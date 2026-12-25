//! Sunduk for Windows, drawn with GPUI.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod art;
mod context_menu;
mod dialogs;
mod disk;
mod drag;
mod file_types;
mod i18n;
mod job;
mod jobview;
mod launch;
mod menu;
mod natural;
mod preview;
mod settings;
mod sysops;
mod tree;
mod ui;
mod updater;
mod view;
mod winrar;

use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, Entity, Pixels, Size, TitlebarOptions, Window, WindowBounds, WindowOptions, px,
    size,
};
use launch::{FileTypes, Launch};
use std::io::Write;
use std::path::PathBuf;

fn main() {
    write_crashes_to_file();
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let launch = launch::parse(&args);
    if let Launch::ExplorerMenu(on) = launch {
        return set_explorer_menu(on);
    }
    if let Launch::FileTypes(state) = launch {
        return set_file_types(state);
    }
    gpui_kit::application().with_assets(art::Assets).run(move |cx| {
        gpui_kit::init(cx);
        ui::setup(cx);
        app::bind_keys(cx);
        match launch {
            Launch::Browse(path) => open_main_window(path, cx),
            command => open_small_window(command, cx),
        }
    });
}

fn set_explorer_menu(on: bool) {
    if !on {
        return context_menu::disable();
    }
    let settings = settings::Settings::load();
    let rar_exe = settings.rar_exe.or_else(winrar::find);
    if let Err(error) = context_menu::enable(settings.language, rar_exe.as_deref()) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

/// The exit code 2 tells the installer that Windows will ask about some archives.
fn set_file_types(state: FileTypes) {
    let lang = settings::Settings::load().language;
    let result = match state {
        FileTypes::Off => return file_types::disable(),
        FileTypes::On => file_types::enable(lang),
        FileTypes::Keep => file_types::keep(lang),
    };
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
    let others = file_types::others();
    if !others.asked.is_empty() || !others.kept.is_empty() {
        std::process::exit(2);
    }
}

fn open_main_window(path: Option<PathBuf>, cx: &mut App) {
    let options = window_options(size(px(1180.0), px(740.0)), size(px(900.0), px(520.0)), cx);
    open(options, cx, |window, cx| cx.new(|cx| app::Sunduk::new(path, window, cx)));
}

/// A window for one command of the Explorer menu. It takes the size of what it shows.
fn open_small_window(launch: Launch, cx: &mut App) {
    let first = size(px(440.0), px(278.0));
    let options =
        WindowOptions { is_resizable: false, ..window_options(first, size(px(1.0), px(1.0)), cx) };
    open(options, cx, |window, cx| cx.new(|cx| app::Sunduk::small(launch, window, cx)));
}

fn open<V: Render>(
    options: WindowOptions,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) {
    gpui_kit::open_window(options, cx, build).detach_and_log_err(cx);
}

fn window_options(size: Size<Pixels>, smallest: Size<Pixels>, cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size, cx))),
        window_min_size: Some(smallest),
        titlebar: Some(TitlebarOptions {
            title: Some("Sunduk".into()),
            appears_transparent: true,
            ..Default::default()
        }),
        app_id: Some("dev.sunduk.app".into()),
        ..Default::default()
    }
}

/// The program has no console, so the reason of a crash goes to `crash.log`.
fn write_crashes_to_file() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(dir) = settings::data_dir() {
            let _ = std::fs::create_dir_all(&dir);
            let file = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("crash.log"));
            if let Ok(mut file) = file {
                let trace = std::backtrace::Backtrace::force_capture();
                let _ = writeln!(file, "Sunduk {}\n{info}\n{trace}\n", updater::VERSION);
            }
        }
        default(info);
    }));
}
