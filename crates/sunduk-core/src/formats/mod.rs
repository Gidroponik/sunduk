pub mod rar_fmt;
pub mod sevenz_fmt;
pub mod tar_fmt;
pub mod zip_fmt;
mod zip_writer;
pub mod zstd_fmt;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

use crate::model::{ArchiveEntry, ArchiveFormat, ArchiveListing, OperationSummary, TestSummary};
use crate::progress::ProgressTracker;
use crate::security::normalize_archive_entry_path;
use crate::SundukError;

/// Source item collected from disk for archiving.
#[derive(Debug, Clone)]
pub struct InputItem {
    pub disk_path: PathBuf,
    pub archive_path: String,
    pub is_dir: bool,
    pub size: u64,
}

/// Recursively scan input paths with `walkdir` into clean relative archive entries.
/// `output` is the new archive. It is left out, in case it replaces a file inside an input folder.
pub fn collect_input_items(
    inputs: &[PathBuf],
    output: &Path,
) -> Result<(Vec<InputItem>, u64), SundukError> {
    if inputs.is_empty() {
        return Err(SundukError::InvalidInput(
            "at least one input file or folder is required".to_owned(),
        ));
    }

    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut total_bytes = 0u64;
    let output = output.canonicalize().ok();
    let is_output = |path: &Path| {
        output.as_ref().is_some_and(|out| {
            path.file_name() == out.file_name() && path.canonicalize().is_ok_and(|p| p == *out)
        })
    };

    for raw_input in inputs {
        if !raw_input.exists() {
            return Err(SundukError::InvalidInput(format!(
                "input path does not exist: {}",
                raw_input.display()
            )));
        }

        let base_parent = raw_input.parent().unwrap_or_else(|| Path::new(""));
        if raw_input.is_file() {
            if is_output(raw_input) {
                return Err(SundukError::InvalidInput(
                    "the new archive cannot replace one of its own input files".to_owned(),
                ));
            }
            let file_name = raw_input
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or_else(|| SundukError::InvalidInput("invalid input filename".to_owned()))?;
            let archive_path = normalize_archive_entry_path(file_name)?;
            if seen.insert(archive_path.clone()) {
                let size = fs::metadata(raw_input)?.len();
                total_bytes = total_bytes.saturating_add(size);
                items.push(InputItem {
                    disk_path: raw_input.clone(),
                    archive_path,
                    is_dir: false,
                    size,
                });
            }
            continue;
        }

        // Directory: walk recursively including the root folder name.
        for entry_res in WalkDir::new(raw_input).follow_links(false) {
            let entry = entry_res.map_err(|e| SundukError::Io(e.into()))?;
            let rel = entry
                .path()
                .strip_prefix(base_parent)
                .unwrap_or(entry.path());
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            let archive_path = normalize_archive_entry_path(&rel_str)?;
            if archive_path.is_empty() {
                continue;
            }
            if !seen.insert(archive_path.clone()) {
                continue;
            }
            let is_dir = entry.file_type().is_dir();
            if !is_dir && is_output(entry.path()) {
                continue;
            }
            let size = if is_dir {
                0
            } else {
                entry.metadata().map(|m| m.len()).unwrap_or(0)
            };
            total_bytes = total_bytes.saturating_add(size);
            items.push(InputItem {
                disk_path: entry.path().to_path_buf(),
                archive_path,
                is_dir,
                size,
            });
        }
    }

    Ok((items, total_bytes))
}

/// Build an `ArchiveEntry`. `path` must be normalized already.
#[allow(clippy::too_many_arguments)]
pub fn make_entry(
    path: String,
    is_dir: bool,
    size: u64,
    compressed_size: Option<u64>,
    modified: Option<String>,
    encrypted: bool,
    method: Option<String>,
    crc32: Option<u32>,
) -> ArchiveEntry {
    let (parent, name) = split_parent_name(&path);
    let ratio = match (is_dir, size, compressed_size) {
        (false, s, Some(c)) if s > 0 => {
            let pct = (1.0 - (c as f64 / s as f64)) * 100.0;
            Some((pct * 10.0).round() / 10.0)
        }
        (false, 0, Some(0)) => Some(0.0),
        _ => None,
    };

    ArchiveEntry {
        path,
        name,
        parent,
        is_dir,
        size,
        compressed_size,
        ratio,
        modified,
        encrypted,
        method,
        crc32,
    }
}

pub fn split_parent_name(path: &str) -> (String, String) {
    match path.rsplit_once('/') {
        Some((parent, name)) => (parent.to_owned(), name.to_owned()),
        None => (String::new(), path.to_owned()),
    }
}

