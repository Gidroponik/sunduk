//! Folders on disk: their contents, the well-known places and the drives.

use crate::tree::{Node, ROOT, Tree};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM, GetLogicalDrives,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Profile,
    SHGetKnownFolderPath,
};
use windows_sys::core::GUID;

/// Reads one folder. Hidden and system files are left out, as in Explorer.
pub fn read_folder(dir: &Path) -> io::Result<Tree> {
    let mut tree = Tree::new();
    for entry in fs::read_dir(dir)? {
        let Ok(entry) = entry else { continue };
        // On Windows this comes with the listing and costs no extra disk access.
        let Ok(meta) = entry.metadata() else { continue };
        if meta.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0 {
            continue;
        }
        let is_dir = meta.is_dir() || (meta.is_symlink() && entry.path().is_dir());
        let mut node = Node::new(entry.file_name().to_string_lossy().into_owned(), ROOT, is_dir);
        node.size = (!is_dir).then_some(meta.len());
        node.modified = local_time(meta.last_write_time()).map(Into::into);
        tree.add(node);
    }
    Ok(tree)
}

fn local_time(ticks: u64) -> Option<String> {
    let file_time = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    let converted = unsafe {
        FileTimeToSystemTime(&file_time, &mut utc) != 0
            && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) != 0
    };
    converted.then(|| {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute, local.wSecond
        )
    })
}

#[derive(Debug, Clone, Default)]
pub struct Places {
    pub home: Option<PathBuf>,
    pub desktop: Option<PathBuf>,
    pub downloads: Option<PathBuf>,
    pub documents: Option<PathBuf>,
    pub drives: Vec<PathBuf>,
}

impl Places {
    pub fn load() -> Self {
        let mask = unsafe { GetLogicalDrives() };
        Self {
            home: known_folder(&FOLDERID_Profile),
            desktop: known_folder(&FOLDERID_Desktop),
            downloads: known_folder(&FOLDERID_Downloads),
            documents: known_folder(&FOLDERID_Documents),
            drives: (b'A'..=b'Z')
                .enumerate()
                .filter(|(bit, _)| mask & (1 << bit) != 0)
                .map(|(_, letter)| PathBuf::from(format!("{}:\\", letter as char)))
                .collect(),
        }
    }
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    let mut text = std::ptr::null_mut();
    let result = unsafe { SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut text) };
    let path = (result == 0 && !text.is_null()).then(|| {
        let length = (0..).take_while(|&at| unsafe { *text.add(at) } != 0).count();
        let wide = unsafe { std::slice::from_raw_parts(text, length) };
        PathBuf::from(OsString::from_wide(wide))
    });
    unsafe { CoTaskMemFree(text.cast()) };
    path
}

/// A path that is still free: `name.zip`, then `name (2).zip` and so on.
pub fn free_path(dir: &Path, stem: &str, extension: &str) -> PathBuf {
    (1..)
        .map(|number| match number {
            1 => dir.join(format!("{stem}.{extension}")),
            _ => dir.join(format!("{stem} ({number}).{extension}")),
        })
        .find(|path| !path.exists())
        .unwrap()
}

/// The same path, or the first free one like it.
pub fn free_variant(path: PathBuf) -> PathBuf {
    match (path.parent(), path.file_stem(), path.extension()) {
        (Some(dir), Some(stem), Some(extension)) => {
            free_path(dir, &stem.to_string_lossy(), &extension.to_string_lossy())
        }
        _ => path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{Column, Sort};

    #[test]
    fn a_folder_is_read_with_sizes_and_dates() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Файл.txt"), "12345").unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        let tree = read_folder(dir.path()).unwrap();
        let by_name = Sort { column: Column::Name, descending: false };
        let rows = tree.rows(ROOT, "", false, by_name);
        let (sub, file) = (tree.node(rows[0]), tree.node(rows[1]));
        assert!(sub.is_dir && sub.size.is_none());
        assert_eq!((file.name.as_ref(), file.size), ("Файл.txt", Some(5)));
        assert_eq!(file.modified.as_ref().unwrap().len(), 19);
        assert!(read_folder(&dir.path().join("none")).is_err());
    }

    #[test]
    fn free_names_do_not_touch_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(free_path(dir.path(), "a", "zip"), dir.path().join("a.zip"));
        fs::write(dir.path().join("a.zip"), "").unwrap();
        fs::write(dir.path().join("a (2).zip"), "").unwrap();
        assert_eq!(free_path(dir.path(), "a", "zip"), dir.path().join("a (3).zip"));
        assert_eq!(free_variant(dir.path().join("a.zip")), dir.path().join("a (3).zip"));
        assert_eq!(free_variant(dir.path().join("b.zip")), dir.path().join("b.zip"));
    }

    #[test]
    fn the_usual_places_exist() {
        let places = Places::load();
        assert!(places.home.unwrap().is_dir());
        assert!(!places.drives.is_empty());
    }
}
