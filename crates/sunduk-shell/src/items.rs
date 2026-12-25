//! What is in the submenu for the files that were clicked.

use sunduk_core::{archive_folder_stem, archive_stem, detect_by_extension};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Longer names are cut in the labels, as Explorer would make a menu as wide as the screen.
const LONGEST: usize = 48;

/// Icons in `menu.rc`, by number.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Picture {
    App = 1,
    Add,
    Archive,
    Extract,
    Mail,
    Open,
    Test,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// Empty for a line between groups.
    pub label: String,
    pub picture: Picture,
    /// The arguments for the program. The paths of the files come after them.
    pub args: Vec<OsString>,
}

impl Item {
    fn new(label: impl Into<String>, picture: Picture, args: &[&str]) -> Self {
        Self { label: label.into(), picture, args: args.iter().map(OsString::from).collect() }
    }

    fn with(mut self, path: &Path) -> Self {
        self.args.push(path.into());
        self
    }

    fn line() -> Self {
        Self::new("", Picture::App, &[])
    }

    pub fn is_line(&self) -> bool {
        self.label.is_empty()
    }
}

/// `russian` is the language of the labels; `rar` tells whether Rar.exe is there to write `.rar`.
pub fn items(files: &[PathBuf], russian: bool, rar: bool) -> Vec<Item> {
    let tr = |en: &'static str, ru: &'static str| if russian { ru } else { en };
    let named = |text: &str, name: &str| text.replace("{}", &shorten(name));
    let Some(first) = files.first() else { return Vec::new() };
    let mut items = Vec::new();

    let is_archive = |path: &PathBuf| detect_by_extension(path).is_ok() && !path.is_dir();
    if files.iter().all(is_archive) {
        let single = files.len() == 1;
        if single {
            items.push(Item::new(tr("Open with Sunduk", "Открыть в Sunduk"), Picture::Open, &[]));
            items.push(Item::new(
                tr("Extract files...", "Извлечь файлы..."),
                Picture::Extract,
                &["extract-dialog"],
            ));
        }
        items.push(Item::new(
            tr("Extract here", "Извлечь в текущую папку"),
            Picture::Extract,
            &["extract", "--here"],
        ));
        let to_folder = if single {
            named(tr("Extract to \"{}\\\"", "Извлечь в \"{}\\\""), &archive_folder_stem(first))
        } else {
            tr("Extract each archive to its own folder", "Извлечь каждый архив в свою папку").into()
        };
        items.push(Item::new(to_folder, Picture::Extract, &["extract", "--to-folder"]));
        items.push(Item::new(tr("Test", "Протестировать"), Picture::Test, &["test"]));
        items.push(Item::line());
    }

    let folder = first.parent().unwrap_or(first);
    let stem = archive_stem(files);
    let archive = |extension: &str| format!("{stem}.{extension}");
    items.push(Item::new(tr("Add to archive...", "Добавить в архив..."), Picture::Add, &["add"]));
    let rar = rar.then_some("rar");
    for extension in rar.into_iter().chain(["zip", "7z"]) {
        let name = archive(extension);
        items.push(
            Item::new(
                named(tr("Add to \"{}\"", "Добавить в \"{}\""), &name),
                Picture::Archive,
                &["create"],
            )
            .with(&folder.join(name)),
        );
    }
    items.push(Item::new(
        tr("Compress and email...", "Сжать и отправить по почте..."),
        Picture::Mail,
        &["add", "--email"],
    ));
    let name = archive(rar.unwrap_or("zip"));
    items.push(
        Item::new(
            named(tr("Compress to \"{}\" and email", "Сжать в \"{}\" и отправить по почте"), &name),
            Picture::Mail,
            &["create", "--email"],
        )
        .with(&folder.join(name)),
    );
    items
}

/// Keeps the beginning and the end, which has the extension.
fn shorten(name: &str) -> String {
    let letters: Vec<char> = name.chars().collect();
    if letters.len() <= LONGEST {
        return name.to_owned();
    }
    let end = letters.len() - LONGEST / 3;
    let start: String = letters[..LONGEST * 2 / 3 - 1].iter().collect();
    format!("{start}…{}", letters[end..].iter().collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(items: &[Item]) -> Vec<&str> {
        items.iter().map(|item| item.label.as_str()).collect()
    }

    #[test]
    fn the_name_of_the_file_is_in_the_labels() {
        let files = [PathBuf::from(r"C:\Work\backup-v5.1.sql")];
        let items = items(&files, false, true);
        assert_eq!(
            labels(&items),
            [
                "Add to archive...",
                "Add to \"backup-v5.1.rar\"",
                "Add to \"backup-v5.1.zip\"",
                "Add to \"backup-v5.1.7z\"",
                "Compress and email...",
                "Compress to \"backup-v5.1.rar\" and email",
            ]
        );
        assert_eq!(items[1].args, ["create", r"C:\Work\backup-v5.1.rar"]);
        assert_eq!(items[5].args, ["create", "--email", r"C:\Work\backup-v5.1.rar"]);
    }

    #[test]
    fn archives_can_be_extracted_too() {
        let one = [PathBuf::from(r"C:\Work\Отчёт.tar.gz")];
        let list = items(&one, true, false);
        assert_eq!(
            labels(&list)[..6],
            [
                "Открыть в Sunduk",
                "Извлечь файлы...",
                "Извлечь в текущую папку",
                "Извлечь в \"Отчёт\\\"",
                "Протестировать",
                "",
            ]
        );
        assert!(!labels(&list).iter().any(|label| label.contains(".rar")));

        let two = [r"C:\Work\a.zip".into(), r"C:\Work\b.7z".into()];
        assert_eq!(labels(&items(&two, false, false))[0], "Extract here");
        assert!(labels(&items(&two, false, false)).contains(&"Add to \"Work.zip\""));
        // With another file among them there is nothing to extract.
        let mixed = [r"C:\Work\a.zip".into(), r"C:\Work\b.txt".into()];
        assert_eq!(labels(&items(&mixed, false, false))[0], "Add to archive...");
        assert!(items(&[], false, true).is_empty());
    }

    #[test]
    fn long_names_are_cut_in_the_middle() {
        let name = format!("{}.zip", "я".repeat(100));
        let short = shorten(&name);
        assert_eq!(short.chars().count(), LONGEST);
        assert!(short.ends_with("я.zip") && short.contains('…'));
    }
}
