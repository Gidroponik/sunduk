use sevenz_rust2::encoder_options::{AesEncoderOptions, Lzma2Options};
use sevenz_rust2::{
    Archive, ArchiveEntry as SevenZEntry, ArchiveWriter, BlockDecoder, EncoderConfiguration,
    EncoderMethod, Error as SevenZError, NtTime, Password, PreparedBlock, SourceReader,
    prepare_block,
};
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::SundukError;
use crate::deflate::ChunkCompressor;
use crate::formats::{
    Changes, InputItem, Selection, build_listing, collect_input_items, format_unix_timestamp, make_entry,
    summary, test_summary,
};
use crate::io_util::{COPY_BUFFER, CachedReader};
use crate::model::{
    ArchiveFormat, ArchiveListing, CompressionLevel, OperationSummary, PreviewContent, TestSummary,
};
use crate::parallel::{ordered_parallel, threads_for_memory, worker_count};
use crate::preview::{build_preview, max_preview_bytes_for_entry};
use crate::progress::{CancelToken, ProgressTracker, TrackedReader};
use crate::security::normalize_archive_entry_path;
use crate::sink::{ExtractRoot, FileSink, OutputFile};

const MIB: u64 = 1024 * 1024;

fn to_password(password: Option<&str>) -> Password {
    password.map(Password::from).unwrap_or_else(Password::empty)
}

fn open_archive(path: &Path, password: &Password) -> Result<Archive, SundukError> {
    let mut reader = CachedReader::open(path)?;
    Archive::read(&mut reader, password).map_err(|e| map_7z_error(e, !password.is_empty()))
}

pub fn list_7z(path: &Path, password: Option<&str>) -> Result<ArchiveListing, SundukError> {
    let archive = open_archive(path, &to_password(password))?;
    let methods: Vec<String> = archive.blocks.iter().map(method_name).collect();
    let mut files_in_block = vec![0u32; archive.blocks.len()];
    for (file, block) in archive.files.iter().zip(&archive.stream_map.file_block_index) {
        if let (true, Some(block)) = (file.has_stream, block) {
            files_in_block[*block] += 1;
        }
    }

    let mut entries = Vec::with_capacity(archive.files.len());
    for (i, file) in archive.files.iter().enumerate() {
        let Ok(norm) = normalize_archive_entry_path(file.name()) else {
            continue;
        };
        if norm.is_empty() {
            continue;
        }
        let block = archive.stream_map.file_block_index[i].filter(|_| file.has_stream);
        // Files that share a block are packed together, so none of them has a size of its own.
        let packed = block.filter(|block| files_in_block[*block] == 1).and_then(|block| {
            let stream = archive.stream_map.block_first_pack_stream_index()[block];
            archive.pack_sizes().get(stream).copied()
        });
        entries.push(make_entry(
            norm,
            file.is_directory(),
            file.size,
            packed,
            file.has_last_modified_date.then(|| format_nt_time(file.last_modified_date)).flatten(),
            block.is_some() && archive.is_file_encrypted(i),
            block.map(|block| methods[block].clone()),
            file.has_crc.then_some(file.crc as u32),
        ));
    }
    build_listing(path, ArchiveFormat::SevenZ, entries)
}

fn is_encrypted(block: &sevenz_rust2::Block) -> bool {
    block.coders.iter().any(|coder| coder.encoder_method_id() == EncoderMethod::ID_AES256_SHA256)
}

fn method_name(block: &sevenz_rust2::Block) -> String {
    let names: Vec<&str> = block
        .coders
        .iter()
        .filter_map(|coder| EncoderMethod::by_id(coder.encoder_method_id()))
        .filter(|method| method.id() != EncoderMethod::ID_AES256_SHA256)
        .map(|method| method.name())
        .collect();
    if names.is_empty() { "7z".to_owned() } else { names.join("+") }
}

fn format_nt_time(time: NtTime) -> Option<String> {
    let since_1970 = u64::from(time).checked_sub(u64::from(NtTime::UNIX_EPOCH))?;
    format_unix_timestamp(since_1970 / 10_000_000)
}

/// How the files are split into blocks. Files in one block are packed together ("solid"), and the
/// blocks are packed in parallel.
struct Plan {
    block_size: u64,
    threads: usize,
    lzma2: Option<Lzma2Options>,
    aes: Option<AesEncoderOptions>,
    preset: u32,
}

