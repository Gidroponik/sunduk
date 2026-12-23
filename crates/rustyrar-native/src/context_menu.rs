use crate::i18n::{Language, tr};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextMenuStatus {
    pub supported: bool,
    pub enabled: bool,
    pub executable: Option<String>,
}

/// Archive extensions that get the "RustyRAR" submenu in Explorer.
const ARCHIVE_EXTS: [&str; 7] = [".zip", ".rar", ".7z", ".tar", ".gz", ".tgz", ".zst"];

/// Key name and menu label of the submenu. The label is the same in every language.
const MENU_LABEL: &str = "RustyRAR";

/// Registry key of the "RustyRAR" submenu for one archive extension.
#[cfg(windows)]
fn submenu_key(ext: &str) -> String {
    format!(r"Software\Classes\SystemFileAssociations\{ext}\shell\RustyRAR")
}

/// Removes the old flat entries that versions before the submenu wrote.
#[cfg(windows)]
fn remove_legacy(hkcu: &winreg::RegKey) {
    let _ = hkcu.delete_subkey_all(r"Software\Classes\*\shell\RustyRAR.Compress");
    let _ = hkcu.delete_subkey_all(r"Software\Classes\Directory\shell\RustyRAR.Compress");
    // These two used to show as flat items on an archive. They are inside the submenu now.
    let _ = hkcu.delete_subkey_all(
        r"Software\Classes\Applications\rustyrar-desktop.exe\shell\RustyRAR.ExtractHere",
    );
    let _ = hkcu.delete_subkey_all(
        r"Software\Classes\Applications\rustyrar-desktop.exe\shell\RustyRAR.ExtractFolder",
    );
    for ext in ARCHIVE_EXTS {
        for verb in ["Open", "ExtractHere", "ExtractFolder"] {
            let _ = hkcu.delete_subkey_all(format!(
                r"Software\Classes\SystemFileAssociations\{ext}\shell\RustyRAR.{verb}"
            ));
        }
    }
}

#[cfg(windows)]
pub fn status() -> ContextMenuStatus {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    // Accept the old flat key too, so an existing menu still reads as "on".
    let enabled = hkcu.open_subkey(submenu_key(".zip")).is_ok()
        || hkcu
            .open_subkey(r"Software\Classes\*\shell\RustyRAR.Compress")
            .is_ok();
    let executable = std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().into_owned());

    ContextMenuStatus {
        supported: true,
        enabled,
        executable,
    }
}

