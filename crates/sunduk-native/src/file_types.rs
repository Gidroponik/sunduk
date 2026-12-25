//! Opens archives in Sunduk on a double click.
//!
//! Every user has a list of file types in the registry that a program may write to. What the user
//! chose or used in Windows before comes first, and Windows never gives such a type to a new
//! program on its own. Once that old choice is forgotten, it asks at the next double click, and
//! the user picks Sunduk there. We forget the choice only when the user asks for Sunduk.

use crate::context_menu::{ARCHIVE_EXTS, tell_explorer, user};
use crate::i18n::Language;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use windows_sys::Win32::UI::Shell::{ASSOCF_INIT_IGNOREUNKNOWN, ASSOCSTR_EXECUTABLE, AssocQueryStringW};
use winreg::RegKey;

/// The page of Windows with the file types of Sunduk.
pub const WINDOWS_PAGE: &str = "ms-settings:defaultapps?registeredAppUser=Sunduk";

const CLASSES: &str = r"Software\Classes";
/// Where Windows keeps what the user chose.
const CHOICES: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts";
const REGISTERED: &str = r"Software\RegisteredApplications";
/// Not in `Software\Sunduk`: that one comes and goes with the Explorer menu.
const APP_KEY: &str = r"Software\Sunduk File Types";
/// Set when the user turned this off, so that an update does not turn it on again.
const OFF: &str = "Off";
/// In the key of a type: the program that had it before.
const PREVIOUS: &str = "Sunduk.Previous";

fn type_name(ext: &str) -> String {
    format!("Sunduk{ext}")
}

pub fn is_enabled() -> bool {
    user().open_subkey(REGISTERED).is_ok_and(|key| key.get_raw_value("Sunduk").is_ok())
}

/// The user wants archives to open here, whatever was chosen for them before.
pub fn enable(lang: Language) -> io::Result<()> {
    forget_others(&user());
    refresh(lang)
}

/// Writes the types again and leaves the choices in Windows alone.
pub fn refresh(lang: Language) -> io::Result<()> {
    let added = add(&user(), &std::env::current_exe()?, lang);
    tell_explorer();
    added
}

/// For updates: respects what the user has turned off here or chosen in Windows since.
pub fn keep(lang: Language) -> io::Result<()> {
    if user().open_subkey(APP_KEY).is_ok_and(|key| key.get_raw_value(OFF).is_ok()) {
        return Ok(());
    }
    refresh(lang)
}

/// Gives the archives back.
pub fn disable() {
    let user = user();
    for ext in ARCHIVE_EXTS {
        if choice(&user, ext) == Some(type_name(ext)) {
            forget_choice(&user, ext);
        }
    }
    remove(&user);
    tell_explorer();
}

/// What the user does in the settings.
pub fn turn_off() {
    disable();
    let _ = user().create_subkey(APP_KEY).and_then(|(key, _)| key.set_value(OFF, &1u32));
}

/// The types that do not open in Sunduk yet.
#[derive(Default)]
pub struct Others {
    /// Windows asks about them at the next double click.
    pub asked: Vec<&'static str>,
    /// They open in another program.
    pub kept: Vec<&'static str>,
}

pub fn others() -> Others {
    let mut others = Others::default();
    let Ok(exe) = std::env::current_exe() else { return others };
    for ext in ARCHIVE_EXTS {
        match opens_with(ext) {
            Some(path) if path.as_os_str().eq_ignore_ascii_case(exe.as_os_str()) => {}
            Some(path) if !path.ends_with("OpenWith.exe") => others.kept.push(ext),
            _ => others.asked.push(ext),
        }
    }
    others
}

fn opens_with(ext: &str) -> Option<PathBuf> {
    let ext: Vec<u16> = std::ffi::OsStr::new(ext).encode_wide().chain([0]).collect();
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    let result = unsafe {
        AssocQueryStringW(
            ASSOCF_INIT_IGNOREUNKNOWN,
            ASSOCSTR_EXECUTABLE,
            ext.as_ptr(),
            std::ptr::null(),
            path.as_mut_ptr(),
            &mut len,
        )
    };
    // The length counts the zero at the end.
    let path = path.get(..(len as usize).checked_sub(1)?)?;
    (result == 0).then(|| std::ffi::OsString::from_wide(path).into())
}