impl Plan {
    fn new(
        level: CompressionLevel,
        password: Option<&str>,
        total_bytes: u64,
        threads: usize,
    ) -> Self {
        let (dict, min_block, max_block) = match level {
            CompressionLevel::Store => (0, 4 * MIB, 16 * MIB),
            CompressionLevel::Fast => (MIB, 2 * MIB, 16 * MIB),
            CompressionLevel::Normal => (8 * MIB, 4 * MIB, 32 * MIB),
            CompressionLevel::Maximum => (64 * MIB, 16 * MIB, 128 * MIB),
        };
        // Smaller blocks for less data, so that all threads have something to do.
        let block_size = (total_bytes / threads as u64).clamp(min_block, max_block);
        let preset = level.sevenz_level();
        let dict = dict.min(block_size.next_power_of_two());
        let lzma2 = (level != CompressionLevel::Store).then(|| {
            let mut options = Lzma2Options::from_level(preset);
            options.set_dictionary_size(dict as u32);
            options
        });
        // The match finder needs up to twelve times the dictionary.
        let threads = threads_for_memory(threads, dict * 12 + block_size * 2);
        Self {
            block_size,
            threads,
            lzma2,
            aes: password.map(|pw| AesEncoderOptions::new(Password::from(pw))),
            preset,
        }
    }

    fn methods(&self, lzma2: Option<Lzma2Options>) -> Vec<EncoderConfiguration> {
        let mut methods: Vec<EncoderConfiguration> = Vec::new();
        if let Some(aes) = &self.aes {
            methods.push(aes.clone().into());
        }
        methods.push(match lzma2 {
            Some(options) => options.into(),
            None => EncoderConfiguration::new(EncoderMethod::COPY),
        });
        methods
    }

    /// Methods for one file that is packed on all threads.
    fn stream_methods(&self, packed: bool, cancel: &CancelToken) -> Vec<EncoderConfiguration> {
        let lzma2 = self.lzma2.as_ref().filter(|_| !packed).map(|_| {
            let mut options =
                Lzma2Options::from_level_mt(self.preset, self.threads as u32, self.block_size);
            options.set_cancellation(cancel.cancel_flag());
            options
        });
        self.methods(lzma2)
    }
}

/// Entry with the times and the attributes of the file. Some programs tell folders from empty
/// files by the attributes alone.
fn new_entry(item: &InputItem) -> SevenZEntry {
    let mut entry = SevenZEntry::from_path(&item.disk_path, item.archive_path.clone());
    if let Ok(meta) = fs::metadata(&item.disk_path) {
        entry.has_windows_attributes = true;
        entry.windows_attributes = meta.file_attributes();
    }
    entry
}

enum Job {
    /// Files that make up one block, and whether their data is packed already.
    Block(Vec<usize>, bool),
    /// A file that is larger than a block.
    Stream(usize, bool),
}

