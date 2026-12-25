//! Dragging files out of an archive into Explorer.
//!
//! Windows wants files that already exist on disk, so unpacking into a temporary folder
//! starts together with the drag and is usually over before the pointer leaves the window.

use crate::app::{Place, Sunduk};
use gpui_kit::prelude::*;
use gpui_kit::{App, ExternalDragPayload, FileDragPaths, SharedString, WeakEntity, Window, div, px};
use sunduk_core::{
    CancelToken, ExtractOptions, ExtractTarget, ProgressTracker, entry_target, extract_archive,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

/// How long the pointer may be held at the window edge while the files are being unpacked.
const PATIENCE: Duration = Duration::from_secs(3);
const KEEP_FILES: Duration = Duration::from_secs(24 * 60 * 60);

type Paths = Vec<(PathBuf, bool)>;

/// The folder for everything short-lived.
pub fn temp_root() -> PathBuf {
    std::env::temp_dir().join("Sunduk")
}

/// Files that came from this very window.
pub fn is_ours(paths: &[PathBuf]) -> bool {
    let root = temp_root();
    paths.iter().any(|path| path.starts_with(&root))
}

/// Removes what earlier drags have left. Fresh files stay: Explorer may still be copying them.
pub fn clean_old_files(cx: &mut Context<Sunduk>) {
    cx.background_spawn(async {
        for entry in std::fs::read_dir(temp_root()).into_iter().flatten().flatten() {
            let old = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .is_ok_and(|time| SystemTime::now().duration_since(time).unwrap_or_default() > KEEP_FILES);
            if old {
                let path = entry.path();
                let _ = std::fs::remove_dir_all(&path).or_else(|_| std::fs::remove_file(&path));
            }
        }
    })
    .detach();
}

/// Files on their way from an archive to a temporary folder.
pub struct DragFiles {
    result: Arc<(Mutex<Option<Option<Paths>>>, Condvar)>,
    cancel: CancelToken,
}

impl DragFiles {
    pub fn unpack(archive: PathBuf, password: Option<String>, entries: Vec<(String, bool)>) -> Self {
        static NUMBER: AtomicU32 = AtomicU32::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let folder = temp_root().join(format!("{}-{number}", std::process::id()));
        let result = Arc::new((Mutex::new(None), Condvar::new()));
        let cancel = CancelToken::new();
        std::thread::spawn({
            let (result, cancel) = (result.clone(), cancel.clone());
            move || {
                let options = ExtractOptions {
                    archive_path: archive,
                    target: ExtractTarget::Custom(folder.clone()),
                    password,
                    selected_entries: entries.iter().map(|(path, _)| path.clone()).collect(),
                    overwrite: true,
                };
                let tracker = ProgressTracker::noop("drag");
                let paths = extract_archive(&options, 0, &tracker, &cancel).ok().map(|_| {
                    let on_disk = |(path, is_dir): &(String, bool)| {
                        Some((entry_target(&folder, path).ok()?, *is_dir))
                    };
                    entries.iter().filter_map(on_disk).filter(|(path, _)| path.exists()).collect()
                });
                if paths.is_none() {
                    let _ = std::fs::remove_dir_all(&folder);
                }
                *result.0.lock().unwrap() = Some(paths);
                result.1.notify_all();
            }
        });
        Self { result, cancel }
    }

    /// The files, or `None` if they are not ready in time.
    pub fn wait(&self, time: Duration) -> Option<Option<Paths>> {
        let (lock, ready) = &*self.result;
        let result = ready.wait_timeout_while(lock.lock().unwrap(), time, |r| r.is_none()).unwrap();
        result.0.clone()
    }
}

impl Drop for DragFiles {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// What the rows carry while they are being dragged.
#[derive(Clone)]
pub struct DraggedRow {
    pub app: WeakEntity<Sunduk>,
    pub row: usize,
}

/// The label under the pointer.
pub struct DragLabel(SharedString);

impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.0))
            .py(px(3.0))
            .rounded(px(3.0))
            .bg(crate::ui::MARK)
            .border_1()
            .border_color(crate::ui::MARK_EDGE)
            .font_family("Segoe UI")
            .text_color(crate::ui::INK)
            .text_size(px(12.0))
            .child(self.0.clone())
    }
}

pub fn begin(dragged: &DraggedRow, cx: &mut App) -> gpui_kit::Entity<DragLabel> {
    let label = dragged.app.update(cx, |app, cx| {
        app.take_row(dragged.row, cx);
        if let (Place::Archive { path, .. }, None) = (&app.place, &app.drag) {
            let entries = app.selected().into_iter().map(|id| (app.tree.path(id), app.tree.node(id).is_dir));
            let password = app.opened.as_ref().and_then(|opened| opened.password.clone());
            app.drag = Some(Arc::new(DragFiles::unpack(path.clone(), password, entries.collect())));
        }
        match app.single() {
            Some(id) => app.tree.node(id).name.clone(),
            None => app.lang.items(app.selection.count as u64).into(),
        }
    });
    cx.new(|_| DragLabel(label.unwrap_or_default()))
}

/// Called when the pointer leaves the window with the rows.
pub fn payload(dragged: &DraggedRow, cx: &mut App) -> Option<ExternalDragPayload> {
    let app = dragged.app.upgrade()?;
    let files: Paths = match app.read(cx).drag.clone() {
        Some(drag) => match drag.wait(PATIENCE) {
            Some(files) => files?,
            None => {
                app.update(cx, |app, cx| {
                    app.notify(
                        app.lang.tr("The files are still being unpacked. Drag them again in a moment."),
                        cx,
                    );
                });
                return None;
            }
        },
        None => {
            let app = app.read(cx);
            let folders = app.selected().into_iter().map(|id| app.tree.node(id).is_dir);
            app.selected_on_disk().into_iter().zip(folders).collect()
        }
    };
    (!files.is_empty()).then(|| ExternalDragPayload::Files(FileDragPaths::new(files)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use sunduk_core::{ArchiveFormat, CompressionLevel, CreateOptions, create_archive};

    #[test]
    fn dragged_entries_appear_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("in/sub")).unwrap();
        std::fs::write(dir.path().join("in/sub/a.txt"), "a").unwrap();
        std::fs::write(dir.path().join("in/b.txt"), "b").unwrap();
        let archive = dir.path().join("x.zip");
        let options = CreateOptions {
            inputs: vec![dir.path().join("in")],
            output_path: archive.clone(),
            format: ArchiveFormat::Zip,
            level: CompressionLevel::Fast,
            password: None,
            threads: 1,
        };
        create_archive(&options, &ProgressTracker::noop(""), &CancelToken::new()).unwrap();

        let drag = DragFiles::unpack(archive, None, vec![("in/sub".into(), true)]);
        let files = drag.wait(Duration::from_secs(20)).unwrap().unwrap();
        assert_eq!(files.len(), 1);
        assert!(files[0].1 && is_ours(&[files[0].0.clone()]));
        assert_eq!(std::fs::read_to_string(files[0].0.join("a.txt")).unwrap(), "a");
        let folder: &Path = files[0].0.parent().unwrap().parent().unwrap();
        assert!(!folder.join("in/b.txt").exists());
        std::fs::remove_dir_all(folder).unwrap();

        let broken = DragFiles::unpack(dir.path().join("none.zip"), None, Vec::new());
        assert_eq!(broken.wait(Duration::from_secs(20)), Some(None));
    }
}
