//! The main window: its state and everything that changes it. Drawing is in `view.rs`,
//! the dialogs are in `dialogs.rs`.

use crate::context_menu;
use crate::dialogs::{
    ConfirmForm, CreateForm, ExtractForm, NameFor, NameForm, PasswordFor, PasswordForm,
};
use crate::disk::{self, Places};
use crate::drag::DragFiles;
use crate::file_types;
use crate::i18n::Language;
use crate::job::{Job, JobFinished, JobState, Task, Work, describe, password_problem};
use crate::launch::Launch;
use crate::menu::Menu;
use crate::preview::Preview;
use crate::settings::Settings;
use crate::sysops;
use crate::tree::{ArchiveInfo, Column, ROOT, Sort, Tree};
use crate::updater::{self, Update};
use crate::winrar::{self, RarExtras};
use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    ClipboardItem, Entity, FocusHandle, KeyBinding, PathPromptOptions, Pixels, ScrollStrategy,
    SharedString, Size, Subscription, Task as UiTask, UniformListScrollHandle, Window, actions,
};
use sunduk_core::{
    ArchiveFormat, CompressionLevel, CreateOptions, ExtractOptions, ExtractTarget, SundukError,
    UpdateOptions, archive_stem, detect_by_extension, list_archive,
};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Folders bigger than this are filtered and sorted away from the interface thread.
const INSTANT_ROWS: usize = 20_000;
/// A quick operation shows only its result, without a flash of the progress dialog.
const PROGRESS_DELAY: Duration = Duration::from_millis(350);
const NOTICE_TIME: Duration = Duration::from_secs(4);
const RESULT_TIME: Duration = Duration::from_secs(8);
/// A small window that is done stays long enough to be seen.
const LINGER: Duration = Duration::from_millis(700);

actions!(
    sunduk,
    [
        OpenArchive, NewArchive, ExtractAll, ExtractTo, TestArchive, DeleteItems, Rename, ShowInfo,
        ShowSettings, SetPassword, FlatView, FindText, Refresh, GoBack, GoForward, GoUp, Dismiss,
        Previous, Next, PageUp, PageDown, First, Last, ExtendUp, ExtendDown, ExtendFirst,
        ExtendLast, Activate, TogglePreview, SelectAll, CopyPath,
    ]
);

pub fn bind_keys(cx: &mut gpui_kit::App) {
    // `Browse` is there only while the file list has the keyboard, so typing is never disturbed.
    let list = Some("Browse");
    let any = Some("Sunduk");
    cx.bind_keys([
        KeyBinding::new("ctrl-o", OpenArchive, any),
        KeyBinding::new("ctrl-n", NewArchive, any),
        KeyBinding::new("alt-a", NewArchive, any),
        KeyBinding::new("ctrl-e", ExtractAll, any),
        KeyBinding::new("alt-w", ExtractAll, any),
        KeyBinding::new("alt-e", ExtractTo, any),
        KeyBinding::new("alt-t", TestArchive, any),
        KeyBinding::new("alt-i", ShowInfo, any),
        KeyBinding::new("ctrl-s", ShowSettings, any),
        KeyBinding::new("ctrl-p", SetPassword, any),
        KeyBinding::new("ctrl-h", FlatView, any),
        KeyBinding::new("ctrl-f", FindText, any),
        KeyBinding::new("f3", FindText, any),
        KeyBinding::new("f5", Refresh, any),
        KeyBinding::new("alt-left", GoBack, any),
        KeyBinding::new("alt-right", GoForward, any),
        KeyBinding::new("alt-up", GoUp, any),
        KeyBinding::new("escape", Dismiss, any),
        KeyBinding::new("up", Previous, list),
        KeyBinding::new("down", Next, list),
        KeyBinding::new("pageup", PageUp, list),
        KeyBinding::new("pagedown", PageDown, list),
        KeyBinding::new("home", First, list),
        KeyBinding::new("end", Last, list),
        KeyBinding::new("shift-up", ExtendUp, list),
        KeyBinding::new("shift-down", ExtendDown, list),
        KeyBinding::new("shift-home", ExtendFirst, list),
        KeyBinding::new("shift-end", ExtendLast, list),
        KeyBinding::new("enter", Activate, list),
        KeyBinding::new("space", TogglePreview, list),
        KeyBinding::new("backspace", GoUp, list),
        KeyBinding::new("delete", DeleteItems, list),
        KeyBinding::new("f2", Rename, list),
        KeyBinding::new("ctrl-a", SelectAll, list),
        KeyBinding::new("ctrl-c", CopyPath, list),
    ]);
}

/// Something that can be shown in the window and returned to with "Back".
#[derive(Debug, Clone, PartialEq)]
pub enum Place {
    Disk(PathBuf),
    Archive { path: PathBuf, dir: String },
}

impl Place {
    pub fn archive(path: &Path) -> Self {
        Place::Archive { path: path.to_path_buf(), dir: String::new() }
    }
}

pub struct OpenedArchive {
    pub info: ArchiveInfo,
    pub password: Option<String>,
}

/// The marked rows. `cursor` and `anchor` are positions in the list.
#[derive(Default)]
pub struct Selection {
    marks: Vec<bool>,
    pub count: usize,
    pub cursor: Option<usize>,
    anchor: usize,
}

impl Selection {
    pub fn contains(&self, id: u32) -> bool {
        self.marks.get(id as usize).copied().unwrap_or(false)
    }

    fn set(&mut self, id: u32, marked: bool) {
        let index = id as usize;
        if self.marks.len() <= index {
            self.marks.resize(index + 1, false);
        }
        if self.marks[index] != marked {
            self.marks[index] = marked;
            if marked { self.count += 1 } else { self.count -= 1 }
        }
    }

    fn clear(&mut self) {
        *self = Self::default();
    }

    /// Marks only `row`.
    fn only(&mut self, rows: &[u32], row: usize) {
        self.clear();
        self.set(rows[row], true);
        self.cursor = Some(row);
        self.anchor = row;
    }

    fn toggle(&mut self, rows: &[u32], row: usize) {
        self.set(rows[row], !self.contains(rows[row]));
        self.cursor = Some(row);
        self.anchor = row;
    }

    /// Marks everything between the anchor and `row`.
    fn extend(&mut self, rows: &[u32], row: usize) {
        let anchor = self.anchor.min(rows.len() - 1);
        self.clear();
        for &id in &rows[anchor.min(row)..=anchor.max(row)] {
            self.set(id, true);
        }
        self.cursor = Some(row);
        self.anchor = anchor;
    }

    fn all(&mut self, rows: &[u32]) {
        let cursor = self.cursor;
        self.clear();
        for &id in rows {
            self.set(id, true);
        }
        self.cursor = cursor;
    }
}

