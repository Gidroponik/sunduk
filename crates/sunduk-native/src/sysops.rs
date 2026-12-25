//! What Windows does for us: moving, copying and deleting files with its own progress windows,
//! file properties and mail.

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows_sys::Win32::System::Mapi::{MapiFileDescW, MapiMessageW};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_SHIFT};
use windows_sys::Win32::UI::Shell::{
    FO_COPY, FO_DELETE, FO_MOVE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOCONFIRMMKDIR,
    FOF_SILENT, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW, SHFILEOPSTRUCTW, SHFileOperationW,
    ShellExecuteExW,
};

/// Runs `work` with COM ready, which the shell functions need.
fn with_com<T>(work: impl FnOnce() -> T) -> T {
    let ready = unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) } >= 0;
    let result = work();
    if ready {
        unsafe { CoUninitialize() };
    }
    result
}

fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

/// `Ok(false)` means that the user has said no.
fn file_operation(
    operation: u32,
    from: &[PathBuf],
    to: Option<&Path>,
    flags: u32,
) -> io::Result<bool> {
    // An empty list would be read as "everything in the current folder" by some versions.
    if from.is_empty() || from.iter().any(|path| !path.is_absolute()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // Every path ends with a zero and the list with one more.
    let mut list: Vec<u16> = from.iter().flat_map(|path| wide(path.as_os_str())).collect();
    list.push(0);
    let to = to.map(|path| {
        let mut path = wide(path.as_os_str());
        path.push(0);
        path
    });
    with_com(|| {
        let mut request = SHFILEOPSTRUCTW {
            hwnd: std::ptr::null_mut(),
            wFunc: operation,
            pFrom: list.as_ptr(),
            pTo: to.as_ref().map_or(std::ptr::null(), |path| path.as_ptr()),
            fFlags: flags as u16,
            fAnyOperationsAborted: 0,
            hNameMappings: std::ptr::null_mut(),
            lpszProgressTitle: std::ptr::null(),
        };
        const CANCELLED: [i32; 2] = [0x4C7, 0x75];
        match unsafe { SHFileOperationW(&mut request) } {
            0 => Ok(request.fAnyOperationsAborted == 0),
            code if CANCELLED.contains(&code) => Ok(false),
            code => Err(io::Error::from_raw_os_error(code)),
        }
    })
}

/// Windows asks about files that exist already and shows its own progress.
pub fn move_or_copy(files: &[PathBuf], folder: &Path, copy: bool) -> io::Result<bool> {
    let operation = if copy { FO_COPY } else { FO_MOVE };
    file_operation(operation, files, Some(folder), FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR)
}

/// To the Recycle Bin. With `ask`, Windows asks first.
pub fn recycle(files: &[PathBuf], ask: bool) -> io::Result<bool> {
    let quiet = if ask { 0 } else { FOF_NOCONFIRMATION | FOF_SILENT };
    file_operation(FO_DELETE, files, None, FOF_ALLOWUNDO | quiet)
}

pub fn show_properties(path: &Path) {
    let file = wide(path.as_os_str());
    let verb = wide("properties".as_ref());
    let mut request = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST,
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        nShow: 1,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut request) };
}

/// What a drop does, as in Explorer: Ctrl copies, Shift moves, and without them files are moved
/// within a drive and copied to another one.
pub fn drop_copies(from: &Path, to: &Path) -> bool {
    let held = |key: u16| unsafe { GetAsyncKeyState(key.into()) } < 0;
    if held(VK_CONTROL) {
        return true;
    }
    !held(VK_SHIFT) && drive(from) != drive(to)
}

fn drive(path: &Path) -> Option<String> {
    match path.components().next() {
        Some(Component::Prefix(prefix)) => {
            Some(prefix.as_os_str().to_string_lossy().to_lowercase())
        }
        _ => None,
    }
}

/// Opens a new message with the file attached in the user's mail program and waits for it.
pub fn send_mail(attachment: &Path) -> io::Result<()> {
    type SendMail =
        unsafe extern "system" fn(usize, usize, *const MapiMessageW, u32, u32) -> u32;
    const LOGON_UI: u32 = 1;
    const DIALOG: u32 = 8;
    const USER_ABORT: u32 = 1;

    let name = wide("mapi32.dll".as_ref());
    let library = unsafe {
        LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32)
    };
    let send = (!library.is_null())
        .then(|| unsafe { GetProcAddress(library, c"MAPISendMailW".as_ptr().cast()) })
        .flatten()
        .ok_or(io::ErrorKind::NotFound)?;
    // SAFETY: this is the documented signature of MAPISendMailW.
    let send: SendMail = unsafe { std::mem::transmute(send) };

    let mut path = wide(attachment.as_os_str());
    let name = attachment.file_name().unwrap_or_default();
    let (mut file_name, mut subject) = (wide(name), wide(name));
    let mut file = MapiFileDescW {
        ulReserved: 0,
        flFlags: 0,
        // The attachment does not stand inside the text.
        nPosition: u32::MAX,
        lpszPathName: path.as_mut_ptr(),
        lpszFileName: file_name.as_mut_ptr(),
        lpFileType: std::ptr::null_mut(),
    };
    let mut message: MapiMessageW = unsafe { std::mem::zeroed() };
    message.lpszSubject = subject.as_mut_ptr();
    message.nFileCount = 1;
    message.lpFiles = &mut file;
    match with_com(|| unsafe { send(0, 0, &message, LOGON_UI | DIALOG, 0) }) {
        0 | USER_ABORT => Ok(()),
        code => Err(io::Error::other(format!("MAPI {code}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn files_are_moved_and_copied_into_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Папка");
        fs::create_dir(&folder).unwrap();
        let files = [dir.path().join("один.txt"), dir.path().join("two.txt")];
        for file in &files {
            fs::write(file, "text").unwrap();
        }
        assert!(move_or_copy(&files[..1], &folder, false).unwrap());
        assert!(move_or_copy(&files[1..], &folder, true).unwrap());
        assert!(!files[0].exists() && files[1].exists());
        assert!(folder.join("один.txt").exists() && folder.join("two.txt").exists());
        assert!(move_or_copy(&[], &folder, false).is_err());
        assert!(recycle(&["relative.txt".into()], false).is_err());
    }

    #[test]
    fn drives_are_told_apart() {
        assert_eq!(drive(Path::new(r"C:\a")), drive(Path::new(r"c:\b\c")));
        assert_ne!(drive(Path::new(r"C:\a")), drive(Path::new(r"D:\a")));
        assert_ne!(drive(Path::new(r"\\server\a\x")), drive(Path::new(r"\\server\b\x")));
    }
}
