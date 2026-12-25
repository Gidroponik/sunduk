//! Menus: what is in them and how they look.

use crate::app::{Dialog, Place, Sunduk};
use crate::art::{Art, art};
use crate::dialogs::PasswordFor;
use crate::i18n::Language;
use crate::sysops;
use crate::ui::{EDGE, FAINT, HOVER, INK, LINE, MARK, PAPER, icon, shadow};
use crate::updater;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Div, MouseButton, Pixels, Point, Role, SharedString, Stateful, Window, anchored, deferred,
    div, px,
};
use sunduk_core::{ExtractTarget, archive_folder_stem, archive_stem};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Menu {
    /// The right-click menu at this point.
    Row(Point<Pixels>),
    /// One of the menus in the bar, by number.
    Bar(usize),
    /// Under the path: folders, drives and archives to go to.
    Places,
    /// A drop-down list in a dialog, by name.
    Choice(&'static str),
}

type Action = Box<dyn Fn(&mut Sunduk, &mut Window, &mut Context<Sunduk>)>;

pub struct Item {
    /// Empty for a line between groups.
    label: SharedString,
    keys: &'static str,
    art: Option<Art>,
    enabled: bool,
    checked: bool,
    action: Option<Action>,
}

impl Item {
    pub fn new(
        label: impl Into<SharedString>,
        action: impl Fn(&mut Sunduk, &mut Window, &mut Context<Sunduk>) + 'static,
    ) -> Self {
        let label = label.into();
        Self { label, action: Some(Box::new(action)), ..Self::line() }
    }

    pub fn line() -> Self {
        Self {
            label: "".into(),
            keys: "",
            art: None,
            enabled: true,
            checked: false,
            action: None,
        }
    }

    pub fn art(self, art: Art) -> Self {
        Self { art: Some(art), ..self }
    }

    pub fn keys(self, keys: &'static str) -> Self {
        Self { keys, ..self }
    }

    pub fn enabled(self, enabled: bool) -> Self {
        Self { enabled, ..self }
    }

    pub fn checked(self, checked: bool) -> Self {
        Self { checked, ..self }
    }
}

pub fn render_items(items: Vec<Item>, cx: &mut Context<Sunduk>) -> Stateful<Div> {
    let rows = items.into_iter().map(|item| {
        let Some(action) = item.action else {
            return div().h(px(1.0)).my(px(3.0)).ml(px(30.0)).bg(LINE).into_any_element();
        };
        let mark = match (item.checked, item.art) {
            (true, _) => icon(IconName::Check).text_color(INK).into_any_element(),
            (false, Some(picture)) => art(picture, 16.0).into_any_element(),
            (false, None) => div().into_any_element(),
        };
        div()
            .id(item.label.clone())
            .role(Role::MenuItem)
            .aria_label(item.label.clone())
            .flex()
            .flex_none()
            .items_center()
            .h(px(23.0))
            .pr(px(12.0))
            .rounded(px(2.0))
            .child(div().flex().flex_none().justify_center().w(px(28.0)).child(mark))
            .child(div().flex_1().min_w_0().truncate().child(item.label))
            .when(!item.keys.is_empty(), |this| {
                this.child(div().flex_none().pl(px(24.0)).text_color(FAINT).child(item.keys))
            })
            .map(|this| {
                if !item.enabled {
                    return this.text_color(FAINT).opacity(0.7);
                }
                this.hover(|style| style.bg(MARK)).on_click(cx.listener(
                    move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.menu = None;
                        action(this, window, cx);
                        cx.notify();
                    },
                ))
            })
            .test_support()
            .into_any_element()
    });
    div()
        .id("menu")
        .occlude()
        .flex()
        .flex_col()
        .p(px(3.0))
        .bg(PAPER)
        .text_color(INK)
        .border_1()
        .border_color(EDGE)
        .shadow(shadow())
        .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_menu(cx)))
        .children(rows)
}

/// Puts a menu below the element that this becomes a child of.
pub fn below(menu: impl IntoElement) -> AnyElement {
    let menu = anchored().snap_to_window_with_margin(px(4.0)).child(menu);
    div().absolute().left_0().top_full().child(deferred(menu).with_priority(2)).into_any_element()
}

impl Sunduk {
    /// The titles in the menu bar.
    fn bar_titles(lang: Language) -> [&'static str; 5] {
        [
            lang.tr("File"),
            lang.tr("Commands"),
            lang.tr("Favorites"),
            lang.tr("Options"),
            lang.tr("Help"),
        ]
    }

