//! Dialogs: a new archive, extraction, a password, small questions and the settings.

use crate::app::{Dialog, Place, Sunduk, UpdateState};
use crate::art::{Art, art};
use crate::disk::free_path;
use crate::file_types;
use crate::i18n::Language;
use crate::job::{After, Task, Work, describe};
use crate::menu::{Item, Menu, below, render_items};
use crate::ui::{
    ACCENT, Button, EDGE, FAINT, HOVER, LINE, PAPER, SOFT, check, dialog, dialog_body, fact,
    field_frame, footer, group, group_body, icon, icon_button, labelled, radio, row, tab,
    text_field, tip, warning_line,
};
use crate::updater;
use crate::winrar::{self, RarExtras};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, Entity, Focusable as _, FontWeight, MouseButton,
    PathPromptOptions, Role, SharedString, Stateful, Subscription, Window, div, px,
};
use sunduk_core::{
    ArchiveFormat, CompressionLevel, CreateOptions, ExtractOptions, ExtractTarget,
    archive_folder_stem, archive_stem, detect_by_extension, resolve_extract_destination,
};
use std::path::{Path, PathBuf};

pub const WIDTH: f32 = 500.0;

const FORMATS: [ArchiveFormat; 6] = [
    ArchiveFormat::Zip,
    ArchiveFormat::SevenZ,
    ArchiveFormat::Rar,
    ArchiveFormat::Tar,
    ArchiveFormat::TarGz,
    ArchiveFormat::TarZst,
];

#[derive(Clone, Copy, PartialEq)]
enum Page {
    General,
    Advanced,
    Files,
}

pub struct CreateForm {
    page: Page,
    inputs: Vec<PathBuf>,
    format: ArchiveFormat,
    level: CompressionLevel,
    threads: usize,
    /// The name of the archive or its full path; for many of them, their folder.
    output: Entity<InputState>,
    /// Where an archive goes that has only a name.
    folder: PathBuf,
    password: Entity<InputState>,
    /// Megabytes in one volume.
    volume: Entity<InputState>,
    show_password: bool,
    extras: RarExtras,
    after: After,
    /// Every file gets an archive of its own.
    separate: bool,
    /// The user typed or picked the path, so it is no longer changed for them.
    own_output: bool,
    /// The path the user was warned about.
    replace: Option<PathBuf>,
    error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl CreateForm {
    pub fn add_inputs(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            if !self.inputs.contains(&path) {
                self.inputs.push(path);
            }
        }
    }

    fn is_rar(&self) -> bool {
        self.format == ArchiveFormat::Rar
    }

    fn encrypts(&self) -> bool {
        self.format.supports_encryption() || self.is_rar()
    }

    fn extension(&self) -> &'static str {
        if self.is_rar() && self.extras.self_extracting { "exe" } else { self.format.extension() }
    }
}

pub struct ExtractForm {
    archive: PathBuf,
    entries: Vec<String>,
    /// Extract the marked entries only.
    only_selected: bool,
    /// The folder that was suggested.
    target: ExtractTarget,
    folder: Entity<InputState>,
    overwrite: bool,
    after: After,
    _subscriptions: Vec<Subscription>,
}

pub enum PasswordFor {
    Open(Place),
    Run(Task),
    /// For the preview and everything after it.
    Keep,
}

pub struct PasswordForm {
    next: PasswordFor,
    archive: PathBuf,
    wrong: bool,
    input: Entity<InputState>,
    visible: bool,
    _subscriptions: Vec<Subscription>,
}

/// A question before something happens to an archive.
pub enum ConfirmForm {
    Delete { archive: PathBuf, entries: Vec<String> },
    Add { files: Vec<PathBuf>, place: Place },
}

#[derive(Clone)]
pub enum NameFor {
    /// A new folder in this one.
    Folder(PathBuf),
    Rename(PathBuf),
}

pub struct NameForm {
    target: NameFor,
    input: Entity<InputState>,
    error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl Dialog {
    /// The height of the small window that holds only this dialog.
    pub fn height(&self) -> f32 {
        match self {
            Dialog::Create(_) => 470.0,
            Dialog::Extract(_) => 252.0,
            _ => 170.0,
        }
    }
}

fn is_focused(input: &Entity<InputState>, window: &Window, cx: &App) -> bool {
    input.read(cx).focus_handle(cx).is_focused(window)
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

/// Changes the form of a new archive when something is clicked.
fn on_create(
    cx: &mut Context<Sunduk>,
    change: impl Fn(&mut CreateForm) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |this, _: &ClickEvent, _, cx| {
        if let Some(Dialog::Create(form)) = &mut this.dialog {
            change(form);
            form.error = None;
            cx.notify();
        }
    })
}

/// The same for a change that also gives the archive another name.
fn on_create_name(
    cx: &mut Context<Sunduk>,
    change: impl Fn(&mut CreateForm) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |this, _: &ClickEvent, window, cx| {
        if let Some(Dialog::Create(form)) = &mut this.dialog {
            change(form);
            form.error = None;
            this.suggest_output(window, cx);
        }
    })
}

fn on_extract(
    cx: &mut Context<Sunduk>,
    change: impl Fn(&mut ExtractForm) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |this, _: &ClickEvent, _, cx| {
        if let Some(Dialog::Extract(form)) = &mut this.dialog {
            change(form);
            cx.notify();
        }
    })
}

impl Sunduk {
    // ---- Common ----

    pub fn show_dialog(&mut self, dialog: Dialog, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.dialog = Some(dialog);
        self.dialog_focus.focus(window, cx);
        cx.notify();
    }