pub fn create_7z(
    inputs: &[PathBuf],
    output_path: &Path,
    level: CompressionLevel,
    password: Option<&str>,
    threads: usize,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<OperationSummary, SundukError> {
    cancel.check()?;
    let (items, total_bytes) = collect_input_items(inputs, output_path)?;
    let file_count = items.iter().filter(|i| !i.is_dir).count() as u64;
    tracker.set_totals(file_count, total_bytes);

    let threads = worker_count(threads);
    let plan = Plan::new(level, password, total_bytes, threads);

    let (file, output) = OutputFile::create(output_path)?;
    let mut writer = ArchiveWriter::new(file).map_err(|e| map_7z_error(e, false))?;
    // As in 7-Zip, the names stay readable, so an encrypted archive can be opened and browsed.
    writer.set_encrypt_header(false);
    add_items(&mut writer, &items, &plan, level, threads, tracker, cancel)?;
    writer.finish()?;
    output.keep();
    Ok(summary(output_path, ArchiveFormat::SevenZ, tracker))
}

/// Writes a changed copy of an archive to `file`. Only blocks that lose an entry are packed again.
#[allow(clippy::too_many_arguments)]
pub fn update_7z(
    archive_path: &Path,
    file: File,
    changes: &Changes,
    level: CompressionLevel,
    password: Option<&str>,
    threads: usize,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<(), SundukError> {
    let archive_password = to_password(password);
    let archive = open_archive(archive_path, &archive_password)?;
    let threads = worker_count(threads);
    let plan = Plan::new(level, password, changes.total_bytes(), threads);
    let copied = fs::metadata(archive_path)?.len();
    tracker.set_totals(changes.file_count(), changes.total_bytes().saturating_add(copied));

    let mut writer = ArchiveWriter::new(file).map_err(|e| map_7z_error(e, false))?;
    // Names that were hidden must not become readable.
    let hidden_names = password.is_some() && has_encrypted_header(archive_path)?;
    writer.set_encrypt_header(hidden_names);

    for entry in archive.files.iter().filter(|entry| !entry.has_stream) {
        if changes.keeps(entry.name()) {
            writer
                .push_archive_entry::<File>(entry.clone(), None)
                .map_err(|e| map_7z_error(e, false))?;
        }
    }
    // (entries that stay, entries that go) for each block
    let mut counts = vec![(0usize, 0usize); archive.blocks.len()];
    for (entry, block) in archive.files.iter().zip(&archive.stream_map.file_block_index) {
        if let (true, Some(block)) = (entry.has_stream, block) {
            let count = &mut counts[*block];
            if changes.keeps(entry.name()) { count.0 += 1 } else { count.1 += 1 }
        }
    }
    let mut source = CachedReader::open(archive_path)?;
    for (block, (stay, go)) in counts.into_iter().enumerate() {
        cancel.check()?;
        if stay == 0 {
            continue;
        }
        if go == 0 {
            let mut source = TrackedReader::new(&mut source, tracker, cancel);
            writer
                .push_raw_block(&archive, block, &mut source, |entry| entry.name().to_owned())
                .map_err(|e| map_7z_error(e, false))?;
        } else {
            if password.is_none() && is_encrypted(&archive.blocks[block]) {
                return Err(SundukError::PasswordRequired);
            }
            repack_block(&mut writer, &archive, block, &mut source, changes, &plan, password, cancel)?;
        }
    }
    add_items(&mut writer, &changes.items, &plan, level, threads, tracker, cancel)?;
    if hidden_names {
        // The writer takes the key for the names from the methods that are set last.
        writer.set_content_methods(plan.methods(None));
    }
    writer.finish()?;
    Ok(())
}

/// Packs the entries of a block that stay.
#[allow(clippy::too_many_arguments)]
fn repack_block(
    writer: &mut ArchiveWriter<File>,
    archive: &Archive,
    block: usize,
    source: &mut CachedReader,
    changes: &Changes,
    plan: &Plan,
    password: Option<&str>,
    cancel: &CancelToken,
) -> Result<(), SundukError> {
    let has_password = password.is_some();
    let password = to_password(password);
    let mut small: Vec<(SevenZEntry, Vec<u8>)> = Vec::new();
    let mut small_bytes = 0;
    let mut failure = None;
    let methods = Arc::new(plan.methods(plan.lzma2.clone()));
    let flush = |writer: &mut ArchiveWriter<File>, small: &mut Vec<(SevenZEntry, Vec<u8>)>| {
        let (entries, data): (Vec<_>, Vec<_>) = std::mem::take(small).into_iter().unzip();
        let readers =
            data.into_iter().map(|data| SourceReader::new(io::Cursor::new(data))).collect();
        prepare_block(methods.clone(), entries, readers)
            .and_then(|block| writer.push_prepared_block(block).map(|_| ()))
            .map_err(|e| map_7z_error(e, false))
    };
    let result = BlockDecoder::new(plan.threads as u32, block, archive, &password, source)
        .for_each_entries(&mut |entry, reader| {
            if !entry.has_stream || !changes.keeps(entry.name()) {
                return Ok(true);
            }
            let step = || -> Result<(), SundukError> {
                cancel.check()?;
                let mut reader = CheckedReader::new(reader, entry);
                if entry.size > plan.block_size {
                    writer.set_content_methods(plan.stream_methods(false, cancel));
                    writer
                        .push_archive_entry(entry.clone(), Some(&mut reader))
                        .map_err(|e| map_7z_error(e, false))?;
                    return reader.finish();
                }
                let mut data = Vec::new();
                reader.read_to_end(&mut data)?;
                reader.finish()?;
                small_bytes += data.len() as u64;
                small.push((entry.clone(), data));
                if small_bytes >= plan.block_size {
                    small_bytes = 0;
                    flush(writer, &mut small)?;
                }
                Ok(())
            };
            step().map_err(|err| match err {
                SundukError::Io(io) if io.raw_os_error().is_none() => io.into(),
                other => {
                    failure = Some(other);
                    SevenZError::Other("stopped".into())
                }
            })?;
            Ok(true)
        });
    if let Some(failure) = failure {
        return Err(failure);
    }
    result.map_err(|e| map_7z_error(e, has_password))?;
    flush(writer, &mut small)
}

/// Makes sure that damaged data does not get a new, matching checksum.
struct CheckedReader<R> {
    inner: R,
    crc: crc32fast::Hasher,
    expected: Option<u32>,
}

impl<R: Read> CheckedReader<R> {
    fn new(inner: R, entry: &SevenZEntry) -> Self {
        let expected = entry.has_crc.then_some(entry.crc as u32);
        Self { inner, crc: crc32fast::Hasher::new(), expected }
    }

    fn finish(self) -> Result<(), SundukError> {
        if self.expected.is_some_and(|expected| expected != self.crc.finalize()) {
            return Err(io::Error::other("checksum mismatch").into());
        }
        Ok(())
    }
}

impl<R: Read> Read for CheckedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.crc.update(&buf[..n]);
        Ok(n)
    }
}

