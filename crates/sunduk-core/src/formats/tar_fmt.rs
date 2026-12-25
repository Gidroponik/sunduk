use flate2::read::MultiGzDecoder;
use std::fs::{self, File, Metadata};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use tar::{Archive, Builder, Entry, EntryType, Header, PaxExtensions};

use crate::SundukError;
use crate::deflate::ParallelGzip;
use crate::formats::{
    Changes, InputItem, Selection, build_listing, collect_input_items, format_unix_timestamp, make_entry,
    summary, test_summary, zstd_fmt,
};
use crate::io_util::{COPY_BUFFER, CachedReader, ReadAhead};
use crate::model::{
    ArchiveEntry, ArchiveFormat, ArchiveListing, CompressionLevel, OperationSummary, PreviewContent,
    TestSummary,
};
use crate::parallel::{IN_FLIGHT_BUDGET, ordered_parallel, worker_count};
use crate::preview::{build_preview, max_preview_bytes_for_entry};
use crate::progress::{CancelToken, CountedReader, ProgressTracker, TrackedReader};
use crate::security::normalize_archive_entry_path;
use crate::sink::{ExtractRoot, FileSink, OutputFile, copy_stream, write_large};

/// Names are far shorter than this. The limit keeps a damaged archive from filling the memory.
const MAX_EXTENSION: u64 = 1024 * 1024;

/// Larger files are read when their turn comes, not in advance.
const PRELOAD_LIMIT: u64 = 4 * 1024 * 1024;

/// Opens the data inside a compressed file.
fn open_decoder(path: &Path, format: ArchiveFormat) -> Result<Box<dyn Read + Send>, SundukError> {
    decoder(File::open(path)?, format)
}

fn decoder<'a>(
    file: impl Read + Send + 'a,
    format: ArchiveFormat,
) -> Result<Box<dyn Read + Send + 'a>, SundukError> {
    let file = BufReader::with_capacity(COPY_BUFFER, file);
    Ok(match format {
        ArchiveFormat::TarGz | ArchiveFormat::Gz => Box::new(MultiGzDecoder::new(file)),
        ArchiveFormat::TarZst | ArchiveFormat::Zst => Box::new(zstd_fmt::decoder(file)?),
        _ => Box::new(file),
    })
}

/// Like [`open_decoder`], but decodes on another thread and reports the progress of the reading.
/// The unpacked size of these formats is not known in advance.
pub fn open_tracked(
    path: &Path,
    format: ArchiveFormat,
    tracker: &ProgressTracker,
) -> Result<Box<dyn Read>, SundukError> {
    let file = File::open(path)?;
    let counter = tracker.track_input(file.metadata()?.len());
    let decoder = decoder(CountedReader::new(file, counter), format)?;
    // A plain TAR needs no decoding, so another thread would only add work.
    Ok(if format == ArchiveFormat::Tar { decoder } else { Box::new(ReadAhead::new(decoder)) })
}

pub fn list_tar(path: &Path, format: ArchiveFormat) -> Result<ArchiveListing, SundukError> {
    let mut entries = Vec::new();
    if format == ArchiveFormat::Tar {
        // Jumps from header to header.
        let mut archive = Archive::new(CachedReader::open(path)?);
        for entry in archive.entries_with_seek()? {
            entries.extend(list_entry(&entry?)?);
        }
    } else {
        let mut archive = Archive::new(open_decoder(path, format)?);
        for entry in archive.entries()? {
            entries.extend(list_entry(&entry?)?);
        }
    }
    build_listing(path, format, entries)
}

fn list_entry<R: Read>(entry: &Entry<'_, R>) -> Result<Option<ArchiveEntry>, SundukError> {
    let norm = normalize_archive_entry_path(&entry.path()?.to_string_lossy())?;
    if norm.is_empty() {
        return Ok(None);
    }
    let header = entry.header();
    Ok(Some(make_entry(
        norm,
        header.entry_type().is_dir(),
        entry.size(),
        None,
        header.mtime().ok().and_then(format_unix_timestamp),
        false,
        Some("TAR".to_owned()),
        None,
    )))
}

