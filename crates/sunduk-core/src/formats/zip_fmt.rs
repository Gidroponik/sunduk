use rayon::prelude::*;
use std::cell::RefCell;
use std::fs::{self, File};
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zip::ZipArchive;
use zip::read::ZipArchiveMetadata;

use crate::SundukError;
use crate::deflate::{ChunkCompressor, ParallelDeflate};
use crate::formats::zip_writer::{
    AES_OVERHEAD, AesWriter, CentralRecord, DEFLATED, Packed, STORED, ZipAes, ZipFileWriter, ZipMeta,
};
use crate::formats::{
    Changes, InputItem, Selection, build_listing, collect_input_items, make_entry, summary, test_summary,
};
use crate::io_util::{COPY_BUFFER, CachedReader};
use crate::model::{
    ArchiveFormat, ArchiveListing, CompressionLevel, OperationSummary, PreviewContent, TestSummary,
};
use crate::parallel::{IN_FLIGHT_BUDGET, ordered_parallel, worker_count};
use crate::preview::{build_preview, max_preview_bytes_for_entry};
use crate::progress::{CancelToken, ProgressTracker, TrackedReader};
use crate::security::normalize_archive_entry_path;
use crate::sink::{ExtractRoot, OutputFile, SMALL_FILE, copy_stream, write_large, write_small};

/// Larger files are cut into chunks that are compressed in parallel.
const WHOLE_FILE_LIMIT: u64 = 8 * 1024 * 1024;

type Zip = ZipArchive<CachedReader>;

pub fn list_zip(path: &Path) -> Result<ArchiveListing, SundukError> {
    let archive = ZipArchive::new(CachedReader::open(path)?)?;
    let mut entries = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        // All of this comes from the central directory, so no entry is touched, and an encrypted
        // archive is listed without its password.
        let entry = archive.by_index_data(i)?;
        let Ok(norm) = normalize_archive_entry_path(&entry.name()?) else {
            continue;
        };
        if norm.is_empty() {
            continue;
        }
        entries.push(make_entry(
            norm,
            entry.is_dir(),
            entry.size(),
            Some(entry.compressed_size()),
            entry.last_modified().map(format_zip_time),
            entry.encrypted(),
            Some(format!("{:?}", entry.compression())),
            Some(entry.crc32()),
        ));
    }
    build_listing(path, ArchiveFormat::Zip, entries)
}

/// A file that a worker thread has packed.
enum Prepared {
    Ready(ZipMeta, Packed, Vec<u8>),
    /// Too large for the memory. It is packed in pieces when its turn comes.
    Stream(ZipMeta),
}

/// Create a `.zip` archive, with optional AES-256 encryption.
///
/// Small files are read, compressed and encrypted on all cores. Large files are compressed on all
/// cores too, in chunks. Only the writing is sequential.
pub fn create_zip(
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

    let (file, output) = OutputFile::create(output_path)?;
    let mut writer = ZipFileWriter::new(file);
    add_items(&mut writer, &items, level, password, threads, tracker, cancel)?;
    writer.finish()?;
    output.keep();
    Ok(summary(output_path, ArchiveFormat::Zip, tracker))
}

