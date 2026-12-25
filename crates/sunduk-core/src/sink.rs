//! Writes unpacked files to disk: safe paths, few system calls, many files at once.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError, RwLock};

use crate::SundukError;
use crate::io_util::COPY_BUFFER;
use crate::parallel::{lock, wait};
use crate::progress::{CancelToken, ProgressTracker};
use crate::security::entry_target;

/// Files up to this size are unpacked into memory and written with one call.
pub const SMALL_FILE: u64 = 4 * 1024 * 1024;
/// Unpacked data that may wait for the disk.
const QUEUE_BUDGET: u64 = 128 * 1024 * 1024;

/// The folder that an archive is unpacked into.
///
/// Each folder on the way to an entry is created, or checked for links that lead out of the root,
/// exactly once. After that its files need no further checks.
pub struct ExtractRoot {
    root: PathBuf,
    canonical: PathBuf,
    overwrite: bool,
    /// Checked folders. The value is true when we created the folder, so it held no files.
    dirs: RwLock<HashMap<PathBuf, bool>>,
}

impl ExtractRoot {
    pub fn new(root: &Path, overwrite: bool) -> Result<Self, SundukError> {
        fs::create_dir_all(root)?;
        Ok(Self {
            root: root.to_path_buf(),
            canonical: fs::canonicalize(root)?,
            overwrite,
            dirs: RwLock::new(HashMap::from([(root.to_path_buf(), false)])),
        })
    }

    /// Path on disk for an archive entry. Rejects names that lead out of the root.
    pub fn target(&self, raw_name: &str) -> Result<PathBuf, SundukError> {
        entry_target(&self.root, raw_name)
    }

    /// Creates a folder inside the root. Returns true if it was not there before.
    pub fn ensure_dir(&self, dir: &Path) -> Result<bool, SundukError> {
        if let Some(created) = self.dirs.read().unwrap_or_else(PoisonError::into_inner).get(dir) {
            return Ok(*created);
        }
        // `dir` comes from `target`, so walking up always ends at the root, which is in the map.
        if let Some(parent) = dir.parent() {
            self.ensure_dir(parent)?;
        }
        let created = match fs::create_dir(dir) {
            Ok(()) => true,
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                self.check_existing_dir(dir)?;
                false
            }
            Err(err) => return Err(err.into()),
        };
        let mut dirs = self.dirs.write().unwrap_or_else(PoisonError::into_inner);
        Ok(*dirs.entry(dir.to_path_buf()).or_insert(created))
    }

    fn check_existing_dir(&self, dir: &Path) -> Result<(), SundukError> {
        let kind = fs::symlink_metadata(dir)?.file_type();
        if kind.is_symlink() {
            // Also true for junctions. A link is fine as long as it stays inside the root.
            let real = fs::canonicalize(dir)?;
            if !real.starts_with(&self.canonical) {
                return Err(SundukError::UnsafePath {
                    entry: dir.display().to_string(),
                    reason: format!("the link leads to '{}', outside the target", real.display()),
                });
            }
        } else if !kind.is_dir() {
            return Err(SundukError::AlreadyExists(dir.display().to_string()));
        }
        Ok(())
    }

    /// Fails if `target` exists and must not be overwritten. Creates its folder.
    pub fn check_conflict(&self, target: &Path) -> Result<(), SundukError> {
        let fresh = match target.parent() {
            Some(parent) => self.ensure_dir(parent)?,
            None => false,
        };
        if !self.overwrite && !fresh && fs::symlink_metadata(target).is_ok() {
            return Err(SundukError::AlreadyExists(target.display().to_string()));
        }
        Ok(())
    }

    /// Opens the output file for an entry, together with its folder.
    pub fn create_file(&self, target: &Path) -> Result<File, SundukError> {
        if let Some(parent) = target.parent() {
            self.ensure_dir(parent)?;
        }
        match OpenOptions::new().write(true).create_new(true).open(target) {
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                if !self.overwrite {
                    return Err(SundukError::AlreadyExists(target.display().to_string()));
                }
                if fs::symlink_metadata(target)?.file_type().is_symlink() {
                    return Err(SundukError::UnsafePath {
                        entry: target.display().to_string(),
                        reason: "destination path is a symbolic link".to_owned(),
                    });
                }
                Ok(File::create(target)?)
            }
            other => Ok(other?),
        }
    }
}

struct Queue {
    files: VecDeque<(PathBuf, Vec<u8>)>,
    /// Bytes in the queue and in the hands of the writer threads.
    bytes: u64,
    /// Files that the writer threads work on right now.
    active: usize,
    /// Lower-case targets seen so far, to keep the order of entries that share a name.
    seen: HashSet<String>,
    error: Option<SundukError>,
    closed: bool,
}