/// Whether the names in the archive need a password.
fn has_encrypted_header(path: &Path) -> Result<bool, SundukError> {
    match open_archive(path, &Password::empty()) {
        Ok(_) => Ok(false),
        Err(SundukError::PasswordRequired | SundukError::InvalidPassword) => Ok(true),
        Err(err) => Err(err),
    }
}

fn add_items(
    writer: &mut ArchiveWriter<File>,
    items: &[InputItem],
    plan: &Plan,
    level: CompressionLevel,
    threads: usize,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<(), SundukError> {
    let jobs = plan_jobs(items, plan, level, threads, cancel)?;

    // Entries without data belong to no block.
    for item in items.iter().filter(|item| item.is_dir || item.size == 0) {
        let mut entry = new_entry(item);
        entry.has_stream = false;
        writer.push_archive_entry::<File>(entry, None).map_err(|e| map_7z_error(e, false))?;
        if !item.is_dir {
            tracker.inc_files(1);
        }
    }

    let packed_methods = Arc::new(plan.methods(None));
    let lzma_methods = Arc::new(plan.methods(plan.lzma2.clone()));
    let pack_block = |files: &[usize], packed: bool| -> Result<PreparedBlock, SundukError> {
        cancel.check()?;
        let entries = files.iter().map(|i| new_entry(&items[*i])).collect();
        let readers = files
            .iter()
            .map(|i| SourceReader::new(LazyFile::new(&items[*i], tracker, cancel)))
            .collect();
        let methods = if packed { &packed_methods } else { &lzma_methods };
        prepare_block(methods.clone(), entries, readers).map_err(|e| map_7z_error(e, false))
    };

    ordered_parallel(
        jobs.len(),
        plan.threads,
        plan.block_size * plan.threads as u64 * 2,
        |i| if matches!(jobs[i], Job::Block(..)) { plan.block_size } else { 0 },
        |i| match &jobs[i] {
            Job::Block(files, packed) => pack_block(files, *packed).map(Some),
            Job::Stream(..) => Ok(None),
        },
        |i, block| {
            if let Some(block) = block {
                writer.push_prepared_block(block).map_err(|e| map_7z_error(e, false))?;
            } else if let Job::Stream(index, packed) = &jobs[i] {
                let item = &items[*index];
                writer.set_content_methods(plan.stream_methods(*packed, cancel));
                writer
                    .push_archive_entry(
                        new_entry(item),
                        Some(LazyFile::new(item, tracker, cancel)),
                    )
                    .map_err(|e| map_7z_error(e, false))?;
            }
            Ok(())
        },
    )
}

fn plan_jobs(
    items: &[InputItem],
    plan: &Plan,
    level: CompressionLevel,
    threads: usize,
    cancel: &CancelToken,
) -> Result<Vec<Job>, SundukError> {
    let mut files: Vec<(usize, bool)> =
        (0..items.len()).filter(|i| !items[*i].is_dir && items[*i].size > 0).map(|i| (i, false)).collect();

    // LZMA is slow, and slowest on data that it cannot shrink. "Maximum" tries regardless.
    if matches!(level, CompressionLevel::Fast | CompressionLevel::Normal) {
        let indexes: Vec<usize> = files.iter().map(|(i, _)| *i).collect();
        ordered_parallel(
            files.len(),
            threads,
            u64::MAX,
            |_| 0,
            |n| {
                cancel.check()?;
                Ok(is_packed_already(&items[indexes[n]]))
            },
            |n, packed| {
                files[n].1 = packed;
                Ok(())
            },
        )?;
    }

    // Files of one kind next to each other share more of their content.
    files.sort_by_cached_key(|(i, packed)| {
        let path = items[*i].archive_path.to_lowercase();
        let name = path.rsplit('/').next().unwrap_or(&path);
        let extension = name.rsplit_once('.').map_or("", |(_, ext)| ext).to_owned();
        (*packed, extension, path)
    });

    let mut jobs = Vec::new();
    let mut block = Vec::new();
    let mut block_bytes = 0;
    let mut block_packed = false;
    let mut streams = Vec::new();
    for (i, packed) in files {
        let size = items[i].size;
        if size > plan.block_size {
            streams.push(Job::Stream(i, packed));
            continue;
        }
        if !block.is_empty() && (block_packed != packed || block_bytes + size > plan.block_size) {
            jobs.push(Job::Block(std::mem::take(&mut block), block_packed));
            block_bytes = 0;
        }
        block_packed = packed;
        block_bytes += size;
        block.push(i);
    }
    if !block.is_empty() {
        jobs.push(Job::Block(block, block_packed));
    }
    // Large files use all threads themselves, so they come after the parallel part.
    jobs.append(&mut streams);
    Ok(jobs)
}

/// Compresses a few samples of a file to see whether it holds packed data, such as a video.
fn is_packed_already(item: &InputItem) -> bool {
    const SAMPLE: u64 = 64 * 1024;
    const SAMPLES: u64 = 4;
    if item.size < 8 * SAMPLE {
        return false;
    }
    let sample = || -> io::Result<bool> {
        let mut file = File::open(&item.disk_path)?;
        let mut compressor = ChunkCompressor::new(1);
        let mut packed = Vec::new();
        let mut read = 0;
        for i in 0..SAMPLES {
            file.seek(SeekFrom::Start((item.size - SAMPLE) / (SAMPLES - 1) * i))?;
            let mut data = Vec::with_capacity(SAMPLE as usize);
            read += file.by_ref().take(SAMPLE).read_to_end(&mut data)?;
            compressor.compress(&[], &data, true, &mut packed)?;
        }
        Ok(packed.len() * 100 > read * 98)
    };
    sample().unwrap_or(false)
}

/// Input file that is open only while it is read.
struct LazyFile<'a> {
    item: &'a InputItem,
    file: Option<TrackedReader<'a, BufReader<File>>>,
    done: bool,
    tracker: &'a ProgressTracker,
    cancel: &'a CancelToken,
}

