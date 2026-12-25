//! Drawing of the main window and of the frame of the small ones.

use crate::app::{Place, Sunduk, UpdateState};
use crate::art::{Art, art};
use crate::dialogs::PasswordFor;
use crate::drag::{self, DraggedRow};
use crate::job::{JobState, Work};
use crate::jobview::{job_card, job_dialog, job_message};
use crate::menu::{Menu, below, render_items};
use crate::tree::{Column, Node};
use crate::ui::{
    ACCENT, Button, EDGE, FACE, FAINT, HOVER, INK, LINE, MARK, MARK_EDGE, PAPER, SOFT, backdrop,
    field_frame, icon, icon_button, scrollbar, shadow, text_field, tip,
};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::base::input::Input;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Div, ExternalPaths, Focusable as _, MouseButton, MouseDownEvent,
    NavigationDirection, Pixels, Role, SharedString, Size, Stateful, Window, WindowControlArea,
    div, hsla, px, relative, size, uniform_list,
};
use sunduk_core::detect_by_extension;
use std::ops::Range;
use std::path::Path;

const ROW: Pixels = px(22.0);
const PREVIEW: f32 = 360.0;
/// Room for the names before other columns are shown.
const NAMES: f32 = 260.0;

struct ColumnLook {
    column: Column,
    title: &'static str,
    width: f32,
    right: bool,
}

impl Sunduk {
    fn columns(&self, window: &Window) -> Vec<ColumnLook> {
        let lang = self.lang;
        let look = |column, title, width, right| ColumnLook { column, title, width, right };
        let mut room = f32::from(window.viewport_size().width) - NAMES;
        if self.preview.is_some() {
            room -= PREVIEW;
        }
        // The most useful columns come first; the others appear when there is room for them.
        let wanted = match self.place {
            Place::Archive { .. } => vec![
                look(Column::Size, lang.tr("Size"), 92.0, true),
                look(Column::Packed, lang.tr("Packed"), 92.0, true),
                look(Column::Type, lang.tr("Type"), 132.0, false),
                look(Column::Modified, lang.tr("Modified"), 124.0, false),
                look(Column::Crc, "CRC32", 78.0, false),
                look(Column::Ratio, lang.tr("Ratio"), 70.0, true),
                look(Column::Method, lang.tr("Method"), 96.0, false),
            ],
            Place::Disk(_) => vec![
                look(Column::Size, lang.tr("Size"), 100.0, true),
                look(Column::Type, lang.tr("Type"), 160.0, false),
                look(Column::Modified, lang.tr("Modified"), 130.0, false),
            ],
        };
        wanted
            .into_iter()
            .take_while(|column| {
                room -= column.width;
                room >= 0.0
            })
            .collect()
    }

    // ---- Title bar ----

