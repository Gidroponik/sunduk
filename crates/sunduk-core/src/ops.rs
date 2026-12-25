use std::path::{Path, PathBuf};

use crate::detect::{archive_folder_stem, detect_format};
use crate::formats::{
    Changes, collect_input_items, rar_fmt, sevenz_fmt, summary, tar_fmt, zip_fmt, zstd_fmt,
};
use crate::model::{
    ArchiveFormat, ArchiveListing, CreateOptions, ExtractOptions, ExtractTarget, OperationSummary,
    PreviewContent, TestSummary, UpdateOptions,
};
use crate::progress::{CancelToken, ProgressTracker};
use crate::SundukError;
use crate::security::normalize_archive_entry_path;
use crate::sink::OutputFile;

/// Inspect an archive's contents without extracting it to disk.
pub fn list_archive(
    archive_path: &Path,
    password: Option<&str>,
) -> Result<ArchiveListing, SundukError> {
    let format = detect_format(archive_path)?;
    match format {
        ArchiveFormat::Zip => zip_fmt::list_zip(archive_path),
        ArchiveFormat::SevenZ => sevenz_fmt::list_7z(archive_path, password),
        ArchiveFormat::Rar => rar_fmt::list_rar(archive_path, password),
        ArchiveFormat::Tar | ArchiveFormat::TarGz | ArchiveFormat::TarZst => {
            tar_fmt::list_tar(archive_path, format)
        }
        ArchiveFormat::Gz => tar_fmt::list_gz(archive_path),
        ArchiveFormat::Zst => zstd_fmt::list_zst(archive_path),
    }
}

/// Resolve the effective output directory for `ExtractTarget`.
pub fn resolve_extract_destination(archive_path: &Path, target: &ExtractTarget) -> PathBuf {
    let parent = archive_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    match target {
        ExtractTarget::Here => parent.to_path_buf(),
        ExtractTarget::ToFolder => parent.join(archive_folder_stem(archive_path)),
        ExtractTarget::Custom(path) => path.clone(),
    }
}

/// Each format wraps the reader and writer errors in its own way, so a cancelled operation is
/// reported as `Cancelled` here, for all of them.
fn cancelled_or<T>(
    result: Result<T, SundukError>,
    cancel: &CancelToken,
) -> Result<T, SundukError> {
    match result {
        Err(_) if cancel.is_cancelled() => Err(SundukError::Cancelled),
        other => other,
    }
}

/// Extract an archive (full or selected entries) with Zip-Slip protection, progress tracking,
/// and cooperative cancellation.
pub fn extract_archive(
    opts: &ExtractOptions,
    threads: usize,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<OperationSummary, SundukError> {
    let format = detect_format(&opts.archive_path)?;
    let dest_dir = resolve_extract_destination(&opts.archive_path, &opts.target);
    let is_new = !dest_dir.exists();
    let pw = opts.password.as_deref().filter(|s| !s.is_empty());

    let result = match format {
        ArchiveFormat::Zip => zip_fmt::extract_zip(
            &opts.archive_path,
            &dest_dir,
            pw,
            &opts.selected_entries,
            opts.overwrite,
            threads,
            tracker,
            cancel,
        ),
        ArchiveFormat::SevenZ => sevenz_fmt::extract_7z(
            &opts.archive_path,
            &dest_dir,
            pw,
            &opts.selected_entries,
            opts.overwrite,
            threads,
            tracker,
            cancel,
        ),
        ArchiveFormat::Rar => rar_fmt::extract_rar(
            &opts.archive_path,
            &dest_dir,
            pw,
            &opts.selected_entries,
            opts.overwrite,
            threads,
            tracker,
            cancel,
        ),
        ArchiveFormat::Tar | ArchiveFormat::TarGz | ArchiveFormat::TarZst | ArchiveFormat::Gz => {
            tar_fmt::extract_tar(
                &opts.archive_path,
                &dest_dir,
                format,
                &opts.selected_entries,
                opts.overwrite,
                threads,
                tracker,
                cancel,
            )
        }
        ArchiveFormat::Zst => zstd_fmt::extract_zst(
            &opts.archive_path,
            &dest_dir,
            opts.overwrite,
            tracker,
            cancel,
        ),
    };
    if result.is_err() && is_new {
        remove_empty_folders(&dest_dir);
    }
    cancelled_or(result, cancel)
}

/// Clears up after a failure, such as a wrong password. Folders with files in them stay.
fn remove_empty_folders(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            remove_empty_folders(&entry.path());
        }
    }
    let _ = std::fs::remove_dir(dir);
}

