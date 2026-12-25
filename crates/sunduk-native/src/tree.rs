//! The contents of an archive or of a folder on disk, ready to be shown as a table.

use crate::natural;
use gpui_kit::SharedString;
use sunduk_core::{ArchiveFormat, ArchiveListing};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::PathBuf;

/// The node every tree starts with.
pub const ROOT: u32 = 0;

#[derive(Debug, Clone)]
pub struct Node {
    pub name: SharedString,
    pub parent: u32,
    pub is_dir: bool,
    pub encrypted: bool,
    /// For a folder: the sum of everything inside, or `None` when it is not known.
    pub size: Option<u64>,
    pub packed: Option<u64>,
    /// ISO time without a zone.
    pub modified: Option<SharedString>,
    pub method: Option<SharedString>,
    pub crc32: Option<u32>,
    pub children: Vec<u32>,
}

impl Node {
    pub fn new(name: impl Into<SharedString>, parent: u32, is_dir: bool) -> Self {
        Self {
            name: name.into(),
            parent,
            is_dir,
            encrypted: false,
            size: None,
            packed: None,
            modified: None,
            method: None,
            crc32: None,
            children: Vec::new(),
        }
    }

    /// Packed size in percent of the real one.
    pub fn ratio(&self) -> Option<f64> {
        let (size, packed) = (self.size?, self.packed?);
        (size > 0).then(|| packed as f64 / size as f64 * 100.0)
    }

    /// What stands behind the last dot, in lower case.
    pub fn extension(&self) -> Option<String> {
        if self.is_dir {
            return None;
        }
        self.name.rsplit_once('.').map(|(_, extension)| extension.to_lowercase())
    }
}

#[derive(Debug, Clone, Default)]
pub struct Tree {
    nodes: Vec<Node>,
}

/// What an opened archive tells about itself.
#[derive(Debug, Clone)]
pub struct ArchiveInfo {
    pub path: PathBuf,
    pub format: ArchiveFormat,
    pub unpacked: u64,
    pub packed: u64,
    pub files: u64,
    pub folders: u64,
    pub encrypted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Name,
    Size,
    Packed,
    Ratio,
    Type,
    Modified,
    Method,
    Crc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
    pub column: Column,
    pub descending: bool,
}

impl Tree {
    pub fn new() -> Self {
        Self { nodes: vec![Node::new("", ROOT, true)] }
    }