impl<'a> LazyFile<'a> {
    fn new(item: &'a InputItem, tracker: &'a ProgressTracker, cancel: &'a CancelToken) -> Self {
        Self { item, file: None, done: false, tracker, cancel }
    }
}

impl Read for LazyFile<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        let file = match &mut self.file {
            Some(file) => file,
            slot => {
                self.tracker.set_current_file(&self.item.archive_path);
                let capacity = (self.item.size as usize).clamp(4096, COPY_BUFFER);
                let file = BufReader::with_capacity(capacity, File::open(&self.item.disk_path)?);
                slot.insert(TrackedReader::new(file, self.tracker, self.cancel))
            }
        };
        let n = file.read(buf)?;
        if n == 0 {
            self.done = true;
            self.file = None;
            self.tracker.inc_files(1);
        }
        Ok(n)
    }
}

/// Visits the wanted files with data. Blocks are decoded in parallel.
///
/// `visit` must read the entry to its end, which also checks the CRC.
fn for_each_file(
    archive_path: &Path,
    archive: &Archive,
    password: &Password,
    threads: usize,
    wanted: impl Fn(&SevenZEntry) -> Result<bool, SundukError> + Sync,
    visit: impl Fn(&SevenZEntry, &mut dyn Read) -> Result<(), SundukError> + Sync,
) -> Result<(), SundukError> {
    let mut left = vec![0usize; archive.blocks.len()];
    for (file, block) in archive.files.iter().zip(&archive.stream_map.file_block_index) {
        if let (true, Some(block)) = (file.has_stream, block) {
            left[*block] += usize::from(wanted(file)?);
        }
    }
    // Large blocks first, so that no thread is left alone with one at the end.
    let mut blocks: Vec<usize> = (0..left.len()).filter(|block| left[*block] > 0).collect();
    blocks.sort_by_key(|block| std::cmp::Reverse(archive.blocks[*block].get_unpack_size()));
    let largest = blocks.first().map_or(0, |block| archive.blocks[*block].get_unpack_size());

    let threads = worker_count(threads);
    // A decoder keeps a dictionary in memory, which is never larger than its block needs it to be.
    let parallel = threads_for_memory(threads.min(blocks.len()), largest.min(128 * MIB) + 8 * MIB);
    let threads_per_block = threads.div_ceil(parallel.max(1)) as u32;

    ordered_parallel(
        blocks.len(),
        parallel,
        u64::MAX,
        |_| 0,
        |n| {
            let block = blocks[n];
            let mut left = left[block];
            let mut failure = None;
            let mut source = CachedReader::open(archive_path)?;
            let result =
                BlockDecoder::new(threads_per_block, block, archive, password, &mut source)
                    .for_each_entries(&mut |entry, reader| {
                        let mut step = || -> Result<bool, SundukError> {
                            if !entry.has_stream || !wanted(entry)? {
                                // The decoder skips over data that is not read.
                                return Ok(true);
                            }
                            visit(entry, reader)?;
                            left -= 1;
                            Ok(left > 0)
                        };
                        step().map_err(|err| match err {
                            // Bad data and a wrong password look the same, so 7z decides.
                            SundukError::Io(io) if io.raw_os_error().is_none() => io.into(),
                            other => {
                                failure = Some(other);
                                SevenZError::Other("stopped".into())
                            }
                        })
                    });
            match (failure, result) {
                (Some(failure), _) => Err(failure),
                (None, result) => {
                    result.map(|_| ()).map_err(|e| map_7z_error(e, !password.is_empty()))
                }
            }
        },
        |_, ()| Ok(()),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn extract_7z(
    archive_path: &Path,
    dest_dir: &Path,
    password: Option<&str>,
    selected: &[String],
    overwrite: bool,
    threads: usize,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<OperationSummary, SundukError> {
    cancel.check()?;
    let password = to_password(password);
    let archive = open_archive(archive_path, &password)?;
    let root = ExtractRoot::new(dest_dir, overwrite)?;
    let selection = Selection::new(selected);
    let wanted = |entry: &SevenZEntry| -> Result<bool, SundukError> {
        let norm = normalize_archive_entry_path(entry.name())?;
        Ok(!norm.is_empty() && !entry.is_anti_item && selection.contains(&norm))
    };

    // Check every name before the first file is written.
    let mut files = 0u64;
    let mut bytes = 0u64;
    let mut empty_files = Vec::new();
    let mut dirs = Vec::new();
    for (i, entry) in archive.files.iter().enumerate() {
        if !wanted(entry)? {
            continue;
        }
        if password.is_empty() && archive.is_file_encrypted(i) {
            return Err(SundukError::PasswordRequired);
        }
        let target = root.target(entry.name())?;
        if entry.is_directory() {
            dirs.push(target);
            continue;
        }
        files += 1;
        bytes = bytes.saturating_add(entry.size);
        if !entry.has_stream {
            empty_files.push(target);
        }
    }
    tracker.set_totals(files, bytes);
    for dir in &dirs {
        root.ensure_dir(dir)?;
    }

    let writers = worker_count(threads);
    FileSink::run(&root, writers, tracker, cancel, |sink| {
        for_each_file(archive_path, &archive, &password, threads, wanted, |entry, reader| {
            tracker.set_current_file(entry.name());
            sink.store(root.target(entry.name())?, reader, entry.size)
        })?;
        // These come last, so a wrong password leaves no files.
        empty_files.into_iter().try_for_each(|target| sink.submit(target, Vec::new()))
    })?;
    Ok(summary(dest_dir, ArchiveFormat::SevenZ, tracker))
}

pub fn test_7z(
    archive_path: &Path,
    password: Option<&str>,
    threads: usize,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<TestSummary, SundukError> {
    cancel.check()?;
    let password = to_password(password);
    let archive = open_archive(archive_path, &password)?;
    let mut files = 0u64;
    for entry in &archive.files {
        normalize_archive_entry_path(entry.name())?;
        files += u64::from(!entry.is_directory());
        if !entry.is_directory() && !entry.has_stream {
            tracker.inc_files(1);
        }
    }
    tracker.set_totals(files, archive.files.iter().map(|f| f.size).fold(0, u64::saturating_add));

    for_each_file(archive_path, &archive, &password, threads, |_| Ok(true), |entry, reader| {
        tracker.set_current_file(entry.name());
        let mut reader = TrackedReader::new(reader, tracker, cancel);
        let mut buf = vec![0u8; (entry.size as usize).clamp(4096, COPY_BUFFER)];
        while reader.read(&mut buf)? > 0 {}
        tracker.inc_files(1);
        Ok(())
    })?;
    Ok(test_summary(archive_path, ArchiveFormat::SevenZ, tracker))
}

pub fn preview_7z(
    archive_path: &Path,
    entry_path: &str,
    password: Option<&str>,
) -> Result<PreviewContent, SundukError> {
    let wanted = normalize_archive_entry_path(entry_path)?;
    let limit = max_preview_bytes_for_entry(&wanted) as u64 + 1;
    let password = to_password(password);
    let archive = open_archive(archive_path, &password)?;
    let index = archive
        .files
        .iter()
        .position(|file| {
            !file.is_directory()
                && normalize_archive_entry_path(file.name()).is_ok_and(|norm| norm == wanted)
        })
        .ok_or_else(|| SundukError::EntryNotFound(entry_path.to_owned()))?;
    let file = &archive.files[index];
    let mut data = Vec::new();
    if let (true, Some(block)) = (file.has_stream, archive.stream_map.file_block_index[index]) {
        let mut source = CachedReader::open(archive_path)?;
        let threads = worker_count(0) as u32;
        BlockDecoder::new(threads, block, &archive, &password, &mut source)
            .for_each_entries(&mut |entry, reader| {
                if !std::ptr::eq(entry, file) {
                    return Ok(true);
                }
                reader.take(limit).read_to_end(&mut data)?;
                Ok(false)
            })
            .map_err(|e| map_7z_error(e, !password.is_empty()))?;
    }
    Ok(build_preview(&wanted, &data, file.size))
}

fn map_7z_error(err: SevenZError, has_password: bool) -> SundukError {
    match err {
        SevenZError::PasswordRequired => SundukError::PasswordRequired,
        SevenZError::MaybeBadPassword(_) if has_password => SundukError::InvalidPassword,
        SevenZError::MaybeBadPassword(_) => SundukError::PasswordRequired,
        // An encrypted list of names turns into garbage when the password is wrong.
        SevenZError::ChecksumVerificationFailed | SevenZError::NextHeaderCrcMismatch
            if has_password =>
        {
            SundukError::InvalidPassword
        }
        SevenZError::Io(err, _) if err.raw_os_error().is_some() => SundukError::Io(err),
        other => SundukError::SevenZ(other.to_string()),
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_data_is_recognized() {
        let dir = tempfile::tempdir().unwrap();
        let text = dir.path().join("text");
        fs::write(&text, "some words that repeat ".repeat(40_000)).unwrap();
        let noise = dir.path().join("noise");
        let mut seed = 7u64;
        let data: Vec<u8> = (0..900_000)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed >> 32) as u8
            })
            .collect();
        fs::write(&noise, data).unwrap();
        let item = |path: &Path| InputItem {
            disk_path: path.to_path_buf(),
            archive_path: String::new(),
            is_dir: false,
            size: fs::metadata(path).unwrap().len(),
        };
        assert!(!is_packed_already(&item(&text)));
        assert!(is_packed_already(&item(&noise)));
    }
}