/// What the user chose for a type in Windows. Newer versions keep it in the first place.
const CHOICE_KEYS: [&str; 2] = [r"UserChoiceLatest\ProgId", "UserChoice"];

fn choice(user: &RegKey, ext: &str) -> Option<String> {
    let read = |key| user.open_subkey(format!(r"{CHOICES}\{ext}\{key}"))?.get_value("ProgId");
    CHOICE_KEYS.into_iter().find_map(|key| io::Result::ok(read(key)))
}

fn forget_choice(user: &RegKey, ext: &str) {
    for key in CHOICE_KEYS.into_iter().chain(["UserChoiceLatest"]) {
        let _ = user.delete_subkey(format!(r"{CHOICES}\{ext}\{key}"));
    }
}

/// Makes Windows ask again about the types that belong to other programs. The chosen program is
/// kept as the one to go back to.
fn forget_others(user: &RegKey) {
    for ext in ARCHIVE_EXTS {
        let chosen = choice(user, ext);
        if chosen.as_ref() == Some(&type_name(ext)) {
            continue;
        }
        forget_choice(user, ext);
        // The programs used so far. While one is listed, Windows goes on with it.
        let _ = user.delete_subkey_all(format!(r"{CHOICES}\{ext}\OpenWithList"));
        if let Some(chosen) = chosen
            && let Ok((file_type, _)) = user.create_subkey(format!(r"{CLASSES}\{ext}"))
        {
            let _ = file_type.set_value("", &chosen);
        }
    }
}

fn add(user: &RegKey, exe: &Path, lang: Language) -> io::Result<()> {
    remove(user);
    let exe = exe.to_string_lossy();
    let (app, _) = user.create_subkey(format!(r"{APP_KEY}\Capabilities"))?;
    app.set_value("ApplicationName", &"Sunduk")?;
    app.set_value("ApplicationDescription", &lang.tr("Archive manager"))?;
    app.set_value("ApplicationIcon", &format!("{exe},0"))?;
    let (types, _) = app.create_subkey("FileAssociations")?;
    for ext in ARCHIVE_EXTS {
        let name = type_name(ext);
        let (class, _) = user.create_subkey(format!(r"{CLASSES}\{name}"))?;
        class.set_value("", &lang.trf("{} archive", &[&ext[1..].to_uppercase()]))?;
        class.create_subkey("DefaultIcon")?.0.set_value("", &format!("{exe},0"))?;
        class.create_subkey(r"shell\open\command")?.0.set_value("", &format!("\"{exe}\" \"%1\""))?;
        types.set_value(ext, &name)?;

        let (file_type, _) = user.create_subkey(format!(r"{CLASSES}\{ext}"))?;
        if let Ok(previous) = file_type.get_value::<String, _>("") {
            file_type.set_value(PREVIOUS, &previous)?;
        }
        file_type.set_value("", &name)?;
        file_type.create_subkey("OpenWithProgids")?.0.set_value(&name, &"")?;
    }
    user.create_subkey(REGISTERED)?.0.set_value("Sunduk", &format!(r"{APP_KEY}\Capabilities"))
}

fn remove(user: &RegKey) {
    if let Ok((registered, _)) = user.create_subkey(REGISTERED) {
        let _ = registered.delete_value("Sunduk");
    }
    let _ = user.delete_subkey_all(APP_KEY);
    for ext in ARCHIVE_EXTS {
        let name = type_name(ext);
        let path = format!(r"{CLASSES}\{ext}");
        // Opened by `create_subkey`, because only that also allows writing.
        if user.open_subkey(&path).is_ok()
            && let Ok((file_type, _)) = user.create_subkey(&path)
        {
            // Another program may have taken the type since.
            if file_type.get_value::<String, _>("").is_ok_and(|current| current == name) {
                let _ = match file_type.get_value::<String, _>(PREVIOUS) {
                    Ok(previous) => file_type.set_value("", &previous),
                    Err(_) => file_type.delete_value(""),
                };
            }
            let _ = file_type.delete_value(PREVIOUS);
            if let Ok((programs, _)) = file_type.create_subkey("OpenWithProgids") {
                let _ = programs.delete_value(&name);
            }
            delete_if_empty(&file_type, "OpenWithProgids");
        }
        delete_if_empty(user, &path);
        let _ = user.delete_subkey_all(format!(r"{CLASSES}\{name}"));
    }
}