impl Queue {
    fn discard(&mut self) {
        for (_, data) in self.files.drain(..) {
            self.bytes -= data.len() as u64;
        }
    }
}

/// Creates files on several threads while the caller goes on unpacking.
///
/// Windows spends far more time on opening and closing a small file than on writing it, so this is
/// where most of the time goes when an archive holds many of them.
pub struct FileSink<'a> {
    pub root: &'a ExtractRoot,
    pub tracker: &'a ProgressTracker,
    pub cancel: &'a CancelToken,
    queue: Mutex<Queue>,
    work: Condvar,
    room: Condvar,
}

impl<'a> FileSink<'a> {
    /// Runs `body` with a sink, and returns after all files are on disk.
    pub fn run<R>(
        root: &'a ExtractRoot,
        threads: usize,
        tracker: &'a ProgressTracker,
        cancel: &'a CancelToken,
        body: impl FnOnce(&Self) -> Result<R, SundukError>,
    ) -> Result<R, SundukError> {
        let sink = Self {
            root,
            tracker,
            cancel,
            queue: Mutex::new(Queue {
                files: VecDeque::new(),
                bytes: 0,
                active: 0,
                seen: HashSet::new(),
                error: None,
                closed: false,
            }),
            work: Condvar::new(),
            room: Condvar::new(),
        };

        struct Close<'s, 'a>(&'s FileSink<'a>);
        impl Drop for Close<'_, '_> {
            fn drop(&mut self) {
                lock(&self.0.queue).closed = true;
                self.0.work.notify_all();
            }
        }

        let result = std::thread::scope(|scope| {
            let close = Close(&sink);
            for _ in 0..threads.max(1) {
                scope.spawn(|| sink.write_files());
            }
            let result = body(&sink);
            if result.is_err() {
                lock(&sink.queue).discard();
            }
            drop(close);
            result
        });
        let error = lock(&sink.queue).error.take();
        // An error of a writer is the cause of the error that `body` reports.
        match error {
            Some(error) => Err(error),
            None => result,
        }
    }

    /// Hands a complete file to the writer threads. Waits while too much data is queued.
    pub fn submit(&self, target: PathBuf, data: Vec<u8>) -> Result<(), SundukError> {
        let mut queue = self.wait_for_room(&target, data.len() as u64)?;
        queue.bytes += data.len() as u64;
        queue.files.push_back((target, data));
        drop(queue);
        self.work.notify_one();
        Ok(())
    }

    /// Writes one file on the calling thread, straight from the decoder.
    pub fn write_stream(
        &self,
        target: &Path,
        reader: &mut dyn Read,
        size_hint: u64,
    ) -> Result<(), SundukError> {
        self.write_with(target, |file| {
            copy_stream(file, reader, size_hint, self.tracker, self.cancel)
        })
    }

    /// Like [`Self::write_stream`], for a decoder that pushes its data. `write` counts the bytes.
    pub fn write_with(
        &self,
        target: &Path,
        write: impl FnOnce(&mut File) -> Result<(), SundukError>,
    ) -> Result<(), SundukError> {
        drop(self.wait_for_room(target, 0)?);
        write_large(self.root, target, write)?;
        self.tracker.inc_files(1);
        Ok(())
    }

    fn wait_for_room(
        &self,
        target: &Path,
        len: u64,
    ) -> Result<MutexGuard<'_, Queue>, SundukError> {
        self.cancel.check()?;
        let key = target.to_string_lossy().to_lowercase();
        let mut queue = lock(&self.queue);
        // An archive can hold a name twice. The later entry must win, so the first one goes first.
        let duplicate = !queue.seen.insert(key);
        loop {
            if queue.error.is_some() {
                // `run` reports the error itself. This only makes the producers stop.
                return Err(SundukError::Other("a file could not be written".to_owned()));
            }
            let idle = queue.files.is_empty() && queue.active == 0;
            if idle || (!duplicate && queue.bytes + len <= QUEUE_BUDGET) {
                return Ok(queue);
            }
            queue = wait(&self.room, queue);
        }
    }

    /// Unpacks one entry: small ones go to the writer threads, large ones are written directly.
    pub fn store(
        &self,
        target: PathBuf,
        reader: &mut dyn Read,
        size: u64,
    ) -> Result<(), SundukError> {
        if size > SMALL_FILE {
            return self.write_stream(&target, reader, size);
        }
        let mut data = Vec::with_capacity(size as usize);
        // The size in the header can be wrong, so do not read more than that into memory.
        reader.take(SMALL_FILE).read_to_end(&mut data)?;
        if data.len() as u64 == SMALL_FILE {
            let mut all = io::Cursor::new(data).chain(reader);
            return self.write_stream(&target, &mut all, size);
        }
        self.submit(target, data)
    }

    fn write_files(&self) {
        loop {
            let (target, data) = {
                let mut queue = lock(&self.queue);
                loop {
                    if let Some(file) = queue.files.pop_front() {
                        queue.active += 1;
                        break file;
                    }
                    if queue.closed {
                        return;
                    }
                    queue = wait(&self.work, queue);
                }
            };
            let result = write_small(self.root, &target, &data, self.tracker, self.cancel);
            let mut queue = lock(&self.queue);
            queue.bytes -= data.len() as u64;
            queue.active -= 1;
            if let Err(error) = result {
                queue.error.get_or_insert(error);
                queue.discard();
            }
            drop(queue);
            self.room.notify_all();
        }
    }
}