/// Create an archive (`.zip`, `.7z`, `.tar`, `.tar.gz`, `.tar.zst`, `.gz`, `.zst`) with optional
/// compression levels, multi-threading, and AES-256 encryption (`.zip` / `.7z`).
pub fn create_archive(
    opts: &CreateOptions,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<OperationSummary, SundukError> {
    if !opts.format.supports_create() {
        return Err(SundukError::UnsupportedFormat(format!(
            "creating {} archives is not supported (RAR is extract-only)",
            opts.format.label()
        )));
    }
    let pw = opts.password.as_deref().filter(|s| !s.is_empty());
    if pw.is_some() && !opts.format.supports_encryption() {
        return Err(SundukError::InvalidInput(format!(
            "{} format does not support AES-256 encryption; choose ZIP or 7Z",
            opts.format.label()
        )));
    }

    let result = match opts.format {
        ArchiveFormat::Zip => zip_fmt::create_zip(
            &opts.inputs,
            &opts.output_path,
            opts.level,
            pw,
            opts.threads,
            tracker,
            cancel,
        ),
        ArchiveFormat::SevenZ => sevenz_fmt::create_7z(
            &opts.inputs,
            &opts.output_path,
            opts.level,
            pw,
            opts.threads,
            tracker,
            cancel,
        ),
        ArchiveFormat::Tar | ArchiveFormat::TarGz | ArchiveFormat::Gz => tar_fmt::create_tar_or_gz(
            &opts.inputs,
            &opts.output_path,
            opts.format,
            opts.level,
            opts.threads,
            tracker,
            cancel,
        ),
        ArchiveFormat::Zst | ArchiveFormat::TarZst => zstd_fmt::create_zst(
            &opts.inputs,
            &opts.output_path,
            opts.format,
            opts.level,
            opts.threads,
            tracker,
            cancel,
        ),
        ArchiveFormat::Rar => Err(SundukError::UnsupportedFormat(
            "creating RAR archives is not supported".to_owned(),
        )),
    };
    cancelled_or(result, cancel)
}

/// Add files to an existing archive and remove entries from it.
///
/// The new version is written next to the archive and takes its place at the very end, so the old
/// one stays intact if anything goes wrong.
pub fn update_archive(
    opts: &UpdateOptions,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<OperationSummary, SundukError> {
    let path = &opts.archive_path;
    let format = detect_format(path)?;
    if !format.supports_update() {
        return Err(SundukError::UnsupportedFormat(format!(
            "{} archives cannot be changed",
            format.label()
        )));
    }
    if opts.inputs.is_empty() && opts.delete.is_empty() {
        return Err(SundukError::InvalidInput("nothing to add or to remove".to_owned()));
    }
    let pw = opts.password.as_deref().filter(|s| !s.is_empty() && format.supports_encryption());
    let items = match opts.inputs.is_empty() {
        true => Vec::new(),
        false => collect_input_items(&opts.inputs, path)?.0,
    };
    let folder = normalize_archive_entry_path(&opts.folder)?;
    let changes = Changes::new(items, &folder, &opts.delete);

    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}.tmp", std::process::id()));
    let new_path = path.with_file_name(name);
    let (file, output) = OutputFile::create(&new_path)?;
    let (level, threads) = (opts.level, opts.threads);
    let result = match format {
        ArchiveFormat::Zip => {
            zip_fmt::update_zip(path, file, &changes, level, pw, threads, tracker, cancel)
        }
        ArchiveFormat::SevenZ => {
            sevenz_fmt::update_7z(path, file, &changes, level, pw, threads, tracker, cancel)
        }
        _ => {
            tar_fmt::update_tar(path, format, file, &changes, level, threads, tracker, cancel)
        }
    };
    cancelled_or(result.and_then(|()| cancel.check()), cancel)?;
    std::fs::rename(&new_path, path)?;
    output.keep();
    Ok(summary(path, format, tracker))
}

/// Verify archive readability, path safety, and decompression checksums without writing files.
pub fn test_archive(
    archive_path: &Path,
    password: Option<&str>,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<TestSummary, SundukError> {
    let format = detect_format(archive_path)?;
    let pw = password.filter(|s| !s.is_empty());
    let result = match format {
        ArchiveFormat::Zip => zip_fmt::test_zip(archive_path, pw, 0, tracker, cancel),
        ArchiveFormat::SevenZ => sevenz_fmt::test_7z(archive_path, pw, 0, tracker, cancel),
        ArchiveFormat::Rar => rar_fmt::test_rar(archive_path, pw, 0, tracker, cancel),
        _ => tar_fmt::test_tar(archive_path, format, tracker, cancel),
    };
    cancelled_or(result, cancel)
}

/// Read an archive entry into memory (bounded to preview caps) for in-app text/code/image preview.
pub fn preview_entry(
    archive_path: &Path,
    entry_path: &str,
    password: Option<&str>,
) -> Result<PreviewContent, SundukError> {
    let format = detect_format(archive_path)?;
    let pw = password.filter(|s| !s.is_empty());
    match format {
        ArchiveFormat::Zip => zip_fmt::preview_zip(archive_path, entry_path, pw),
        ArchiveFormat::SevenZ => sevenz_fmt::preview_7z(archive_path, entry_path, pw),
        ArchiveFormat::Rar => rar_fmt::preview_rar(archive_path, entry_path, pw),
        _ => tar_fmt::preview_tar_or_gz(archive_path, format, entry_path),
    }
}