    fn render_title_bar(&self) -> Div {
        div()
            .flex()
            .flex_none()
            .h(px(32.0))
            .bg(PAPER)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .window_control_area(WindowControlArea::Drag)
                    .child(art(Art::SmallLogo, 16.0))
                    .child(div().truncate().child(format!("{} — Sunduk", self.place_name()))),
            )
            .child(window_buttons())
    }

    // ---- Toolbar ----

    fn render_toolbar(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let busy = self.is_busy(cx);
        let inside = self.opened.is_some();
        let marked = self.selection.count > 0;
        let archive = self.archive_at_hand().is_some() && !busy;

        type Action = fn(&mut Sunduk, &mut Window, &mut Context<Sunduk>);
        let button = |id: &'static str,
                      picture: Art,
                      label: &'static str,
                      hint: &'static str,
                      enabled: bool,
                      action: Action| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .flex()
                .flex_col()
                .flex_none()
                .items_center()
                .justify_center()
                .gap(px(3.0))
                .min_w(px(68.0))
                .h(px(62.0))
                .px(px(6.0))
                .rounded(px(3.0))
                .border_1()
                .border_color(hsla(0.0, 0.0, 0.0, 0.0))
                .child(art(picture, 34.0).when(!enabled, |this| this.opacity(0.35)))
                .child(div().text_color(if enabled { INK } else { FAINT }).child(label))
                .when(enabled, |this| {
                    this.hover(|style| style.bg(HOVER).border_color(MARK_EDGE))
                        .active(|style| style.bg(MARK))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            action(this, window, cx);
                        }))
                })
                .tooltip(tip(hint))
                .test_support()
        };
        let line = || div().w(px(1.0)).h(px(46.0)).mx(px(3.0)).bg(LINE);

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(1.0))
            .px(px(6.0))
            .pt(px(2.0))
            .pb(px(5.0))
            .child(button(
                "add",
                Art::Add,
                lang.tr("Add"),
                if inside {
                    lang.tr("Add files to the opened archive")
                } else {
                    lang.tr("Pack the selected files")
                },
                !busy,
                |this, window, cx| this.add(window, cx),
            ))
            .child(button(
                "extract",
                Art::Extract,
                lang.tr("Extract"),
                lang.tr("Extract to a chosen folder"),
                archive,
                |this, window, cx| this.extract_dialog(window, cx),
            ))
            .child(button(
                "test",
                Art::Test,
                lang.tr("Test"),
                lang.tr("Check the archive for errors"),
                archive,
                |this, window, cx| this.test(window, cx),
            ))
            .child(line())
            .child(button(
                "view",
                Art::View,
                lang.tr("View"),
                lang.tr("Look inside a file without extracting it"),
                true,
                |this, _, cx| this.toggle_preview(cx),
            ))
            .child(button(
                "delete",
                Art::Delete,
                lang.tr("Delete"),
                lang.tr("Delete the selected items"),
                marked && !busy,
                |this, window, cx| this.delete_selected(window, cx),
            ))
            .child(button(
                "find",
                Art::Find,
                lang.tr("Find"),
                lang.tr("Find files by name"),
                true,
                |this, window, cx| this.find(window, cx),
            ))
            .child(line())
            .child(button(
                "email",
                Art::Mail,
                lang.tr("Email"),
                lang.tr("Pack the selected files and send them by mail"),
                !inside && marked && !busy,
                |this, window, cx| this.new_archive(this.selected_on_disk(), true, window, cx),
            ))
            .child(button(
                "info",
                Art::Info,
                lang.tr("Info"),
                if inside { lang.tr("Archive information") } else { lang.tr("Properties") },
                true,
                |this, window, cx| this.info(window, cx),
            ))
    }

    // ---- Path ----

    fn render_path_bar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let searching = !self.search.read(cx).value().is_empty();
        let search_focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        let search = text_field(&self.search, search_focused, true).w(px(210.0)).child(if searching {
            icon_button("clear-search", IconName::X, lang.tr("Clear"), true, cx.listener(
                |this, _, window, cx| {
                    this.search.update(cx, |search, cx| search.set_value("", window, cx));
                    this.show_rows(cx);
                    this.focus.focus(window, cx);
                },
            ))
        } else {
            icon(IconName::Search).text_color(FAINT).into_any_element()
        });

        let above = self.place_above();
        let up = div()
            .id("up")
            .role(Role::Button)
            .aria_label(lang.tr("Up"))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(24.0))
            .rounded(px(3.0))
            .child(art(Art::Up, 18.0).when(above.is_none(), |this| this.opacity(0.35)))
            .when(above.is_some(), |this| {
                this.hover(|style| style.bg(MARK))
                    .on_click(cx.listener(|this, _, window, cx| this.go_up(window, cx)))
            })
            .tooltip(tip(lang.tr("Up")))
            .test_support();

        let look = match &self.place {
            Place::Archive { .. } => Art::Archive,
            Place::Disk(path) if path.parent().is_none() => Art::Drive,
            Place::Disk(_) => Art::Folder,
        };
        let focused = self.address.read(cx).focus_handle(cx).is_focused(window);
        let open = self.menu == Some(Menu::Places);
        let list_button = div()
            .id("places")
            .role(Role::Button)
            .aria_label(lang.tr("Folders and drives"))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(20.0))
            .rounded(px(2.0))
            .hover(|style| style.bg(MARK))
            .child(icon(IconName::ChevronDown))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_menu(Menu::Places, cx);
                }),
            )
            .test_support();
        let address = field_frame(focused, true)
            .relative()
            .flex_1()
            .min_w_0()
            .pr(px(2.0))
            .child(art(look, 16.0))
            .child(div().flex_1().min_w_0().child(Input::new(&self.address)))
            .when(self.loading.is_some(), |this| {
                this.child(div().flex_none().text_color(FAINT).child(lang.tr("Loading...")))
            })
            .child(list_button)
            .when(open, |this| {
                let menu = render_items(self.place_items(), cx).min_w(px(320.0)).max_w(px(560.0));
                this.child(below(menu))
            });
        let password = self.opened.as_ref().filter(|opened| opened.info.encrypted).map(|opened| {
            let known = opened.password.is_some();
            div()
                .id("password")
                .role(Role::Button)
                .aria_label(lang.tr("Set password..."))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(24.0))
                .rounded(px(3.0))
                .hover(|style| style.bg(MARK))
                .child(art(Art::Key, 16.0).when(!known, |this| this.opacity(0.5)))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.ask_password(PasswordFor::Keep, false, window, cx);
                }))
                .tooltip(tip(lang.tr("Set password...")))
                .test_support()
        });

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .h(px(33.0))
            .px(px(6.0))
            .border_t_1()
            .border_color(LINE)
            .child(up)
            .child(address)
            .children(password)
            .child(search)
    }

    // ---- List ----

    /// Whether the list starts with "..", the way up.
    pub fn has_up_row(&self, cx: &gpui_kit::App) -> bool {
        self.place_above().is_some() && self.search.read(cx).value().is_empty()
    }

    fn render_list(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let columns = self.columns(window);
        let header = |column: Column, title: &'static str| {
            let sorted = self.sort.column == column;
            let arrow = if self.sort.descending { IconName::ChevronDown } else { IconName::ChevronUp };
            div()
                .id(title)
                .flex()
                .items_center()
                .gap(px(3.0))
                .h_full()
                .px(px(6.0))
                .border_r_1()
                .border_color(LINE)
                .hover(|style| style.bg(HOVER))
                .child(div().truncate().child(title))
                .when(sorted, |this| this.child(icon(arrow).size(px(11.0))))
                .on_click(cx.listener(move |this, _, _, cx| this.sort_by(column, cx)))
        };
        let head = div()
            .flex()
            .flex_none()
            .h(px(23.0))
            .border_b_1()
            .border_color(LINE)
            .child(header(Column::Name, lang.tr("Name")).flex_1().min_w_0())
            .children(columns.iter().map(|look| {
                header(look.column, look.title)
                    .w(px(look.width))
                    .flex_none()
                    .when(look.right, |this| this.justify_end())
            }));

        let empty = self.rows.is_empty() && self.loading.is_none();
        let searching = !self.search.read(cx).value().is_empty();
        let up = usize::from(self.has_up_row(cx));
        let list = uniform_list(
            "rows",
            self.rows.len() + up,
            cx.processor(move |this, range: Range<usize>, window: &mut Window, cx| {
                let columns = this.columns(window);
                range
                    .map(|line| match line.checked_sub(up) {
                        Some(row) => this.render_row(row, &columns, window, cx),
                        None => this.render_up_row(cx),
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.list_scroll)
        .size_full();

        let hint = match &self.place {
            Place::Archive { .. } => lang.trf("Drop to add to {}", &[&self.place_name()]),
            Place::Disk(_) => {
                lang.tr("Drop to open or pack. On a folder: move there, Ctrl copies.").to_owned()
            }
        };
        let accepts_files = self.dialog.is_none() && !self.is_busy(cx);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(PAPER)
            .border_1()
            .border_color(EDGE)
            .child(head)
            .child(
                div()
                    .id("list")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    // A click past the last row takes the marks off.
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.focus.focus(window, cx);
                        this.clear_selection(cx);
                    }))
                    .child(list)
                    .child(scrollbar("list-scrollbar", &self.list_scroll))
                    .when(empty, |this| {
                        this.child(
                            div()
                                .absolute()
                                .top(px(60.0))
                                .left_0()
                                .right_0()
                                .flex()
                                .justify_center()
                                .text_color(FAINT)
                                .child(if searching {
                                    lang.tr("Nothing found")
                                } else {
                                    lang.tr("This folder is empty")
                                }),
                        )
                    })
                    .when(accepts_files, |this| this.child(drop_hint(hint))),
            )
    }

    /// The first row leads to the folder above. Files dropped on it go there.
    fn render_up_row(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let row = div()
            .id("up-row")
            .aria_label("..")
            .w_full()
            .flex()
            .items_center()
            .gap(px(5.0))
            .h(ROW)
            .px(px(6.0))
            .border_1()
            .border_color(hsla(0.0, 0.0, 0.0, 0.0))
            .hover(|style| style.bg(HOVER))
            .child(art(Art::Up, 16.0))
            .child("..")
            .on_click(cx.listener(|this, event: &gpui_kit::ClickEvent, window, cx| {
                cx.stop_propagation();
                this.focus.focus(window, cx);
                if event.click_count() == 2 {
                    this.go_up(window, cx);
                }
            }));
        match self.place_above() {
            Some(place) => self.drop_target(row, place, cx),
            None => row,
        }
    }

    /// Lets files from Explorer and rows of the list be dropped on an element.
    fn drop_target(
        &self,
        element: Stateful<Div>,
        place: Place,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let app = cx.weak_entity();
        element
            .can_drop({
                let place = place.clone();
                move |dragged, _, cx| {
                    let Some(app) = app.upgrade() else { return false };
                    let app = app.read(cx);
                    !app.is_busy(cx) && (!dragged.is::<DraggedRow>() || app.accepts_rows(&place))
                }
            })
            .drag_over::<DraggedRow>(|style, _, _, _| style.bg(MARK).border_color(ACCENT))
            .drag_over::<ExternalPaths>(|style, _, _, _| style.bg(MARK).border_color(ACCENT))
            .on_drop(cx.listener({
                let place = place.clone();
                move |this, _: &DraggedRow, window, cx| this.drop_rows(place.clone(), window, cx)
            }))
            .on_drop(cx.listener(move |this, files: &ExternalPaths, window, cx| {
                if this.dialog.is_none() {
                    this.drop_files(files.paths().to_vec(), place.clone(), window, cx);
                }
            }))
    }

    fn render_row(
        &self,
        row: usize,
        columns: &[ColumnLook],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let lang = self.lang;
        let id = self.rows[row];
        let node = self.tree.node(id);
        let marked = self.selection.contains(id);
        let active = self.focus.is_focused(window);
        let cursor = self.selection.cursor == Some(row) && active;
        // Search results may come from any folder, so they show where they are.
        let place = (node.parent != self.dir).then(|| self.tree.path(node.parent));

        let cells = columns.iter().map(|look| {
            let cell = div()
                .flex_none()
                .w(px(look.width))
                .px(px(6.0))
                .truncate()
                .when(look.right, |this| this.text_right());
            match look.column {
                Column::Size => cell.children(node.size.map(|size| lang.number(size))),
                Column::Packed => cell.children(node.packed.map(|size| lang.number(size))),
                Column::Modified => cell.children(node.modified.as_ref().map(|time| lang.date(time))),
                Column::Ratio => cell.children(node.ratio().map(|ratio| format!("{ratio:.0}%"))),
                Column::Type => cell.child(self.kind(node)),
                Column::Method => cell.children(node.method.clone()),
                Column::Crc => cell.children(node.crc32.map(|crc| format!("{crc:08X}"))),
                Column::Name => cell,
            }
        });

        let dragged = DraggedRow { app: cx.weak_entity(), row };
        let element = div()
            .id(("row", row))
            .role(Role::Row)
            .aria_label(node.name.clone())
            .w_full()
            .flex()
            .items_center()
            .h(ROW)
            .border_1()
            .border_color(match (marked, cursor) {
                (_, true) => MARK_EDGE,
                _ => hsla(0.0, 0.0, 0.0, 0.0),
            })
            .map(|this| match (marked, active) {
                (true, true) => this.bg(MARK),
                (true, false) => this.bg(LINE),
                _ => this.hover(|style| style.bg(HOVER)),
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(5.0))
                    .px(px(6.0))
                    .child(art(row_art(node), 16.0))
                    .child(div().truncate().child(node.name.clone()))
                    .when(node.encrypted, |this| {
                        this.child(icon(IconName::Lock).size(px(11.0)).text_color(FAINT))
                    })
                    .children(place.map(|place| {
                        div().flex_1().min_w_0().truncate().text_color(FAINT).child(place)
                    })),
            )
            .children(cells)
            .on_click(cx.listener(move |this, event, window, cx| {
                cx.stop_propagation();
                this.click_row(row, event, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.focus.focus(window, cx);
                    this.take_row(row, cx);
                    this.menu = Some(Menu::Row(event.position));
                    cx.notify();
                }),
            )
            .on_drag(dragged, |dragged, _, _, cx| drag::begin(dragged, cx))
            .external_drag_payload(|dragged: &DraggedRow, _, cx| drag::payload(dragged, cx));
        match self.place_of(id) {
            Some(place) => self.drop_target(element, place, cx),
            None => element,
        }
    }

    pub fn kind(&self, node: &Node) -> SharedString {
        let lang = self.lang;
        if node.is_dir {
            return lang.tr("Folder").into();
        }
        let path = Path::new(node.name.as_ref());
        if let Ok(format) = detect_by_extension(path) {
            return lang.trf("{} archive", &[format.label()]).into();
        }
        match path.extension() {
            Some(extension) => {
                lang.trf("{} file", &[&extension.to_string_lossy().to_uppercase()]).into()
            }
            None => lang.tr("File").into(),
        }
    }

    /// "Selected: 3 (1.2 MB)". The size of a folder on the disk is not known.
    pub fn selected_text(&self) -> String {
        let count = self.lang.number(self.selection.count as u64);
        let sizes = self.selected().into_iter().map(|id| self.tree.node(id).size);
        match sizes.sum::<Option<u64>>() {
            Some(size) => self.lang.trf("Selected: {} ({})", &[&count, &self.lang.bytes(size)]),
            None => self.lang.trf("Selected: {}", &[&count]),
        }
    }

    fn render_status(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let left = match (&self.opened, self.selection.count) {
            (_, 1..) => self.selected_text(),
            (Some(opened), _) => {
                let info = &opened.info;
                lang.trf(
                    "{} archive, {} unpacked, {} packed",
                    &[info.format.label(), &lang.bytes(info.unpacked), &lang.bytes(info.packed)],
                )
            }
            (None, _) => String::new(),
        };
        let folders = self.rows.iter().filter(|&&id| self.tree.node(id).is_dir).count() as u64;
        let files = self.rows.len() as u64 - folders;
        let bytes: u64 = self.rows.iter().filter_map(|&id| self.tree.node(id).size).sum();
        let total = lang.trf(
            "Total: {}, {}, {}",
            &[&lang.folders(folders), &lang.files(files), &lang.bytes(bytes)],
        );
        let update = match &self.update {
            UpdateState::Available(update) => Some(
                div()
                    .id("update")
                    .flex_none()
                    .px(px(8.0))
                    .text_color(ACCENT)
                    .hover(|style| style.underline())
                    .child(lang.trf("Version {} is available", &[&update.version]))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.show_dialog(crate::app::Dialog::About, window, cx);
                    })),
            ),
            _ => None,
        };
        let cell = || div().flex().items_center().h_full().px(px(8.0)).min_w_0();
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(23.0))
            .text_color(SOFT)
            .child(cell().w(relative(0.5)).child(div().truncate().child(left)))
            .child(div().w(px(1.0)).h(px(15.0)).bg(LINE))
            .child(cell().flex_1().child(div().truncate().child(total)))
            .children(update)
    }

    // ---- Things on top ----

    /// The buttons for a job in its present state.
    fn job_buttons(&self, cx: &mut Context<Self>) -> Vec<Button> {
        let lang = self.lang;
        let Some(active) = &self.active else { return Vec::new() };
        let job = active.job.read(cx);
        let mut buttons = Vec::new();
        let close = |cx: &mut Context<Self>| {
            Button::new("close-job", lang.tr("Close")).on_click(cx.listener(|this, _, window, cx| {
                this.close_job(window, cx);
            }))
        };
        match &job.state {
            JobState::Running => {
                if active.dialog && !self.compact {
                    buttons.push(Button::new("background", lang.tr("In background")).on_click(
                        cx.listener(|this, _, _, cx| {
                            if let Some(active) = &mut this.active {
                                active.dialog = false;
                            }
                            cx.notify();
                        }),
                    ));
                }
                let pause = if job.is_paused() { lang.tr("Resume") } else { lang.tr("Pause") };
                let can_pause = job.can_pause();
                buttons.push(Button::new("pause", pause).disabled(!can_pause).on_click(
                    cx.listener(|this, _, _, cx| {
                        if let Some(active) = &this.active {
                            active.job.read(cx).toggle_pause();
                            cx.notify();
                        }
                    }),
                ));
                buttons.push(Button::new("cancel-job", lang.tr("Cancel")).on_click(cx.listener(
                    |this, _, _, cx| {
                        if let Some(active) = &this.active {
                            active.job.read(cx).cancel();
                            cx.notify();
                        }
                    },
                )));
            }
            JobState::Done(report) => {
                let output = report.output.clone();
                let task = job.task.clone();
                if let Work::Create { .. } = task.work
                    && !self.compact
                {
                    let path = output.clone();
                    buttons.push(Button::new("open-result", lang.tr("Open")).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.active = None;
                            this.go(Place::archive(&path), window, cx);
                        },
                    )));
                }
                if let Work::Create { .. } | Work::Extract(_) = task.work {
                    buttons.push(Button::new("open-folder", lang.tr("Open folder")).on_click(
                        cx.listener(move |this, _, window, cx| {
                            crate::app::show_result(&task, &output, cx);
                            this.close_job(window, cx);
                        }),
                    ));
                }
                if self.compact {
                    buttons.push(close(cx).primary());
                }
            }
            JobState::Failed(error) => {
                if let sunduk_core::SundukError::AlreadyExists(_) = error {
                    let task = job.task.clone();
                    buttons.push(Button::new("replace-files", lang.tr("Replace")).primary().on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.start(task.clone().replacing_files(), window, cx);
                        }),
                    ));
                }
                if self.compact {
                    buttons.push(close(cx));
                }
            }
        }
        buttons
    }

    fn close_job(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.active = None;
        if self.compact {
            window.remove_window();
        }
        cx.notify();
    }

    fn render_job(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let buttons = self.job_buttons(cx);
        let active = self.active.as_ref()?;
        let lang = self.lang;
        let running = active.job.read(cx).is_running();
        if running && active.dialog {
            let hide = icon_button("hide-job", IconName::X, lang.tr("In background"), true, cx.listener(
                |this, _, _, cx| {
                    if let Some(active) = &mut this.active {
                        active.dialog = false;
                    }
                    cx.notify();
                },
            ));
            let dialog = job_dialog(active.job.read(cx), lang, buttons, hide);
            return Some(backdrop(framed(dialog)).into_any_element());
        }
        if running {
            // Quick operations never get here; long ones were sent to the background.
            active.job.read(cx).progress()?;
        }
        let close = (!running).then(|| {
            icon_button("close-card", IconName::X, lang.tr("Close"), true, cx.listener(
                |this, _, window, cx| this.close_job(window, cx),
            ))
        });
        let buttons = buttons.into_iter().map(Button::no_focus).collect();
        let card = job_card(active.job.read(cx), lang, buttons, close);
        Some(div().absolute().right(px(16.0)).bottom(px(36.0)).child(card).into_any_element())
    }

    // ---- Small windows ----

    /// What fills a small window, and how big it has to be.
    fn render_small(&self, window: &Window, cx: &mut Context<Self>) -> Option<(Stateful<Div>, Size<Pixels>)> {
        if let Some(dialog) = &self.dialog {
            let height = dialog.height();
            let content = self.render_dialog(window, cx)?;
            return Some((content, size(px(crate::dialogs::WIDTH), px(height))));
        }
        let buttons = self.job_buttons(cx);
        let active = self.active.as_ref()?;
        let lang = self.lang;
        let running = active.job.read(cx).is_running();
        let close = icon_button("close-dialog", IconName::X, lang.tr("Close"), true, cx.listener(
            |this, _, window, cx| {
                // Closing the window drops the job, which cancels it.
                this.close_job(window, cx);
            },
        ));
        let job = active.job.read(cx);
        // The bar stays for the moment before the window closes by itself.
        let test = matches!(job.task.work, Work::Test { .. });
        let failed = matches!(job.state, JobState::Failed(_));
        if running || !(test || failed || job.task.after.email) {
            return Some((job_dialog(job, lang, buttons, close), size(px(440.0), px(278.0))));
        }
        Some((job_message(job, lang, buttons, close), size(px(440.0), px(172.0))))
    }

    fn render_compact(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let content = self.render_small(window, cx);
        if let Some((_, size)) = &content
            && self.compact_size != Some(*size)
        {
            self.compact_size = Some(*size);
            let size = *size;
            // The size of a window cannot change while it is being drawn.
            window.on_next_frame(move |window, _| window.resize(size));
        }
        let content = content.map(|(content, _)| content.size_full().max_w_full().max_h_full());
        self.with_dialog_keys(div().size_full().border_1().border_color(EDGE).children(content), cx)
    }

    /// Enter presses the main button of a dialog.
    fn with_dialog_keys(&self, element: Div, cx: &mut Context<Self>) -> Div {
        element.key_context("Dialog").on_key_down(cx.listener(
            |this, event: &gpui_kit::KeyDownEvent, window, cx| {
                // Only when no button of the dialog has the keyboard.
                if event.keystroke.key == "enter" && this.dialog_focus.is_focused(window) {
                    this.confirm(window, cx);
                }
            },
        ))
    }

    fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let dialog = self.render_dialog(window, cx).map(|content| {
            self.with_dialog_keys(backdrop(framed(content)), cx)
        });
        let preview = self.preview.as_ref().map(|preview| self.render_preview(preview, cx));
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, window, cx| this.go_back(window, cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _, window, cx| this.go_forward(window, cx)),
            )
            .child(self.render_title_bar())
            .child(self.render_menu_bar(cx))
            .child(self.render_toolbar(cx))
            .child(self.render_path_bar(window, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(4.0))
                    .px(px(6.0))
                    .child(self.render_list(window, cx))
                    .children(preview),
            )
            .child(self.render_status(cx))
            .children(self.render_job(cx))
            .children(dialog)
            .children(self.render_row_menu(cx))
            .children(self.notice.clone().map(notice))
    }
}