/// Creates a file from data in memory.
pub fn write_small(
    root: &ExtractRoot,
    target: &Path,
    data: &[u8],
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<(), SundukError> {
    cancel.check()?;
    root.create_file(target)?.write_all(data)?;
    tracker.inc_bytes(data.len() as u64);
    tracker.inc_files(1);
    Ok(())
}

/// Creates a file and fills it with `write`. A file that turns out to be bad is removed again.
pub fn write_large(
    root: &ExtractRoot,
    target: &Path,
    write: impl FnOnce(&mut File) -> Result<(), SundukError>,
) -> Result<(), SundukError> {
    let mut file = root.create_file(target)?;
    let result = write(&mut file);
    drop(file);
    if result.is_err() {
        let _ = fs::remove_file(target);
    }
    result
}

/// Copies a stream to a file in large pieces.
pub fn copy_stream(
    file: &mut File,
    reader: &mut dyn Read,
    size_hint: u64,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<(), SundukError> {
    let mut buf = vec![0u8; (size_hint as usize).clamp(64 * 1024, COPY_BUFFER)];
    loop {
        cancel.check()?;
        let n = match reader.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err.into()),
        };
        file.write_all(&buf[..n])?;
        tracker.inc_bytes(n as u64);
    }
}

/// A new archive. It is removed again unless [`OutputFile::keep`] is called.
pub struct OutputFile {
    path: PathBuf,
    keep: bool,
}

impl OutputFile {
    pub fn create(path: &Path) -> Result<(File, Self), SundukError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        Ok((File::create(path)?, Self { path: path.to_path_buf(), keep: false }))
    }

    pub fn keep(mut self) {
        self.keep = true;
    }
}

impl Drop for OutputFile {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn later_entry_with_the_same_name_wins() {
        let dir = TempDir::new().unwrap();
        let root = ExtractRoot::new(dir.path(), true).unwrap();
        let tracker = ProgressTracker::noop("test");
        let cancel = CancelToken::new();
        FileSink::run(&root, 8, &tracker, &cancel, |sink| {
            for i in 0..200u32 {
                let name = if i % 2 == 0 { "a/File.txt" } else { "a/file.TXT" };
                sink.submit(root.target(name)?, vec![b'x'; (200 - i) as usize])?;
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(fs::read(dir.path().join("a/file.txt")).unwrap(), b"x");
    }

    #[test]
    fn existing_files_are_kept_without_overwrite() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        fs::write(dir.path().join("sub/old.txt"), "old").unwrap();
        let tracker = ProgressTracker::noop("test");
        let cancel = CancelToken::new();
        let root = ExtractRoot::new(dir.path(), false).unwrap();
        let target = root.target("sub/old.txt").unwrap();
        assert!(matches!(root.check_conflict(&target), Err(SundukError::AlreadyExists(_))));
        let result = FileSink::run(&root, 4, &tracker, &cancel, |sink| {
            sink.submit(target.clone(), b"new".to_vec())?;
            for i in 0..100 {
                sink.submit(root.target(&format!("sub/{i}"))?, vec![0; 10])?;
            }
            Ok(())
        });
        assert!(matches!(result, Err(SundukError::AlreadyExists(_))), "{result:?}");
        assert_eq!(fs::read(&target).unwrap(), b"old");
    }

    #[test]
    fn junction_out_of_the_root_is_rejected() {
        let dir = TempDir::new().unwrap();
        let root_dir = dir.path().join("root");
        let outside = dir.path().join("outside");
        fs::create_dir_all(&root_dir).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let link = root_dir.join("link");
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .output()
            .unwrap()
            .status;
        assert!(status.success());
        let root = ExtractRoot::new(&root_dir, true).unwrap();
        let target = root.target("link/evil.txt").unwrap();
        assert!(matches!(root.create_file(&target), Err(SundukError::UnsafePath { .. })));
        assert!(fs::read_dir(&outside).unwrap().next().is_none());
    }
}