/// Writes a changed copy of an archive to `file`. Entries that stay are not packed again.
#[allow(clippy::too_many_arguments)]
pub fn update_zip(
    archive_path: &Path,
    file: File,
    changes: &Changes,
    level: CompressionLevel,
    password: Option<&str>,
    threads: usize,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<(), SundukError> {
    let archive = ZipArchive::new(CachedReader::open(archive_path)?)?;
    if archive.offset() != 0 {
        return Err(SundukError::InvalidInput(
            "a ZIP archive with other data in front of it cannot be changed".to_owned(),
        ));
    }
    // The reader looks at names that this module does not have to decode again.
    let mut keep = HashMap::new();
    for i in 0..archive.len() {
        let entry = archive.by_index_data(i)?;
        keep.insert(entry.header_start(), changes.keeps(&entry.name()?));
    }
    let end = archive.central_directory_start();
    let mut source = CachedReader::open(archive_path)?;
    let mut directory = Vec::new();
    source.seek(SeekFrom::Start(end))?;
    source.read_to_end(&mut directory)?;
    let mut records = CentralRecord::parse_all(&directory, end)?;
    // An entry that the reader does not list was hidden by a later one with the same name.
    records.retain(|record| keep.get(&record.offset).copied().unwrap_or(false));

    let copied = records.iter().fold(0u64, |sum, record| sum.saturating_add(record.span));
    tracker.set_totals(changes.file_count(), changes.total_bytes().saturating_add(copied));

    let mut writer = ZipFileWriter::new(file);
    writer.set_comment(archive.comment());
    for record in &records {
        cancel.check()?;
        source.seek(SeekFrom::Start(record.offset))?;
        let mut data = TrackedReader::new((&mut source).take(record.span), tracker, cancel);
        writer.copy_entry(record, &mut data)?;
    }
    add_items(&mut writer, &changes.items, level, password, threads, tracker, cancel)?;
    writer.finish()?;
    Ok(())
}

fn add_items(
    writer: &mut ZipFileWriter,
    items: &[InputItem],
    level: CompressionLevel,
    password: Option<&str>,
    threads: usize,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<(), SundukError> {
    let threads = worker_count(threads);
    ordered_parallel(
        items.len(),
        threads,
        IN_FLIGHT_BUDGET,
        |i| if items[i].size > WHOLE_FILE_LIMIT { 0 } else { items[i].size },
        |i| prepare(&items[i], level, password, tracker, cancel),
        |i, prepared| match prepared {
            Prepared::Ready(meta, packed, data) => writer.add(meta, packed, &data),
            Prepared::Stream(meta) => {
                tracker.set_current_file(&items[i].archive_path);
                add_large(writer, &items[i], meta, level, password, threads, tracker, cancel)
            }
        },
    )
}

thread_local! {
    /// The compressor of this worker thread, together with its level.
    static COMPRESSOR: RefCell<Option<(u32, ChunkCompressor)>> = const { RefCell::new(None) };
}

fn prepare(
    item: &InputItem,
    level: CompressionLevel,
    password: Option<&str>,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<Prepared, SundukError> {
    cancel.check()?;
    let file = if item.is_dir { None } else { Some(File::open(&item.disk_path)?) };
    let modified = match &file {
        Some(file) => file.metadata()?.modified().ok(),
        None => fs::metadata(&item.disk_path)?.modified().ok(),
    };
    let meta = ZipMeta { name: item.archive_path.clone(), is_dir: item.is_dir, modified };
    let Some(file) = file else {
        return Ok(Prepared::Ready(meta, Packed::default(), Vec::new()));
    };
    if item.size > WHOLE_FILE_LIMIT {
        return Ok(Prepared::Stream(meta));
    }

    tracker.set_current_file(&item.archive_path);
    let mut data = Vec::with_capacity(item.size as usize + 1);
    TrackedReader::new(file, tracker, cancel).read_to_end(&mut data)?;
    tracker.inc_files(1);

    let mut packed = Packed {
        method: STORED,
        crc32: crc32fast::hash(&data),
        size: data.len() as u64,
        compressed_size: data.len() as u64,
        encrypted: false,
    };
    if level != CompressionLevel::Store && !data.is_empty() {
        let level = level.gzip_level();
        let compressed = COMPRESSOR.with_borrow_mut(|slot| -> std::io::Result<Vec<u8>> {
            if slot.as_ref().is_none_or(|(of, _)| *of != level) {
                *slot = Some((level, ChunkCompressor::new(level)));
            }
            let mut out = Vec::new();
            if let Some((_, compressor)) = slot {
                compressor.compress(&[], &data, true, &mut out)?;
            }
            Ok(out)
        })?;
        if compressed.len() < data.len() {
            packed.method = DEFLATED;
            data = compressed;
        }
    }
    if let Some(password) = password {
        let (mut aes, header) = ZipAes::new(password)?;
        aes.encrypt(&mut data);
        let mut sealed = Vec::with_capacity(data.len() + AES_OVERHEAD as usize);
        sealed.extend_from_slice(&header);
        sealed.append(&mut data);
        sealed.extend_from_slice(&aes.finish());
        data = sealed;
        packed.encrypted = true;
    }
    packed.compressed_size = data.len() as u64;
    Ok(Prepared::Ready(meta, packed, data))
}

#[allow(clippy::too_many_arguments)]
fn add_large(
    writer: &mut ZipFileWriter,
    item: &InputItem,
    meta: ZipMeta,
    level: CompressionLevel,
    password: Option<&str>,
    threads: usize,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<(), SundukError> {
    let mut reader = TrackedReader::new(File::open(&item.disk_path)?, tracker, cancel);
    let entry = writer.begin(meta, item.size, password.is_some())?;
    let mut packed = match password {
        Some(password) => {
            let mut sealed = AesWriter::new(&mut *writer, password)?;
            let packed = pack_stream(&mut reader, &mut sealed, level, threads)?;
            sealed.finish()?;
            packed
        }
        None => pack_stream(&mut reader, &mut *writer, level, threads)?,
    };
    if password.is_some() {
        packed.encrypted = true;
        packed.compressed_size += AES_OVERHEAD;
    }
    writer.end(entry, packed)?;
    tracker.inc_files(1);
    Ok(())
}

fn pack_stream(
    reader: &mut impl Read,
    out: &mut impl Write,
    level: CompressionLevel,
    threads: usize,
) -> std::io::Result<Packed> {
    if level == CompressionLevel::Store {
        let mut crc = crc32fast::Hasher::new();
        let mut size = 0;
        let mut buf = vec![0u8; COPY_BUFFER];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            crc.update(&buf[..n]);
            size += n as u64;
            out.write_all(&buf[..n])?;
        }
        return Ok(Packed {
            method: STORED,
            crc32: crc.finalize(),
            size,
            compressed_size: size,
            encrypted: false,
        });
    }
    let mut deflate = ParallelDeflate::new(out, level.gzip_level(), threads);
    deflate.copy_from(reader)?;
    let (_, totals) = deflate.finish()?;
    Ok(Packed {
        method: DEFLATED,
        crc32: totals.crc32,
        size: totals.bytes_in,
        compressed_size: totals.bytes_out,
        encrypted: false,
    })
}

/// Opens the archive for one worker thread, without parsing its index again.
fn open_worker(path: &Path, index: &Arc<ZipArchiveMetadata>) -> Result<Zip, SundukError> {
    let reader = CachedReader::open(path)?;
    // SAFETY: `index` was read from the same file. The function is marked unsafe only because a
    // mismatch would give wrong data: each offset is still checked when it is read.
    Ok(unsafe { ZipArchive::unsafe_new_with_metadata(reader, index.clone()) })
}

fn open_entry<'a>(
    archive: &'a mut Zip,
    index: usize,
    password: Option<&str>,
) -> Result<zip::read::ZipFile<'a, CachedReader>, SundukError> {
    if !archive.by_index_data(index)?.encrypted() {
        return Ok(archive.by_index(index)?);
    }
    let password = password.ok_or(SundukError::PasswordRequired)?;
    archive.by_index_decrypt(index, password.as_bytes()).map_err(map_zip_decrypt_error)
}

/// Extract a `.zip` archive on all cores, enforcing Zip-Slip protection on every entry.
#[allow(clippy::too_many_arguments)]
pub fn extract_zip(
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
    let root = ExtractRoot::new(dest_dir, overwrite)?;
    let selection = Selection::new(selected);
    let archive = ZipArchive::new(CachedReader::open(archive_path)?)?;

    // Look at all names before the first file is written, so an unsafe archive leaves nothing.
    let mut files: Vec<(usize, PathBuf, u64)> = Vec::new();
    let mut dirs = Vec::new();
    let mut by_path = HashMap::new();
    for i in 0..archive.len() {
        let entry = archive.by_index_data(i)?;
        let raw_name = entry.name()?;
        let norm = normalize_archive_entry_path(&raw_name)?;
        if norm.is_empty() || !selection.contains(&norm) {
            continue;
        }
        let target = root.target(&raw_name)?;
        if entry.is_dir() {
            dirs.push(target);
            continue;
        }
        if entry.encrypted() && password.is_none() {
            return Err(SundukError::PasswordRequired);
        }
        let file = (i, target, entry.size());
        // Two threads must not write the same file. As usual, the later entry wins.
        match by_path.entry(file.1.to_string_lossy().to_lowercase()) {
            Entry::Occupied(slot) => files[*slot.get()] = file,
            Entry::Vacant(slot) => {
                slot.insert(files.len());
                files.push(file);
            }
        }
    }
    drop(by_path);
    let total_bytes = files.iter().fold(0u64, |sum, (_, _, size)| sum.saturating_add(*size));
    for dir in &dirs {
        root.ensure_dir(dir)?;
    }
    for (_, target, _) in &files {
        root.check_conflict(target)?;
    }
    tracker.set_totals(files.len() as u64, total_bytes);

    let index = archive.metadata();
    let one = |archive: &mut Zip, (i, target, size): &(usize, PathBuf, u64)| {
        cancel.check()?;
        let mut entry = open_entry(archive, *i, password)?;
        tracker.set_current_file(entry.name()?);
        let mut head = Vec::new();
        if *size <= SMALL_FILE {
            head.reserve_exact(*size as usize + 1);
            entry.by_ref().take(SMALL_FILE + 1).read_to_end(&mut head)?;
            if head.len() as u64 <= SMALL_FILE {
                return write_small(&root, target, &head, tracker, cancel);
            }
        }
        // A large file, or one that is larger than its header says.
        let mut data = Cursor::new(head).chain(entry);
        write_large(&root, target, |file| copy_stream(file, &mut data, *size, tracker, cancel))?;
        tracker.inc_files(1);
        Ok(())
    };

    build_rayon_pool(threads)?.install(|| {
        files
            .par_iter()
            .map_init(
                || None::<Zip>,
                |worker, file| {
                    if worker.is_none() {
                        *worker = Some(open_worker(archive_path, &index)?);
                    }
                    worker.as_mut().map_or(Ok(()), |archive| one(archive, file))
                },
            )
            .try_for_each(|result| result)
    })?;

    Ok(summary(dest_dir, ArchiveFormat::Zip, tracker))
}

pub fn test_zip(
    archive_path: &Path,
    password: Option<&str>,
    threads: usize,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<TestSummary, SundukError> {
    cancel.check()?;
    let archive = ZipArchive::new(CachedReader::open(archive_path)?)?;
    let mut files = Vec::new();
    let mut total_bytes = 0u64;
    for i in 0..archive.len() {
        let entry = archive.by_index_data(i)?;
        normalize_archive_entry_path(&entry.name()?)?;
        if !entry.is_dir() {
            files.push(i);
            total_bytes = total_bytes.saturating_add(entry.size());
        }
    }
    tracker.set_totals(files.len() as u64, total_bytes);

    let index = archive.metadata();
    let one = |archive: &mut Zip, buf: &mut Vec<u8>, i: usize| -> Result<(), SundukError> {
        let mut entry = open_entry(archive, i, password)?;
        tracker.set_current_file(entry.name()?);
        loop {
            cancel.check()?;
            // The reader checks the CRC when it reaches the end.
            let n = entry.read(buf)?;
            if n == 0 {
                break;
            }
            tracker.inc_bytes(n as u64);
        }
        tracker.inc_files(1);
        Ok(())
    };
    build_rayon_pool(threads)?.install(|| {
        files
            .par_iter()
            .map_init(
                || None::<(Zip, Vec<u8>)>,
                |worker, i| {
                    if worker.is_none() {
                        *worker = Some((open_worker(archive_path, &index)?, vec![0; COPY_BUFFER]));
                    }
                    worker.as_mut().map_or(Ok(()), |(archive, buf)| one(archive, buf, *i))
                },
            )
            .try_for_each(|result| result)
    })?;

    Ok(test_summary(archive_path, ArchiveFormat::Zip, tracker))
}

pub fn preview_zip(
    archive_path: &Path,
    entry_path: &str,
    password: Option<&str>,
) -> Result<PreviewContent, SundukError> {
    let wanted = normalize_archive_entry_path(entry_path)?;
    let mut archive = ZipArchive::new(CachedReader::open(archive_path)?)?;
    let index = archive
        .index_for_name(&wanted)
        .or_else(|| {
            // The name in the archive can have other separators than the normalized one.
            (0..archive.len()).find(|i| {
                matches!(archive.name_for_index(*i), Some(Ok(name))
                    if normalize_archive_entry_path(&name).is_ok_and(|norm| norm == wanted))
            })
        })
        .ok_or_else(|| SundukError::EntryNotFound(entry_path.to_owned()))?;

    let entry = open_entry(&mut archive, index, password)?;
    if entry.is_dir() {
        return Err(SundukError::InvalidInput("cannot preview a directory entry".to_owned()));
    }
    let total = entry.size();
    let mut buf = Vec::new();
    entry.take(max_preview_bytes_for_entry(&wanted) as u64 + 1).read_to_end(&mut buf)?;
    Ok(build_preview(&wanted, &buf, total))
}

fn map_zip_decrypt_error(err: zip::result::ZipError) -> SundukError {
    match err {
        zip::result::ZipError::InvalidPassword => SundukError::InvalidPassword,
        zip::result::ZipError::UnsupportedArchive(msg)
            if msg.to_ascii_lowercase().contains("password") =>
        {
            SundukError::PasswordRequired
        }
        other => other.into(),
    }
}

fn format_zip_time(dt: zip::DateTime) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second()
    )
}

fn build_rayon_pool(threads: usize) -> Result<rayon::ThreadPool, SundukError> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(worker_count(threads))
        .build()
        .map_err(|e| SundukError::Other(format!("failed to initialize worker pool: {e}")))
}