impl Render for Sunduk {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let context = if !self.compact && self.dialog.is_none() && self.focus.is_focused(window) {
            "Sunduk Browse"
        } else {
            "Sunduk"
        };
        let content = if self.compact {
            self.render_compact(window, cx)
        } else {
            self.render_main(window, cx)
        };
        let root = Self::with_actions(div(), cx)
            .key_context(context)
            .track_focus(&self.focus)
            .group("window")
            .size_full()
            .bg(FACE)
            .text_color(INK)
            .text_size(px(12.0))
            .line_height(px(16.0))
            .font_family("Segoe UI")
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.dropped(paths.paths(), window, cx);
            }));
        root.child(content)
    }
}

/// A dialog inside the main window has a frame of its own.
fn framed(dialog: Stateful<Div>) -> Stateful<Div> {
    dialog.border_1().border_color(EDGE).shadow(shadow())
}

/// Appears while files from Explorer are held over the window. The rows stay visible, because
/// folders among them take files too.
fn drop_hint(text: String) -> Div {
    div()
        .absolute()
        .inset_0()
        .invisible()
        .group_drag_over::<ExternalPaths>("window", |style| style.visible())
        .border_2()
        .border_color(ACCENT)
        .flex()
        .items_end()
        .justify_center()
        .pb(px(12.0))
        .child(
            div()
                .px(px(12.0))
                .py(px(5.0))
                .rounded(px(3.0))
                .bg(ACCENT)
                .text_color(PAPER)
                .shadow(shadow())
                .child(text),
        )
}

