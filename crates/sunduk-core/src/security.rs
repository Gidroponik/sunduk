use std::path::{Component, Path, PathBuf};

use crate::SundukError;

/// Path on disk for an untrusted archive entry. It is always below `dest_root`.
///
/// - Rejects NUL bytes, drive prefixes (`C:\`), UNC prefixes (`\\host\share`), root `/`, and `..`.
/// - Accepts both separators (`\` and `/`).
/// - Rejects Windows device names (`CON`, `NUL`, `COM1`, etc.).
/// - Replaces the characters that Windows does not allow in a name. A colon would otherwise write
///   to a hidden alternate data stream.
///
/// This looks at the name only. [`crate::sink::ExtractRoot`] checks the folders on disk for links.
pub fn entry_target(dest_root: &Path, raw_entry_path: &str) -> Result<PathBuf, SundukError> {
    let rel = normalize_archive_entry_path(raw_entry_path)?;
    if rel.is_empty() {
        return Err(SundukError::UnsafePath {
            entry: raw_entry_path.to_owned(),
            reason: "empty entry path".to_owned(),
        });
    }

    let mut out = dest_root.to_path_buf();
    for segment in rel.split('/') {
        // Windows drops these itself, which could turn a harmless name into another one.
        let segment = segment.trim_end_matches([' ', '.']);
        if segment.is_empty() {
            return Err(SundukError::UnsafePath {
                entry: raw_entry_path.to_owned(),
                reason: "name made of dots or spaces".to_owned(),
            });
        }
        if is_windows_reserved_name(segment) {
            return Err(SundukError::UnsafePath {
                entry: raw_entry_path.to_owned(),
                reason: format!("reserved Windows device name '{segment}'"),
            });
        }
        let forbidden = |c: char| c < ' ' || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*');
        if segment.contains(forbidden) {
            out.push(segment.replace(forbidden, "_"));
        } else {
            out.push(segment);
        }
    }
    Ok(out)
}

/// Normalize an archive entry path into clean forward-slash relative segments.
/// Rejects path traversal (`..`), absolute paths, drive letters, and NUL bytes.
pub fn normalize_archive_entry_path(raw: &str) -> Result<String, SundukError> {
    if raw.contains('\0') {
        return Err(SundukError::UnsafePath {
            entry: raw.to_owned(),
            reason: "contains NUL byte".to_owned(),
        });
    }

    let slash_norm = raw.replace('\\', "/");
    let trimmed = slash_norm.trim_end_matches('/');

    // Reject explicit Windows drive prefixes like "C:" or UNC "//server/share" even on Linux hosts.
    if slash_norm.starts_with('/')
        || slash_norm.starts_with("//")
        || (slash_norm.as_bytes().get(1) == Some(&b':')
            && slash_norm
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphabetic))
    {
        return Err(SundukError::UnsafePath {
            entry: raw.to_owned(),
            reason: "absolute or drive-qualified path is forbidden".to_owned(),
        });
    }

    let mut clean_parts: Vec<&str> = Vec::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_str().ok_or_else(|| SundukError::UnsafePath {
                    entry: raw.to_owned(),
                    reason: "non-UTF-8 path segment".to_owned(),
                })?;
                if s == ".." {
                    return Err(SundukError::UnsafePath {
                        entry: raw.to_owned(),
                        reason: "parent directory traversal ('..') is forbidden".to_owned(),
                    });
                }
                if !s.is_empty() && s != "." {
                    clean_parts.push(s);
                }
            }
            Component::CurDir => {}
            Component::ParentDir => {
                return Err(SundukError::UnsafePath {
                    entry: raw.to_owned(),
                    reason: "parent directory traversal ('..') is forbidden".to_owned(),
                });
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(SundukError::UnsafePath {
                    entry: raw.to_owned(),
                    reason: "root or prefix component is forbidden".to_owned(),
                });
            }
        }
    }

    // Double-check split segments directly in case platform Path::components treated backslashes differently.
    for raw_seg in trimmed.split('/') {
        if raw_seg == ".." {
            return Err(SundukError::UnsafePath {
                entry: raw.to_owned(),
                reason: "parent directory traversal ('..') is forbidden".to_owned(),
            });
        }
    }

    Ok(clean_parts.join("/"))
}

fn is_windows_reserved_name(segment: &str) -> bool {
    let stem = segment.split('.').next().unwrap_or(segment).trim_end();
    if ["CON", "PRN", "AUX", "NUL"].iter().any(|name| stem.eq_ignore_ascii_case(name)) {
        return true;
    }
    let bytes = stem.as_bytes();
    bytes.len() == 4
        && (bytes[..3].eq_ignore_ascii_case(b"COM") || bytes[..3].eq_ignore_ascii_case(b"LPT"))
        && (b'1'..=b'9').contains(&bytes[3])
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn rejects_zip_slip_variants() {
        let dir = TempDir::new().unwrap();
        let bad_cases = [
            "../evil.txt",
            "a/../../evil.txt",
            "..\\..\\Windows\\System32\\cmd.exe",
            "/etc/passwd",
            "C:\\Users\\victim\\bad.txt",
            "D:relative_drive.txt",
            "//server/share/file.txt",
            ".. /evil.txt",
            "a/.../evil.txt",
            "dir/CON.txt",
            "lpt1 .log",
            "nul",
            "foo\0bar.txt",
        ];
        for bad in bad_cases {
            let res = entry_target(dir.path(), bad);
            assert!(res.is_err(), "expected Zip-Slip rejection for '{bad}'");
        }
    }

    #[test]
    fn accepts_safe_nested_paths() {
        let dir = TempDir::new().unwrap();
        let ok = entry_target(dir.path(), "./crates/core/src/lib.rs").unwrap();
        assert!(ok.starts_with(dir.path()));
        assert!(ok.ends_with(Path::new("crates").join("core").join("src").join("lib.rs")));

        let colon = entry_target(dir.path(), "notes.txt:hidden").unwrap();
        assert!(colon.ends_with("notes.txt_hidden"));

        let win_sep = entry_target(dir.path(), "docs\\readme.md").unwrap();
        assert!(win_sep.ends_with(Path::new("docs").join("readme.md")));
    }
}
