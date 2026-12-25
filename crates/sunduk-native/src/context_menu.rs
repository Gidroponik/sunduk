//! The Sunduk items in the right-click menu of Explorer.
//!
//! The items with the names of the clicked files come from `sunduk_shell.dll`. Without it, as in
//! a copy of the program alone, there are simple items that live in the registry only.

use crate::i18n::Language;
use std::io;
use std::path::{Path, PathBuf};
use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

const LIBRARY: &str = "sunduk_shell.dll";
/// `CLASS_ID` of the library.
const CLASS_ID: &str = "{8619E2CA-8EB1-4B52-ADBE-2F5BEE6EE613}";
const HANDLER_KEYS: [&str; 2] = [
    r"Software\Classes\*\shellex\ContextMenuHandlers\Sunduk",
    r"Software\Classes\Directory\shellex\ContextMenuHandlers\Sunduk",
];
/// What the library reads: the language and where Rar.exe is.
const SETTINGS_KEY: &str = r"Software\Sunduk";

/// The files that are archives for Windows.
pub const ARCHIVE_EXTS: [&str; 7] = [".zip", ".rar", ".7z", ".tar", ".gz", ".tgz", ".zst"];
const COMPRESS_KEYS: [&str; 2] = [
    r"Software\Classes\*\shell\Sunduk.Compress",
    r"Software\Classes\Directory\shell\Sunduk.Compress",
];
const APP_KEY: &str = r"Software\Classes\Applications\sunduk-desktop.exe";

/// The program was called RustyRAR before, and its items may still be there.
mod old {
    pub const PROGRAM: &str = "rustyrar-desktop.exe";
    pub const CLASS_ID: &str = "{6B0E9A54-3C1F-4D57-9E0B-7A42F1C8D35E}";

    pub fn key(key: &str) -> String {
        key.replace("Sunduk", "RustyRAR").replace("sunduk", "rustyrar")
    }
}

fn class_key(id: &str) -> String {
    format!(r"Software\Classes\CLSID\{id}")
}

fn submenu_key(ext: &str) -> String {
    format!(r"Software\Classes\SystemFileAssociations\{ext}\shell\Sunduk")
}

pub fn user() -> RegKey {
    RegKey::predef(HKEY_CURRENT_USER)
}

pub fn is_enabled() -> bool {
    let user = user();
    [HANDLER_KEYS[0], COMPRESS_KEYS[0]].iter().any(|key| user.open_subkey(key).is_ok())
        || std::env::current_exe().is_ok_and(|exe| has_old_name(&user, &exe))
}

/// Takes the items out of Explorer.
pub fn disable() {
    let user = user();
    if std::env::current_exe().is_ok_and(|exe| has_old_name(&user, &exe)) {
        remove_old_name(&user);
    }
    remove(&user);
    tell_explorer();
}

/// Adds the items with labels in the given language. Works without administrator rights.
pub fn enable(lang: Language, rar_exe: Option<&Path>) -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let user = user();
    if has_old_name(&user, &exe) {
        remove_old_name(&user);
    }
    let added = add(&user, &exe, lang, rar_exe);
    tell_explorer();
    added
}

/// Replaces the items of older versions: those under the old name, and the simple ones once the
/// library is there.
pub fn upgrade(lang: Language, rar_exe: Option<&Path>) {
    let Ok(exe) = std::env::current_exe() else { return };
    if has_old_name(&user(), &exe) || is_outdated(&user(), &exe) {
        let _ = enable(lang, rar_exe);
    }
}

/// Only for items that start this very program: another copy may have added its own.
fn is_outdated(user: &RegKey, exe: &Path) -> bool {
    let icon: Option<String> =
        user.open_subkey(COMPRESS_KEYS[0]).and_then(|key| key.get_value("Icon")).ok();
    icon == Some(format!("{},0", exe.to_string_lossy())) && library(exe).is_some()
}

/// Only for a RustyRAR from the folder of this program. One that is installed on its own stays.
fn has_old_name(user: &RegKey, exe: &Path) -> bool {
    let icon: Option<String> = user
        .open_subkey(format!(r"{}\DefaultIcon", old::key(APP_KEY)))
        .and_then(|key| key.get_value(""))
        .ok();
    icon == Some(format!("{},0", exe.with_file_name(old::PROGRAM).to_string_lossy()))
}