    pub fn node(&self, id: u32) -> &Node {
        &self.nodes[id as usize]
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn add(&mut self, node: Node) -> u32 {
        let id = self.nodes.len() as u32;
        self.nodes[node.parent as usize].children.push(id);
        self.nodes.push(node);
        id
    }

    /// Builds the folder tree of an archive. Folders without an entry of their own are added.
    pub fn from_listing(listing: ArchiveListing) -> (Self, ArchiveInfo) {
        let mut tree = Self::new();
        tree.nodes.reserve(listing.entries.len());
        let mut folders: HashMap<String, u32> = HashMap::from([(String::new(), ROOT)]);
        let mut methods: HashMap<String, SharedString> = HashMap::new();
        let mut files = 0;
        // Entries of one folder usually stand side by side.
        let mut last = (String::new(), ROOT);

        for entry in listing.entries {
            let path = entry.path.trim_matches('/');
            let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
            if name.is_empty() {
                continue;
            }
            if last.0 != dir {
                last = (dir.to_owned(), tree.folder(&mut folders, dir));
            }
            let id = if entry.is_dir {
                tree.folder(&mut folders, path)
            } else {
                files += 1;
                let id = tree.add(Node::new(name.to_owned(), last.1, false));
                let node = &mut tree.nodes[id as usize];
                node.size = Some(entry.size);
                node.packed = entry.compressed_size;
                node.crc32 = entry.crc32;
                id
            };
            let method = entry.method.map(|method| {
                methods.entry(method).or_insert_with_key(|name| name.clone().into()).clone()
            });
            let node = &mut tree.nodes[id as usize];
            node.encrypted |= entry.encrypted;
            node.modified = entry.modified.map(Into::into);
            if !entry.is_dir {
                node.method = method;
            }
        }
        tree.sum_folders();

        let info = ArchiveInfo {
            path: listing.archive_path,
            format: listing.format,
            unpacked: listing.total_uncompressed,
            packed: listing.archive_size,
            files,
            folders: tree.len() as u64 - 1 - files,
            encrypted: listing.has_encrypted_entries,
        };
        (tree, info)
    }

    fn folder(&mut self, folders: &mut HashMap<String, u32>, path: &str) -> u32 {
        if let Some(&id) = folders.get(path) {
            return id;
        }
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        // A path thousands of levels deep must not overflow the stack.
        let parent = match folders.get(parent) {
            Some(&id) => id,
            None => {
                let mut id = ROOT;
                let ends = parent.match_indices('/').map(|(at, _)| at).chain([parent.len()]);
                for end in ends {
                    let part = &parent[..end];
                    id = match folders.get(part) {
                        Some(&known) => known,
                        None => {
                            let name = part.rsplit('/').next().unwrap_or(part).to_owned();
                            let new = self.add(Node::new(name, id, true));
                            folders.insert(part.to_owned(), new);
                            new
                        }
                    };
                }
                id
            }
        };
        let id = self.add(Node::new(name.to_owned(), parent, true));
        folders.insert(path.to_owned(), id);
        id
    }

    /// A folder is always added before its contents, so one pass from the end is enough.
    fn sum_folders(&mut self) {
        for index in (1..self.nodes.len()).rev() {
            let node = &self.nodes[index];
            let (parent, size, packed) = (node.parent as usize, node.size, node.packed);
            let parent = &mut self.nodes[parent];
            *parent.size.get_or_insert(0) += size.unwrap_or(0);
            if let Some(packed) = packed {
                *parent.packed.get_or_insert(0) += packed;
            }
        }
        for node in &mut self.nodes {
            if node.is_dir {
                node.size.get_or_insert(0);
            }
        }
    }

    /// The path of a node inside the tree, with `/` between the parts.
    pub fn path(&self, id: u32) -> String {
        let mut parts = Vec::new();
        let mut at = id;
        while at != ROOT {
            parts.push(self.node(at).name.as_ref());
            at = self.node(at).parent;
        }
        parts.reverse();
        parts.join("/")
    }

    /// Finds the folder with this path, or the deepest part of it that exists.
    pub fn find_folder(&self, path: &str) -> u32 {
        let mut at = ROOT;
        for part in path.split('/').filter(|part| !part.is_empty()) {
            let next = self.node(at).children.iter().copied().find(|&id| {
                let node = self.node(id);
                node.is_dir && node.name == part
            });
            match next {
                Some(id) => at = id,
                None => break,
            }
        }
        at
    }

    /// The rows to show: the contents of `dir`, or every match in the whole tree when there is a
    /// filter. A `flat` list has all files below `dir` and no folders.
    pub fn rows(&self, dir: u32, filter: &str, flat: bool, sort: Sort) -> Vec<u32> {
        let filter = filter.trim().to_lowercase();
        let mut rows = Vec::new();
        if filter.is_empty() && !flat {
            rows.extend_from_slice(&self.node(dir).children);
        } else {
            let mut folders = vec![if filter.is_empty() { dir } else { ROOT }];
            while let Some(folder) = folders.pop() {
                for &id in &self.node(folder).children {
                    let node = self.node(id);
                    if node.is_dir {
                        folders.push(id);
                    }
                    if !(flat && node.is_dir) && contains(&node.name, &filter) {
                        rows.push(id);
                    }
                }
            }
        }
        rows.sort_unstable_by(|&a, &b| self.compare(a, b, sort));
        rows
    }

    /// Folders stay on top in every order; equal values are ordered by name.
    fn compare(&self, a: u32, b: u32, sort: Sort) -> Ordering {
        let (x, y) = (self.node(a), self.node(b));
        let by_name = || natural::compare(&x.name, &y.name);
        let order = match sort.column {
            Column::Name => by_name(),
            Column::Size => x.size.cmp(&y.size),
            Column::Packed => x.packed.cmp(&y.packed),
            Column::Ratio => x.ratio().partial_cmp(&y.ratio()).unwrap_or(Ordering::Equal),
            Column::Type => x.extension().cmp(&y.extension()),
            Column::Crc => x.crc32.cmp(&y.crc32),
            Column::Modified => x.modified.cmp(&y.modified),
            Column::Method => x.method.cmp(&y.method),
        };
        let order = if sort.descending { order.reverse() } else { order };
        y.is_dir.cmp(&x.is_dir).then(order).then_with(by_name).then(a.cmp(&b))
    }
}

/// Case-insensitive search. `lower` is already in lower case.
fn contains(name: &str, lower: &str) -> bool {
    if name.is_ascii() && lower.is_ascii() {
        return lower.is_empty()
            || name
                .as_bytes()
                .windows(lower.len())
                .any(|part| part.eq_ignore_ascii_case(lower.as_bytes()));
    }
    name.to_lowercase().contains(lower)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sunduk_core::ArchiveEntry;

    const BY_NAME: Sort = Sort { column: Column::Name, descending: false };

    fn entry(path: &str, size: u64) -> ArchiveEntry {
        let is_dir = path.ends_with('/');
        ArchiveEntry {
            path: path.to_owned(),
            name: String::new(),
            parent: String::new(),
            is_dir,
            size,
            compressed_size: (!is_dir).then_some(size / 2),
            ratio: None,
            modified: Some("2026-11-20T16:10:00".to_owned()),
            encrypted: path.contains("secret"),
            method: Some("Deflated".to_owned()),
            crc32: None,
        }
    }

    fn tree(paths: &[(&str, u64)]) -> (Tree, ArchiveInfo) {
        let entries: Vec<_> = paths.iter().map(|(path, size)| entry(path, *size)).collect();
        Tree::from_listing(ArchiveListing {
            archive_path: "a.zip".into(),
            format: ArchiveFormat::Zip,
            format_label: "ZIP".into(),
            archive_size: 10,
            total_uncompressed: 20,
            total_compressed: 10,
            entry_count: entries.len(),
            folder_count: 0,
            has_encrypted_entries: false,
            entries,
        })
    }

    fn names(tree: &Tree, rows: &[u32]) -> Vec<String> {
        rows.iter().map(|&id| tree.path(id)).collect()
    }

    #[test]
    fn missing_folders_are_added_and_summed() {
        let (tree, info) = tree(&[
            ("app/bin/run", 100),
            ("app/info.txt", 20),
            ("README.md", 10),
            ("app/", 0),
            ("empty/", 0),
        ]);
        let rows = tree.rows(ROOT, "", false, BY_NAME);
        assert_eq!(names(&tree, &rows), ["app", "empty", "README.md"]);
        assert_eq!(tree.node(rows[0]).size, Some(120));
        assert_eq!(tree.node(rows[0]).packed, Some(60));
        assert_eq!(tree.node(rows[1]).size, Some(0));
        assert_eq!((info.files, info.folders), (3, 3));
    }

    #[test]
    fn a_folder_shows_its_direct_contents_folders_first() {
        let (tree, _) = tree(&[
            ("a/b/", 0),
            ("a/b/z10", 1),
            ("a/b/z9", 1),
            ("a/b/lib/x", 1),
            ("other", 1),
        ]);
        let dir = tree.find_folder("a/b");
        let rows = tree.rows(dir, "", false, BY_NAME);
        assert_eq!(names(&tree, &rows), ["a/b/lib", "a/b/z9", "a/b/z10"]);
        assert_eq!(tree.find_folder("a/none/deep"), tree.find_folder("a"));
    }

    #[test]
    fn search_looks_into_subfolders_and_ignores_case() {
        let (tree, _) = tree(&[("a/ICON.png", 1), ("a/b/Иконка.png", 1), ("read.me", 1)]);
        let find = |text| names(&tree, &tree.rows(ROOT, text, false, BY_NAME));
        assert_eq!(find("icon"), ["a/ICON.png"]);
        assert_eq!(find("иКон"), ["a/b/Иконка.png"]);
        assert_eq!(find("B"), ["a/b"]);
        let inside = tree.rows(tree.find_folder("a/b"), "read", false, BY_NAME);
        assert_eq!(names(&tree, &inside), ["read.me"]);
    }

    #[test]
    fn flat_view_and_sorting() {
        let (tree, _) = tree(&[("d/secret.txt", 5), ("big", 9), ("small", 1), ("e/", 0)]);
        let by_size = Sort { column: Column::Size, descending: true };
        let rows = |dir, flat| names(&tree, &tree.rows(dir, "", flat, by_size));
        assert_eq!(rows(ROOT, false), ["d", "e", "big", "small"]);
        assert_eq!(rows(ROOT, true), ["big", "d/secret.txt", "small"]);
        assert_eq!(rows(tree.find_folder("d"), true), ["d/secret.txt"]);
    }

    #[test]
    fn a_very_deep_path_is_fine() {
        let deep = "x/".repeat(20_000) + "file";
        let (tree, _) = tree(&[(&deep, 7)]);
        assert_eq!(tree.node(ROOT).size, Some(7));
        assert_eq!(tree.len(), 20_002);
    }
}