/// Writes the Explorer menu labels in the chosen language. The registry key
/// names stay the same, so switching language never breaks the menu.
#[cfg(windows)]
pub fn set_enabled(enable: bool, lang: Language) -> Result<ContextMenuStatus, String> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let compress_label = tr(lang, "Compress with RustyRAR");
    let open_label = tr(lang, "Open with RustyRAR");
    // Inside the "RustyRAR" submenu the name is already on the parent line.
    let menu_here_label = tr(lang, "Extract Here");
    let menu_folder_label = tr(lang, "Extract to Folder");

    if !enable {
        let _ = hkcu.delete_subkey_all(r"Software\Classes\*\shell\RustyRAR.Compress");
        let _ = hkcu.delete_subkey_all(r"Software\Classes\Directory\shell\RustyRAR.Compress");
        let _ = hkcu.delete_subkey_all(r"Software\Classes\Applications\rustyrar-desktop.exe");
        remove_legacy(&hkcu);
        for ext in ARCHIVE_EXTS {
            let _ = hkcu.delete_subkey_all(submenu_key(ext));
        }
        return Ok(status());
    }

    let exe_path = std::env::current_exe()
        .map_err(|e| format!("unable to resolve current executable: {e}"))?;
    let exe_str = exe_path.to_string_lossy().into_owned();
    let icon_val = format!("{exe_str},0");

    // Old flat entries would show up next to the submenu, so drop them first.
    remove_legacy(&hkcu);

    let (compress_file, _) = hkcu
        .create_subkey(r"Software\Classes\*\shell\RustyRAR.Compress")
        .map_err(|e| format!("registry write error: {e}"))?;
    compress_file
        .set_value("", &compress_label)
        .map_err(|e| e.to_string())?;
    compress_file
        .set_value("Icon", &icon_val)
        .map_err(|e| e.to_string())?;
    let (compress_file_cmd, _) = hkcu
        .create_subkey(r"Software\Classes\*\shell\RustyRAR.Compress\command")
        .map_err(|e| e.to_string())?;
    compress_file_cmd
        .set_value("", &format!("\"{exe_str}\" create \"%1.zip\" \"%1\""))
        .map_err(|e| e.to_string())?;

    let (compress_dir, _) = hkcu
        .create_subkey(r"Software\Classes\Directory\shell\RustyRAR.Compress")
        .map_err(|e| e.to_string())?;
    compress_dir
        .set_value("", &compress_label)
        .map_err(|e| e.to_string())?;
    compress_dir
        .set_value("Icon", &icon_val)
        .map_err(|e| e.to_string())?;
    let (compress_dir_cmd, _) = hkcu
        .create_subkey(r"Software\Classes\Directory\shell\RustyRAR.Compress\command")
        .map_err(|e| e.to_string())?;
    compress_dir_cmd
        .set_value("", &format!("\"{exe_str}\" create \"%1.zip\" \"%1\""))
        .map_err(|e| e.to_string())?;

    // Register in Windows "Open with..." menu for supported archive extensions
    let (app_key, _) = hkcu
        .create_subkey(r"Software\Classes\Applications\rustyrar-desktop.exe")
        .map_err(|e| e.to_string())?;
    app_key
        .set_value("FriendlyAppName", &"RustyRAR")
        .map_err(|e| e.to_string())?;
    let (app_icon, _) = hkcu
        .create_subkey(r"Software\Classes\Applications\rustyrar-desktop.exe\DefaultIcon")
        .map_err(|e| e.to_string())?;
    app_icon.set_value("", &icon_val).map_err(|e| e.to_string())?;
    let (app_cmd, _) = hkcu
        .create_subkey(r"Software\Classes\Applications\rustyrar-desktop.exe\shell\open\command")
        .map_err(|e| e.to_string())?;
    app_cmd
        .set_value("", &format!("\"{exe_str}\" \"%1\""))
        .map_err(|e| e.to_string())?;
    let (supported, _) = hkcu
        .create_subkey(r"Software\Classes\Applications\rustyrar-desktop.exe\SupportedTypes")
        .map_err(|e| e.to_string())?;
    for ext in ARCHIVE_EXTS {
        supported.set_value(ext, &"").map_err(|e| e.to_string())?;
    }

    // One "RustyRAR" submenu per extension: Open, Extract Here, Extract to Folder.
    for ext in ARCHIVE_EXTS {
        let menu_key = submenu_key(ext);
        let (menu, _) = hkcu
            .create_subkey(&menu_key)
            .map_err(|e| format!("registry write error: {e}"))?;
        menu.set_value("MUIVerb", &MENU_LABEL)
            .map_err(|e| e.to_string())?;
        menu.set_value("Icon", &icon_val)
            .map_err(|e| e.to_string())?;
        // An empty SubCommands value tells Explorer to use the "shell" subkey below.
        menu.set_value("SubCommands", &"")
            .map_err(|e| e.to_string())?;

        for (key, label, cmd) in [
            ("open", open_label, format!("\"{exe_str}\" \"%1\"")),
            (
                "extract_here",
                menu_here_label,
                format!("\"{exe_str}\" extract --here \"%1\""),
            ),
            (
                "extract_folder",
                menu_folder_label,
                format!("\"{exe_str}\" extract --to-folder \"%1\""),
            ),
        ] {
            let item_key = format!(r"{menu_key}\shell\{key}");
            let (item, _) = hkcu.create_subkey(&item_key).map_err(|e| e.to_string())?;
            item.set_value("MUIVerb", &label)
                .map_err(|e| e.to_string())?;
            item.set_value("Icon", &icon_val)
                .map_err(|e| e.to_string())?;
            let (item_cmd, _) = hkcu
                .create_subkey(format!(r"{item_key}\command"))
                .map_err(|e| e.to_string())?;
            item_cmd.set_value("", &cmd).map_err(|e| e.to_string())?;
        }
    }

    Ok(status())
}

#[cfg(not(windows))]
pub fn status() -> ContextMenuStatus {
    ContextMenuStatus {
        supported: false,
        enabled: false,
        executable: None,
    }
}

#[cfg(not(windows))]
pub fn set_enabled(_enable: bool, lang: Language) -> Result<ContextMenuStatus, String> {
    Err(tr(lang, "Windows Explorer context menu is available only on Windows.").to_owned())
}