fn library(exe: &Path) -> Option<PathBuf> {
    Some(exe.with_file_name(LIBRARY)).filter(|path| path.is_file())
}

pub fn tell_explorer() {
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null());
    }
}

/// Removes the items of this version and of the ones before it.
fn remove(user: &RegKey) {
    remove_items(user, CLASS_ID, str::to_owned);
}

fn remove_old_name(user: &RegKey) {
    remove_items(user, old::CLASS_ID, old::key);
}

fn remove_items(user: &RegKey, class_id: &str, name: fn(&str) -> String) {
    for key in HANDLER_KEYS.into_iter().chain(COMPRESS_KEYS).chain([APP_KEY, SETTINGS_KEY]) {
        let _ = user.delete_subkey_all(name(key));
    }
    let _ = user.delete_subkey_all(class_key(class_id));
    for ext in ARCHIVE_EXTS {
        let menu = name(&submenu_key(ext));
        let _ = user.delete_subkey_all(&menu);
        for verb in ["Open", "ExtractHere", "ExtractFolder"] {
            let _ = user.delete_subkey_all(format!("{menu}.{verb}"));
        }
    }
}

fn add(user: &RegKey, exe: &Path, lang: Language, rar_exe: Option<&Path>) -> io::Result<()> {
    remove(user);
    let library = library(exe);
    let exe = exe.to_string_lossy();
    let icon = format!("{exe},0");

    // The "Open with" list of Windows.
    let (app, _) = user.create_subkey(APP_KEY)?;
    app.set_value("FriendlyAppName", &"Sunduk")?;
    app.create_subkey("DefaultIcon")?.0.set_value("", &icon)?;
    app.create_subkey(r"shell\open\command")?.0.set_value("", &format!("\"{exe}\" \"%1\""))?;
    let (types, _) = app.create_subkey("SupportedTypes")?;
    for ext in ARCHIVE_EXTS {
        types.set_value(ext, &"")?;
    }

    match library {
        Some(library) => add_library(user, &library, lang, rar_exe),
        None => add_simple_items(user, &exe, &icon, lang),
    }
}

fn add_library(
    user: &RegKey,
    library: &Path,
    lang: Language,
    rar_exe: Option<&Path>,
) -> io::Result<()> {
    let (settings, _) = user.create_subkey(SETTINGS_KEY)?;
    settings.set_value("Language", &lang.code())?;
    if let Some(rar_exe) = rar_exe {
        settings.set_value("RarExe", &rar_exe.as_os_str())?;
    }
    let (class, _) = user.create_subkey(class_key(CLASS_ID))?;
    class.set_value("", &"Sunduk")?;
    let (server, _) = class.create_subkey("InprocServer32")?;
    server.set_value("", &library.as_os_str())?;
    server.set_value("ThreadingModel", &"Apartment")?;
    for key in HANDLER_KEYS {
        user.create_subkey(key)?.0.set_value("", &CLASS_ID)?;
    }
    Ok(())
}

