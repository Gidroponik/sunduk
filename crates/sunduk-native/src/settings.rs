//! Settings kept in `%LOCALAPPDATA%\Sunduk\native_settings.json`.

use crate::i18n::Language;
use serde_json::{Map, Value, json};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_RECENT: usize = 10;

pub fn data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("Sunduk"))
}

/// Where the settings were while the program was called RustyRAR.
fn old_file(file: &Path) -> Option<PathBuf> {
    Some(file.parent()?.with_file_name("RustyRAR").join(file.file_name()?))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    file: Option<PathBuf>,
    pub language: Language,
    pub rar_exe: Option<PathBuf>,
    pub recent: Vec<PathBuf>,
    pub favorites: Vec<PathBuf>,
}

impl Settings {
    pub fn load() -> Self {
        Self::load_from(data_dir().map(|dir| dir.join("native_settings.json")))
    }

    fn load_from(file: Option<PathBuf>) -> Self {
        let source = file.clone().filter(|file| file.exists());
        let source = source.or_else(|| file.as_deref().and_then(old_file));
        let values = source.as_deref().map(read_values).unwrap_or_default();
        let text = |key: &str| values.get(key).and_then(Value::as_str).map(str::trim);
        let paths = |key: &str| -> Vec<PathBuf> {
            let list = values.get(key).and_then(Value::as_array).into_iter().flatten();
            list.filter_map(Value::as_str).map(PathBuf::from).collect()
        };
        Self {
            language: text("language").and_then(Language::from_code).unwrap_or_else(Language::detect),
            rar_exe: text("rar_exe_path").filter(|path| !path.is_empty()).map(PathBuf::from),
            recent: paths("recent_archives"),
            favorites: paths("favorites"),
            file,
        }
    }

    /// Writes the settings and keeps the keys this version does not know.
    pub fn save(&self) {
        let Some(file) = &self.file else { return };
        let mut values = read_values(file);
        values.insert("language".into(), json!(self.language.code()));
        values.insert(
            "rar_exe_path".into(),
            json!(self.rar_exe.as_deref().map(Path::to_string_lossy).unwrap_or_default()),
        );
        for (key, paths) in [("recent_archives", &self.recent), ("favorites", &self.favorites)] {
            let paths = paths.iter().map(|path| json!(path.to_string_lossy())).collect();
            values.insert(key.into(), paths);
        }
        let Ok(text) = serde_json::to_string_pretty(&values) else { return };
        // The rename leaves the old file whole if writing is cut short.
        let draft = file.with_extension("json.tmp");
        if let Some(dir) = file.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if fs::write(&draft, text).is_ok() {
            let _ = fs::rename(&draft, file);
        }
    }

    pub fn remember(&mut self, archive: &Path) {
        self.recent.retain(|path| path != archive);
        self.recent.insert(0, archive.to_path_buf());
        self.recent.truncate(MAX_RECENT);
        self.save();
    }

    /// Adds the path to the favorites or takes it out.
    pub fn toggle_favorite(&mut self, path: &Path) {
        match self.favorites.iter().position(|known| known == path) {
            Some(index) => drop(self.favorites.remove(index)),
            None => self.favorites.push(path.to_path_buf()),
        }
        self.save();
    }

    pub fn forget(&mut self, archive: &Path) {
        self.recent.retain(|path| path != archive);
        self.save();
    }
}

fn read_values(file: &Path) -> Map<String, Value> {
    fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_from_under_the_old_name_are_taken_over_once() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("RustyRAR").join("native_settings.json");
        fs::create_dir_all(old.parent().unwrap()).unwrap();
        fs::write(&old, r#"{"language":"ru","favorites":["a"]}"#).unwrap();
        let file = dir.path().join("Sunduk").join("native_settings.json");

        let mut settings = Settings::load_from(Some(file.clone()));
        assert_eq!((settings.language, settings.favorites.len()), (Language::Ru, 1));
        settings.toggle_favorite(Path::new("a"));
        assert!(Settings::load_from(Some(file)).favorites.is_empty());
        assert!(fs::read_to_string(&old).unwrap().contains("favorites"));
    }

    #[test]
    fn settings_survive_a_restart_and_keep_foreign_keys() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Sunduk").join("native_settings.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, r#"{"theme":"light","language":"ru"}"#).unwrap();

        let mut settings = Settings::load_from(Some(file.clone()));
        assert_eq!(settings.language, Language::Ru);
        settings.language = Language::En;
        settings.rar_exe = Some(r"C:\Rar.exe".into());
        for n in 0..12 {
            settings.remember(Path::new(&format!("{n}.zip")));
        }
        settings.remember(Path::new("5.zip"));
        for path in ["a", "b", "a"] {
            settings.toggle_favorite(Path::new(path));
        }
        assert_eq!(settings.favorites, [Path::new("b")]);

        let again = Settings::load_from(Some(file.clone()));
        assert_eq!(again, settings);
        assert_eq!(again.recent.len(), MAX_RECENT);
        assert_eq!(again.recent[0], Path::new("5.zip"));
        assert_eq!(read_values(&file)["theme"], "light");
    }
}