pub fn build_listing(
    archive_path: &Path,
    format: ArchiveFormat,
    entries: Vec<ArchiveEntry>,
) -> Result<ArchiveListing, SundukError> {
    let archive_size = fs::metadata(archive_path)?.len();
    let mut total_uncompressed = 0u64;
    let mut total_compressed = 0u64;
    let mut folder_count = 0usize;
    let mut has_encrypted_entries = false;

    for e in &entries {
        if e.is_dir {
            folder_count += 1;
        } else {
            total_uncompressed = total_uncompressed.saturating_add(e.size);
            total_compressed = total_compressed.saturating_add(e.compressed_size.unwrap_or(0));
        }
        if e.encrypted {
            has_encrypted_entries = true;
        }
    }

    if total_compressed == 0 && !entries.is_empty() {
        total_compressed = archive_size;
    }

    let entry_count = entries.len().saturating_sub(folder_count);

    Ok(ArchiveListing {
        archive_path: archive_path.to_path_buf(),
        format,
        format_label: format.label().to_owned(),
        archive_size,
        total_uncompressed,
        total_compressed,
        entry_count,
        folder_count,
        has_encrypted_entries,
        entries,
    })
}

/// The entries that the user picked. A picked folder stands for everything in it.
pub struct Selection(HashSet<String>);

impl Selection {
    pub fn new(selected: &[String]) -> Self {
        Self(selected.iter().map(|path| path.trim_end_matches('/').to_owned()).collect())
    }

    /// True if everything is wanted.
    pub fn is_all(&self) -> bool {
        self.0.is_empty()
    }

    pub fn contains(&self, path: &str) -> bool {
        self.is_all()
            || self.0.contains(path)
            || path.match_indices('/').any(|(end, _)| self.0.contains(&path[..end]))
    }
}

/// What is different in the new version of an archive.
pub struct Changes {
    /// Added at the end. They replace entries with the same path.
    pub items: Vec<InputItem>,
    deleted: Option<Selection>,
    replaced: HashSet<String>,
}

impl Changes {
    /// `folder` is where the new items go inside the archive. An empty one means the root.
    pub fn new(mut items: Vec<InputItem>, folder: &str, deleted: &[String]) -> Self {
        if !folder.is_empty() {
            for item in &mut items {
                item.archive_path = format!("{folder}/{}", item.archive_path);
            }
        }
        let replaced = items.iter().map(|item| item.archive_path.to_lowercase()).collect();
        let deleted = (!deleted.is_empty()).then(|| Selection::new(deleted));
        Self { items, deleted, replaced }
    }

    /// Whether an entry of the old archive stays. As on disk, the case of a name does not matter.
    /// A path that cannot be normalized is never shown to the user, so nobody asked to remove it.
    pub fn keeps(&self, raw_path: &str) -> bool {
        let Ok(path) = normalize_archive_entry_path(raw_path) else {
            return true;
        };
        !self.deleted.as_ref().is_some_and(|deleted| deleted.contains(&path))
            && !self.replaced.contains(&path.to_lowercase())
    }

    pub fn file_count(&self) -> u64 {
        self.items.iter().filter(|item| !item.is_dir).count() as u64
    }

    pub fn total_bytes(&self) -> u64 {
        self.items.iter().fold(0, |sum, item| sum.saturating_add(item.size))
    }
}

/// Summary of a finished operation.
pub fn summary(
    output_path: &Path,
    format: ArchiveFormat,
    tracker: &ProgressTracker,
) -> OperationSummary {
    tracker.finish();
    let snap = tracker.snapshot();
    OperationSummary {
        output_path: output_path.to_path_buf(),
        format,
        files_processed: snap.files_done,
        bytes_processed: snap.bytes_done,
        elapsed_ms: snap.elapsed_ms,
        average_speed_mb_s: snap.speed_mb_s,
    }
}

/// Summary of a finished integrity test.
pub fn test_summary(
    archive_path: &Path,
    format: ArchiveFormat,
    tracker: &ProgressTracker,
) -> TestSummary {
    tracker.finish();
    let snap = tracker.snapshot();
    TestSummary {
        archive_path: archive_path.to_path_buf(),
        format,
        files_tested: snap.files_done,
        bytes_verified: snap.bytes_done,
        elapsed_ms: snap.elapsed_ms,
        ok: true,
    }
}

/// Local time, as Explorer shows it.
pub fn format_unix_timestamp(secs: u64) -> Option<String> {
    let time = chrono::DateTime::from_timestamp(secs.try_into().ok()?, 0)?;
    Some(time.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string())
}

#[cfg(test)]
mod tests {
    use super::Selection;

    #[test]
    fn selection_matches_files_and_folders() {
        let picked = Selection::new(&["docs/".to_owned(), "src/main.rs".to_owned()]);
        assert!(picked.contains("docs") && picked.contains("docs/a/b.txt"));
        assert!(picked.contains("src/main.rs"));
        assert!(!picked.contains("docs2/a") && !picked.contains("src") && !picked.contains("src/lib.rs"));
        assert!(Selection::new(&[]).contains("anything"));
    }
}