fn add_simple_items(user: &RegKey, exe: &str, icon: &str, lang: Language) -> io::Result<()> {
    // The keys keep their names in every language, so only the labels change.
    let add = |key: &str, label_name: &str, label: &str, args: &str| -> io::Result<()> {
        let (item, _) = user.create_subkey(key)?;
        item.set_value(label_name, &label)?;
        item.set_value("Icon", &icon)?;
        item.create_subkey("command")?.0.set_value("", &format!("\"{exe}\" {args}\"%1\""))
    };
    for key in COMPRESS_KEYS {
        add(key, "", lang.tr("Add to archive with Sunduk"), "add ")?;
    }
    for ext in ARCHIVE_EXTS {
        let menu_key = submenu_key(ext);
        let (menu, _) = user.create_subkey(&menu_key)?;
        menu.set_value("MUIVerb", &"Sunduk")?;
        menu.set_value("Icon", &icon)?;
        // An empty value tells Explorer to take the items from the "shell" key below.
        menu.set_value("SubCommands", &"")?;
        for (key, label, args) in [
            ("open", lang.tr("Open"), ""),
            ("extract", lang.tr("Extract files..."), "extract-dialog "),
            ("extract_here", lang.tr("Extract here"), "extract --here "),
            ("extract_folder", lang.tr("Extract to folder"), "extract --to-folder "),
            ("test", lang.tr("Test archive"), "test "),
        ] {
            add(&format!(r"{menu_key}\shell\{key}"), "MUIVerb", label, args)?;
        }
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A key that stands for `HKEY_CURRENT_USER`, so the real menu is left alone.
    pub struct Scratch(String, pub RegKey);

    impl Scratch {
        pub fn new(name: &str) -> Self {
            let path = format!(r"Software\Sunduk-test-{name}-{}", std::process::id());
            let key = user().create_subkey(&path).unwrap().0;
            Self(path, key)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = user().delete_subkey_all(&self.0);
        }
    }

    pub fn value(key: &RegKey, path: &str, name: &str) -> String {
        key.open_subkey(path).unwrap().get_value(name).unwrap()
    }

    #[test]
    fn the_library_takes_the_place_of_the_simple_items() {
        let scratch = Scratch::new("menu");
        let key = &scratch.1;
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("sunduk-desktop.exe");

        add(key, &exe, Language::Ru, None).unwrap();
        let command = value(key, &format!(r"{}\shell\extract\command", submenu_key(".zip")), "");
        assert_eq!(command, format!("\"{}\" extract-dialog \"%1\"", exe.display()));
        assert!(!is_outdated(key, &exe));

        let library = dir.path().join(LIBRARY);
        std::fs::write(&library, "").unwrap();
        assert!(is_outdated(key, &exe));
        assert!(!is_outdated(key, &dir.path().join("other.exe")));

        add(key, &exe, Language::Ru, Some(Path::new(r"C:\Rar.exe"))).unwrap();
        assert!(!is_outdated(key, &exe));
        assert!(key.open_subkey(COMPRESS_KEYS[0]).is_err());
        assert!(key.open_subkey(submenu_key(".zip")).is_err());
        assert_eq!(value(key, HANDLER_KEYS[0], ""), CLASS_ID);
        let server = value(key, &format!(r"{}\InprocServer32", class_key(CLASS_ID)), "");
        assert_eq!(Path::new(&server), library);
        assert_eq!(value(key, SETTINGS_KEY, "Language"), "ru");
        assert_eq!(value(key, SETTINGS_KEY, "RarExe"), r"C:\Rar.exe");

        remove(key);
        for path in HANDLER_KEYS.into_iter().chain([APP_KEY, SETTINGS_KEY]) {
            assert!(key.open_subkey(path).is_err(), "{path}");
        }
        assert!(key.open_subkey(class_key(CLASS_ID)).is_err());
    }

    #[test]
    fn the_items_under_the_old_name_go_away() {
        let scratch = Scratch::new("old");
        let key = &scratch.1;
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("sunduk-desktop.exe");
        let icon = format!("{},0", dir.path().join(old::PROGRAM).display());
        let app = old::key(APP_KEY);
        assert_eq!(app, r"Software\Classes\Applications\rustyrar-desktop.exe");
        let items =
            [app.clone(), old::key(HANDLER_KEYS[0]), old::key(SETTINGS_KEY), class_key(old::CLASS_ID)];
        for path in &items {
            key.create_subkey(path).unwrap();
        }
        key.create_subkey(format!(r"{app}\DefaultIcon")).unwrap().0.set_value("", &icon).unwrap();

        assert!(has_old_name(key, &exe));
        assert!(!has_old_name(key, Path::new(r"C:\Elsewhere\sunduk-desktop.exe")));
        add(key, &exe, Language::Ru, None).unwrap();
        remove_old_name(key);
        for path in &items {
            assert!(key.open_subkey(path).is_err(), "{path}");
        }
        assert!(key.open_subkey(APP_KEY).is_ok());
        assert!(!has_old_name(key, &exe));
    }

    #[test]
    fn the_library_has_the_same_class() {
        let source = include_str!("../../sunduk-shell/src/lib.rs");
        let number = CLASS_ID.trim_matches(['{', '}']).replacen('-', "_", 4);
        let digits = |text: &str| text.replace('_', "");
        assert!(digits(source).contains(&format!("0x{}", digits(&number))));
    }
}