fn notice(text: SharedString) -> Div {
    div().absolute().bottom(px(36.0)).left_0().right_0().flex().justify_center().child(
        div()
            .max_w(px(560.0))
            .px(px(12.0))
            .py(px(7.0))
            .rounded(px(3.0))
            .bg(hsla(0.15, 1.0, 0.94, 1.0))
            .border_1()
            .border_color(EDGE)
            .shadow(shadow())
            .child(text),
    )
}

fn row_art(node: &Node) -> Art {
    if node.is_dir {
        return Art::Folder;
    }
    if detect_by_extension(Path::new(node.name.as_ref())).is_ok() {
        return Art::Archive;
    }
    match node.extension().unwrap_or_default().as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "svg" | "avif" | "tif" | "tiff" => {
            Art::Image
        }
        "mp3" | "flac" | "wav" | "ogg" | "m4a" | "aac" | "opus" => Art::Audio,
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "wmv" => Art::Video,
        "txt" | "md" | "pdf" | "doc" | "docx" | "rtf" | "log" | "ini" | "csv" => Art::Text,
        "rs" | "js" | "ts" | "py" | "c" | "cpp" | "h" | "cs" | "java" | "go" | "html" | "css"
        | "json" | "toml" | "yaml" | "yml" | "xml" | "sh" | "bat" | "ps1" => Art::Code,
        "exe" | "msi" | "dll" | "com" | "scr" => Art::App,
        _ => Art::File,
    }
}

/// Minimize, maximize and close. Windows handles the clicks itself, so its snap menu works.
fn window_buttons() -> Div {
    let button = |id: &'static str, look: IconName, area: WindowControlArea| {
        let close = id == "close-window";
        div()
            .id(id)
            .group(id)
            .flex()
            .items_center()
            .justify_center()
            .w(px(46.0))
            .h_full()
            .window_control_area(area)
            .hover(move |style| style.bg(if close { hsla(0.99, 0.8, 0.46, 1.0) } else { LINE }))
            .child(
                icon(look)
                    .size(px(if id == "maximize" { 10.0 } else { 14.0 }))
                    .text_color(INK)
                    .when(close, |this| this.group_hover(id, |style| style.text_color(PAPER))),
            )
    };
    div()
        .flex()
        .flex_none()
        .h_full()
        .child(button("minimize", IconName::Minus, WindowControlArea::Min))
        .child(button("maximize", IconName::Square, WindowControlArea::Max))
        .child(button("close-window", IconName::X, WindowControlArea::Close))
}