    /// Enter in a field presses the main button of the dialog.
    fn watch_field(
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(input, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.confirm(window, cx),
            _ => cx.notify(),
        })
    }

    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.dialog {
            Some(Dialog::Create(_)) => self.create(window, cx),
            Some(Dialog::Extract(_)) => self.run_extract(window, cx),
            Some(Dialog::Password(_)) => self.use_password(window, cx),
            Some(Dialog::Confirm(_)) => self.agree(window, cx),
            Some(Dialog::Name(_)) => self.finish_name(window, cx),
            Some(Dialog::Info | Dialog::Settings | Dialog::About) => self.close_dialog(window, cx),
            None => {}
        }
    }

    fn cancel_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("cancel", self.lang.tr("Cancel"))
            .on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx)))
    }

    fn frame(&self, title: impl Into<SharedString>, cx: &mut Context<Self>) -> Stateful<Div> {
        let close = icon_button(
            "close-dialog",
            IconName::X,
            self.lang.tr("Close"),
            true,
            cx.listener(|this, _, window, cx| this.close_dialog(window, cx)),
        );
        // The keyboard comes back here when a control that had it goes away.
        dialog(title, px(WIDTH), close).track_focus(&self.dialog_focus)
    }

    pub fn render_dialog(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        Some(match self.dialog.as_ref()? {
            Dialog::Create(form) => self.render_create(form, window, cx),
            Dialog::Extract(form) => self.render_extract(form, window, cx),
            Dialog::Password(form) => self.render_password(form, window, cx),
            Dialog::Confirm(form) => self.render_confirm(form, cx),
            Dialog::Name(form) => self.render_name(form, window, cx),
            Dialog::Info => self.render_info(cx),
            Dialog::Settings => self.render_settings(cx),
            Dialog::About => self.render_about(cx),
        })
    }

    /// A drop-down list. `name` tells it from the others.
    fn select(
        &self,
        name: &'static str,
        shown: impl Into<SharedString>,
        items: Vec<Item>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let menu = Menu::Choice(name);
        let open = self.menu == Some(menu);
        field_frame(open, true)
            .id(name)
            .role(Role::ComboBox)
            .aria_label(name)
            .relative()
            .hover(|style| style.border_color(ACCENT))
            .child(div().flex_1().min_w_0().truncate().child(shown.into()))
            .child(icon(IconName::ChevronDown))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.toggle_menu(menu, cx)),
            )
            .test_support()
            .when(open, |this| {
                this.child(below(render_items(items, cx).min_w(px(200.0)).max_w(px(420.0))))
            })
            .into_any_element()
    }

    // ---- New archive ----

    pub fn new_archive(
        &mut self,
        inputs: Vec<PathBuf>,
        email: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy(cx) {
            return;
        }
        let output = cx.new(|cx| InputState::new(window, cx));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let volume = cx.new(|cx| InputState::new(window, cx));
        let subscriptions = vec![
            cx.subscribe_in(&output, window, |this, _, event: &InputEvent, _, _| {
                if let (InputEvent::Change, Some(Dialog::Create(form))) = (event, &mut this.dialog) {
                    form.own_output = true;
                    form.replace = None;
                }
            }),
            Self::watch_field(&output, window, cx),
            Self::watch_field(&password, window, cx),
            Self::watch_field(&volume, window, cx),
        ];
        let form = CreateForm {
            // Without files the first thing to do is to choose them.
            page: if inputs.is_empty() { Page::Files } else { Page::General },
            inputs,
            format: ArchiveFormat::Zip,
            level: CompressionLevel::Normal,
            threads: 0,
            output,
            folder: PathBuf::new(),
            password,
            volume,
            show_password: false,
            extras: RarExtras::default(),
            after: After { email, ..After::default() },
            separate: false,
            own_output: false,
            replace: None,
            error: None,
            _subscriptions: subscriptions,
        };
        self.show_dialog(Dialog::Create(form), window, cx);
        self.suggest_output(window, cx);
    }

    /// Fills in a free file name next to the first input, or fixes the extension of the user's.
    pub fn suggest_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.current_folder();
        let Some(Dialog::Create(form)) = &mut self.dialog else { return };
        let extension = form.extension();
        if !form.own_output {
            let first = form.inputs.first().and_then(|first| first.parent());
            form.folder = first.unwrap_or(&current).to_path_buf();
        }
        let path = if form.own_output && !form.separate {
            let typed = PathBuf::from(form.output.read(cx).value().trim());
            if typed.file_name().is_none() {
                return;
            }
            // A self-extracting archive may become an ordinary one again.
            let is_exe = typed.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe"));
            let stem = if is_exe {
                typed.file_stem().unwrap_or_default().to_string_lossy().into_owned()
            } else {
                archive_folder_stem(&typed)
            };
            typed.with_file_name(format!("{stem}.{extension}"))
        } else if form.separate {
            form.folder.clone()
        } else {
            let path = free_path(&form.folder, &archive_stem(&form.inputs), extension);
            path.file_name().unwrap_or_default().into()
        };
        let text = path.to_string_lossy().into_owned();
        form.output.update(cx, |input, cx| input.set_value(text, window, cx));
        form.replace = None;
        cx.notify();
    }

    fn current_folder(&self) -> PathBuf {
        match &self.place {
            Place::Disk(dir) => dir.clone(),
            Place::Archive { path, .. } => path.parent().unwrap_or(Path::new("")).to_path_buf(),
        }
    }

    fn add_inputs_with_picker(
        &mut self,
        folders: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
                    if let Some(Dialog::Create(form)) = &mut this.dialog {
                        form.add_inputs(paths);
                        this.suggest_output(window, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn pick_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Create(form)) = &self.dialog else { return };
        if form.separate {
            return self.pick_folder(window, cx);
        }
        let path = form.folder.join(form.output.read(cx).value().trim());
        let dir = path.parent().filter(|dir| dir.is_dir()).unwrap_or(&form.folder).to_path_buf();
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned());
        let picked = cx.prompt_for_new_path(&dir, name.as_deref());
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(path))) = picked.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    let Some(Dialog::Create(form)) = &mut this.dialog else { return };
                    form.own_output = true;
                    form.folder = path.parent().unwrap_or(Path::new("")).to_path_buf();
                    let name = file_name(&path);
                    form.output.update(cx, |input, cx| input.set_value(name, window, cx));
                    this.suggest_output(window, cx);
                    // The system dialog has already asked about an existing file.
                    if let Some(Dialog::Create(form)) = &mut this.dialog
                        && form.folder.join(form.output.read(cx).value().as_ref()) == path
                    {
                        form.replace = Some(path);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Lets the user choose the folder for the archives or for the extracted files.
    fn pick_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(self.lang.tr("Select").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, window, cx| {
                    let field = match &this.dialog {
                        Some(Dialog::Create(form)) => &form.output,
                        Some(Dialog::Extract(form)) => &form.folder,
                        _ => return,
                    };
                    let text = path.to_string_lossy().into_owned();
                    field.clone().update(cx, |input, cx| input.set_value(text, window, cx));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (lang, rar_exe) = (self.lang, self.rar_exe());
        let Some(Dialog::Create(form)) = &mut self.dialog else { return };
        let output = form.output.read(cx).value().trim().to_owned();
        if form.inputs.is_empty() || output.is_empty() {
            return;
        }
        let output_path = form.folder.join(output);
        let mut extras = RarExtras::default();
        if form.is_rar() {
            if rar_exe.is_none() {
                let text = lang.tr("RAR needs Rar.exe from WinRAR. Set its path in Settings.");
                form.error = Some(text.into());
                return cx.notify();
            }
            extras = form.extras.clone();
            let volume = form.volume.read(cx).value().trim().to_owned();
            if !volume.is_empty() {
                match volume.parse() {
                    Ok(size @ 1..) => extras.volume_mb = Some(size),
                    _ => {
                        form.error = Some(lang.tr("The size of a volume is a whole number.").into());
                        return cx.notify();
                    }
                }
            }
        }
        let exists = output_path.is_file() || winrar::has_volumes(&output_path, &extras);
        if !form.separate && exists && form.replace.as_ref() != Some(&output_path) {
            form.replace = Some(output_path);
            return cx.notify();
        }

        let password = form.password.read(cx).value().to_string();
        let password = Some(password).filter(|text| form.encrypts() && !text.is_empty());
        let outputs = if form.separate {
            separate_outputs(&form.inputs, &output_path, form.extension())
        } else {
            vec![(form.inputs.clone(), output_path)]
        };
        let tasks = outputs.into_iter().map(|(inputs, output_path)| {
            let options = CreateOptions {
                inputs,
                output_path,
                format: form.format,
                level: form.level,
                password: password.clone(),
                threads: form.threads,
            };
            let work =
                Work::Create { options, rar_exe: rar_exe.clone(), extras: extras.clone() };
            Task { work, after: form.after }
        });
        let tasks = tasks.collect();
        self.enqueue(tasks, window, cx);
    }

    fn render_create(
        &self,
        form: &CreateForm,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let lang = self.lang;
        let ready = !form.inputs.is_empty() && !form.output.read(cx).value().trim().is_empty();
        let replacing = form.replace.is_some();
        let heads = [
            ("page-general", lang.tr("General"), Page::General),
            ("page-advanced", lang.tr("Advanced"), Page::Advanced),
            ("page-files", lang.tr("Files"), Page::Files),
        ]
        .map(|(id, label, page)| {
            tab(id, label, form.page == page, on_create(cx, move |form| form.page = page))
        });
        let page = match form.page {
            Page::General => self.render_general(form, window, cx),
            Page::Advanced => self.render_advanced(form, cx),
            Page::Files => self.render_files(form, cx),
        };
        let warning = form.error.clone().or_else(|| {
            replacing.then(|| {
                lang.tr("This file already exists. Press the button again to replace it.").into()
            })
        });
        let label = if replacing { lang.tr("Replace") } else { "OK" };
        self.frame(lang.tr("Archive name and parameters"), cx)
            .child(
                dialog_body().child(
                    page.relative()
                        .mt(px(23.0))
                        .h(px(352.0))
                        .p(px(12.0))
                        .gap(px(10.0))
                        .border_1()
                        .border_color(EDGE)
                        // Over the frame, so that the open page and its head are one sheet.
                        .child(
                            div()
                                .absolute()
                                .left(px(-1.0))
                                .top(px(-25.0))
                                .flex()
                                .gap(px(2.0))
                                .children(heads),
                        ),
                ),
            )
            .child(
                footer()
                    .child(div().flex_1().min_w_0().children(warning.map(warning_line)))
                    .child(
                        Button::new("create", label).primary().disabled(!ready).on_click(
                            cx.listener(|this, _, window, cx| this.create(window, cx)),
                        ),
                    )
                    .child(self.cancel_button(cx)),
            )
    }

    fn render_general(&self, form: &CreateForm, window: &Window, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let rar = form.is_rar();
        let encrypts = form.encrypts();
        let output = text_field(&form.output, is_focused(&form.output, window, cx), true).flex_1();
        let output = row().child(output).child(
            Button::new("pick-output", lang.tr("Browse..."))
                .on_click(cx.listener(|this, _, window, cx| this.pick_output(window, cx))),
        );
        let whole_path = Path::new(form.output.read(cx).value().trim()).is_absolute();
        let folder = form.folder.to_string_lossy().into_owned();
        let name = if form.separate {
            labelled(lang.tr("Folder for the archives"), output)
        } else {
            labelled(lang.tr("Archive name"), output).when(!whole_path, |this| {
                this.child(
                    div()
                        .id("output-folder")
                        .truncate()
                        .text_color(SOFT)
                        .tooltip(tip(folder.clone()))
                        .child(lang.trf("In folder {}", &[&folder])),
                )
            })
        };

        let formats = FORMATS.map(|format| {
            let set = on_create_name(cx, move |form| form.format = format);
            div().w(px(98.0)).child(radio(format.label(), format.label(), form.format == format, set))
        });
        let levels = [
            (CompressionLevel::Store, lang.tr("Store")),
            (CompressionLevel::Fast, lang.tr("Fast")),
            (CompressionLevel::Normal, lang.tr("Normal")),
            (CompressionLevel::Maximum, lang.tr("Best")),
        ];
        let level = levels.iter().find(|(level, _)| *level == form.level).map_or("", |(_, name)| name);
        let items = levels.map(|(level, label)| {
            Item::new(label, move |this, _, _| {
                if let Some(Dialog::Create(form)) = &mut this.dialog {
                    form.level = level;
                }
            })
            .checked(level == form.level)
        });
        let level = self.select("level", level, items.into(), cx);
        let volume = text_field(&form.volume, rar && is_focused(&form.volume, window, cx), rar);
        let password = text_field(
            &form.password,
            encrypts && is_focused(&form.password, window, cx),
            encrypts,
        )
        .child(icon_button(
            "show-password",
            if form.show_password { IconName::EyeOff } else { IconName::Eye },
            lang.tr("Show password"),
            encrypts,
            cx.listener(|this, _, window, cx| {
                if let Some(Dialog::Create(form)) = &mut this.dialog {
                    form.show_password = !form.show_password;
                    let masked = !form.show_password;
                    form.password.update(cx, |input, cx| input.set_masked(masked, window, cx));
                    cx.notify();
                }
            }),
        ));

        let extras = &form.extras;
        let options = group_body()
            .child(check(
                "delete-source",
                lang.tr("Delete files after archiving"),
                form.after.delete_source,
                true,
                on_create(cx, |form| form.after.delete_source ^= true),
            ))
            .child(check(
                "test-after",
                lang.tr("Test archived files"),
                form.after.test,
                true,
                on_create(cx, |form| form.after.test ^= true),
            ))
            .child(check(
                "sfx",
                lang.tr("Create SFX archive"),
                rar && extras.self_extracting,
                rar,
                on_create_name(cx, |form| form.extras.self_extracting ^= true),
            ))
            .child(check(
                "solid",
                lang.tr("Create solid archive"),
                rar && extras.solid,
                rar,
                on_create(cx, |form| form.extras.solid ^= true),
            ))
            .child(check(
                "recovery",
                lang.tr("Add recovery record"),
                rar && extras.recovery,
                rar,
                on_create(cx, |form| form.extras.recovery ^= true),
            ))
            .child(check(
                "lock",
                lang.tr("Lock archive"),
                rar && extras.lock,
                rar,
                on_create(cx, |form| form.extras.lock ^= true),
            ));

        let left = div()
            .flex()
            .flex_col()
            .flex_1()
            .gap(px(10.0))
            .child(
                group(lang.tr("Archive format"), group_body().child(div().flex().flex_wrap().gap_y(px(5.0)).children(formats))),
            )
            .child(labelled(lang.tr("Compression method"), level))
            .child(labelled(lang.tr("Split to volumes, MB (RAR)"), volume));
        let right = div()
            .flex()
            .flex_col()
            .flex_1()
            .gap(px(10.0))
            .child(group(lang.tr("Archiving options"), options));
        let hint =
            if encrypts { lang.tr("Password") } else { lang.tr("This format has no encryption") };
        div()
            .flex()
            .flex_col()
            .child(name)
            .child(div().flex().gap(px(12.0)).child(left).child(right))
            .child(labelled(hint, password))
    }

    fn render_advanced(&self, form: &CreateForm, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        let label = move |count: usize| match count {
            0 => lang.tr("Automatic").to_owned(),
            _ => count.to_string(),
        };
        let counts = [0, 1, 2, 4, 6, 8, 12, 16, 24, 32, 64].into_iter();
        let items = counts.filter(|&count| count <= cores).map(|count| {
            Item::new(label(count), move |this, _, _| {
                if let Some(Dialog::Create(form)) = &mut this.dialog {
                    form.threads = count;
                }
            })
            .checked(count == form.threads)
        });
        let threads = self.select("threads", label(form.threads), items.collect(), cx);
        div()
            .flex()
            .flex_col()
            .child(labelled(lang.tr("CPU threads"), threads).w(px(220.0)))
            .child(
                group(lang.tr("Archives"), group_body().child(check(
                    "separate",
                    lang.tr("Put each file to a separate archive"),
                    form.separate,
                    form.inputs.len() > 1 || form.separate,
                    on_create_name(cx, |form| {
                        form.separate ^= true;
                        form.own_output = false;
                    }),
                ))),
            )
            .child(
                group(lang.tr("When the archive is ready"), group_body()
                        .child(check(
                            "email",
                            lang.tr("Send it by mail"),
                            form.after.email,
                            true,
                            on_create(cx, |form| form.after.email ^= true),
                        ))
                        .child(check(
                            "open-after",
                            lang.tr("Show it in Explorer"),
                            form.after.open_folder,
                            true,
                            on_create(cx, |form| form.after.open_folder ^= true),
                        )),),
            )
    }

    fn render_files(&self, form: &CreateForm, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let rows = form.inputs.iter().enumerate().map(|(index, path)| {
            let look = if path.is_dir() { Art::Folder } else { Art::File };
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.0))
                .h(px(22.0))
                .px(px(6.0))
                .hover(|style| style.bg(HOVER))
                .child(art(look, 16.0))
                .child(div().flex_none().max_w(px(250.0)).truncate().child(file_name(path)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(FAINT)
                        .children(path.parent().map(|dir| dir.to_string_lossy().into_owned())),
                )
                .child(icon_button(
                    ("remove", index),
                    IconName::X,
                    lang.tr("Remove"),
                    true,
                    on_create_name(cx, move |form| {
                        form.inputs.remove(index);
                    }),
                ))
        });
        let empty = form.inputs.is_empty();
        let list = div()
            .id("inputs")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py(px(2.0))
            .bg(PAPER)
            .border_1()
            .border_color(EDGE)
            .children(rows)
            .when(empty, |this| {
                this.child(
                    div()
                        .p(px(30.0))
                        .text_center()
                        .text_color(FAINT)
                        .child(lang.tr("Drop files here or add them with the buttons")),
                )
            });
        div().flex().flex_col().child(list).child(
            row()
                .child(Button::new("add-files", lang.tr("Add files")).on_click(cx.listener(
                    |this, _, window, cx| this.add_inputs_with_picker(false, window, cx),
                )))
                .child(Button::new("add-folder", lang.tr("Add folder")).on_click(cx.listener(
                    |this, _, window, cx| this.add_inputs_with_picker(true, window, cx),
                )))
                .child(
                    Button::new("clear", lang.tr("Clear"))
                        .disabled(empty)
                        .on_click(on_create_name(cx, |form| form.inputs.clear())),
                ),
        )
    }

    // ---- Extraction ----

    pub fn extract_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(archive) = self.archive_at_hand() else { return };
        let inside = matches!(self.place, Place::Archive { .. });
        let entries = if inside { self.selected_entries() } else { Vec::new() };
        let target = if inside { self.smart_target() } else { ExtractTarget::ToFolder };
        self.show_extract_dialog(archive, entries, target, window, cx);
    }

    pub fn show_extract_dialog(
        &mut self,
        archive: PathBuf,
        entries: Vec<String>,
        target: ExtractTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy(cx) {
            return;
        }
        let to = resolve_extract_destination(&archive, &target).to_string_lossy().into_owned();
        let folder = cx.new(|cx| InputState::new(window, cx));
        folder.update(cx, |input, cx| input.set_value(to, window, cx));
        let subscriptions = vec![Self::watch_field(&folder, window, cx)];
        let form = ExtractForm {
            only_selected: !entries.is_empty(),
            target,
            folder,
            archive,
            entries,
            overwrite: false,
            after: After::default(),
            _subscriptions: subscriptions,
        };
        self.show_dialog(Dialog::Extract(form), window, cx);
    }

    fn run_extract(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Extract(form)) = &self.dialog else { return };
        let typed = form.folder.read(cx).value().trim().to_owned();
        if typed.is_empty() {
            return;
        }
        // A bare name is a folder next to the archive.
        let folder = form.archive.parent().unwrap_or(Path::new("")).join(typed);
        let suggested = resolve_extract_destination(&form.archive, &form.target);
        let target =
            if folder == suggested { form.target.clone() } else { ExtractTarget::Custom(folder) };
        let options = ExtractOptions {
            archive_path: form.archive.clone(),
            target,
            password: self.opened.as_ref().and_then(|opened| opened.password.clone()),
            selected_entries: if form.only_selected { form.entries.clone() } else { Vec::new() },
            overwrite: form.overwrite,
        };
        let mut after = form.after;
        // The archive still holds what was not taken out.
        after.delete_source &= !form.only_selected;
        self.start(Task { work: Work::Extract(options), after }, window, cx);
    }

    fn render_extract(
        &self,
        form: &ExtractForm,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let lang = self.lang;
        let empty = form.folder.read(cx).value().trim().is_empty();
        let folder = text_field(&form.folder, is_focused(&form.folder, window, cx), true).flex_1();
        let existing = group(lang.tr("Existing files"), group_body()
                .child(radio(
                    "ask",
                    lang.tr("Ask before replacing"),
                    !form.overwrite,
                    on_extract(cx, |form| form.overwrite = false),
                ))
                .child(radio(
                    "replace",
                    lang.tr("Replace without asking"),
                    form.overwrite,
                    on_extract(cx, |form| form.overwrite = true),
                )),).flex_1();
        let after = group(lang.tr("When it is done"), group_body()
                .child(check(
                    "open-after",
                    lang.tr("Show files in Explorer"),
                    form.after.open_folder,
                    true,
                    on_extract(cx, |form| form.after.open_folder ^= true),
                ))
                .child(check(
                    "delete-archive",
                    lang.tr("Delete archive"),
                    form.after.delete_source && !form.only_selected,
                    !form.only_selected,
                    on_extract(cx, |form| form.after.delete_source ^= true),
                )),).flex_1();
        self.frame(lang.tr("Extraction path and options"), cx)
            .child(
                dialog_body()
                    .child(
                        div()
                            .truncate()
                            .text_color(SOFT)
                            .child(lang.trf("Archive {}", &[&file_name(&form.archive)])),
                    )
                    .child(labelled(
                        lang.tr("Destination path (will be created if it does not exist)"),
                        row().child(folder).child(
                            Button::new("pick-folder", lang.tr("Browse...")).on_click(
                                cx.listener(|this, _, window, cx| this.pick_folder(window, cx)),
                            ),
                        ),
                    ))
                    .when(!form.entries.is_empty(), |this| {
                        this.child(
                            group(lang.tr("What to extract"), group_body()
                                    .child(radio(
                                        "selected",
                                        self.selected_text(),
                                        form.only_selected,
                                        on_extract(cx, |form| form.only_selected = true),
                                    ))
                                    .child(radio(
                                        "whole",
                                        lang.tr("Whole archive"),
                                        !form.only_selected,
                                        on_extract(cx, |form| form.only_selected = false),
                                    )),),
                        )
                    })
                    .child(div().flex().gap(px(12.0)).child(existing).child(after)),
            )
            .child(
                footer()
                    .child(
                        Button::new("extract-now", "OK").primary().disabled(empty).on_click(
                            cx.listener(|this, _, window, cx| this.run_extract(window, cx)),
                        ),
                    )
                    .child(self.cancel_button(cx)),
            )
    }

    // ---- Password ----

    pub fn ask_password(
        &mut self,
        next: PasswordFor,
        wrong: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let archive = match &next {
            PasswordFor::Open(Place::Archive { path, .. } | Place::Disk(path)) => path.clone(),
            PasswordFor::Run(task) => task.archive().to_path_buf(),
            PasswordFor::Keep => self.archive_at_hand().unwrap_or_default(),
        };
        let input = cx.new(|cx| InputState::new(window, cx).masked(true));
        let subscriptions = vec![Self::watch_field(&input, window, cx)];
        let form = PasswordForm {
            next,
            archive,
            wrong,
            input: input.clone(),
            visible: false,
            _subscriptions: subscriptions,
        };
        self.show_dialog(Dialog::Password(form), window, cx);
        input.update(cx, |input, cx| input.focus(window, cx));
    }

    fn use_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Password(form)) = &self.dialog else { return };
        let password = form.input.read(cx).value().to_string();
        if password.is_empty() {
            return;
        }
        let Some(Dialog::Password(form)) = self.dialog.take() else { return };
        self.focus.focus(window, cx);
        match form.next {
            PasswordFor::Open(place) => self.load(place, Some(password), window, cx),
            PasswordFor::Run(task) => self.start(task.with_password(password), window, cx),
            PasswordFor::Keep => {
                if let Some(opened) = &mut self.opened {
                    opened.password = Some(password);
                }
                self.update_preview(cx);
                cx.notify();
            }
        }
    }

    fn render_password(
        &self,
        form: &PasswordForm,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let lang = self.lang;
        let empty = form.input.read(cx).value().is_empty();
        let field = text_field(&form.input, is_focused(&form.input, window, cx), true).child(
            icon_button(
                "show-password",
                if form.visible { IconName::EyeOff } else { IconName::Eye },
                lang.tr("Show password"),
                true,
                cx.listener(|this, _, window, cx| {
                    if let Some(Dialog::Password(form)) = &mut this.dialog {
                        form.visible = !form.visible;
                        let masked = !form.visible;
                        form.input.update(cx, |input, cx| input.set_masked(masked, window, cx));
                        cx.notify();
                    }
                }),
            ),
        );
        let caption = lang.trf("Enter the password for {}", &[&file_name(&form.archive)]);
        let wrong = form
            .wrong
            .then(|| warning_line(lang.tr("Incorrect password. Try again.").into()));
        self.frame(lang.tr("Enter password"), cx)
            .child(dialog_body().child(labelled(caption, field)).children(wrong))
            .child(
                footer()
                    .child(Button::new("continue", "OK").primary().disabled(empty).on_click(
                        cx.listener(|this, _, window, cx| this.use_password(window, cx)),
                    ))
                    .child(self.cancel_button(cx)),
            )
    }

    // ---- Questions ----

    pub fn confirm_delete(
        &mut self,
        archive: PathBuf,
        entries: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_dialog(Dialog::Confirm(ConfirmForm::Delete { archive, entries }), window, cx);
    }

    pub fn confirm_add(
        &mut self,
        files: Vec<PathBuf>,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_dialog(Dialog::Confirm(ConfirmForm::Add { files, place }), window, cx);
    }

    fn agree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Confirm(form)) = self.dialog.take() else { return };
        self.focus.focus(window, cx);
        match form {
            ConfirmForm::Delete { archive, entries } => {
                self.delete_entries(archive, entries, window, cx);
            }
            ConfirmForm::Add { files, place } => self.add_to_archive(files, place, window, cx),
        }
        cx.notify();
    }

    fn render_confirm(&self, form: &ConfirmForm, cx: &mut Context<Self>) -> Stateful<Div> {
        let lang = self.lang;
        let what = |names: Vec<String>| match names.as_slice() {
            [single] => format!("\"{single}\""),
            _ => lang.items(names.len() as u64),
        };
        let (title, picture, text, yes, other) = match form {
            ConfirmForm::Delete { archive, entries } => {
                let names = entries.iter().map(|entry| file_name(Path::new(entry))).collect();
                let args = [what(names), file_name(archive)];
                (
                    lang.tr("Delete"),
                    Art::Delete,
                    lang.trf("Delete {} from archive {}?", &[&args[0], &args[1]]),
                    lang.tr("Delete"),
                    None,
                )
            }
            ConfirmForm::Add { files, place } => {
                let names = files.iter().map(|path| file_name(path)).collect();
                let to = match place {
                    Place::Archive { path, dir } if dir.is_empty() => file_name(path),
                    Place::Archive { path, dir } => {
                        format!("{}\\{}", file_name(path), dir.replace('/', "\\"))
                    }
                    Place::Disk(path) => file_name(path),
                };
                // An archive may have been dropped to be opened.
                let archive = match files.as_slice() {
                    [file] if file.is_file() && detect_by_extension(file).is_ok() => Some(file.clone()),
                    _ => None,
                };
                (
                    lang.tr("Add files to archive"),
                    Art::Add,
                    lang.trf("Add {} to {}?", &[&what(names), &to]),
                    lang.tr("Add"),
                    archive,
                )
            }
        };
        let open = other.map(|archive| {
            Button::new("open-dropped", lang.tr("Open it instead")).on_click(cx.listener(
                move |this, _, window, cx| {
                    this.dialog = None;
                    this.go(Place::archive(&archive), window, cx);
                },
            ))
        });
        self.frame(title, cx)
            .child(
                dialog_body().child(
                    row()
                        .gap(px(14.0))
                        .py(px(4.0))
                        .child(art(picture, 34.0))
                        .child(div().flex_1().min_w_0().child(text)),
                ),
            )
            .child(
                footer()
                    .children(open)
                    .child(
                        Button::new("yes", yes)
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| this.agree(window, cx))),
                    )
                    .child(self.cancel_button(cx)),
            )
    }

    pub fn show_name_dialog(
        &mut self,
        target: NameFor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = match &target {
            NameFor::Folder(_) => self.lang.tr("New folder").to_owned(),
            NameFor::Rename(path) => file_name(path),
        };
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |input, cx| input.set_value(name, window, cx));
        let subscriptions = vec![Self::watch_field(&input, window, cx)];
        let form = NameForm {
            target,
            input: input.clone(),
            error: None,
            _subscriptions: subscriptions,
        };
        self.show_dialog(Dialog::Name(form), window, cx);
        input.update(cx, |input, cx| input.focus(window, cx));
    }

    fn finish_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Name(form)) = &self.dialog else { return };
        let name = form.input.read(cx).value().trim().to_owned();
        let target = form.target.clone();
        if name.is_empty() {
            return;
        }
        match self.use_name(&target, &name, window, cx) {
            Ok(()) => self.close_dialog(window, cx),
            Err(error) => {
                use std::io::ErrorKind;
                let text = match error.kind() {
                    ErrorKind::InvalidInput => {
                        self.lang.tr("This name cannot be used for a file.").to_owned()
                    }
                    ErrorKind::AlreadyExists => self.lang.trf("Already exists: {}", &[&name]),
                    _ => describe(&error.into(), self.lang),
                };
                if let Some(Dialog::Name(form)) = &mut self.dialog {
                    form.error = Some(text.into());
                }
                cx.notify();
            }
        }
    }

    fn render_name(
        &self,
        form: &NameForm,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let lang = self.lang;
        let title = match form.target {
            NameFor::Folder(_) => lang.tr("New folder"),
            NameFor::Rename(_) => lang.tr("Rename"),
        };
        let empty = form.input.read(cx).value().trim().is_empty();
        let field = text_field(&form.input, is_focused(&form.input, window, cx), true);
        self.frame(title, cx)
            .child(
                dialog_body()
                    .child(labelled(lang.tr("New name"), field))
                    .children(form.error.clone().map(warning_line)),
            )
            .child(
                footer()
                    .child(Button::new("use-name", "OK").primary().disabled(empty).on_click(
                        cx.listener(|this, _, window, cx| this.finish_name(window, cx)),
                    ))
                    .child(self.cancel_button(cx)),
            )
    }

    // ---- Information and settings ----

    fn close_footer(&self, cx: &mut Context<Self>) -> Div {
        footer().child(
            Button::new("close", self.lang.tr("Close"))
                .primary()
                .on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx))),
        )
    }

    fn render_info(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let lang = self.lang;
        let frame = self.frame(lang.tr("Archive information"), cx);
        let Some(opened) = &self.opened else { return frame };
        let info = &opened.info;
        let bytes = |size: u64| format!("{} ({})", lang.bytes(size), lang.number(size));
        let ratio = match info.unpacked {
            0 => "—".to_owned(),
            size => format!("{:.0}%", info.packed as f64 / size as f64 * 100.0),
        };
        let line = || div().h(px(1.0)).bg(LINE);
        let folder = info.path.parent().unwrap_or(Path::new("")).to_string_lossy().into_owned();
        frame
            .child(
                dialog_body()
                    .gap(px(6.0))
                    .child(
                        row()
                            .gap(px(12.0))
                            .child(art(Art::Box, 40.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(file_name(&info.path)),
                                    )
                                    .child(div().truncate().text_color(SOFT).child(folder)),
                            ),
                    )
                    .child(line())
                    .child(fact(lang.tr("Format"), info.format.label()))
                    .child(fact(lang.tr("Files"), lang.number(info.files)))
                    .child(fact(lang.tr("Folders"), lang.number(info.folders)))
                    .child(line())
                    .child(fact(lang.tr("Unpacked size"), bytes(info.unpacked)))
                    .child(fact(lang.tr("Packed size"), bytes(info.packed)))
                    .child(fact(lang.tr("Ratio"), ratio))
                    .child(line())
                    .child(fact(
                        lang.tr("Encryption"),
                        if info.encrypted { lang.tr("Yes") } else { lang.tr("No") },
                    )),
            )
            .child(self.close_footer(cx))
    }

    fn pick_rar_exe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Rar.exe".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = this.update(cx, |this, cx| {
                    let is_exe = |path: &PathBuf| {
                        path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
                    };
                    if let Some(path) = paths.into_iter().find(is_exe) {
                        this.settings.rar_exe = Some(path);
                        this.settings.save();
                    } else {
                        this.notify(this.lang.tr("Rar.exe was not found"), cx);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn render_settings(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let lang = self.lang;
        let rar_exe = match self.rar_exe() {
            Some(path) => path.to_string_lossy().into_owned(),
            None => lang.tr("Rar.exe was not found").to_owned(),
        };
        let opens_archives = file_types::is_enabled();
        let others = if opens_archives { file_types::others() } else { file_types::Others::default() };
        let state = match (others.kept.as_slice(), others.asked.as_slice()) {
            ([], []) => None,
            ([], asked) => Some(lang.trf(
                "At the first double click on {} Windows asks which program to use. Choose Sunduk and “Always”.",
                &[&asked.join(", ")],
            )),
            (kept, _) => {
                Some(lang.trf("Windows keeps another program for {}", &[&kept.join(", ")]))
            }
        };
        let languages = Language::ALL.map(|language| {
            radio(
                language.code(),
                language.label(),
                lang == language,
                cx.listener(move |this, _, window, cx| this.set_language(language, window, cx)),
            )
        });
        self.frame(lang.tr("Settings"), cx)
            .child(
                dialog_body()
                    .child(
                        group(lang.tr("Language"), group_body().child(row().gap(px(24.0)).children(languages))),
                    )
                    .child(group(
                        lang.tr("Windows integration"),
                        group_body()
                            .child(check(
                                "explorer-menu",
                                lang.tr("Show Sunduk in the right-click menu of Explorer"),
                                self.explorer_menu,
                                true,
                                cx.listener(|this, _, _, cx| this.toggle_explorer_menu(cx)),
                            ))
                            .child(check(
                                "file-types",
                                lang.tr("Open archives in Sunduk on a double click"),
                                opens_archives,
                                true,
                                cx.listener(|this, _, _, cx| this.toggle_file_types(cx)),
                            ))
                            .when_some(state, |this, state| {
                                this.child(
                                    row()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_color(SOFT)
                                                .child(state),
                                        )
                                        .child(
                                            Button::new("windows-types", lang.tr("Choose in Windows..."))
                                                .on_click(|_, _, cx| {
                                                    cx.open_url(file_types::WINDOWS_PAGE);
                                                }),
                                        ),
                                )
                            }),
                    ))
                    .child(
                        group(lang.tr("RAR archives"), group_body()
                                .child(div().text_color(SOFT).child(lang.tr(
                                    "RAR files are opened without WinRAR. Its Rar.exe is needed to create and change them.",
                                )))
                                .child(
                                    row()
                                        .child(div().flex_1().min_w_0().truncate().child(rar_exe))
                                        .child(
                                            Button::new("pick-rar", lang.tr("Browse...")).on_click(
                                                cx.listener(|this, _, window, cx| {
                                                    this.pick_rar_exe(window, cx);
                                                }),
                                            ),
                                        ),
                                ),),
                    ),
            )
            .child(self.close_footer(cx))
    }

    fn render_about(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let lang = self.lang;
        let state = match &self.update {
            UpdateState::Unknown => String::new(),
            UpdateState::Checking => lang.tr("Checking...").to_owned(),
            UpdateState::Latest => lang.tr("You have the latest version").to_owned(),
            UpdateState::Available(update) => {
                lang.trf("Version {} is available", &[&update.version])
            }
            UpdateState::Installing => lang.tr("Downloading...").to_owned(),
            UpdateState::Failed(error) => format!("{}. {error}", lang.tr("Failed")),
        };
        let waiting = matches!(self.update, UpdateState::Checking | UpdateState::Installing);
        let button = match &self.update {
            UpdateState::Available(_) => Button::new("install", lang.tr("Install"))
                .on_click(cx.listener(|this, _, _, cx| this.install_update(cx))),
            _ => Button::new("check-updates", lang.tr("Check for updates"))
                .disabled(waiting)
                .on_click(cx.listener(|this, _, _, cx| this.check_updates(cx))),
        };
        self.frame(lang.tr("About Sunduk"), cx)
            .child(
                dialog_body()
                    .child(
                        row().gap(px(14.0)).child(art(Art::Logo, 52.0)).child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .text_size(px(17.0))
                                        .line_height(px(22.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("Sunduk"),
                                )
                                .child(lang.trf("Version {}", &[updater::VERSION]))
                                .child(div().text_color(SOFT).child("ZIP, 7z, RAR, TAR, GZ, ZST")),
                        ),
                    )
                    .children(updater::REPOSITORY.map(|_| {
                        row()
                            .child(button)
                            .child(div().flex_1().min_w_0().text_color(SOFT).child(state))
                    })),
            )
            .child(
                footer()
                    .children(updater::REPOSITORY.map(|repository| {
                        Button::new("github", lang.tr("Page on GitHub")).on_click(
                            move |_, _, cx| cx.open_url(&updater::home_page(repository)),
                        )
                    }))
                    .child(Button::new("close", lang.tr("Close")).primary().on_click(
                        cx.listener(|this, _, window, cx| this.close_dialog(window, cx)),
                    )),
            )
    }
}