fn delete_if_empty(parent: &RegKey, path: &str) {
    let empty = parent
        .open_subkey(path)
        .and_then(|key| key.query_info())
        .is_ok_and(|info| info.sub_keys == 0 && info.values == 0);
    if empty {
        let _ = parent.delete_subkey(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context_menu::tests::{Scratch, value};

    #[test]
    fn archives_are_taken_over_and_given_back() {
        let scratch = Scratch::new("types");
        let key = &scratch.1;
        let set = |path: &str, text: &str| {
            key.create_subkey(path).unwrap().0.set_value("", &text).unwrap();
        };
        set(r"Software\Classes\.zip", "WinRAR.ZIP");
        set(r"Software\Classes\.7z", "WinRAR");

        // Twice: an update must not forget the first program.
        for _ in 0..2 {
            add(key, Path::new(r"C:\Sunduk\sunduk-desktop.exe"), Language::Ru).unwrap();
        }
        for ext in ARCHIVE_EXTS {
            let name = value(key, &format!(r"Software\Classes\{ext}"), "");
            assert_eq!(name, value(key, &format!(r"{APP_KEY}\Capabilities\FileAssociations"), ext));
            let command = value(key, &format!(r"Software\Classes\{name}\shell\open\command"), "");
            assert_eq!(command, r#""C:\Sunduk\sunduk-desktop.exe" "%1""#);
        }
        assert_eq!(value(key, r"Software\Classes\Sunduk.zip", ""), "Архив ZIP");
        let capabilities = value(key, REGISTERED, "Sunduk");
        assert_eq!(value(key, &capabilities, "ApplicationName"), "Sunduk");

        set(r"Software\Classes\.7z", "Other");
        remove(key);
        assert_eq!(value(key, r"Software\Classes\.zip", ""), "WinRAR.ZIP");
        assert_eq!(value(key, r"Software\Classes\.7z", ""), "Other");
        let left: Vec<_> = key.open_subkey(CLASSES).unwrap().enum_keys().flatten().collect();
        assert_eq!(left, [".7z", ".zip"]);
        assert_eq!(key.open_subkey(r"Software\Classes\.zip").unwrap().enum_values().count(), 1);
        assert!(key.open_subkey(APP_KEY).is_err());
    }

    #[test]
    fn the_choice_of_another_program_is_forgotten() {
        let scratch = Scratch::new("choice");
        let key = &scratch.1;
        let choose = |ext: &str, program: &str| {
            let path = format!(r"{CHOICES}\{ext}\UserChoice");
            key.create_subkey(path).unwrap().0.set_value("ProgId", &program).unwrap();
        };
        choose(".zip", "WinRAR.ZIP");
        choose(".rar", "Sunduk.rar");
        key.create_subkey(format!(r"{CHOICES}\.zip\OpenWithList")).unwrap();
        forget_others(key);
        add(key, Path::new(r"C:\sunduk-desktop.exe"), Language::En).unwrap();

        assert_eq!(key.open_subkey(format!(r"{CHOICES}\.zip")).unwrap().enum_keys().count(), 0);
        assert_eq!(choice(key, ".rar").as_deref(), Some("Sunduk.rar"));
        assert_eq!(value(key, r"Software\Classes\.zip", ""), "Sunduk.zip");
        remove(key);
        assert_eq!(value(key, r"Software\Classes\.zip", ""), "WinRAR.ZIP");
    }

    #[test]
    fn windows_tells_which_program_opens_a_type() {
        assert!(opens_with(".txt").is_some_and(|path| path.is_absolute()));
        assert_eq!(opens_with(".sunduk-has-no-such-type"), None);
    }
}
