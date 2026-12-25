use std::fs::File;
use std::io::{self, BufRead, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use crate::SundukError;
use crate::formats::tar_fmt::{
    extract_single, list_single, open_single, open_tracked, write_tar, write_tar_items,
};
use crate::formats::{collect_input_items, summary};
use crate::io_util::COPY_BUFFER;
use crate::model::{ArchiveFormat, ArchiveListing, CompressionLevel, OperationSummary};
use crate::parallel::worker_count;
use crate::progress::{CancelToken, ProgressTracker};
use crate::sink::{ExtractRoot, OutputFile};

pub fn decoder<R: BufRead>(reader: R) -> io::Result<impl Read + use<R>> {
    let mut decoder = zstd::stream::read::Decoder::with_buffer(reader)?;
    // Accept archives that were made with `zstd --long`, up to its largest window.
    decoder.window_log_max(31)?;
    Ok(decoder)
}

pub fn encoder(
    file: File,
    level: CompressionLevel,
    threads: usize,
    size: u64,
) -> io::Result<zstd::stream::write::Encoder<'static, BufWriter<File>>> {
    let file = BufWriter::with_capacity(COPY_BUFFER, file);
    let mut encoder = zstd::stream::write::Encoder::new(file, level.zstd_level())?;
    encoder.include_checksum(true)?;
    // Extra threads cost memory and time to start, and small inputs give them no work.
    if size > 4 * 1024 * 1024 {
        encoder.multithread(threads as u32)?;
    }
    Ok(encoder)
}

pub fn list_zst(path: &Path) -> Result<ArchiveListing, SundukError> {
    list_single(path, ArchiveFormat::Zst, zst_inner_name(path), "Zstandard")
}

/// Multi-threaded Zstandard compression, with zstd's own worker threads.
///
/// A single file becomes a plain `.zst`. A folder, or more than one input, goes through TAR.
pub fn create_zst(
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
    if let ([src], ArchiveFormat::Zst) = (inputs, format)
        && src.is_file() {
            let mut reader = open_single(src, tracker, cancel)?;
            let size = src.metadata()?.len();
            let (file, output) = OutputFile::create(output_path)?;
            let mut encoder = encoder(file, level, threads, size)?;
            let mut buf = vec![0u8; COPY_BUFFER];
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                encoder.write_all(&buf[..n])?;
            }
            encoder.finish()?.flush()?;
            output.keep();
            tracker.inc_files(1);
            return Ok(summary(output_path, format, tracker));
        }

    let (items, total_bytes) = collect_input_items(inputs, output_path)?;
    let file_count = items.iter().filter(|i| !i.is_dir).count() as u64;
    tracker.set_totals(file_count, total_bytes);

    let (file, output) = OutputFile::create(output_path)?;
    write_tar(file, ArchiveFormat::TarZst, level, threads, total_bytes, |builder| {
        write_tar_items(builder, &items, threads, tracker, cancel)
    })?;
    output.keep();
    Ok(summary(output_path, format, tracker))
}

pub fn extract_zst(
    archive_path: &Path,
    dest_dir: &Path,
    overwrite: bool,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<OperationSummary, SundukError> {
    cancel.check()?;
    let root = ExtractRoot::new(dest_dir, overwrite)?;
    let mut reader = open_tracked(archive_path, ArchiveFormat::Zst, tracker)?;
    extract_single(&root, &zst_inner_name(archive_path), &mut reader, tracker, cancel)?;
    Ok(summary(dest_dir, ArchiveFormat::Zst, tracker))
}

fn zst_inner_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let lower = name.to_ascii_lowercase();
    for suffix in [".zst", ".zstd"] {
        if lower.ends_with(suffix) && name.len() > suffix.len() {
            return name[..name.len() - suffix.len()].to_owned();
        }
    }
    format!("{name}.out")
}