/// One archive for every input, each with a name that nothing else has.
fn separate_outputs(
    inputs: &[PathBuf],
    folder: &Path,
    extension: &str,
) -> Vec<(Vec<PathBuf>, PathBuf)> {
    let mut taken = Vec::new();
    for input in inputs {
        let stem = archive_stem(std::slice::from_ref(input));
        let path = (1..)
            .map(|number| match number {
                1 => stem.clone(),
                _ => format!("{stem} ({number})"),
            })
            .map(|stem| folder.join(format!("{stem}.{extension}")))
            .find(|path| {
                !path.exists() && !taken.iter().any(|(_, other): &(_, PathBuf)| same(other, path))
            })
            .unwrap();
        taken.push((vec![input.clone()], path));
    }
    taken
}

/// Windows does not tell `A.zip` from `a.zip`.
fn same(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separate_archives_never_share_a_name() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("b.zip"), "old").unwrap();
        let inputs = ["a.txt", "A.jpg", "b.txt"].map(|name| dir.path().join(name));
        let outputs = separate_outputs(&inputs, dir.path(), "zip");
        let names: Vec<_> = outputs.iter().map(|(_, path)| file_name(path)).collect();
        assert_eq!(names, ["a.zip", "A (2).zip", "b (2).zip"]);
        assert_eq!(outputs[1].0, [inputs[1].clone()]);
    }
}