pub enum Dialog {
    Create(CreateForm),
    Extract(ExtractForm),
    Password(PasswordForm),
    Confirm(ConfirmForm),
    Name(NameForm),
    Info,
    Settings,
    About,
}

/// Files that were added to or taken out of the opened archive.
type Entries = Vec<String>;

pub struct ActiveJob {
    pub job: Entity<Job>,
    /// The dialog is on screen; otherwise there is only a card in the corner.
    pub dialog: bool,
    _subscriptions: [Subscription; 2],
    _timer: UiTask<()>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum UpdateState {
    Unknown,
    Checking,
    Latest,
    Available(Update),
    Installing,
    Failed(String),
}

/// The main window, or one of the small windows for the Explorer menu. Those hold a dialog and the
/// progress of its work, without the files behind it.
pub struct Sunduk {
    pub compact: bool,
    /// The size that the small window has been given.
    pub compact_size: Option<Size<Pixels>>,
    pub settings: Settings,
    pub lang: Language,
    pub places: Places,
    pub focus: FocusHandle,
    pub dialog_focus: FocusHandle,
    pub search: Entity<InputState>,
    /// The path above the list. It can be typed.
    pub address: Entity<InputState>,
    pub place: Place,
    pub back: Vec<Place>,
    pub forward: Vec<Place>,
    pub opened: Option<OpenedArchive>,
    pub tree: Arc<Tree>,
    pub dir: u32,
    pub rows: Arc<Vec<u32>>,
    pub sort: Sort,
    /// All files of the archive in one list, without folders.
    pub flat: bool,
    pub selection: Selection,
    pub loading: Option<UiTask<()>>,
    sorting: Option<UiTask<()>>,
    pub list_scroll: UniformListScrollHandle,
    pub preview: Option<Preview>,
    pub menu: Option<Menu>,
    /// A click on the title of an open menu closes it first and must not open it again.
    closed_menu: Option<(Menu, Instant)>,
    pub dialog: Option<Dialog>,
    pub active: Option<ActiveJob>,
    /// Work that waits for the active one.
    queue: VecDeque<Task>,
    pub drag: Option<Arc<DragFiles>>,
    pub notice: Option<SharedString>,
    notice_timer: Option<UiTask<()>>,
    pub update: UpdateState,
    pub explorer_menu: bool,
    /// The item to mark when the next list is ready.
    mark_name: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl Sunduk {
    fn build(compact: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = Settings::load();
        let places = Places::load();
        let search = cx.new(|cx| InputState::new(window, cx));
        let address = cx.new(|cx| InputState::new(window, cx));
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let home = places.home.clone().unwrap_or_else(|| PathBuf::from("C:\\"));
        let subscriptions = vec![
            cx.subscribe_in(&search, window, Self::on_search),
            cx.subscribe_in(&address, window, Self::on_address),
        ];
        Self {
            compact,
            compact_size: None,
            lang: settings.language,
            settings,
            focus,
            dialog_focus: cx.focus_handle(),
            search,
            address,
            place: Place::Disk(home),
            back: Vec::new(),
            forward: Vec::new(),
            opened: None,
            tree: Arc::new(Tree::new()),
            dir: ROOT,
            rows: Arc::default(),
            sort: Sort { column: Column::Name, descending: false },
            flat: false,
            selection: Selection::default(),
            loading: None,
            sorting: None,
            list_scroll: UniformListScrollHandle::new(),
            preview: None,
            menu: None,
            closed_menu: None,
            dialog: None,
            active: None,
            queue: VecDeque::new(),
            drag: None,
            notice: None,
            notice_timer: None,
            update: UpdateState::Unknown,
            explorer_menu: context_menu::is_enabled(),
            mark_name: None,
            places,
            _subscriptions: subscriptions,
        }
    }

    pub fn new(start: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::build(false, window, cx);
        match start {
            Some(path) if path.is_dir() => this.load(Place::Disk(path), None, window, cx),
            Some(path) => {
                // "Up" from the archive leads to the folder it is in.
                if let Some(dir) = path.parent() {
                    this.place = Place::Disk(dir.to_path_buf());
                }
                this.load(Place::archive(&path), None, window, cx);
            }
            None => this.load(this.place.clone(), None, window, cx),
        }
        this.place_changed(window, cx);
        this.check_updates_quietly(cx);
        crate::drag::clean_old_files(cx);
        if this.explorer_menu {
            let (lang, rar_exe) = (this.lang, this.rar_exe());
            cx.background_spawn(async move { context_menu::upgrade(lang, rar_exe.as_deref()) })
                .detach();
        }
        this
    }

    /// A small window for one command of the Explorer menu.
    pub fn small(launch: Launch, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::build(true, window, cx);
        match launch {
            Launch::CreateDialog { inputs, email } => {
                this.new_archive(inputs, email, window, cx);
            }
            Launch::ExtractDialog(archive) => {
                this.show_extract_dialog(archive, Vec::new(), ExtractTarget::ToFolder, window, cx);
            }
            Launch::Create { output, inputs, email } => {
                let task = this.create_task(output, inputs, email);
                this.start(task, window, cx);
            }
            Launch::Extract { archives, target } => {
                this.queue = archives
                    .into_iter()
                    .map(|archive_path| {
                        Work::Extract(ExtractOptions {
                            archive_path,
                            target: target.clone(),
                            password: None,
                            selected_entries: Vec::new(),
                            overwrite: false,
                        })
                        .into()
                    })
                    .collect();
                this.start_next(window, cx);
            }
            Launch::Test(archives) => {
                this.queue = archives
                    .into_iter()
                    .map(|archive| Work::Test { archive, password: None }.into())
                    .collect();
                this.start_next(window, cx);
            }
            Launch::Browse(_) | Launch::ExplorerMenu(_) | Launch::FileTypes(_) => {}
        }
        this
    }

    // ---- Places ----

    pub fn go(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        if place != self.place {
            self.back.push(self.place.clone());
            self.forward.clear();
        }
        self.load(place, None, window, cx);
    }

    pub fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(place) = self.back.pop() {
            self.forward.push(self.place.clone());
            self.load(place, None, window, cx);
        }
    }

    pub fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(place) = self.forward.pop() {
            self.back.push(self.place.clone());
            self.load(place, None, window, cx);
        }
    }

    pub fn place_above(&self) -> Option<Place> {
        match &self.place {
            Place::Archive { path, dir } if dir.is_empty() => {
                Some(Place::Disk(path.parent()?.to_path_buf()))
            }
            Place::Archive { path, dir } => Some(Place::Archive {
                path: path.clone(),
                dir: dir.rsplit_once('/').map_or("", |(parent, _)| parent).to_owned(),
            }),
            Place::Disk(path) => Some(Place::Disk(path.parent()?.to_path_buf())),
        }
    }

