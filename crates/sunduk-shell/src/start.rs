//! Starts the program that lies next to this library.

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::{CloseHandle, E_FAIL, HMODULE, MAX_PATH};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::Threading::{
    CreateProcessW, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTUPINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
use windows::core::{HSTRING, PCWSTR, PWSTR, Result, h};

const PROGRAM: &str = "sunduk-desktop.exe";
/// Windows takes 32767 characters. A list of files is used long before that.
const LONGEST_COMMAND: usize = 8000;

/// This library, as opposed to the program that has loaded it.
pub fn module() -> Option<HMODULE> {
    let mut found = HMODULE::default();
    let flags =
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    let here = PCWSTR(module as fn() -> Option<HMODULE> as *const u16);
    // SAFETY: the address is inside this library.
    unsafe { GetModuleHandleExW(flags, here, &mut found).ok()? };
    Some(found)
}

fn program_path() -> Option<PathBuf> {
    let mut path = vec![0; MAX_PATH as usize * 8];
    // SAFETY: the buffer is as long as it says.
    let length = unsafe { GetModuleFileNameW(Some(module()?), &mut path) } as usize;
    let path = PathBuf::from(OsString::from_wide(&path[..length]));
    Some(path.with_file_name(PROGRAM)).filter(|path| path.is_file())
}

/// A value that the program has left in its key.
fn setting(name: &HSTRING) -> Option<String> {
    let mut text = [0u16; 1024];
    let mut size = size_of_val(&text) as u32;
    // SAFETY: the buffer is as long as it says.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            h!("Software\\Sunduk"),
            name,
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    result.ok().ok()?;
    let length = text.iter().position(|&letter| letter == 0)?;
    Some(String::from_utf16_lossy(&text[..length])).filter(|text| !text.is_empty())
}

pub fn is_russian() -> bool {
    const LANG_RUSSIAN: u16 = 0x19;
    match setting(h!("Language")) {
        Some(code) => code == "ru",
        // SAFETY: takes nothing and only returns a number.
        None => unsafe { GetUserDefaultUILanguage() & 0x3FF == LANG_RUSSIAN },
    }
}

/// Whether `.rar` files can be written, which takes the user's own copy of WinRAR.
pub fn has_rar() -> bool {
    let chosen = setting(h!("RarExe")).map(PathBuf::from);
    let usual = std::env::var_os("ProgramFiles")
        .map(|dir| PathBuf::from(dir).join("WinRAR").join("Rar.exe"));
    chosen.into_iter().chain(usual).any(|path| path.is_file())
}

pub fn program(args: &[OsString], files: &[PathBuf]) -> Result<()> {
    let program = program_path().ok_or(E_FAIL)?;
    let mut command = quoted(program.as_os_str());
    for arg in args {
        command.push(u16::from(b' '));
        command.extend(quoted(arg));
    }
    let names: Vec<u16> = files
        .iter()
        .flat_map(|file| std::iter::once(u16::from(b' ')).chain(quoted(file.as_os_str())))
        .collect();
    if command.len() + names.len() < LONGEST_COMMAND {
        command.extend(names);
    } else {
        command.extend(" --list ".encode_utf16());
        command.extend(quoted(write_list(files)?.as_os_str()));
    }
    command.push(0);

    // The clicked files should stay free, so the program does not start in their folder.
    let folder = HSTRING::from(program.parent().unwrap_or(Path::new("")));
    let start = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut process = PROCESS_INFORMATION::default();
    // SAFETY: the command ends with a zero and is ours to change; the handles are closed at once.
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        CreateProcessW(
            &HSTRING::from(program.as_path()),
            Some(PWSTR(command.as_mut_ptr())),
            None,
            None,
            false,
            PROCESS_CREATION_FLAGS(0),
            None,
            &folder,
            &start,
            &mut process,
        )?;
        let _ = CloseHandle(process.hThread);
        let _ = CloseHandle(process.hProcess);
    }
    Ok(())
}

/// Paths have no quotes in them, but `C:\` ends with a backslash that would hide the last quote.
fn quoted(text: &OsStr) -> Vec<u16> {
    let (quote, backslash) = (u16::from(b'"'), u16::from(b'\\'));
    let mut out = vec![quote];
    out.extend(text.encode_wide());
    let slashes = out.iter().rev().take_while(|&&letter| letter == backslash).count();
    out.extend(std::iter::repeat_n(backslash, slashes));
    out.push(quote);
    out
}

/// The program reads this file and deletes it.
fn write_list(files: &[PathBuf]) -> Result<PathBuf> {
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    let folder = std::env::temp_dir().join("Sunduk");
    std::fs::create_dir_all(&folder)?;
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let path = folder.join(format!("menu-{}-{number}.lst", std::process::id()));
    let lines: Vec<_> = files.iter().map(|file| file.to_string_lossy()).collect();
    std::fs::write(&path, lines.join("\n"))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_quoted() {
        let text = |path: &str| String::from_utf16(&quoted(path.as_ref())).unwrap();
        assert_eq!(text(r"C:\a b\ё.txt"), r#""C:\a b\ё.txt""#);
        assert_eq!(text(r"C:\"), r#""C:\\""#);
    }

    #[test]
    fn a_list_holds_every_name() {
        let files = [PathBuf::from(r"C:\ё.txt"), PathBuf::from(r"C:\b [1].txt")];
        let list = write_list(&files).unwrap();
        assert_eq!(std::fs::read_to_string(&list).unwrap(), "C:\\ё.txt\nC:\\b [1].txt");
        std::fs::remove_file(list).unwrap();
    }
}