    pub fn render_menu_bar(&self, cx: &mut Context<Self>) -> Div {
        let titles = Self::bar_titles(self.lang).into_iter().enumerate().map(|(index, title)| {
            let menu = Menu::Bar(index);
            let open = self.menu == Some(menu);
            div()
                .id(("bar", index))
                .role(Role::MenuItem)
                .aria_label(title)
                .relative()
                .flex()
                .items_center()
                .h_full()
                .px(px(9.0))
                .rounded(px(2.0))
                .when(open, |this| this.bg(MARK))
                .hover(|style| style.bg(if open { MARK } else { HOVER }))
                .child(title)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| this.toggle_menu(menu, cx)),
                )
                // With one menu open, the pointer alone goes through the others.
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    if *over && matches!(this.menu, Some(Menu::Bar(open)) if open != index) {
                        this.menu = Some(menu);
                        cx.notify();
                    }
                }))
                .test_support()
                .when(open, |this| {
                    let items = self.bar_items(index);
                    this.child(below(render_items(items, cx).min_w(px(230.0)).max_w(px(420.0))))
                })
        });
        div().flex().flex_none().h(px(23.0)).px(px(4.0)).children(titles.collect::<Vec<_>>())
    }

    fn bar_items(&self, index: usize) -> Vec<Item> {
        let lang = self.lang;
        let inside = self.opened.is_some();
        match index {
            0 => {
                let mut items = vec![
                    Item::new(lang.tr("Open archive..."), |this, window, cx| {
                        this.pick_archive(window, cx);
                    })
                    .art(Art::Open)
                    .keys("Ctrl+O"),
                    Item::new(lang.tr("New archive..."), |this, window, cx| {
                        this.new_archive(this.selected_on_disk(), false, window, cx);
                    })
                    .art(Art::Add)
                    .keys("Ctrl+N"),
                    Item::new(lang.tr("New folder..."), |this, window, cx| {
                        this.ask_name(true, window, cx);
                    })
                    .art(Art::Folder)
                    .enabled(!inside),
                    Item::line(),
                    Item::new(lang.tr("Set password..."), |this, window, cx| {
                        this.ask_password(PasswordFor::Keep, false, window, cx);
                    })
                    .art(Art::Key)
                    .keys("Ctrl+P")
                    .enabled(inside),
                    Item::new(lang.tr("Copy path"), |this, _, cx| this.copy_path(cx))
                        .keys("Ctrl+C"),
                    Item::new(lang.tr("Select all"), |this, _, cx| this.select_all(cx))
                        .keys("Ctrl+A"),
                ];
                if !self.settings.recent.is_empty() {
                    items.push(Item::line());
                    items.extend(self.settings.recent.iter().map(|path| go_to(path, Art::Archive)));
                }
                items.push(Item::line());
                items.push(Item::new(lang.tr("Exit"), |_, window, _| window.remove_window()));
                items
            }
            1 => self.command_items(),
            2 => {
                let (Place::Disk(here) | Place::Archive { path: here, .. }) = &self.place;
                let known = self.settings.favorites.contains(here);
                let label = if known {
                    lang.tr("Remove from favorites")
                } else {
                    lang.tr("Add to favorites")
                };
                let here = here.clone();
                let mut items = vec![
                    Item::new(label, move |this, _, _| this.settings.toggle_favorite(&here))
                        .art(Art::Star),
                ];
                if !self.settings.favorites.is_empty() {
                    items.push(Item::line());
                }
                items.extend(self.settings.favorites.iter().map(|path| {
                    let archive = sunduk_core::detect_by_extension(path).is_ok();
                    go_to(path, if archive { Art::Archive } else { Art::Folder })
                }));
                items
            }
            3 => {
                let mut items = vec![
                    Item::new(lang.tr("Settings..."), |this, window, cx| {
                        this.show_dialog(Dialog::Settings, window, cx);
                    })
                    .keys("Ctrl+S"),
                    Item::line(),
                    Item::new(lang.tr("Viewer pane"), |this, _, cx| this.toggle_preview(cx))
                        .checked(self.preview.is_some())
                        .keys("Space"),
                    Item::new(lang.tr("Flat folders view"), |this, _, cx| this.toggle_flat(cx))
                        .checked(self.flat)
                        .enabled(inside)
                        .keys("Ctrl+H"),
                    Item::line(),
                ];
                items.extend(Language::ALL.map(|language| {
                    Item::new(language.label(), move |this, window, cx| {
                        this.set_language(language, window, cx);
                    })
                    .checked(language == lang)
                }));
                items
            }
            _ => {
                let mut items = Vec::new();
                if let Some(repository) = updater::REPOSITORY {
                    items.extend([
                        Item::new(lang.tr("Check for updates"), |this, window, cx| {
                            this.show_dialog(Dialog::About, window, cx);
                            this.check_updates(cx);
                        }),
                        Item::new(lang.tr("Page on GitHub"), move |_, _, cx| {
                            cx.open_url(&updater::home_page(repository));
                        }),
                        Item::line(),
                    ]);
                }
                let about = Item::new(lang.tr("About Sunduk"), |this, window, cx| {
                    this.show_dialog(Dialog::About, window, cx);
                });
                items.push(about.art(Art::Info));
                items
            }
        }
    }

    fn command_items(&self) -> Vec<Item> {
        let lang = self.lang;
        let inside = self.opened.is_some();
        let marked = self.selection.count > 0;
        let archive = self.archive_at_hand().is_some();
        let mut items = vec![
            Item::new(
                if inside { lang.tr("Add files to archive...") } else { lang.tr("Add to archive...") },
                |this, window, cx| this.add(window, cx),
            )
            .art(Art::Add)
            .keys("Alt+A"),
        ];
        if inside {
            items.push(
                Item::new(lang.tr("Add folder to archive..."), |this, window, cx| {
                    this.add_to_opened(true, window, cx);
                })
                .art(Art::Folder),
            );
        }
        items.extend([
            Item::new(lang.tr("Extract files..."), |this, window, cx| {
                this.extract_dialog(window, cx);
            })
            .art(Art::Extract)
            .keys("Alt+E")
            .enabled(archive),
            Item::new(lang.tr("Extract without questions"), |this, window, cx| {
                this.extract_smart(window, cx);
            })
            .keys("Alt+W")
            .enabled(archive),
            Item::new(lang.tr("Test archive"), |this, window, cx| this.test(window, cx))
                .art(Art::Test)
                .keys("Alt+T")
                .enabled(archive),
            Item::line(),
            Item::new(lang.tr("View file"), |this, _, cx| this.toggle_preview(cx))
                .art(Art::View)
                .keys("Space"),
            Item::new(lang.tr("Delete"), |this, window, cx| this.delete_selected(window, cx))
                .art(Art::Delete)
                .keys("Del")
                .enabled(marked),
            Item::new(lang.tr("Rename..."), |this, window, cx| this.ask_name(false, window, cx))
                .keys("F2")
                .enabled(!inside && self.selection.count == 1),
            Item::line(),
            Item::new(lang.tr("Find files"), |this, window, cx| this.find(window, cx))
                .art(Art::Find)
                .keys("F3"),
            Item::new(
                if inside { lang.tr("Archive information") } else { lang.tr("Properties") },
                |this, window, cx| this.info(window, cx),
            )
            .art(Art::Info)
            .keys("Alt+I"),
            Item::new(lang.tr("Refresh"), |this, window, cx| this.refresh(window, cx)).keys("F5"),
        ]);
        items
    }

    /// The items of the right-click menu, like those that the program adds to Explorer.
    fn row_items(&self, cx: &Context<Self>) -> Vec<Item> {
        let lang = self.lang;
        let inside = self.opened.is_some();
        let busy = self.is_busy(cx);
        let single = self.single();
        let single_node = single.map(|id| self.tree.node(id));
        let is_dir = single_node.is_some_and(|node| node.is_dir);
        let mut items = Vec::new();

        if single.is_some() {
            items.push(
                Item::new(lang.tr("Open"), |this, window, cx| this.activate(window, cx))
                    .art(if is_dir { Art::Folder } else { Art::Open })
                    .keys("Enter"),
            );
            if inside && !is_dir {
                items.push(
                    Item::new(lang.tr("View file"), |this, _, cx| {
                        if this.preview.is_none() {
                            this.toggle_preview(cx);
                        }
                    })
                    .art(Art::View)
                    .keys("Space"),
                );
            }
        }
        if let Some(archive) = self.archive_at_hand() {
            let folder = archive_folder_stem(&archive);
            items.extend([
                Item::line(),
                Item::new(lang.tr("Extract files..."), |this, window, cx| {
                    this.extract_dialog(window, cx);
                })
                .art(Art::Extract)
                .keys("Alt+E")
                .enabled(!busy),
                Item::new(lang.tr("Extract here"), |this, window, cx| {
                    this.extract(ExtractTarget::Here, window, cx);
                })
                .art(Art::Extract)
                .enabled(!busy),
                Item::new(lang.trf("Extract to \"{}\\\"", &[&folder]), |this, window, cx| {
                    this.extract(ExtractTarget::ToFolder, window, cx);
                })
                .art(Art::Extract)
                .enabled(!busy),
                Item::new(lang.tr("Test archive"), |this, window, cx| this.test(window, cx))
                    .art(Art::Test)
                    .keys("Alt+T")
                    .enabled(!busy),
            ]);
        }
        if !inside {
            items.push(Item::line());
            items.extend(self.compress_items(busy));
        }
        items.push(Item::line());
        if inside {
            items.push(
                Item::new(lang.tr("Add files to archive..."), |this, window, cx| {
                    this.add(window, cx);
                })
                .art(Art::Add)
                .keys("Alt+A")
                .enabled(!busy),
            );
        } else {
            items.push(Item::new(lang.tr("Show in Explorer"), |this, _, cx| {
                if let Some(path) = this.selected_on_disk().first() {
                    cx.reveal_path(path);
                }
            }));
        }
        items.push(Item::new(lang.tr("Copy path"), |this, _, cx| this.copy_path(cx)).keys("Ctrl+C"));
        if !inside {
            items.push(
                Item::new(lang.tr("Rename..."), |this, window, cx| this.ask_name(false, window, cx))
                    .keys("F2")
                    .enabled(single.is_some()),
            );
        }
        items.push(
            Item::new(lang.tr("Delete"), |this, window, cx| this.delete_selected(window, cx))
                .art(Art::Delete)
                .keys("Del")
                .enabled(!busy),
        );
        if !inside {
            items.push(Item::new(lang.tr("Properties"), |this, _, _| {
                if let Some(path) = this.selected_on_disk().first() {
                    sysops::show_properties(path);
                }
            }));
        }
        if matches!(items.first(), Some(item) if item.action.is_none()) {
            items.remove(0);
        }
        items
    }

    fn compress_items(&self, busy: bool) -> Vec<Item> {
        let lang = self.lang;
        let stem = archive_stem(&self.selected_on_disk());
        let mut items = vec![
            Item::new(lang.tr("Add to archive..."), |this, window, cx| {
                this.new_archive(this.selected_on_disk(), false, window, cx);
            })
            .art(Art::Add)
            .keys("Alt+A")
            .enabled(!busy),
        ];
        let rar = self.rar_exe().is_some().then_some("rar");
        for extension in rar.into_iter().chain(["zip", "7z"]) {
            let label = lang.trf("Add to \"{}\"", &[&format!("{stem}.{extension}")]);
            items.push(
                Item::new(label, move |this, window, cx| {
                    this.quick_create(extension, false, window, cx);
                })
                .art(Art::Archive)
                .enabled(!busy),
            );
        }
        let mailed = rar.unwrap_or("zip");
        let label = lang.trf("Compress to \"{}\" and email", &[&format!("{stem}.{mailed}")]);
        items.extend([
            Item::new(lang.tr("Compress and email..."), |this, window, cx| {
                this.new_archive(this.selected_on_disk(), true, window, cx);
            })
            .art(Art::Mail)
            .enabled(!busy),
            Item::new(label, |this, window, cx| this.quick_create(mailed, true, window, cx))
                .art(Art::Mail)
                .enabled(!busy),
        ]);
        items
    }

    /// Folders and archives to go to, for the list under the path.
    pub fn place_items(&self) -> Vec<Item> {
        let lang = self.lang;
        let places = &self.places;
        let known = [
            (&places.desktop, lang.tr("Desktop"), Art::Desktop),
            (&places.documents, lang.tr("Documents"), Art::Folder),
            (&places.downloads, lang.tr("Downloads"), Art::Downloads),
            (&places.home, lang.tr("Home"), Art::Home),
        ];
        let mut items: Vec<_> = known
            .into_iter()
            .filter_map(|(path, name, art)| {
                let place = Place::Disk(path.clone()?);
                Some(Item::new(name, move |this, window, cx| this.go(place.clone(), window, cx)).art(art))
            })
            .collect();
        items.push(Item::line());
        items.extend(places.drives.iter().map(|drive| go_to(drive, Art::Drive)));
        if !self.settings.recent.is_empty() {
            items.push(Item::line());
            items.extend(self.settings.recent.iter().take(6).map(|path| go_to(path, Art::Archive)));
        }
        items
    }

    pub fn render_row_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(Menu::Row(at)) = self.menu else { return None };
        let menu = render_items(self.row_items(cx), cx).min_w(px(250.0)).max_w(px(420.0));
        let menu = anchored().position(at).snap_to_window_with_margin(px(4.0)).child(menu);
        Some(deferred(menu).with_priority(1).into_any_element())
    }
}

fn go_to(path: &std::path::Path, art: Art) -> Item {
    let path: PathBuf = path.to_path_buf();
    Item::new(path.to_string_lossy().into_owned(), move |this, window, cx| {
        let place = if path.is_dir() { Place::Disk(path.clone()) } else { Place::archive(&path) };
        this.go(place, window, cx);
    })
    .art(art)
}