    pub fn go_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(above) = self.place_above() else { return };
        // The folder that was just left stays marked, so the way back is one key.
        self.mark_name = match &self.place {
            Place::Archive { dir, .. } if !dir.is_empty() => {
                dir.rsplit('/').next().map(str::to_owned)
            }
            Place::Archive { path, .. } | Place::Disk(path) => {
                path.file_name().map(|name| name.to_string_lossy().into_owned())
            }
        };
        self.go(above, window, cx);
    }

    pub fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let password = self.opened.take().and_then(|opened| opened.password);
        self.places = Places::load();
        self.load(self.place.clone(), password, window, cx);
    }

    /// Reads a folder or an archive in the background and then shows it.
    pub fn load(
        &mut self,
        place: Place,
        password: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        if !self.search.read(cx).value().is_empty() {
            self.search.update(cx, |search, cx| search.set_value("", window, cx));
        }
        match place {
            Place::Archive { path, dir }
                if self.opened.as_ref().is_some_and(|opened| opened.info.path == path) =>
            {
                self.loading = None;
                self.dir = self.tree.find_folder(&dir);
                self.place = Place::Archive { dir: self.tree.path(self.dir), path };
                self.place_changed(window, cx);
                self.show_rows(cx);
            }
            Place::Disk(path) => {
                let read = cx.background_spawn({
                    let path = path.clone();
                    async move { disk::read_folder(&path) }
                });
                self.loading = Some(cx.spawn_in(window, async move |this, cx| {
                    let result = read.await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.loading = None;
                        match result {
                            Ok(tree) => {
                                this.opened = None;
                                this.place = Place::Disk(path);
                                this.show_tree(tree, ROOT, window, cx);
                            }
                            Err(error) => this.failed_to_open(&path, &error.into(), cx),
                        }
                    });
                }));
            }
            Place::Archive { path, dir } => {
                let read = cx.background_spawn({
                    let (path, password) = (path.clone(), password.clone());
                    async move {
                        let listing = list_archive(&path, password.as_deref())?;
                        Ok::<_, SundukError>(Tree::from_listing(listing))
                    }
                });
                self.loading = Some(cx.spawn_in(window, async move |this, cx| {
                    let result = read.await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.loading = None;
                        match result {
                            Ok((tree, info)) => {
                                this.settings.remember(&path);
                                this.opened = Some(OpenedArchive { info, password });
                                let folder = tree.find_folder(&dir);
                                this.place = Place::Archive { dir: tree.path(folder), path };
                                this.show_tree(tree, folder, window, cx);
                            }
                            Err(error) => match password_problem(&error) {
                                Some(wrong) => {
                                    let next = PasswordFor::Open(Place::Archive { path, dir });
                                    this.ask_password(next, wrong, window, cx);
                                }
                                None => this.failed_to_open(&path, &error, cx),
                            },
                        }
                    });
                }));
            }
        }
        cx.notify();
    }

    fn failed_to_open(&mut self, path: &Path, error: &SundukError, cx: &mut Context<Self>) {
        if !path.exists() {
            self.settings.forget(path);
        }
        self.stay_here();
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
        let title = self.lang.trf("Could not open {}", &[&name]);
        self.notify(format!("{title}. {}", describe(error, self.lang)), cx);
    }

    /// The way to a new place has failed: "Back" must not lead to the one on screen.
    fn stay_here(&mut self) {
        if self.back.last() == Some(&self.place) {
            self.back.pop();
        }
    }

    fn show_tree(&mut self, tree: Tree, dir: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.tree = Arc::new(tree);
        self.dir = dir;
        self.place_changed(window, cx);
        self.show_rows(cx);
    }

    /// The name of the archive or the folder for the title bar.
    pub fn place_name(&self) -> String {
        let (Place::Disk(path) | Place::Archive { path, .. }) = &self.place;
        path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
    }

    fn address_text(&self) -> String {
        match &self.place {
            Place::Disk(path) => path.to_string_lossy().into_owned(),
            Place::Archive { path, dir } => {
                path.join(dir.replace('/', "\\")).to_string_lossy().trim_end_matches('\\').to_owned()
            }
        }
    }

    /// Brings everything that names the place on screen up to date.
    fn place_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.update_search_hint(window, cx);
        window.set_window_title(&format!("{} — Sunduk", self.place_name()));
        let text = self.address_text();
        self.address.update(cx, |address, cx| address.set_value(text, window, cx));
    }

    fn on_address(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::PressEnter { .. } => {
                let typed = self.address.read(cx).value().trim().trim_matches('"').to_owned();
                match find_place(Path::new(&typed)) {
                    Some(place) => {
                        self.focus.focus(window, cx);
                        self.go(place, window, cx);
                    }
                    None => self.notify(self.lang.trf("Could not find {}", &[&typed]), cx),
                }
            }
            // What was typed but not used does not stay.
            InputEvent::Blur => {
                let text = self.address_text();
                self.address.update(cx, |address, cx| address.set_value(text, window, cx));
                cx.notify();
            }
            InputEvent::Focus => cx.notify(),
            InputEvent::Change => {}
        }
    }

    fn update_search_hint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hint = match self.place {
            Place::Archive { .. } => self.lang.tr("Search in archive"),
            Place::Disk(_) => self.lang.tr("Search in folder"),
        };
        self.search.update(cx, |search, cx| search.set_placeholder(hint, window, cx));
    }

    // ---- Rows ----

    /// Filters and sorts what is on screen and starts from its top.
    pub fn show_rows(&mut self, cx: &mut Context<Self>) {
        let (tree, dir, sort) = (self.tree.clone(), self.dir, self.sort);
        let flat = self.flat && self.opened.is_some();
        let filter = self.search.read(cx).value();
        let make = move || tree.rows(dir, &filter, flat, sort);
        if self.tree.len() <= INSTANT_ROWS {
            self.sorting = None;
            self.set_rows(make(), cx);
            return;
        }
        let rows = cx.background_spawn(async move { make() });
        self.sorting = Some(cx.spawn(async move |this, cx| {
            let rows = rows.await;
            let _ = this.update(cx, |this, cx| {
                this.sorting = None;
                this.set_rows(rows, cx);
            });
        }));
    }

    fn set_rows(&mut self, rows: Vec<u32>, cx: &mut Context<Self>) {
        self.rows = Arc::new(rows);
        self.selection.clear();
        self.drag = None;
        let marked = self.mark_name.take().and_then(|name| {
            self.rows.iter().position(|&id| self.tree.node(id).name == name)
        });
        match marked {
            Some(row) => {
                self.selection.only(&self.rows, row);
                self.scroll_to(row, ScrollStrategy::Center, cx);
            }
            None => self.list_scroll.scroll_to_item(0, ScrollStrategy::Top),
        }
        self.selection_changed(cx);
    }

    fn on_search(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => self.show_rows(cx),
            InputEvent::PressEnter { .. } => {
                self.focus.focus(window, cx);
                if !self.rows.is_empty() && self.selection.count == 0 {
                    self.selection.only(&self.rows, 0);
                    self.selection_changed(cx);
                }
            }
            InputEvent::Focus | InputEvent::Blur => cx.notify(),
        }
    }

    pub fn sort_by(&mut self, column: Column, cx: &mut Context<Self>) {
        let same = self.sort.column == column;
        self.sort = Sort {
            column,
            // Biggest and newest first is what one looks for in the other columns.
            descending: if same {
                !self.sort.descending
            } else {
                matches!(column, Column::Size | Column::Packed | Column::Modified)
            },
        };
        self.show_rows(cx);
    }

    pub fn toggle_flat(&mut self, cx: &mut Context<Self>) {
        self.flat = !self.flat;
        self.show_rows(cx);
    }

    pub fn click_row(
        &mut self,
        row: usize,
        event: &gpui_kit::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if row >= self.rows.len() {
            return;
        }
        self.focus.focus(window, cx);
        let keys = event.modifiers();
        if event.click_count() == 2 && !keys.control && !keys.shift {
            self.selection.only(&self.rows, row);
            self.activate(window, cx);
            return;
        }
        if keys.shift {
            self.selection.extend(&self.rows, row);
        } else if keys.control {
            self.selection.toggle(&self.rows, row);
        } else {
            self.selection.only(&self.rows, row);
        }
        self.selection_changed(cx);
    }

    /// Marks the row under the pointer unless it is already among the marked ones.
    pub fn take_row(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(&id) = self.rows.get(row)
            && !self.selection.contains(id)
        {
            self.selection.only(&self.rows, row);
            self.selection_changed(cx);
        }
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selection.all(&self.rows);
        self.selection_changed(cx);
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if self.selection.count > 0 {
            self.selection.clear();
            self.selection_changed(cx);
        }
    }

    fn selection_changed(&mut self, cx: &mut Context<Self>) {
        self.drag = None;
        self.update_preview(cx);
        cx.notify();
    }

    /// Moves the cursor by `step` rows; `extend` marks everything on the way.
    fn move_cursor(&mut self, step: isize, extend: bool, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() - 1;
        let row = match self.selection.cursor {
            Some(cursor) => cursor.saturating_add_signed(step).min(last),
            None if step == isize::MAX => last,
            None => 0,
        };
        if extend {
            self.selection.extend(&self.rows, row);
        } else {
            self.selection.only(&self.rows, row);
        }
        self.scroll_to(row, ScrollStrategy::Nearest, cx);
        self.selection_changed(cx);
    }

    fn scroll_to(&self, row: usize, strategy: ScrollStrategy, cx: &gpui_kit::App) {
        self.list_scroll.scroll_to_item(row + usize::from(self.has_up_row(cx)), strategy);
    }

    pub fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| search.focus(window, cx));
    }

    /// The marked nodes in the order of the list.
    pub fn selected(&self) -> Vec<u32> {
        if self.selection.count == 0 {
            return Vec::new();
        }
        self.rows.iter().copied().filter(|&id| self.selection.contains(id)).collect()
    }

    /// The only marked node, if there is exactly one.
    pub fn single(&self) -> Option<u32> {
        (self.selection.count == 1).then(|| self.selected()[0])
    }

    pub fn archive_format(&self, id: u32) -> Option<ArchiveFormat> {
        let node = self.tree.node(id);
        if node.is_dir { None } else { detect_by_extension(Path::new(node.name.as_ref())).ok() }
    }

    /// Opens the marked item: a folder, an archive, or the preview of a file.
    pub fn activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let Some(id) = self.single() else { return };
        let is_dir = self.tree.node(id).is_dir;
        match self.place.clone() {
            Place::Archive { path, .. } if is_dir => {
                self.go(Place::Archive { path, dir: self.tree.path(id) }, window, cx);
            }
            Place::Archive { .. } => self.open_from_archive(id, cx),
            Place::Disk(dir) => {
                let path = dir.join(self.tree.path(id));
                if is_dir {
                    self.go(Place::Disk(path), window, cx);
                } else if self.archive_format(id).is_some() {
                    self.go(Place::archive(&path), window, cx);
                } else {
                    cx.open_with_system(&path);
                }
            }
        }
        cx.notify();
    }

    /// Unpacks one file to a temporary folder and opens it in its own program.
    fn open_from_archive(&mut self, id: u32, cx: &mut Context<Self>) {
        const PROGRAMS: [&str; 22] = [
            "exe", "com", "scr", "pif", "msi", "msix", "bat", "cmd", "ps1", "vbs", "vbe", "js",
            "jse", "wsf", "wsh", "hta", "lnk", "url", "reg", "cpl", "jar", "msc",
        ];
        let extension = self.tree.node(id).extension().unwrap_or_default();
        if PROGRAMS.contains(&extension.as_str()) {
            let text = self.lang.tr("Programs are not started from an archive. Extract the file first.");
            return self.notify(text, cx);
        }
        let Place::Archive { path, .. } = &self.place else { return };
        let password = self.opened.as_ref().and_then(|opened| opened.password.clone());
        let files = DragFiles::unpack(path.clone(), password, vec![(self.tree.path(id), false)]);
        let lang = self.lang;
        cx.spawn(async move |this, cx| {
            let wait = async move { files.wait(Duration::from_secs(600)).flatten() };
            let paths = cx.background_spawn(wait).await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| match paths.first() {
                Some((path, _)) => cx.open_with_system(path),
                // The preview says what is wrong and asks for a password if one is needed.
                None if this.preview.is_none() => this.toggle_preview(cx),
                None => this.notify(lang.tr("Failed"), cx),
            });
        })
        .detach();
    }

    pub fn copy_path(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected();
        let paths: Vec<String> = match &self.place {
            Place::Disk(dir) if selected.is_empty() => vec![dir.to_string_lossy().into_owned()],
            Place::Archive { path, .. } if selected.is_empty() => {
                vec![path.to_string_lossy().into_owned()]
            }
            Place::Disk(dir) => selected
                .iter()
                .map(|&id| dir.join(self.tree.path(id)).to_string_lossy().into_owned())
                .collect(),
            Place::Archive { .. } => selected.iter().map(|&id| self.tree.path(id)).collect(),
        };
        cx.write_to_clipboard(ClipboardItem::new_string(paths.join("\r\n")));
        self.notify(self.lang.tr("Path copied"), cx);
    }

    // ---- Preview ----

    pub fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        match self.preview.take() {
            Some(preview) => preview.release(cx),
            None => {
                self.preview = Some(Preview::default());
                self.update_preview(cx);
            }
        }
        cx.notify();
    }

    pub fn update_preview(&mut self, cx: &mut Context<Self>) {
        let Some(old) = self.preview.take() else { return };
        old.release(cx);
        let file = self.single().filter(|&id| !self.tree.node(id).is_dir);
        let mut preview = Preview::default();
        if let (Some(id), Some(opened)) = (file, &self.opened) {
            preview.load(&opened.info.path, self.tree.path(id), opened.password.clone(), cx);
        }
        self.preview = Some(preview);
    }

    // ---- Operations ----

    /// The "Add" button: files for the opened archive, or a new archive of the marked files.
    pub fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.place {
            Place::Archive { .. } => self.add_to_opened(false, window, cx),
            Place::Disk(_) => self.new_archive(self.selected_on_disk(), false, window, cx),
        }
    }

    /// Facts about the opened archive, or the properties of a file.
    pub fn info(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.place {
            Place::Archive { .. } => self.show_dialog(Dialog::Info, window, cx),
            Place::Disk(dir) => {
                let files = self.selected_on_disk();
                sysops::show_properties(files.first().unwrap_or(dir));
            }
        }
    }

    /// Entries for the core; an empty list means the whole archive.
    pub fn selected_entries(&self) -> Vec<String> {
        self.selected().into_iter().map(|id| self.tree.path(id)).collect()
    }

    /// One folder or file at the top goes next to the archive, several get a folder of their own.
    pub fn smart_target(&self) -> ExtractTarget {
        if self.selection.count == 0 && self.tree.node(ROOT).children.len() <= 1 {
            ExtractTarget::Here
        } else {
            ExtractTarget::ToFolder
        }
    }

    /// The archive that an "Extract" button works on: the opened one or the marked file.
    pub fn archive_at_hand(&self) -> Option<PathBuf> {
        match &self.place {
            Place::Archive { path, .. } => Some(path.clone()),
            Place::Disk(dir) => {
                let id = self.single()?;
                self.archive_format(id)?;
                Some(dir.join(self.tree.path(id)))
            }
        }
    }

    pub fn extract(&mut self, target: ExtractTarget, window: &mut Window, cx: &mut Context<Self>) {
        let Some(archive_path) = self.archive_at_hand() else { return };
        let inside = matches!(self.place, Place::Archive { .. });
        let options = ExtractOptions {
            archive_path,
            target,
            password: self.opened.as_ref().and_then(|opened| opened.password.clone()),
            selected_entries: if inside { self.selected_entries() } else { Vec::new() },
            overwrite: false,
        };
        self.start(Work::Extract(options).into(), window, cx);
    }

    pub fn extract_smart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = match self.place {
            Place::Archive { .. } => self.smart_target(),
            Place::Disk(_) => ExtractTarget::ToFolder,
        };
        self.extract(target, window, cx);
    }

    pub fn test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(archive) = self.archive_at_hand() else { return };
        let password = self.opened.as_ref().and_then(|opened| opened.password.clone());
        self.start(Work::Test { archive, password }.into(), window, cx);
    }

    pub fn is_busy(&self, cx: &gpui_kit::App) -> bool {
        self.active.as_ref().is_some_and(|active| active.job.read(cx).is_running())
    }

    pub fn start(&mut self, task: Task, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy(cx) {
            return;
        }
        self.dialog = None;
        self.menu = None;
        self.focus.focus(window, cx);
        let job = Job::start(task, cx);
        let subscriptions = [
            cx.observe(&job, |_, _, cx| cx.notify()),
            cx.subscribe_in(&job, window, Self::on_job_finished),
        ];
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PROGRESS_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                if this.is_busy(cx)
                    && let Some(active) = &mut this.active
                {
                    active.dialog = true;
                    cx.notify();
                }
            });
        });
        let dialog = self.compact;
        self.active = Some(ActiveJob { job, dialog, _subscriptions: subscriptions, _timer: timer });
        cx.notify();
    }

    /// Adds work for later and starts it if nothing else is going on.
    pub fn enqueue(&mut self, tasks: Vec<Task>, window: &mut Window, cx: &mut Context<Self>) {
        self.queue.extend(tasks);
        if !self.is_busy(cx) {
            self.start_next(window, cx);
        }
    }

    fn start_next(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.queue.pop_front() {
            Some(task) => {
                self.start(task, window, cx);
                true
            }
            None => false,
        }
    }

    fn on_job_finished(
        &mut self,
        job: &Entity<Job>,
        _: &JobFinished,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = job.read(cx).task.clone();
        if let JobState::Failed(error) = &job.read(cx).state
            && let Some(wrong) = password_problem(error)
        {
            self.active = None;
            self.ask_password(PasswordFor::Run(task), wrong, window, cx);
            return;
        }
        let done = match &job.read(cx).state {
            JobState::Done(report) => Some(report.output.clone()),
            _ => None,
        };
        // A password that worked is kept for the next steps with this archive.
        if let Some(password) = task.password()
            && done.is_some()
            && let Some(opened) = &mut self.opened
            && opened.info.path == task.archive()
            && opened.password.as_ref() != Some(password)
        {
            opened.password = Some(password.clone());
            self.update_preview(cx);
        }

        if let Some(output) = &done {
            if task.after.open_folder {
                show_result(&task, output, cx);
            }
            if task.after.email {
                self.send_mail(output.clone(), window, cx);
            }
        } else {
            // The rest is not started behind the back of someone who has just said "Cancel".
            if job.read(cx).is_cancelled() {
                self.queue.clear();
            }
        }
        let was_test = matches!(task.work, Work::Test { .. });
        // An error stays on screen. A test is there for its result.
        let go_on = done.is_some() && !(self.compact && was_test);
        if go_on && self.start_next(window, cx) {
            return;
        }

        let compact = self.compact;
        if let Some(active) = &mut self.active {
            active.dialog = compact;
            if done.is_some() && !(compact && (was_test || task.after.email)) {
                active._timer = cx.spawn_in(window, async move |this, cx| {
                    let time = if compact { LINGER } else { RESULT_TIME };
                    cx.background_executor().timer(time).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        if compact {
                            window.remove_window();
                        }
                        this.active = None;
                        cx.notify();
                    });
                });
            }
        }
        if !compact {
            self.show_changes(&task, window, cx);
        }
        cx.notify();
    }

    /// New files should be seen at once.
    fn show_changes(&mut self, task: &Task, window: &mut Window, cx: &mut Context<Self>) {
        match &self.place {
            Place::Archive { path, .. }
                if matches!(task.work, Work::Update { .. }) && path == task.archive() =>
            {
                if let Work::Update { options, .. } = &task.work {
                    let first = options.inputs.first().and_then(|path| path.file_name());
                    self.mark_name = first.map(|name| name.to_string_lossy().into_owned());
                }
                self.refresh(window, cx);
            }
            Place::Disk(dir) if !matches!(task.work, Work::Test { .. }) => {
                let changed = task.destination().unwrap_or_else(|| task.archive().to_path_buf());
                if let Ok(below) = changed.strip_prefix(dir) {
                    let name = below.components().next();
                    self.mark_name =
                        name.map(|name| name.as_os_str().to_string_lossy().into_owned());
                    self.load(self.place.clone(), None, window, cx);
                }
            }
            _ => {}
        }
    }

    fn send_mail(&mut self, file: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let (send, sent) = futures_channel::oneshot::channel();
        // The mail program may keep the call for as long as the message is being written.
        std::thread::spawn({
            let file = file.clone();
            move || drop(send.send(sysops::send_mail(&file)))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = sent.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Ok(Ok(())) = result {
                    if this.compact {
                        window.remove_window();
                    }
                    return;
                }
                // Without a mail program the archive is still useful.
                cx.reveal_path(&file);
                this.notify(this.lang.tr("No mail program answered. The archive is shown in Explorer."), cx);
            });
        })
        .detach();
    }

    // ---- Opening and creating ----

    pub fn pick_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(self.lang.tr("Open").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.go(Place::archive(&path), window, cx);
                });
            }
        })
        .detach();
    }

    /// Files chosen for the opened archive.
    pub fn add_to_opened(&mut self, folders: bool, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.place.clone();
        let label = if folders { self.lang.tr("Add folder") } else { self.lang.tr("Add files") };
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: !folders,
            directories: folders,
            multiple: true,
            prompt: Some(label.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.add_to_archive(paths, place, window, cx);
                });
            }
        })
        .detach();
    }

    pub fn rar_exe(&self) -> Option<PathBuf> {
        self.settings.rar_exe.clone().filter(|path| path.is_file()).or_else(winrar::find)
    }

    /// Whether entries of this archive can be added and removed.
    fn can_change(&self, format: ArchiveFormat) -> bool {
        format.supports_update() || (format == ArchiveFormat::Rar && self.rar_exe().is_some())
    }

    /// Changes an archive: `delete` goes, `inputs` are added to the folder `dir`.
    fn change_archive(
        &mut self,
        path: PathBuf,
        dir: String,
        inputs: Vec<PathBuf>,
        delete: Entries,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let format = detect_by_extension(&path).ok().filter(|format| self.can_change(*format));
        let opened = self.opened.as_ref().filter(|opened| opened.info.path == path);
        let format = opened.map(|opened| opened.info.format).filter(|f| self.can_change(*f)).or(format);
        let Some(format) = format else {
            let text = self.lang.tr("This archive cannot be changed. RAR needs Rar.exe from WinRAR.");
            return self.notify(text, cx);
        };
        let password = opened.and_then(|opened| opened.password.clone());
        let options = UpdateOptions {
            archive_path: path,
            inputs,
            folder: dir,
            delete,
            level: CompressionLevel::Normal,
            password,
            threads: 0,
        };
        let rar_exe = self.rar_exe().filter(|_| format == ArchiveFormat::Rar);
        self.start(Work::Update { options, rar_exe }.into(), window, cx);
    }

    pub fn add_to_archive(
        &mut self,
        inputs: Vec<PathBuf>,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Place::Archive { path, dir } = place {
            self.change_archive(path, dir, inputs, Vec::new(), window, cx);
        }
    }

    pub fn delete_entries(
        &mut self,
        path: PathBuf,
        entries: Entries,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !entries.is_empty() {
            self.change_archive(path, String::new(), Vec::new(), entries, window, cx);
        }
    }

    /// Deletes the marked items after a question.
    pub fn delete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.count == 0 || self.is_busy(cx) || self.dialog.is_some() {
            return;
        }
        match self.place.clone() {
            Place::Disk(_) => {
                let files = self.selected_on_disk();
                self.file_work(move || sysops::recycle(&files, true), window, cx);
            }
            Place::Archive { path, .. } => {
                let entries = self.selected_entries();
                self.confirm_delete(path, entries, window, cx);
            }
        }
    }

    /// Runs a file operation of Windows, which may ask questions of its own, and shows the result.
    fn file_work(
        &mut self,
        work: impl FnOnce() -> std::io::Result<bool> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        let (send, done) = futures_channel::oneshot::channel();
        std::thread::spawn(move || drop(send.send(work())));
        cx.spawn_in(window, async move |this, cx| {
            let result = done.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Ok(Err(error)) = result {
                    this.notify(describe(&error.into(), this.lang), cx);
                }
                if let Place::Disk(_) = this.place {
                    this.refresh(window, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn ask_name(&mut self, new_folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Place::Disk(dir) = &self.place else { return };
        let target = match (new_folder, self.selected_on_disk().as_slice()) {
            (true, _) => NameFor::Folder(dir.clone()),
            (false, [path]) => NameFor::Rename(path.clone()),
            _ => return,
        };
        self.show_name_dialog(target, window, cx);
    }

    pub fn use_name(
        &mut self,
        target: &NameFor,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> std::io::Result<()> {
        // Anything else would be a path to another place.
        if name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) || name == ".." {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        match target {
            NameFor::Folder(dir) => std::fs::create_dir(dir.join(name))?,
            NameFor::Rename(path) => {
                let new = path.with_file_name(name);
                let same_file = new.to_string_lossy().to_lowercase()
                    == path.to_string_lossy().to_lowercase();
                if new.exists() && !same_file {
                    return Err(std::io::ErrorKind::AlreadyExists.into());
                }
                std::fs::rename(path, new)?;
            }
        }
        self.mark_name = Some(name.to_owned());
        self.load(self.place.clone(), None, window, cx);
        Ok(())
    }

    // ---- Dropping files ----

    /// Where files go that are dropped on this row: a folder, or an archive on the disk.
    pub fn place_of(&self, id: u32) -> Option<Place> {
        let is_dir = self.tree.node(id).is_dir;
        match &self.place {
            Place::Archive { path, .. } => {
                is_dir.then(|| Place::Archive { path: path.clone(), dir: self.tree.path(id) })
            }
            Place::Disk(dir) => {
                let path = dir.join(self.tree.path(id));
                if is_dir {
                    return Some(Place::Disk(path));
                }
                self.archive_format(id).filter(|f| self.can_change(*f)).map(|_| Place::archive(&path))
            }
        }
    }

    /// Whether the marked rows may be dropped there.
    pub fn accepts_rows(&self, place: &Place) -> bool {
        match (&self.place, place) {
            // Nothing goes into itself.
            (Place::Disk(_), Place::Disk(to) | Place::Archive { path: to, .. }) => {
                !self.selected_on_disk().iter().any(|path| to.starts_with(path))
            }
            // Out of an archive into the folder that it is in.
            (Place::Archive { dir, .. }, Place::Disk(_)) => dir.is_empty(),
            // Entries of an archive cannot be moved within it.
            (Place::Archive { .. }, Place::Archive { .. }) => false,
        }
    }

    pub fn drop_rows(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy(cx) || !self.accepts_rows(&place) {
            return;
        }
        match (&self.place, place) {
            (Place::Disk(_), place) => self.drop_files(self.selected_on_disk(), place, window, cx),
            (Place::Archive { .. }, Place::Disk(folder)) => {
                self.extract(ExtractTarget::Custom(folder), window, cx);
            }
            _ => {}
        }
    }

    /// Moves or copies files into a folder, or offers to add them to an archive.
    pub fn drop_files(
        &mut self,
        files: Vec<PathBuf>,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(first) = files.first() else { return };
        match place {
            Place::Disk(folder) => {
                // Files that are there already stay where they are.
                if files.iter().all(|file| file.parent() == Some(&folder)) {
                    return;
                }
                let copy = crate::drag::is_ours(&files) || sysops::drop_copies(first, &folder);
                self.file_work(move || sysops::move_or_copy(&files, &folder, copy), window, cx);
            }
            Place::Archive { .. } => self.confirm_add(files, place, window, cx),
        }
    }

    /// Files dropped into the window, but not on a row that takes them.
    pub fn dropped(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy(cx) || paths.is_empty() || crate::drag::is_ours(paths) {
            return;
        }
        if let Some(dialog) = &mut self.dialog {
            if let Dialog::Create(form) = dialog {
                form.add_inputs(paths.to_vec());
                self.suggest_output(window, cx);
            }
            return;
        }
        match (paths, &self.place) {
            (_, Place::Archive { .. }) => {
                self.confirm_add(paths.to_vec(), self.place.clone(), window, cx);
            }
            // Our own rows, dropped where they came from.
            (_, Place::Disk(dir)) if paths.iter().all(|path| path.parent() == Some(dir)) => {}
            ([path], _) if path.is_file() && detect_by_extension(path).is_ok() => {
                self.go(Place::archive(path), window, cx);
            }
            _ => self.new_archive(paths.to_vec(), false, window, cx),
        }
    }

    // ---- New archives without questions ----

    pub fn create_task(&self, output: PathBuf, inputs: Vec<PathBuf>, email: bool) -> Task {
        // The menu always offers the same name; an archive that is already there must survive.
        let output_path = disk::free_variant(output);
        let format = detect_by_extension(&output_path)
            .ok()
            .filter(|format| format.supports_create() || *format == ArchiveFormat::Rar)
            .unwrap_or(ArchiveFormat::Zip);
        let options = CreateOptions {
            inputs,
            output_path,
            format,
            level: CompressionLevel::Normal,
            password: None,
            threads: 0,
        };
        let work = Work::Create { options, rar_exe: self.rar_exe(), extras: RarExtras::default() };
        let mut task = Task::from(work);
        task.after.email = email;
        task
    }

    /// "Add to name.zip".
    pub fn quick_create(
        &mut self,
        extension: &str,
        email: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let inputs = self.selected_on_disk();
        let Place::Disk(dir) = &self.place else { return };
        if !inputs.is_empty() {
            let output = dir.join(format!("{}.{extension}", archive_stem(&inputs)));
            let task = self.create_task(output, inputs, email);
            self.start(task, window, cx);
        }
    }

    /// Paths of the marked files on disk.
    pub fn selected_on_disk(&self) -> Vec<PathBuf> {
        match &self.place {
            Place::Disk(dir) => {
                self.selected().into_iter().map(|id| dir.join(self.tree.path(id))).collect()
            }
            Place::Archive { .. } => Vec::new(),
        }
    }

    // ---- Small things ----

    /// Opens a menu, or closes it if the click was on the title of an open one.
    pub fn toggle_menu(&mut self, menu: Menu, cx: &mut Context<Self>) {
        let just_closed = self.closed_menu.take().is_some_and(|(closed, at)| {
            closed == menu && at.elapsed() < Duration::from_millis(300)
        });
        self.menu = (!just_closed && self.menu != Some(menu)).then_some(menu);
        cx.notify();
    }

    pub fn close_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.take() {
            self.closed_menu = Some((menu, Instant::now()));
            cx.notify();
        }
    }

    pub fn notify(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some(text.into());
        self.notice_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE_TIME).await;
            let _ = this.update(cx, |this, cx| {
                this.notice = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn set_language(&mut self, lang: Language, window: &mut Window, cx: &mut Context<Self>) {
        self.lang = lang;
        self.settings.language = lang;
        self.settings.save();
        self.update_search_hint(window, cx);
        self.menu = None;
        if self.explorer_menu {
            // The items in Explorer are written in the language of the program.
            let _ = context_menu::enable(lang, self.rar_exe().as_deref());
        }
        if file_types::is_enabled() {
            let _ = file_types::refresh(lang);
        }
        cx.notify();
    }

    pub fn toggle_explorer_menu(&mut self, cx: &mut Context<Self>) {
        if self.explorer_menu {
            context_menu::disable();
        } else if let Err(error) = context_menu::enable(self.lang, self.rar_exe().as_deref()) {
            self.notify(error.to_string(), cx);
        }
        self.explorer_menu = context_menu::is_enabled();
        cx.notify();
    }

    pub fn toggle_file_types(&mut self, cx: &mut Context<Self>) {
        if file_types::is_enabled() {
            file_types::turn_off();
        } else if let Err(error) = file_types::enable(self.lang) {
            self.notify(error.to_string(), cx);
        }
        cx.notify();
    }

    fn check_updates_quietly(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            // The first seconds belong to the files the user came for.
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let result = cx.background_spawn(async { updater::check() }).await;
            let _ = this.update(cx, |this, cx| {
                if let (UpdateState::Unknown, Ok(Some(update))) = (&this.update, result) {
                    this.update = UpdateState::Available(update);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn check_updates(&mut self, cx: &mut Context<Self>) {
        self.update = UpdateState::Checking;
        cx.notify();
        let check = cx.background_spawn(async { updater::check() });
        cx.spawn(async move |this, cx| {
            let result = check.await;
            let _ = this.update(cx, |this, cx| {
                this.update = match result {
                    Ok(Some(update)) => UpdateState::Available(update),
                    Ok(None) => UpdateState::Latest,
                    Err(error) => UpdateState::Failed(error),
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub fn install_update(&mut self, cx: &mut Context<Self>) {
        let UpdateState::Available(update) = self.update.clone() else { return };
        if let Some(page) = updater::download_page() {
            cx.open_url(&page);
            return;
        }
        self.update = UpdateState::Installing;
        cx.notify();
        let install = cx.background_spawn(async move { updater::install(&update) });
        cx.spawn(async move |this, cx| {
            let result = install.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => cx.quit(),
                Err(error) => {
                    this.update = UpdateState::Failed(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Escape closes the topmost thing.
    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let finished = self.active.is_some() && !self.is_busy(cx);
        if self.menu.take().is_some() {
        } else if self.compact {
            // Escape must not throw away work that is still going.
            if !self.is_busy(cx) {
                window.remove_window();
            }
        } else if self.dialog.is_some() {
            self.close_dialog(window, cx);
        } else if self.active.as_ref().is_some_and(|active| active.dialog) {
            self.active.as_mut().unwrap().dialog = false;
        } else if finished {
            self.active = None;
        } else if !self.search.read(cx).value().is_empty() {
            self.search.update(cx, |search, cx| search.set_value("", window, cx));
            self.focus.focus(window, cx);
            self.show_rows(cx);
        } else if !self.focus.is_focused(window) {
            self.focus.focus(window, cx);
        } else {
            self.clear_selection(cx);
        }
        cx.notify();
    }

    pub fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Dialog::Password(_)) = self.dialog.take() {
            self.stay_here();
            // The rest of the work is not started after a "Cancel".
            self.queue.clear();
        }
        self.menu = None;
        if self.compact {
            window.remove_window();
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Connects the keys to what they do.
    pub fn with_actions<E: InteractiveElement>(element: E, cx: &mut Context<Self>) -> E {
        const PAGE: isize = 15;
        element
            .on_action(cx.listener(|this, _: &OpenArchive, window, cx| {
                if this.dialog.is_none() {
                    this.pick_archive(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NewArchive, window, cx| {
                if this.dialog.is_none() && !this.is_busy(cx) {
                    this.add(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ExtractTo, window, cx| {
                if this.dialog.is_none() && !this.is_busy(cx) {
                    this.extract_dialog(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &TestArchive, window, cx| {
                if this.dialog.is_none() {
                    this.test(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &DeleteItems, window, cx| {
                this.delete_selected(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Rename, window, cx| this.ask_name(false, window, cx)))
            .on_action(cx.listener(|this, _: &ShowInfo, window, cx| {
                if this.dialog.is_none() {
                    this.info(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ShowSettings, window, cx| {
                if this.dialog.is_none() {
                    this.show_dialog(Dialog::Settings, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SetPassword, window, cx| {
                if this.dialog.is_none() && this.opened.is_some() {
                    this.ask_password(PasswordFor::Keep, false, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FlatView, _, cx| this.toggle_flat(cx)))
            .on_action(cx.listener(|this, _: &ExtractAll, window, cx| {
                if this.dialog.is_none() && !this.is_busy(cx) {
                    this.extract_smart(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FindText, window, cx| {
                if this.dialog.is_none() {
                    this.find(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Refresh, window, cx| this.refresh(window, cx)))
            .on_action(cx.listener(|this, _: &GoBack, window, cx| this.go_back(window, cx)))
            .on_action(cx.listener(|this, _: &GoForward, window, cx| this.go_forward(window, cx)))
            .on_action(cx.listener(|this, _: &GoUp, window, cx| this.go_up(window, cx)))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| this.dismiss(window, cx)))
            .on_action(cx.listener(|this, _: &Previous, _, cx| this.move_cursor(-1, false, cx)))
            .on_action(cx.listener(|this, _: &Next, _, cx| this.move_cursor(1, false, cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.move_cursor(-PAGE, false, cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.move_cursor(PAGE, false, cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| {
                this.move_cursor(isize::MIN, false, cx);
            }))
            .on_action(cx.listener(|this, _: &Last, _, cx| {
                this.move_cursor(isize::MAX, false, cx);
            }))
            .on_action(cx.listener(|this, _: &ExtendUp, _, cx| this.move_cursor(-1, true, cx)))
            .on_action(cx.listener(|this, _: &ExtendDown, _, cx| this.move_cursor(1, true, cx)))
            .on_action(cx.listener(|this, _: &ExtendFirst, _, cx| {
                this.move_cursor(isize::MIN, true, cx);
            }))
            .on_action(cx.listener(|this, _: &ExtendLast, _, cx| {
                this.move_cursor(isize::MAX, true, cx);
            }))
            .on_action(cx.listener(|this, _: &Activate, window, cx| this.activate(window, cx)))
            .on_action(cx.listener(|this, _: &TogglePreview, _, cx| this.toggle_preview(cx)))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| this.select_all(cx)))
            .on_action(cx.listener(|this, _: &CopyPath, _, cx| this.copy_path(cx)))
    }
}

/// Finds the place for a typed path. It may lead into an archive.
fn find_place(path: &Path) -> Option<Place> {
    if !path.is_absolute() {
        return None;
    }
    if path.is_dir() {
        return Some(Place::Disk(path.to_path_buf()));
    }
    let archive = path.ancestors().find(|part| part.is_file())?;
    let dir = path.strip_prefix(archive).ok()?.to_string_lossy().replace('\\', "/");
    Some(Place::Archive { path: archive.to_path_buf(), dir })
}

/// Shows an unpacked folder, or a new archive in its folder.
pub fn show_result(task: &Task, output: &Path, cx: &mut gpui_kit::App) {
    match task.work {
        Work::Extract(_) => cx.open_with_system(output),
        _ => cx.reveal_path(output),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_paths_may_lead_into_an_archive() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.zip");
        std::fs::write(&archive, "").unwrap();
        assert_eq!(find_place(dir.path()), Some(Place::Disk(dir.path().to_path_buf())));
        assert_eq!(find_place(&archive), Some(Place::archive(&archive)));
        assert_eq!(
            find_place(&archive.join("x").join("y")),
            Some(Place::Archive { path: archive, dir: "x/y".into() })
        );
        assert_eq!(find_place(&dir.path().join("none")), None);
        assert_eq!(find_place(Path::new("relative")), None);
    }

    #[test]
    fn marking_rows() {
        let rows = [5, 3, 9, 1];
        let mut selection = Selection::default();
        selection.only(&rows, 1);
        selection.extend(&rows, 3);
        assert_eq!(selection.count, 3);
        assert!(!selection.contains(5) && selection.contains(9));
        // The anchor stays, so the range can turn around.
        selection.extend(&rows, 0);
        assert_eq!(selection.count, 2);
        assert!(selection.contains(5) && selection.contains(3));
        selection.toggle(&rows, 0);
        assert_eq!((selection.count, selection.cursor), (1, Some(0)));
        selection.all(&rows);
        assert_eq!(selection.count, 4);
        selection.clear();
        assert_eq!((selection.count, selection.cursor), (0, None));
    }
}