pub fn create_tar_or_gz(
    inputs: &[PathBuf],
    output_path: &Path,
    format: ArchiveFormat,
    level: CompressionLevel,
    threads: usize,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<OperationSummary, SundukError> {
    cancel.check()?;
    let threads = worker_count(threads);

    if format == ArchiveFormat::Gz {
        let [src] = inputs else {
            return Err(single_file_only());
        };
        if !src.is_file() {
            return Err(single_file_only());
        }
        let mut reader = open_single(src, tracker, cancel)?;
        let (file, output) = OutputFile::create(output_path)?;
        let mut encoder = ParallelGzip::new(file, level.gzip_level(), threads)?;
        encoder.copy_from(&mut reader)?;
        encoder.finish()?;
        output.keep();
        tracker.inc_files(1);
        return Ok(summary(output_path, format, tracker));
    }

    let (items, total_bytes) = collect_input_items(inputs, output_path)?;
    let file_count = items.iter().filter(|i| !i.is_dir).count() as u64;
    tracker.set_totals(file_count, total_bytes);

    let (file, output) = OutputFile::create(output_path)?;
    write_tar(file, format, level, threads, total_bytes, |builder| {
        write_tar_items(builder, &items, threads, tracker, cancel)
    })?;
    output.keep();
    Ok(summary(output_path, format, tracker))
}

/// Runs `fill` on a new TAR archive that is packed as `format` asks. `size` is how much data to
/// expect.
pub fn write_tar(
    file: File,
    format: ArchiveFormat,
    level: CompressionLevel,
    threads: usize,
    size: u64,
    fill: impl FnOnce(&mut Builder<&mut dyn Write>) -> Result<(), SundukError>,
) -> Result<(), SundukError> {
    let fill = |out: &mut dyn Write| -> Result<(), SundukError> {
        let mut builder = Builder::new(out);
        fill(&mut builder)?;
        builder.into_inner()?;
        Ok(())
    };
    match format {
        ArchiveFormat::TarGz => {
            let mut encoder = ParallelGzip::new(file, level.gzip_level(), threads)?;
            fill(&mut encoder)?;
            encoder.finish()?;
        }
        ArchiveFormat::TarZst => {
            // TAR writes in small pieces, and each call into zstd takes a lock.
            let encoder = zstd_fmt::encoder(file, level, threads, size)?;
            let mut out = BufWriter::with_capacity(COPY_BUFFER, encoder);
            fill(&mut out)?;
            out.into_inner().map_err(|e| e.into_error())?.finish()?.flush()?;
        }
        _ => {
            let mut out = BufWriter::with_capacity(COPY_BUFFER, file);
            fill(&mut out)?;
            out.flush()?;
        }
    }
    Ok(())
}

/// Writes a changed copy of an archive to `file`. Entries that stay keep all of their metadata,
/// but the stream around them has to be packed again.
#[allow(clippy::too_many_arguments)]
pub fn update_tar(
    archive_path: &Path,
    format: ArchiveFormat,
    file: File,
    changes: &Changes,
    level: CompressionLevel,
    threads: usize,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<(), SundukError> {
    let threads = worker_count(threads);
    let source = File::open(archive_path)?;
    let size = source.metadata()?.len().saturating_add(changes.total_bytes());
    tracker.set_totals(changes.file_count(), size);
    let source = decoder(TrackedReader::new(source, tracker, cancel), format)?;

    write_tar(file, format, level, threads, size, |builder| {
        copy_kept_entries(Archive::new(source), builder, changes, cancel)?;
        write_tar_items(builder, &changes.items, threads, tracker, cancel)
    })
}

fn copy_kept_entries(
    mut archive: Archive<impl Read>,
    builder: &mut Builder<&mut dyn Write>,
    changes: &Changes,
    cancel: &CancelToken,
) -> Result<(), SundukError> {
    // Headers that describe the entry after them, such as one with a long name.
    let mut extensions: Vec<(Header, Vec<u8>)> = Vec::new();
    let mut long_name = None;
    for entry in archive.entries()?.raw(true) {
        cancel.check()?;
        let mut entry = entry?;
        let header = entry.header().clone();
        let kind = header.entry_type();
        if kind.is_gnu_longname() || kind.is_gnu_longlink() || kind.is_pax_local_extensions() {
            let mut data = Vec::new();
            (&mut entry).take(MAX_EXTENSION + 1).read_to_end(&mut data)?;
            if data.len() as u64 > MAX_EXTENSION {
                return Err(SundukError::Other("a TAR header is too large".to_owned()));
            }
            if kind.is_gnu_longname() {
                let name = data.split(|byte| *byte == 0).next().unwrap_or_default();
                long_name = Some(String::from_utf8_lossy(name).into_owned());
            } else if kind.is_pax_local_extensions() {
                for field in PaxExtensions::new(&data) {
                    let field = field?;
                    match field.key_bytes() {
                        b"path" => {
                            let name = String::from_utf8_lossy(field.value_bytes());
                            long_name = Some(name.into_owned());
                        }
                        // The size in the header is not the real one then.
                        b"size" => {
                            return Err(SundukError::InvalidInput(
                                "this TAR archive cannot be changed: it holds files in the \
                                 extended size format"
                                    .to_owned(),
                            ));
                        }
                        _ => {}
                    }
                }
            }
            extensions.push((header, data));
            continue;
        }
        let name = match long_name.take() {
            Some(name) => name,
            None => entry.path()?.to_string_lossy().into_owned(),
        };
        let extensions = std::mem::take(&mut extensions);
        if kind.is_pax_global_extensions() || changes.keeps(&name) {
            for (header, data) in &extensions {
                builder.append(header, &data[..])?;
            }
            builder.append(&header, &mut entry)?;
        }
    }
    Ok(())
}

fn single_file_only() -> SundukError {
    SundukError::InvalidInput(
        "single-stream .gz requires exactly one input file (use .tar.gz for folders or multiple files)"
            .to_owned(),
    )
}

/// Opens the only input of a single-file format and sets the totals.
pub fn open_single<'a>(
    src: &Path,
    tracker: &'a ProgressTracker,
    cancel: &'a CancelToken,
) -> Result<TrackedReader<'a, File>, SundukError> {
    let file = File::open(src)?;
    tracker.set_totals(1, file.metadata()?.len());
    tracker.set_current_file(src.file_name().unwrap_or_default().to_string_lossy());
    Ok(TrackedReader::new(file, tracker, cancel))
}

