//! What the program was started for: the main window or a job from the Explorer menu.

use sunduk_core::ExtractTarget;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub enum Launch {
    /// The main window, opened on an archive or a folder if one was given.
    Browse(Option<PathBuf>),
    Extract { archives: Vec<PathBuf>, target: ExtractTarget },
    /// The dialog that asks where to extract.
    ExtractDialog(PathBuf),
    Create { output: PathBuf, inputs: Vec<PathBuf>, email: bool },
    /// The dialog with all options of a new archive.
    CreateDialog { inputs: Vec<PathBuf>, email: bool },
    Test(Vec<PathBuf>),
    /// Turns the Explorer menu on or off without a window, for the installer.
    ExplorerMenu(bool),
    /// Says which program opens archives on a double click, for the installer.
    FileTypes(FileTypes),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FileTypes {
    On,
    Off,
    /// On, unless the user has turned it off before.
    Keep,
}

/// Reads one of
/// - `<archive or folder>`
/// - `extract [--here|--to-folder] <archives...>` and `extract-dialog <archive>`
/// - `create [--email] <output> <inputs...>` and `add [--email] <inputs...>`
/// - `test <archives...>`
/// - `explorer-menu on|off` and `file-types on|off|keep`
///
/// `--list <file>` stands for the paths in a UTF-8 file, one in each line.
pub fn parse(args: &[OsString]) -> Launch {
    let Some(first) = args.first() else {
        return Launch::Browse(None);
    };
    if first == "explorer-menu" {
        return Launch::ExplorerMenu(args.get(1).is_none_or(|state| state != "off"));
    }
    if first == "file-types" {
        return Launch::FileTypes(match args.get(1).and_then(|state| state.to_str()) {
            Some("off") => FileTypes::Off,
            Some("keep") => FileTypes::Keep,
            _ => FileTypes::On,
        });
    }
    let mut target = ExtractTarget::Here;
    let mut email = false;
    let mut paths = Vec::new();
    let mut rest = args[1..].iter();
    while let Some(arg) = rest.next() {
        match arg.to_str() {
            Some("--to-folder") => target = ExtractTarget::ToFolder,
            Some("--here") => target = ExtractTarget::Here,
            Some("--email") => email = true,
            Some("--list") => {
                paths.extend(rest.next().map(|file| read_list(Path::new(file))).unwrap_or_default());
            }
            _ => paths.push(full(arg)),
        }
    }
    let command = first.to_str().unwrap_or_default().to_ascii_lowercase();
    match command.as_str() {
        "extract" if !paths.is_empty() => return Launch::Extract { archives: paths, target },
        "extract-dialog" if !paths.is_empty() => {
            return Launch::ExtractDialog(paths.swap_remove(0));
        }
        "create" if paths.len() >= 2 => {
            let output = paths.remove(0);
            return Launch::Create { output, inputs: paths, email };
        }
        "add" if !paths.is_empty() => return Launch::CreateDialog { inputs: paths, email },
        "test" if !paths.is_empty() => return Launch::Test(paths),
        _ => {}
    }
    Launch::Browse(Some(full(first)).filter(|path| path.exists()))
}

/// The full path with backslashes: the window needs the parent folders.
fn full(path: &OsStr) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.into())
}

/// The Explorer menu writes a list when a command line would be too long, and we clean it up.
fn read_list(file: &Path) -> Vec<PathBuf> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    if file.starts_with(crate::drag::temp_root()) {
        let _ = std::fs::remove_file(file);
    }
    text.lines().filter(|line| !line.is_empty()).map(|line| full(line.as_ref())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> Launch {
        parse(&args.iter().map(OsString::from).collect::<Vec<_>>())
    }

    #[test]
    fn explorer_commands_are_understood() {
        assert_eq!(run(&[]), Launch::Browse(None));
        assert_eq!(run(&["explorer-menu", "on"]), Launch::ExplorerMenu(true));
        assert_eq!(run(&["explorer-menu", "off"]), Launch::ExplorerMenu(false));
        assert_eq!(run(&["file-types", "on"]), Launch::FileTypes(FileTypes::On));
        assert_eq!(run(&["file-types", "off"]), Launch::FileTypes(FileTypes::Off));
        assert_eq!(run(&["file-types", "keep"]), Launch::FileTypes(FileTypes::Keep));
        assert_eq!(
            run(&["extract", "--to-folder", r"C:\a b.zip", r"C:\c.7z"]),
            Launch::Extract {
                archives: vec![r"C:\a b.zip".into(), r"C:\c.7z".into()],
                target: ExtractTarget::ToFolder
            }
        );
        assert_eq!(
            run(&["extract", r"C:\a.zip"]),
            Launch::Extract { archives: vec![r"C:\a.zip".into()], target: ExtractTarget::Here }
        );
        assert_eq!(
            run(&["extract-dialog", r"C:\a.zip"]),
            Launch::ExtractDialog(r"C:\a.zip".into())
        );
        assert_eq!(run(&["test", r"C:\a.zip"]), Launch::Test(vec![r"C:\a.zip".into()]));
        let here = std::env::current_dir().unwrap();
        assert_eq!(
            run(&["create", "out.zip", "one", "C:/dir/two"]),
            Launch::Create {
                output: here.join("out.zip"),
                inputs: vec![here.join("one"), r"C:\dir\two".into()],
                email: false,
            }
        );
    }

    #[test]
    fn long_selections_come_in_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let list = dir.path().join("list.txt");
        std::fs::write(&list, "C:\\один.txt\nC:\\two words\n").unwrap();
        assert_eq!(
            run(&["add", "--email", "--list", list.to_str().unwrap()]),
            Launch::CreateDialog {
                inputs: vec![r"C:\один.txt".into(), r"C:\two words".into()],
                email: true
            }
        );
        // Only lists from our own folder are removed.
        assert!(list.exists());
    }

    #[test]
    fn a_missing_path_opens_the_empty_window() {
        assert_eq!(run(&[r"Z:\no\such\file.zip"]), Launch::Browse(None));
        assert_eq!(run(&["extract"]), Launch::Browse(None));
        assert_eq!(run(&["create", "out.zip"]), Launch::Browse(None));
    }
}