/// Appends all items. Other threads open and read the small files in advance.
pub fn write_tar_items<W: Write>(
    builder: &mut Builder<W>,
    items: &[InputItem],
    threads: usize,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<(), SundukError> {
    ordered_parallel(
        items.len(),
        threads,
        IN_FLIGHT_BUDGET,
        |i| if items[i].size > PRELOAD_LIMIT { 0 } else { items[i].size },
        |i| -> Result<(Metadata, Option<Vec<u8>>), SundukError> {
            cancel.check()?;
            let item = &items[i];
            if item.is_dir || item.size > PRELOAD_LIMIT {
                return Ok((fs::metadata(&item.disk_path)?, None));
            }
            let mut file = File::open(&item.disk_path)?;
            let meta = file.metadata()?;
            let mut data = Vec::with_capacity(meta.len() as usize + 1);
            file.read_to_end(&mut data)?;
            Ok((meta, Some(data)))
        },
        |i, (meta, data)| {
            cancel.check()?;
            let item = &items[i];
            tracker.set_current_file(&item.archive_path);
            if item.is_dir {
                builder.append_dir(&item.archive_path, &item.disk_path)?;
                return Ok(());
            }
            let mut header = tar::Header::new_gnu();
            header.set_metadata(&meta);
            match data {
                Some(data) => {
                    header.set_size(data.len() as u64);
                    header.set_cksum();
                    let data = TrackedReader::new(&data[..], tracker, cancel);
                    builder.append_data(&mut header, &item.archive_path, data)?;
                }
                None => {
                    header.set_size(meta.len());
                    header.set_cksum();
                    let file = File::open(&item.disk_path)?;
                    let file = BufReader::with_capacity(COPY_BUFFER, file);
                    // The header is written first, so a file that grows is cut at its old size.
                    let file = TrackedReader::new(file, tracker, cancel).take(meta.len());
                    builder.append_data(&mut header, &item.archive_path, file)?;
                }
            }
            tracker.inc_files(1);
            Ok(())
        },
    )
}

#[allow(clippy::too_many_arguments)]
pub fn extract_tar(
    archive_path: &Path,
    dest_dir: &Path,
    format: ArchiveFormat,
    selected: &[String],
    overwrite: bool,
    threads: usize,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<OperationSummary, SundukError> {
    cancel.check()?;
    let root = ExtractRoot::new(dest_dir, overwrite)?;
    let mut reader = open_tracked(archive_path, format, tracker)?;
    if format == ArchiveFormat::Gz {
        extract_single(&root, &gzip_inner_name(archive_path), &mut reader, tracker, cancel)?;
        return Ok(summary(dest_dir, format, tracker));
    }

    let selection = Selection::new(selected);
    FileSink::run(&root, worker_count(threads), tracker, cancel, |sink| {
        let mut archive = Archive::new(reader);
        for entry in archive.entries()? {
            cancel.check()?;
            let mut entry = entry?;
            let raw_path = entry.path()?.to_string_lossy().into_owned();
            let norm = normalize_archive_entry_path(&raw_path)?;
            if norm.is_empty() {
                continue;
            }
            let kind = entry.header().entry_type();

            // Links are never created. One that points out of the folder marks a hostile archive.
            if kind == EntryType::Symlink || kind == EntryType::Link {
                if let Ok(Some(link)) = entry.link_name() {
                    let link = link.to_string_lossy();
                    if root.target(&link).is_err() {
                        return Err(SundukError::UnsafePath {
                            entry: raw_path,
                            reason: format!("symlink/hardlink target '{link}' escapes destination"),
                        });
                    }
                }
                continue;
            }
            if !selection.contains(&norm) {
                continue;
            }

            let target = root.target(&raw_path)?;
            tracker.set_current_file(&norm);
            if kind.is_dir() {
                root.ensure_dir(&target)?;
            } else {
                let size = entry.size();
                sink.store(target, &mut entry, size)?;
            }
        }
        Ok(())
    })?;
    Ok(summary(dest_dir, format, tracker))
}

/// Unpacks a format that holds one file without a folder structure.
pub fn extract_single(
    root: &ExtractRoot,
    name: &str,
    reader: &mut dyn Read,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<(), SundukError> {
    tracker.set_totals(1, 0);
    tracker.set_current_file(name);
    let target = root.target(name)?;
    write_large(root, &target, |file| copy_stream(file, reader, u64::MAX, tracker, cancel))?;
    tracker.inc_files(1);
    Ok(())
}

pub fn test_tar(
    archive_path: &Path,
    format: ArchiveFormat,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<TestSummary, SundukError> {
    cancel.check()?;
    let reader = open_tracked(archive_path, format, tracker)?;
    let mut buf = vec![0u8; COPY_BUFFER];
    if matches!(format, ArchiveFormat::Gz | ArchiveFormat::Zst) {
        read_all(reader, &mut buf, tracker, cancel)?;
        return Ok(test_summary(archive_path, format, tracker));
    }
    let mut archive = Archive::new(reader);
    for entry in archive.entries()? {
        let entry = entry?;
        let raw_path = entry.path()?.to_string_lossy().into_owned();
        if normalize_archive_entry_path(&raw_path)?.is_empty() {
            continue;
        }
        tracker.set_current_file(&raw_path);
        if !entry.header().entry_type().is_dir() {
            read_all(entry, &mut buf, tracker, cancel)?;
        }
    }
    // The checksum of the compressed stream comes after the last entry.
    io::copy(&mut archive.into_inner(), &mut io::sink())?;
    Ok(test_summary(archive_path, format, tracker))
}

fn read_all(
    reader: impl Read,
    buf: &mut [u8],
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<(), SundukError> {
    let mut reader = TrackedReader::new(reader, tracker, cancel);
    while reader.read(buf)? > 0 {}
    tracker.inc_files(1);
    Ok(())
}

pub fn preview_tar_or_gz(
    archive_path: &Path,
    format: ArchiveFormat,
    entry_path: &str,
) -> Result<PreviewContent, SundukError> {
    let limit = max_preview_bytes_for_entry(entry_path) as u64 + 1;
    let mut buf = Vec::new();
    match format {
        ArchiveFormat::Gz | ArchiveFormat::Zst => {
            open_decoder(archive_path, format)?.take(limit).read_to_end(&mut buf)?;
            Ok(build_preview(entry_path, &buf, buf.len() as u64))
        }
        ArchiveFormat::Tar => {
            let mut archive = Archive::new(CachedReader::open(archive_path)?);
            preview_entry(archive.entries_with_seek()?, entry_path, limit)
        }
        _ => {
            let mut archive = Archive::new(open_decoder(archive_path, format)?);
            preview_entry(archive.entries()?, entry_path, limit)
        }
    }
}

fn preview_entry<R: Read>(
    entries: tar::Entries<'_, R>,
    entry_path: &str,
    limit: u64,
) -> Result<PreviewContent, SundukError> {
    let wanted = normalize_archive_entry_path(entry_path)?;
    for entry in entries {
        let entry = entry?;
        let found = !entry.header().entry_type().is_dir()
            && normalize_archive_entry_path(&entry.path()?.to_string_lossy())
                .is_ok_and(|norm| norm == wanted);
        if found {
            let total = entry.size();
            let mut buf = Vec::new();
            entry.take(limit).read_to_end(&mut buf)?;
            return Ok(build_preview(&wanted, &buf, total));
        }
    }
    Err(SundukError::EntryNotFound(entry_path.to_owned()))
}

pub fn list_gz(path: &Path) -> Result<ArchiveListing, SundukError> {
    list_single(path, ArchiveFormat::Gz, gzip_inner_name(path), "GZip")
}

/// Listing of a format that holds one file. The unpacked size is not stored reliably.
pub fn list_single(
    path: &Path,
    format: ArchiveFormat,
    name: String,
    method: &str,
) -> Result<ArchiveListing, SundukError> {
    let size = fs::metadata(path)?.len();
    let name = normalize_archive_entry_path(&name)?;
    let method = Some(method.to_owned());
    let entry = make_entry(name, false, size, Some(size), None, false, method, None);
    build_listing(path, format, vec![entry])
}

fn gzip_inner_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    match name.len().checked_sub(3) {
        Some(end) if end > 0 && name.to_ascii_lowercase().ends_with(".gz") => name[..end].to_owned(),
        _ => format!("{name}.out"),
    }
}
