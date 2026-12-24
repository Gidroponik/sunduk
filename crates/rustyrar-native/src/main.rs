#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod context_menu;
mod dialogs;
mod i18n;
#[cfg(windows)]
mod updater;

use eframe::egui::{
    self, Align, Color32, Frame, Layout, Margin, RichText,
    Rounding, ScrollArea, Stroke, Vec2,
};
use rustyrar_core::{
    create_archive, extract_archive, list_archive, test_archive, ArchiveEntry, ArchiveFormat,
    ArchiveListing, CancelToken, CompressionLevel, CreateOptions, ExtractOptions, ExtractTarget,
    OperationSummary, ProgressTracker, RustyRarError, TestSummary,
};
use i18n::Language;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

const APP_TITLE: &str = "RustyRAR";
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const GITHUB_URL: &str = "https://github.com/Sujalx77/Rustyrar";
const ACCENT: Color32 = Color32::from_rgb(234, 113, 40);

fn fmt_bytes(b: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let bf = b as f64;
    if bf >= GB {
        format!("{:.2} GB", bf / GB)
    } else if bf >= MB {
        format!("{:.1} MB", bf / MB)
    } else if bf >= KB {
        format!("{:.1} KB", bf / KB)
    } else {
        format!("{b} B")
    }
}

fn load_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../../../desktop/src-tauri/icons/128x128.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width: w,
        height: h,
    })
}

#[cfg(windows)]
fn setup_fonts(ctx: &egui::Context) {
    use egui::{FontData, FontDefinitions, FontFamily};
    let mut fonts = FontDefinitions::default();
    if let Ok(bytes) = std::fs::read("C:\\Windows\\Fonts\\segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe".into(), FontData::from_owned(bytes));
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe".into());
    }
    if let Ok(bytes) = std::fs::read("C:\\Windows\\Fonts\\consola.ttf") {
        fonts
            .font_data
            .insert("consola".into(), FontData::from_owned(bytes));
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "consola".into());
    }
    // Chinese, Japanese and Korean glyphs, so a Chinese interface shows no empty boxes.
    // Latin text still uses the fonts above, because these fonts are added last.
    for path in [
        "C:\\Windows\\Fonts\\Deng.ttf",
        "C:\\Windows\\Fonts\\simhei.ttf",
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\simsun.ttc",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("cjk".into(), FontData::from_owned(bytes));
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .push("cjk".into());
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .push("cjk".into());
            break;
        }
    }
    ctx.set_fonts(fonts);
}

#[cfg(target_os = "macos")]
fn setup_fonts(ctx: &egui::Context) {
    use egui::{FontData, FontDefinitions, FontFamily};
    let candidates = [
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        "/System/Library/Fonts/STHeiti Light.ttc",
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
    ];
    let mut fonts = FontDefinitions::default();
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("cjk".into(), FontData::from_owned(bytes));
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .push("cjk".into());
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .push("cjk".into());
            ctx.set_fonts(fonts);
            break;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ThemeMode {
    Dark,
    Light,
}

#[derive(Clone)]
enum LaunchMode {
    Normal(Option<PathBuf>),
    QuickExtract {
        archive: PathBuf,
        target: ExtractTarget,
    },
    QuickCreate {
        output: PathBuf,
        inputs: Vec<PathBuf>,
    },
}

fn parse_launch_mode() -> LaunchMode {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if args.is_empty() {
        return LaunchMode::Normal(None);
    }
    if args[0].eq_ignore_ascii_case(std::ffi::OsStr::new("extract")) {
        let mut to_folder = false;
        let mut archive = None;
        for a in &args[1..] {
            if a == "--to-folder" {
                to_folder = true;
            } else if a == "--here" {
                to_folder = false;
            } else if !a.as_encoded_bytes().starts_with(b"--") {
                archive = Some(PathBuf::from(a));
            }
        }
        if let Some(p) = archive {
            let target = if to_folder {
                ExtractTarget::ToFolder
            } else {
                ExtractTarget::Here
            };
            return LaunchMode::QuickExtract { archive: p, target };
        }
    }
    if args[0].eq_ignore_ascii_case(std::ffi::OsStr::new("create")) && args.len() >= 3 {
        let output = PathBuf::from(&args[1]);
        let inputs = args[2..].iter().map(PathBuf::from).collect();
        return LaunchMode::QuickCreate { output, inputs };
    }
    let p = PathBuf::from(&args[0]);
    if p.exists() {
        LaunchMode::Normal(Some(p))
    } else {
        LaunchMode::Normal(None)
    }
}

enum OpResult {
    Extract(Result<OperationSummary, String>),
    Create(Result<OperationSummary, String>),
    Test(Result<TestSummary, String>),
    #[cfg(windows)]
    Update(Result<updater::UpdateInfo, String>),
}

struct SharedState {
    busy: bool,
    status: String,
    current_file: String,
    progress_pct: f32,
    files_done: u64,
    files_total: u64,
    bytes_done: u64,
    bytes_total: u64,
    speed_mb_s: f64,
    eta_ms: Option<u64>,
    elapsed_ms: u64,
    result: Option<OpResult>,
    done: bool,
    had_error: bool,
}

/// What to run again once the user has typed the password.
#[derive(Clone)]
enum PasswordRetry {
    Open(PathBuf),
    Extract {
        archive: PathBuf,
        target: ExtractTarget,
        entries: Vec<String>,
        overwrite: bool,
    },
    Test(PathBuf),
}

struct PasswordPrompt {
    retry: PasswordRetry,
    wrong: bool,
    input: String,
    visible: bool,
    focused: bool,
}

/// `Some(true)` for a wrong password, `Some(false)` for a missing one, `None` for other errors.
fn password_issue(err: &str) -> Option<bool> {
    if err == RustyRarError::InvalidPassword.to_string() {
        Some(true)
    } else if err == RustyRarError::PasswordRequired.to_string() {
        Some(false)
    } else {
        None
    }
}

struct RustyRarApp {
    theme: ThemeMode,
    language: Language,
    mode: LaunchMode,
    logo_tex: Option<egui::TextureHandle>,

    // Open archive state
    listing: Option<ArchiveListing>,
    current_dir: String,
    archive_password: String,
    last_op: Option<PasswordRetry>,
    password_prompt: Option<PasswordPrompt>,
    filter: String,
    last_error: Option<String>,
    toast: Option<String>,

    // Create archive modal
    show_create: bool,
    create_inputs: Vec<PathBuf>,
    create_format: ArchiveFormat,
    create_level: CompressionLevel,
    create_password: String,

    // Settings modal
    show_settings: bool,
    rar_exe_path: String,
    #[cfg(windows)]
    ctx_menu_enabled: bool,
    #[cfg(windows)]
    update_info: Option<updater::UpdateInfo>,
    #[cfg(windows)]
    update_checking: bool,
    #[cfg(windows)]
    update_error: Option<String>,
    #[cfg(windows)]
    update_available_dot: bool,

    // Background job state
    cancel: CancelToken,
    shared: Arc<Mutex<SharedState>>,
    /// Set when a quick window shows a success, so it can close by itself.
    quick_close_at: Option<std::time::Instant>,
}

impl RustyRarApp {
    fn new(cc: &eframe::CreationContext<'_>, mode: LaunchMode) -> Self {
        #[cfg(any(windows, target_os = "macos"))]
        setup_fonts(&cc.egui_ctx);
        let logo_tex = {
            let bytes = include_bytes!("../../../desktop/src-tauri/icons/128x128.png");
            image::load_from_memory(bytes).ok().map(|img| {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let color_image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                cc.egui_ctx
                    .load_texture("logo", color_image, egui::TextureOptions::LINEAR)
            })
        };

        #[cfg(windows)]
        let ctx_menu_enabled = context_menu::status().enabled;
        let saved_rar = Self::load_rar_exe_path()
            .or_else(|| Self::detect_rar_exe().map(|p| p.to_string_lossy().into_owned()))
            .unwrap_or_default();
        let mut app = Self {
            theme: Self::load_theme(),
            language: Self::load_language(),
            mode: mode.clone(),
            logo_tex,
            listing: None,
            current_dir: String::new(),
            archive_password: String::new(),
            last_op: None,
            password_prompt: None,
            filter: String::new(),
            last_error: None,
            toast: None,
            show_create: false,
            create_inputs: Vec::new(),
            create_format: ArchiveFormat::Zip,
            create_level: CompressionLevel::Normal,
            create_password: String::new(),
            show_settings: false,
            rar_exe_path: saved_rar,
            #[cfg(windows)]
            ctx_menu_enabled,
            #[cfg(windows)]
            update_info: None,
            #[cfg(windows)]
            update_checking: false,
            #[cfg(windows)]
            update_error: None,
            #[cfg(windows)]
            update_available_dot: false,
            cancel: CancelToken::new(),
            shared: Arc::new(Mutex::new(SharedState {
                busy: false,
                status: String::new(),
                current_file: String::new(),
                progress_pct: 0.0,
                files_done: 0,
                files_total: 0,
                bytes_done: 0,
                bytes_total: 0,
                speed_mb_s: 0.0,
                eta_ms: None,
                elapsed_ms: 0,
                result: None,
                done: false,
                had_error: false,
            })),
            quick_close_at: None,
        };

        match mode {
            LaunchMode::Normal(Some(p)) => app.open_archive(p),
            LaunchMode::QuickExtract { archive, target } => {
                app.start_extract(archive, target, Vec::new(), true);
            }
            LaunchMode::QuickCreate { output, inputs } => {
                app.start_create_direct(inputs, output, ArchiveFormat::Zip, CompressionLevel::Normal, None);
            }
            LaunchMode::Normal(None) => {
                // Silent background update check on startup
                #[cfg(windows)]
                app.trigger_update_check(cc.egui_ctx.clone());
            }
        }
        app
    }

    fn apply_theme(&self, ctx: &egui::Context) {
        let mut visuals = match self.theme {
            ThemeMode::Dark => egui::Visuals::dark(),
            ThemeMode::Light => egui::Visuals::light(),
        };
        if self.theme == ThemeMode::Dark {
            visuals.panel_fill = Color32::from_rgb(18, 18, 22);
            visuals.window_fill = Color32::from_rgb(24, 24, 29);
            visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(26, 27, 32);
            visuals.widgets.inactive.bg_fill = Color32::from_rgb(36, 37, 44);
            visuals.widgets.hovered.bg_fill = Color32::from_rgb(48, 50, 58);
            visuals.widgets.active.bg_fill = ACCENT;
        }
        visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(234, 113, 40, 80);
        visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
        ctx.set_visuals(visuals);
    }

    fn open_archive(&mut self, path: PathBuf) {
        // A password typed for one archive must not be reused for the next one.
        self.archive_password.clear();
        self.password_prompt = None;
        self.open_with_current_password(path);
    }

    /// Shows the error, or asks for the password if that is what went wrong.
    fn handle_op_error(&mut self, err: String, retry: Option<PasswordRetry>) {
        if let (Some(wrong), Some(retry)) = (password_issue(&err), retry) {
            self.password_prompt = Some(PasswordPrompt {
                retry,
                wrong,
                input: String::new(),
                visible: false,
                focused: false,
            });
            self.last_error = None;
        } else {
            self.last_error = Some(err);
        }
    }

    fn submit_password(&mut self) {
        let Some(prompt) = self.password_prompt.take() else {
            return;
        };
        self.archive_password = prompt.input;
        self.last_error = None;
        match prompt.retry {
            PasswordRetry::Open(path) => self.open_with_current_password(path),
            PasswordRetry::Extract {
                archive,
                target,
                entries,
                overwrite,
            } => self.start_extract(archive, target, entries, overwrite),
            PasswordRetry::Test(path) => self.start_test(path),
        }
    }

    /// Returns `Some(true)` when the password is accepted and `Some(false)` when cancelled.
    fn password_form(ui: &mut egui::Ui, lang: Language, prompt: &mut PasswordPrompt) -> Option<bool> {
        let (PasswordRetry::Open(path)
        | PasswordRetry::Test(path)
        | PasswordRetry::Extract { archive: path, .. }) = &prompt.retry;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        ui.label(i18n::trf(lang, "Enter the password for {}", &[&name]));
        if prompt.wrong {
            ui.label(
                RichText::new(i18n::tr(lang, "Incorrect password. Try again."))
                    .color(Color32::from_rgb(248, 113, 113)),
            );
        }
        ui.add_space(6.0);
        let field = ui.add(
            egui::TextEdit::singleline(&mut prompt.input)
                .password(!prompt.visible)
                .desired_width(320.0),
        );
        if !prompt.focused {
            field.request_focus();
            prompt.focused = true;
        }
        let mut submit = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.checkbox(&mut prompt.visible, i18n::tr(lang, "Show password"));
        ui.add_space(6.0);
        let mut cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
        ui.horizontal(|ui| {
            let ok = egui::Button::new(RichText::new(i18n::tr(lang, "OK")).color(Color32::WHITE))
                .fill(ACCENT);
            submit |= ui.add(ok).clicked();
            cancel |= ui.button(i18n::tr(lang, "Cancel")).clicked();
        });
        if cancel {
            return Some(false);
        }
        if submit && prompt.input.is_empty() {
            prompt.focused = false;
            return None;
        }
        submit.then_some(true)
    }

    fn open_with_current_password(&mut self, path: PathBuf) {
        let pw = (!self.archive_password.is_empty()).then_some(self.archive_password.as_str());
        match list_archive(&path, pw) {
            Ok(listing) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                self.toast = Some(i18n::trf(
                    self.language,
                    "Opened {} ({} files)",
                    &[&name, &listing.entry_count.to_string()],
                ));
                self.listing = Some(listing);
                self.current_dir.clear();
                self.last_error = None;
            }
            Err(e) => {
                self.handle_op_error(e.to_string(), Some(PasswordRetry::Open(path)));
            }
        }
    }

    fn make_tracker(op: &str, shared: Arc<Mutex<SharedState>>) -> ProgressTracker {
        ProgressTracker::new(op, 0, 0, move |ev| {
            if let Ok(mut s) = shared.lock() {
                s.progress_pct = ev.percent as f32;
                s.files_done = ev.files_done;
                s.files_total = ev.files_total;
                s.bytes_done = ev.bytes_done;
                s.bytes_total = ev.bytes_total;
                s.speed_mb_s = ev.speed_mb_s;
                s.eta_ms = ev.eta_ms;
                s.elapsed_ms = ev.elapsed_ms;
                s.current_file = ev.current_file;
            }
        })
    }

    fn start_extract(
        &mut self,
        archive_path: PathBuf,
        target: ExtractTarget,
        selected_entries: Vec<String>,
        overwrite: bool,
    ) {
        self.last_op = Some(PasswordRetry::Extract {
            archive: archive_path.clone(),
            target: target.clone(),
            entries: selected_entries.clone(),
            overwrite,
        });
        self.cancel = CancelToken::new();
        self.quick_close_at = None;
        let cancel = self.cancel.clone();
        let shared = self.shared.clone();
        let password = (!self.archive_password.is_empty()).then(|| self.archive_password.clone());
        let lang = self.language;
        {
            let mut s = shared.lock().unwrap();
            s.busy = true;
            s.done = false;
            s.had_error = false;
            s.progress_pct = 0.0;
            s.files_done = 0;
            s.files_total = 0;
            s.bytes_done = 0;
            s.bytes_total = 0;
            s.speed_mb_s = 0.0;
            s.eta_ms = None;
            s.elapsed_ms = 0;
            s.current_file.clear();
            let name = archive_path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            s.status = i18n::trf(lang, "Extracting {}...", &[&name]);
        }
        thread::spawn(move || {
            let tracker = Self::make_tracker("extract", shared.clone());
            let opts = ExtractOptions {
                archive_path,
                target,
                password,
                selected_entries,
                overwrite,
            };
            let res = extract_archive(&opts, 0, &tracker, &cancel).map_err(|e| e.to_string());
            let mut s = shared.lock().unwrap();
            s.busy = false;
            s.done = true;
            s.had_error = res.is_err();
            if res.is_ok() {
                s.progress_pct = 100.0;
            }
            s.status = match &res {
                Ok(sum) => i18n::trf(
                    lang,
                    "Extracted {} files ({}) in {}s",
                    &[
                        &sum.files_processed.to_string(),
                        &fmt_bytes(sum.bytes_processed),
                        &format!("{:.2}", sum.elapsed_ms as f64 / 1000.0),
                    ],
                ),
                Err(err) => err.clone(),
            };
            s.result = Some(OpResult::Extract(res));
        });
    }

    fn settings_file() -> Option<PathBuf> {
        #[cfg(windows)]
        {
            return std::env::var_os("LOCALAPPDATA")
                .map(|b| PathBuf::from(b).join("RustyRAR").join("native_settings.json"));
        }
        #[cfg(not(windows))]
        {
            if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
                return Some(PathBuf::from(xdg).join("rustyrar").join("native_settings.json"));
            }
            return std::env::var_os("HOME")
                .map(|h| PathBuf::from(h).join(".config").join("rustyrar").join("native_settings.json"));
        }
    }

    fn load_settings() -> serde_json::Value {
        Self::settings_file()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|txt| serde_json::from_str::<serde_json::Value>(&txt).ok())
            .unwrap_or_else(|| serde_json::Value::Object(serde_json::Map::new()))
    }

    /// Writes one key and keeps every other saved setting.
    fn save_setting(key: &str, value: serde_json::Value) {
        if let Some(p) = Self::settings_file() {
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let mut obj = Self::load_settings();
            if let Some(map) = obj.as_object_mut() {
                map.insert(key.to_owned(), value);
            }
            if let Ok(s) = serde_json::to_string_pretty(&obj) {
                let _ = std::fs::write(p, s);
            }
        }
    }

    fn load_rar_exe_path() -> Option<String> {
        Self::load_settings()
            .get("rar_exe_path")
            .and_then(|s| s.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_owned())
    }

    fn save_rar_exe_path(path: &str) {
        Self::save_setting("rar_exe_path", serde_json::json!(path.trim()));
    }

    fn load_language() -> Language {
        Self::load_settings()
            .get("language")
            .and_then(|s| s.as_str())
            .and_then(Language::from_code)
            .unwrap_or_else(Language::detect)
    }

    fn save_language(lang: Language) {
        Self::save_setting("language", serde_json::json!(lang.code()));
    }

    fn load_theme() -> ThemeMode {
        match Self::load_settings().get("theme").and_then(|s| s.as_str()) {
            Some("light") => ThemeMode::Light,
            _ => ThemeMode::Dark,
        }
    }

    fn save_theme(theme: ThemeMode) {
        let code = match theme {
            ThemeMode::Dark => "dark",
            ThemeMode::Light => "light",
        };
        Self::save_setting("theme", serde_json::json!(code));
    }

    fn detect_rar_exe() -> Option<PathBuf> {
        #[cfg(windows)]
        {
            for cand in [
                r"C:\Program Files\WinRAR\Rar.exe",
                r"C:\Program Files (x86)\WinRAR\Rar.exe",
            ] {
                let p = PathBuf::from(cand);
                if p.is_file() {
                    return Some(p);
                }
            }
            use std::os::windows::process::CommandExt;
            if let Ok(out) = std::process::Command::new("where.exe")
                .arg("rar.exe")
                .creation_flags(0x0800_0000)
                .output()
            {
                if out.status.success() {
                    if let Some(line) = String::from_utf8_lossy(&out.stdout).lines().next() {
                        let p = PathBuf::from(line.trim());
                        if p.is_file() {
                            return Some(p);
                        }
                    }
                }
            }
        }
        #[cfg(not(windows))]
        {
            if let Ok(out) = std::process::Command::new("which").arg("rar").output() {
                if out.status.success() {
                    if let Some(line) = String::from_utf8_lossy(&out.stdout).lines().next() {
                        let p = PathBuf::from(line.trim());
                        if p.is_file() {
                            return Some(p);
                        }
                    }
                }
            }
        }
        None
    }

    fn create_rar_external(
        rar_exe: &std::path::Path,
        inputs: &[PathBuf],
        output_path: &std::path::Path,
        level: CompressionLevel,
        password: Option<&str>,
    ) -> Result<OperationSummary, String> {
        let started = std::time::Instant::now();
        let m_flag = match level {
            CompressionLevel::Store => "-m0",
            CompressionLevel::Fast => "-m1",
            CompressionLevel::Normal => "-m3",
            CompressionLevel::Maximum => "-m5",
        };
        let mut cmd = std::process::Command::new(rar_exe);
        cmd.args(["a", "-r", "-ep1", "-y", m_flag]);
        if let Some(pw) = password.filter(|s| !s.is_empty()) {
            cmd.arg(format!("-p{pw}"));
        }
        cmd.arg(output_path);
        for inp in inputs {
            cmd.arg(inp);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let out = cmd
            .output()
            .map_err(|e| format!("Failed to launch Rar.exe: {e}"))?;
        if !out.status.success() {
            let err_txt = String::from_utf8_lossy(&out.stderr);
            let std_txt = String::from_utf8_lossy(&out.stdout);
            let detail = if !err_txt.trim().is_empty() {
                err_txt.trim()
            } else {
                std_txt.trim()
            };
            return Err(format!(
                "Rar.exe failed (exit {}): {}",
                out.status.code().unwrap_or(-1),
                detail.lines().last().unwrap_or("unknown error")
            ));
        }
        let bytes = std::fs::metadata(output_path).map(|m| m.len()).unwrap_or(0);
        let elapsed_ms = started.elapsed().as_millis() as u64;
        let secs = (elapsed_ms as f64 / 1000.0).max(0.001);
        Ok(OperationSummary {
            output_path: output_path.to_path_buf(),
            format: ArchiveFormat::Rar,
            files_processed: inputs.len() as u64,
            bytes_processed: bytes,
            elapsed_ms,
            average_speed_mb_s: (bytes as f64 / (1024.0 * 1024.0)) / secs,
        })
    }

    fn start_create_direct(
        &mut self,
        inputs: Vec<PathBuf>,
        output_path: PathBuf,
        format: ArchiveFormat,
        level: CompressionLevel,
        password: Option<String>,
    ) {
        self.cancel = CancelToken::new();
        self.quick_close_at = None;
        let cancel = self.cancel.clone();
        let shared = self.shared.clone();
        let rar_exe = (!self.rar_exe_path.trim().is_empty())
            .then(|| PathBuf::from(self.rar_exe_path.trim()));
        let lang = self.language;
        {
            let mut s = shared.lock().unwrap();
            s.busy = true;
            s.done = false;
            s.had_error = false;
            s.progress_pct = 0.0;
            s.files_done = 0;
            s.files_total = 0;
            s.bytes_done = 0;
            s.bytes_total = 0;
            s.speed_mb_s = 0.0;
            s.eta_ms = None;
            s.elapsed_ms = 0;
            s.current_file.clear();
            let name = output_path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            s.status = i18n::trf(lang, "Creating {}...", &[&name]);
        }
        thread::spawn(move || {
            let res = if format == ArchiveFormat::Rar {
                match rar_exe {
                    Some(exe) if exe.is_file() => Self::create_rar_external(
                        &exe,
                        &inputs,
                        &output_path,
                        level,
                        password.as_deref(),
                    ),
                    _ => Err("External Rar.exe not configured. Set its path in Settings.".to_owned()),
                }
            } else {
                let tracker = Self::make_tracker("create", shared.clone());
                let opts = CreateOptions {
                    inputs,
                    output_path,
                    format,
                    level,
                    password,
                    threads: 0,
                };
                create_archive(&opts, &tracker, &cancel).map_err(|e| e.to_string())
            };
            let mut s = shared.lock().unwrap();
            s.busy = false;
            s.done = true;
            s.had_error = res.is_err();
            if res.is_ok() {
                s.progress_pct = 100.0;
            }
            s.status = match &res {
                Ok(sum) => i18n::trf(
                    lang,
                    "Created {} ({} files, {}) in {}s",
                    &[
                        &sum.output_path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy(),
                        &sum.files_processed.to_string(),
                        &fmt_bytes(sum.bytes_processed),
                        &format!("{:.2}", sum.elapsed_ms as f64 / 1000.0),
                    ],
                ),
                Err(err) => err.clone(),
            };
            s.result = Some(OpResult::Create(res));
        });
    }

    fn start_test(&mut self, archive_path: PathBuf) {
        self.last_op = Some(PasswordRetry::Test(archive_path.clone()));
        self.cancel = CancelToken::new();
        self.quick_close_at = None;
        let cancel = self.cancel.clone();
        let shared = self.shared.clone();
        let password = (!self.archive_password.is_empty()).then(|| self.archive_password.clone());
        {
            let mut s = shared.lock().unwrap();
            s.busy = true;
            s.progress_pct = 0.0;
            s.files_done = 0;
            s.files_total = 0;
            s.bytes_done = 0;
            s.bytes_total = 0;
            s.speed_mb_s = 0.0;
            s.eta_ms = None;
            s.elapsed_ms = 0;
            s.current_file.clear();
            s.status = i18n::tr(self.language, "Testing archive integrity...").to_owned();
        }
        thread::spawn(move || {
            let tracker = Self::make_tracker("test", shared.clone());
            let res = test_archive(&archive_path, password.as_deref(), &tracker, &cancel)
                .map_err(|e| e.to_string());
            let mut s = shared.lock().unwrap();
            s.busy = false;
            s.result = Some(OpResult::Test(res));
        });
    }

    #[cfg(windows)]
    fn trigger_update_check(&mut self, ctx: egui::Context) {
        if self.update_checking {
            return;
        }
        self.update_checking = true;
        self.update_error = None;
        let shared = self.shared.clone();
        thread::spawn(move || {
            let res = updater::check_for_update();
            let mut s = shared.lock().unwrap();
            s.result = Some(OpResult::Update(res));
            ctx.request_repaint();
        });
    }

    fn poll_shared(&mut self) {
        let taken = {
            let mut s = self.shared.lock().unwrap();
            s.result.take()
        };
        if let Some(res) = taken {
            match res {
                OpResult::Extract(Err(_)) | OpResult::Create(Err(_)) | OpResult::Test(Err(_))
                    if self.cancel.is_cancelled() =>
                {
                    let msg = i18n::tr(self.language, "Operation cancelled").to_owned();
                    self.shared.lock().unwrap().status = msg.clone();
                    self.toast = Some(msg);
                    self.last_error = None;
                }
                OpResult::Extract(Ok(sum)) => {
                    self.toast = Some(i18n::trf(
                        self.language,
                        "Extracted {} files ({}) in {}s",
                        &[
                            &sum.files_processed.to_string(),
                            &fmt_bytes(sum.bytes_processed),
                            &format!("{:.2}", sum.elapsed_ms as f64 / 1000.0),
                        ],
                    ));
                    self.last_error = None;
                }
                OpResult::Extract(Err(e)) | OpResult::Test(Err(e)) => {
                    let retry = self.last_op.take();
                    self.handle_op_error(e, retry);
                }
                OpResult::Create(Ok(sum)) => {
                    self.toast = Some(i18n::trf(
                        self.language,
                        "Created {} ({})",
                        &[
                            &sum.output_path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy(),
                            &fmt_bytes(sum.bytes_processed),
                        ],
                    ));
                    self.show_create = false;
                    self.open_archive(sum.output_path);
                }
                OpResult::Create(Err(e)) => self.last_error = Some(e),
                OpResult::Test(Ok(sum)) => {
                    self.toast = Some(i18n::trf(
                        self.language,
                        "Integrity OK: {} files verified ({})",
                        &[&sum.files_tested.to_string(), &fmt_bytes(sum.bytes_verified)],
                    ));
                    self.last_error = None;
                }
                #[cfg(windows)]
                OpResult::Update(Ok(info)) => {
                    self.update_checking = false;
                    self.update_available_dot = info.update_available;
                    self.update_info = Some(info);
                }
                #[cfg(windows)]
                OpResult::Update(Err(e)) => {
                    self.update_checking = false;
                    self.update_error = Some(e);
                }
            }
        }
    }

    /// Seconds a quick window stays open after a success before it closes.
    const QUICK_AUTO_CLOSE_SECS: u64 = 3;

    fn draw_quick_mode(&mut self, ctx: &egui::Context) {
        if let Some(prompt) = &mut self.password_prompt {
            let lang = self.language;
            let answer = egui::CentralPanel::default()
                .show(ctx, |ui| {
                    ui.add_space(14.0);
                    ui.heading(i18n::tr(lang, "Password required"));
                    ui.add_space(8.0);
                    Self::password_form(ui, lang, prompt)
                })
                .inner;
            match answer {
                Some(true) => {
                    self.submit_password();
                    ctx.request_repaint();
                }
                Some(false) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                None => {}
            }
            return;
        }
        let (
            busy,
            status,
            done,
            had_error,
            pct,
            cur_file,
            files_done,
            files_total,
            bytes_done,
            bytes_total,
            speed,
            eta_ms,
            elapsed_ms,
            output,
        ) = {
            let s = self.shared.lock().unwrap();
            let output = s.result.as_ref().and_then(|r| match r {
                OpResult::Extract(Ok(sum)) | OpResult::Create(Ok(sum)) => {
                    Some(sum.output_path.clone())
                }
                _ => None,
            });
            (
                s.busy,
                s.status.clone(),
                s.done,
                s.had_error,
                s.progress_pct,
                s.current_file.clone(),
                s.files_done,
                s.files_total,
                s.bytes_done,
                s.bytes_total,
                s.speed_mb_s,
                s.eta_ms,
                s.elapsed_ms,
                output,
            )
        };
        let lang = self.language;
        let is_quick = matches!(
            self.mode,
            LaunchMode::QuickExtract { .. } | LaunchMode::QuickCreate { .. }
        );

        // Close a quick window by itself after a success. On an error or a cancel
        // the window stays open, so the message can be read.
        let mut closes_in: Option<u64> = None;
        if is_quick && done && !had_error {
            let started = *self
                .quick_close_at
                .get_or_insert_with(std::time::Instant::now);
            let left = std::time::Duration::from_secs(Self::QUICK_AUTO_CLOSE_SECS)
                .saturating_sub(started.elapsed());
            if left.is_zero() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            closes_in = Some(left.as_secs() + 1);
        } else {
            self.quick_close_at = None;
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(14.0);
                ui.heading(
                    RichText::new(if matches!(self.mode, LaunchMode::QuickCreate { .. }) {
                        i18n::tr(lang, "RustyRAR — Creating Archive")
                    } else {
                        i18n::tr(lang, "RustyRAR — Extracting")
                    })
                    .size(18.0)
                    .strong(),
                );
                ui.add_space(8.0);
                ui.label(RichText::new(status).color(if had_error && !self.cancel.is_cancelled() {
                    Color32::from_rgb(248, 113, 113)
                } else {
                    Color32::GRAY
                }));
                ui.add_space(10.0);
                let frac = (pct / 100.0).clamp(0.0, 1.0);
                ui.add(
                    egui::ProgressBar::new(if done && !had_error { 1.0 } else { frac })
                        .desired_width(420.0)
                        .fill(ACCENT),
                );
                ui.label(RichText::new(format!("{:.0}%", frac * 100.0)).monospace());
                if busy {
                    if files_total > 0 {
                        ui.label(
                            RichText::new(i18n::trf(
                                lang,
                                "Files: {} / {}",
                                &[&files_done.to_string(), &files_total.to_string()],
                            ))
                            .small()
                            .monospace(),
                        );
                    }
                    if bytes_total > 0 {
                        ui.label(
                            RichText::new(i18n::trf(
                                lang,
                                "Size: {} / {}",
                                &[&fmt_bytes(bytes_done), &fmt_bytes(bytes_total)],
                            ))
                            .small()
                            .monospace(),
                        );
                    }
                    let mut parts: Vec<String> = Vec::new();
                    if speed > 0.0 {
                        parts.push(i18n::trf(lang, "Speed: {} MB/s", &[&format!("{speed:.1}")]));
                    }
                    if let Some(eta) = eta_ms {
                        parts.push(i18n::trf(
                            lang,
                            "ETA: {}s",
                            &[&format!("{:.0}", eta as f64 / 1000.0)],
                        ));
                    }
                    if elapsed_ms > 0 {
                        parts.push(i18n::trf(
                            lang,
                            "Elapsed: {}s",
                            &[&format!("{:.1}", elapsed_ms as f64 / 1000.0)],
                        ));
                    }
                    if !parts.is_empty() {
                        ui.label(RichText::new(parts.join("  ·  ")).small().monospace());
                    }
                    if !cur_file.is_empty() {
                        ui.label(RichText::new(cur_file).small().weak());
                    }
                } else if let Some(out) = output {
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(i18n::trf(lang, "Output: {}", &[&out.display().to_string()]))
                            .small()
                            .weak(),
                    );
                }
                ui.add_space(12.0);
                if busy {
                    if ui.button(i18n::tr(lang, "Cancel")).clicked() {
                        self.cancel.cancel();
                    }
                } else if ui.button(i18n::tr(lang, "Close")).clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if let Some(left) = closes_in {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(i18n::trf(lang, "Closes in {}s", &[&left.to_string()]))
                            .small()
                            .weak(),
                    );
                }
            });
        });
        if busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        } else if closes_in.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }

    fn smart_extract_target(listing: &ArchiveListing) -> ExtractTarget {
        let mut top = std::collections::HashSet::new();
        for e in &listing.entries {
            let clean = e.path.trim_start_matches(['/', '\\']);
            if let Some(first) = clean.split(['/', '\\']).find(|s| !s.is_empty()) {
                top.insert(first.to_owned());
            }
        }
        if top.len() <= 1 {
            ExtractTarget::Here
        } else {
            ExtractTarget::ToFolder
        }
    }

    fn toolbar_btn(ui: &mut egui::Ui, label: &str, glyph: &str, glyph_color: Color32, enabled: bool) -> bool {
        let desired = Vec2::new(66.0, 56.0);
        let (rect, resp) = ui.allocate_exact_size(
            desired,
            if enabled {
                egui::Sense::click()
            } else {
                egui::Sense::hover()
            },
        );
        let bg = if enabled && resp.hovered() {
            ui.visuals().widgets.hovered.bg_fill
        } else {
            Color32::TRANSPARENT
        };
        let stroke = if enabled && resp.hovered() {
            Stroke::new(1.0_f32, ACCENT)
        } else {
            Stroke::NONE
        };
        ui.painter().rect(rect, Rounding::same(4.0), bg, stroke);
        let gcol = if enabled { glyph_color } else { Color32::from_gray(110) };
        let tcol = if enabled { ui.visuals().text_color() } else { Color32::from_gray(110) };
        ui.painter().text(
            rect.center_top() + Vec2::new(0.0, 20.0),
            egui::Align2::CENTER_CENTER,
            glyph,
            egui::FontId::proportional(20.0),
            gcol,
        );
        ui.painter().text(
            rect.center_bottom() - Vec2::new(0.0, 11.0),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(11.5),
            tcol,
        );
        enabled && resp.clicked()
    }

    fn draw_main_ui(&mut self, ctx: &egui::Context) {
        let busy = self.shared.lock().unwrap().busy;
        let has_listing = self.listing.is_some();
        let dark = self.theme == ThemeMode::Dark;
        let chrome_bg = if dark {
            Color32::from_rgb(24, 24, 28)
        } else {
            Color32::from_rgb(246, 246, 246)
        };
        let border_col = if dark {
            Color32::from_rgb(48, 50, 56)
        } else {
            Color32::from_rgb(212, 212, 216)
        };

        // 1. Classic WinRAR Menu Bar
        egui::TopBottomPanel::top("menu_bar")
            .frame(Frame::none().fill(chrome_bg).inner_margin(Margin::symmetric(6.0, 2.0)))
            .show(ctx, |ui| {
                egui::menu::bar(ui, |ui| {
                    ui.menu_button(i18n::tr(self.language, "File"), |ui| {
                        if ui.button(i18n::tr(self.language, "Open Archive...")).clicked() {
                            ui.close_menu();
                            if let Some(p) = dialogs::open_archive_dialog(self.language) {
                                self.open_archive(p);
                            }
                        }
                        if ui.button(i18n::tr(self.language, "Create Archive...")).clicked() {
                            ui.close_menu();
                            self.show_create = true;
                        }
                        ui.separator();
                        if ui.button(i18n::tr(self.language, "Exit")).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                    ui.menu_button(i18n::tr(self.language, "Commands"), |ui| {
                        if ui.add_enabled(has_listing && !busy, egui::Button::new(i18n::tr(self.language, "Extract Here"))).clicked() {
                            ui.close_menu();
                            if let Some(l) = self.listing.clone() {
                                self.start_extract(l.archive_path, ExtractTarget::Here, Vec::new(), true);
                            }
                        }
                        if ui.add_enabled(has_listing && !busy, egui::Button::new(i18n::tr(self.language, "Extract to Folder"))).clicked() {
                            ui.close_menu();
                            if let Some(l) = self.listing.clone() {
                                self.start_extract(l.archive_path, ExtractTarget::ToFolder, Vec::new(), true);
                            }
                        }
                        if ui.add_enabled(has_listing && !busy, egui::Button::new(i18n::tr(self.language, "Smart Extract (BandiZip-style)"))).clicked() {
                            ui.close_menu();
                            if let Some(l) = self.listing.clone() {
                                let tgt = Self::smart_extract_target(&l);
                                self.start_extract(l.archive_path, tgt, Vec::new(), true);
                            }
                        }
                        if ui.add_enabled(has_listing && !busy, egui::Button::new(i18n::tr(self.language, "Extract To..."))).clicked() {
                            ui.close_menu();
                            if let Some(l) = self.listing.clone() {
                                if let Some(dir) = dialogs::pick_folder_dialog(self.language, "Select Extract Folder") {
                                    self.start_extract(l.archive_path, ExtractTarget::Custom(dir), Vec::new(), true);
                                }
                            }
                        }
                        ui.separator();
                        if ui.add_enabled(has_listing && !busy, egui::Button::new(i18n::tr(self.language, "Test Archive"))).clicked() {
                            ui.close_menu();
                            if let Some(l) = self.listing.clone() {
                                self.start_test(l.archive_path);
                            }
                        }
                    });
                    ui.menu_button(i18n::tr(self.language, "Tools"), |ui| {
                        if ui.button(i18n::tr(self.language, "Clear Current View")).clicked() {
                            ui.close_menu();
                            self.listing = None;
                            self.current_dir.clear();
                            self.filter.clear();
                        }
                    });
                    ui.menu_button(i18n::tr(self.language, "Options"), |ui| {
                        if ui.button(i18n::tr(self.language, "Settings...")).clicked() {
                            ui.close_menu();
                            self.show_settings = true;
                        }
                        ui.separator();
                        if ui.selectable_label(self.theme == ThemeMode::Light, i18n::tr(self.language, "Light Theme (Classic WinRAR)")).clicked() {
                            self.theme = ThemeMode::Light;
                            Self::save_theme(self.theme);
                            ui.close_menu();
                        }
                        if ui.selectable_label(self.theme == ThemeMode::Dark, i18n::tr(self.language, "Dark Theme")).clicked() {
                            self.theme = ThemeMode::Dark;
                            Self::save_theme(self.theme);
                            ui.close_menu();
                        }
                        ui.separator();
                        ui.menu_button(i18n::tr(self.language, "Language:"), |ui| {
                            for lang in i18n::Language::ALL {
                                if ui
                                    .selectable_label(self.language == lang, lang.label())
                                    .clicked()
                                {
                                    self.language = lang;
                                    Self::save_language(lang);
                                    ui.close_menu();
                                }
                            }
                        });
                    });
                    ui.menu_button(i18n::tr(self.language, "Help"), |ui| {
                        if ui.button(i18n::tr(self.language, "GitHub Repository")).clicked() {
                            ui.close_menu();
                            ctx.open_url(egui::OpenUrl::new_tab("https://github.com/Sujalx77/Rustyrar"));
                        }
                        ui.label(RichText::new(i18n::trf(self.language, "RustyRAR v{} by Sujalx7", &[APP_VERSION])).small().weak());
                    });
                });
            });

        // 2. Classic WinRAR Big Icon Toolbar
        egui::TopBottomPanel::top("toolbar")
            .frame(
                Frame::none()
                    .fill(chrome_bg)
                    .stroke(Stroke::new(1.0_f32, border_col))
                    .inner_margin(Margin::symmetric(8.0, 4.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if Self::toolbar_btn(ui, i18n::tr(self.language, "Add"), "➕", ACCENT, !busy) {
                        self.show_create = true;
                    }
                    if Self::toolbar_btn(ui, i18n::tr(self.language, "Open"), "📂", Color32::from_rgb(234, 179, 8), !busy) {
                        if let Some(p) = dialogs::open_archive_dialog(self.language) {
                            self.open_archive(p);
                        }
                    }
                    ui.separator();
                    if Self::toolbar_btn(ui, i18n::tr(self.language, "Extract To"), "📤", Color32::from_rgb(59, 130, 246), has_listing && !busy) {
                        if let Some(l) = self.listing.clone() {
                            if let Some(dir) = dialogs::pick_folder_dialog(self.language, "Select Extract Folder") {
                                self.start_extract(l.archive_path, ExtractTarget::Custom(dir), Vec::new(), true);
                            }
                        }
                    }
                    if Self::toolbar_btn(ui, i18n::tr(self.language, "Smart"), "⚡", Color32::from_rgb(34, 197, 94), has_listing && !busy) {
                        if let Some(l) = self.listing.clone() {
                            let tgt = Self::smart_extract_target(&l);
                            let mode_lbl = match tgt {
                                ExtractTarget::Here => {
                                    i18n::tr(self.language, "Here (single root item)")
                                }
                                ExtractTarget::ToFolder => {
                                    i18n::tr(self.language, "New subfolder (multiple items)")
                                }
                                ExtractTarget::Custom(_) => i18n::tr(self.language, "Custom"),
                            };
                            self.toast = Some(i18n::trf(
                                self.language,
                                "Smart Extract → {}",
                                &[mode_lbl],
                            ));
                            self.start_extract(l.archive_path, tgt, Vec::new(), true);
                        }
                    }
                    if Self::toolbar_btn(ui, i18n::tr(self.language, "Test"), "✔", Color32::from_rgb(16, 185, 129), has_listing && !busy) {
                        if let Some(l) = self.listing.clone() {
                            self.start_test(l.archive_path);
                        }
                    }
                    ui.separator();
                    if Self::toolbar_btn(ui, i18n::tr(self.language, "Find"), "🔍", Color32::from_rgb(96, 165, 250), has_listing) {
                        // Focus stays on filter box in address bar
                        self.toast = Some(i18n::tr(self.language, "Type in the Filter box on the right to search entries.").to_owned());
                    }
                    if Self::toolbar_btn(ui, i18n::tr(self.language, "Info"), "ℹ", Color32::from_rgb(56, 189, 248), true) {
                        self.show_settings = true;
                    }
                    #[cfg(not(windows))]
                    let set_lbl = i18n::tr(self.language, "Settings");
                    #[cfg(windows)]
                    let set_lbl = if self.update_available_dot {
                        i18n::tr(self.language, "Settings*")
                    } else {
                        i18n::tr(self.language, "Settings")
                    };
                    if Self::toolbar_btn(ui, set_lbl, "⚙", Color32::from_rgb(156, 163, 175), true) {
                        self.show_settings = true;
                    }
                });
            });

        // 3. Classic Address Bar Row
        egui::TopBottomPanel::top("addr_bar")
            .frame(
                Frame::none()
                    .fill(chrome_bg)
                    .stroke(Stroke::new(1.0_f32, border_col))
                    .inner_margin(Margin::symmetric(8.0, 4.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(tex) = &self.logo_tex {
                        ui.image((tex.id(), Vec2::splat(20.0)));
                    }
                    let filter_w = 190.0;
                    if let Some(listing) = self.listing.as_ref() {
                        let can_up = !self.current_dir.is_empty();
                        if ui
                            .add_enabled(can_up, egui::Button::new("⬆"))
                            .clicked()
                        {
                            self.current_dir = parent_dir(&self.current_dir);
                        }
                        let archive_name = listing
                            .archive_path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| listing.archive_path.to_string_lossy().into_owned());
                        let crumbs_w = (ui.available_width() - filter_w - 18.0).max(120.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(crumbs_w, 22.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ScrollArea::horizontal()
                                    .id_salt("addr_breadcrumbs")
                                    .show(ui, |ui| {
                                        let is_root = self.current_dir.is_empty();
                                        let root_label = if is_root {
                                            RichText::new(&archive_name).strong()
                                        } else {
                                            RichText::new(&archive_name)
                                        };
                                        if ui
                                            .selectable_label(is_root, root_label)
                                            .clicked()
                                        {
                                            self.current_dir.clear();
                                        }
                                        if !self.current_dir.is_empty() {
                                            let parts: Vec<String> = self
                                                .current_dir
                                                .split('/')
                                                .filter(|s| !s.is_empty())
                                                .map(ToOwned::to_owned)
                                                .collect();
                                            let mut acc = String::new();
                                            for (i, part) in parts.iter().enumerate() {
                                                if !acc.is_empty() {
                                                    acc.push('/');
                                                }
                                                acc.push_str(part);
                                                let target = acc.clone();
                                                let is_last = i + 1 == parts.len();
                                                ui.label(RichText::new("›").weak());
                                                let txt = if is_last {
                                                    RichText::new(part).strong()
                                                } else {
                                                    RichText::new(part)
                                                };
                                                if ui
                                                    .selectable_label(is_last, txt)
                                                    .clicked()
                                                {
                                                    self.current_dir = target;
                                                }
                                            }
                                        }
                                    });
                            },
                        );
                    } else {
                        let mut path_txt = i18n::tr(self.language, "Drop an archive here or click Open...").to_owned();
                        let addr_w = (ui.available_width() - filter_w - 22.0).max(160.0);
                        ui.add_enabled(
                            false,
                            egui::TextEdit::singleline(&mut path_txt).desired_width(addr_w),
                        );
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut self.filter)
                            .desired_width(filter_w)
                            .hint_text(i18n::tr(self.language, "Filter entries...")),
                    );
                });
            });

        // 4. Classic Bottom Status Bar
        egui::TopBottomPanel::bottom("status_bar")
            .frame(
                Frame::none()
                    .fill(chrome_bg)
                    .stroke(Stroke::new(1.0_f32, border_col))
                    .inner_margin(Margin::symmetric(10.0, 4.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if busy {
                        let (pct, cur_file) = {
                            let s = self.shared.lock().unwrap();
                            (s.progress_pct, s.current_file.clone())
                        };
                        let frac = (pct / 100.0).clamp(0.0, 1.0);
                        ui.add(egui::ProgressBar::new(frac).desired_width(220.0).fill(ACCENT));
                        ui.label(RichText::new(format!("{:.0}%", frac * 100.0)).monospace());
                        ui.label(cur_file);
                        if ui.button(i18n::tr(self.language, "Cancel")).clicked() {
                            self.cancel.cancel();
                        }
                        ctx.request_repaint_after(std::time::Duration::from_millis(60));
                    } else if let Some(err) = &self.last_error {
                        ui.label(RichText::new(err).color(Color32::from_rgb(248, 113, 113)).small());
                    } else if let Some(msg) = &self.toast {
                        ui.label(RichText::new(msg).color(Color32::from_rgb(34, 197, 94)).small());
                    } else if let Some(l) = &self.listing {
                        ui.label(
                            RichText::new(i18n::trf(
                                self.language,
                                "Total {} folders and {} files  •  {} unpacked ({} packed, {})",
                                &[
                                    &l.folder_count.to_string(),
                                    &l.entry_count.to_string(),
                                    &fmt_bytes(l.total_uncompressed),
                                    &fmt_bytes(l.archive_size),
                                    l.format_label.as_str(),
                                ],
                            ))
                            .small(),
                        );
                    } else {
                        ui.label(
                            RichText::new(i18n::trf(self.language, "RustyRAR v{}  •  ZIP / RAR / 7Z / TAR / ZST  •  Zero WebView2", &[APP_VERSION]))
                                .small()
                                .weak(),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(i18n::tr(self.language, "Made by Sujal🌸")).small().weak());
                    });
                });
            });

        // Handle drag-and-drop archive opening
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if let Some(first) = dropped.first() {
            self.open_archive(first.clone());
        }

        // 5. Classic Tight File List Table
        egui::CentralPanel::default().show(ctx, |ui| {
            if let Some(listing) = self.listing.clone() {
                let filter_lower = self.filter.trim().to_lowercase();
                let show_up = filter_lower.is_empty() && !self.current_dir.is_empty();
                let rows = build_dir_view(&listing.entries, &self.current_dir, &filter_lower);
                let mut navigate_to: Option<String> = None;

                if show_up
                    && !ctx.wants_keyboard_input()
                    && ctx.input(|i| i.key_pressed(egui::Key::Backspace))
                {
                    navigate_to = Some(parent_dir(&self.current_dir));
                }

                let folder_color = if self.theme == ThemeMode::Dark {
                    Color32::from_rgb(245, 190, 65)
                } else {
                    Color32::from_rgb(190, 130, 15)
                };

                ScrollArea::both()
                    .id_salt(("entries_scroll", &self.current_dir))
                    .auto_shrink([false; 2])
                    .show(ui, |ui| {
                    egui::Grid::new(("entries_grid", &self.current_dir))
                        .num_columns(7)
                        .striped(true)
                        .spacing([18.0, 3.0])
                        .min_col_width(68.0)
                        .show(ui, |ui| {
                            ui.strong(i18n::tr(self.language, "Name"));
                            ui.strong(i18n::tr(self.language, "Size"));
                            ui.strong(i18n::tr(self.language, "Type"));
                            ui.strong(i18n::tr(self.language, "Packed"));
                            ui.strong(i18n::tr(self.language, "Ratio"));
                            ui.strong(i18n::tr(self.language, "Modified"));
                            ui.strong(i18n::tr(self.language, "Method"));
                            ui.end_row();

                            if show_up {
                                let up_resp = ui
                                    .add(
                                        egui::Label::new(
                                            RichText::new("📁 ..").color(folder_color).strong(),
                                        )
                                        .selectable(false)
                                        .sense(egui::Sense::click()),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                                if up_resp.double_clicked() {
                                    navigate_to = Some(parent_dir(&self.current_dir));
                                }
                                ui.label("");
                                ui.label("");
                                ui.label("");
                                ui.label("");
                                ui.label("");
                                ui.label("");
                                ui.end_row();
                            }

                            for row in rows.iter().take(3000) {
                                let lock = if row.encrypted { " 🔒" } else { "" };
                                if row.is_dir {
                                    let label_txt = format!("📁 {}{lock}", row.display_name);
                                    let resp = ui
                                        .add(
                                            egui::Label::new(
                                                RichText::new(label_txt).color(folder_color),
                                            )
                                            .selectable(false)
                                            .sense(egui::Sense::click()),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                                    if resp.double_clicked() {
                                        navigate_to = Some(row.full_path.clone());
                                    }
                                } else {
                                    ui.add(
                                        egui::Label::new(format!("📄 {}{lock}", row.display_name))
                                            .selectable(false),
                                    );
                                }
                                ui.label(if row.is_dir {
                                    "".into()
                                } else {
                                    fmt_bytes(row.size)
                                });
                                let ext_type = if row.is_dir {
                                    i18n::tr(self.language, "File folder").to_owned()
                                } else {
                                    let base = row
                                        .display_name
                                        .rsplit('/')
                                        .next()
                                        .unwrap_or(&row.display_name);
                                    base.rsplit_once('.')
                                        .map(|(_, ext)| {
                                            i18n::trf(
                                                self.language,
                                                "{} File",
                                                &[&ext.to_ascii_uppercase()],
                                            )
                                        })
                                        .unwrap_or_else(|| i18n::tr(self.language, "File").to_owned())
                                };
                                ui.label(ext_type);
                                ui.label(
                                    row.compressed_size
                                        .map(fmt_bytes)
                                        .unwrap_or_else(|| "".into()),
                                );
                                ui.label(
                                    row.ratio
                                        .map(|r| format!("{r:.1}%"))
                                        .unwrap_or_else(|| "".into()),
                                );
                                ui.label(
                                    row.modified
                                        .as_deref()
                                        .map(|m| m.chars().take(16).collect::<String>().replace('T', " "))
                                        .unwrap_or_else(|| "".into()),
                                );
                                ui.label(row.method.as_deref().unwrap_or(""));
                                ui.end_row();
                            }
                        });
                });

                if let Some(next_dir) = navigate_to {
                    self.current_dir = next_dir;
                }
            } else {
                ui.vertical_centered(|ui| {
                    ui.add_space(120.0);
                    if let Some(tex) = &self.logo_tex {
                        ui.image((tex.id(), Vec2::splat(96.0)));
                    }
                    ui.add_space(14.0);
                    ui.heading(RichText::new(i18n::tr(self.language, "Drop an archive here to open")).size(22.0).strong());
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(i18n::tr(self.language, "Supports ZIP, RAR (extract), 7Z, TAR, TAR.GZ, TAR.ZST, GZ, and ZST"))
                            .weak(),
                    );
                    ui.add_space(18.0);
                    ui.horizontal(|ui| {
                        ui.add_space(ui.available_width() / 2.0 - 115.0);
                        if ui.button(i18n::tr(self.language, "Open Archive")).clicked() {
                            if let Some(p) = dialogs::open_archive_dialog(self.language) {
                                self.open_archive(p);
                            }
                        }
                        if ui.button(i18n::tr(self.language, "Create Archive")).clicked() {
                            self.show_create = true;
                        }
                    });
                });
            }
        });

        // Password prompt
        if let Some(prompt) = &mut self.password_prompt {
            let lang = self.language;
            let answer = egui::Window::new(i18n::tr(lang, "Password required"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| Self::password_form(ui, lang, prompt))
                .and_then(|r| r.inner)
                .flatten();
            match answer {
                Some(true) => {
                    self.submit_password();
                    ctx.request_repaint();
                }
                Some(false) => self.password_prompt = None,
                None => {}
            }
        }

        // Create Archive modal
        if self.show_create {
            let mut open = self.show_create;
            egui::Window::new(i18n::tr(self.language, "Create Archive"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_width(480.0)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        if ui.button(i18n::tr(self.language, "Add Files")).clicked() {
                            self.create_inputs.extend(dialogs::pick_files_dialog(self.language));
                        }
                        if ui.button(i18n::tr(self.language, "Add Folder")).clicked() {
                            if let Some(d) = dialogs::pick_folder_dialog(self.language, "Select Folder to Compress") {
                                self.create_inputs.push(d);
                            }
                        }
                        if ui.button(i18n::tr(self.language, "Clear")).clicked() {
                            self.create_inputs.clear();
                        }
                    });
                    ui.add_space(6.0);
                    Frame::none()
                        .rounding(Rounding::same(6.0))
                        .stroke(Stroke::new(1.0_f32, Color32::from_gray(70)))
                        .inner_margin(Margin::same(8.0))
                        .show(ui, |ui| {
                            if self.create_inputs.is_empty() {
                                ui.label(RichText::new(i18n::tr(self.language, "No files or folders selected.")).weak());
                            } else {
                                ScrollArea::vertical().max_height(130.0).show(ui, |ui| {
                                    for p in &self.create_inputs {
                                        ui.label(p.to_string_lossy());
                                    }
                                });
                            }
                        });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.label(i18n::tr(self.language, "Format:"));
                        for fmt in [
                            ArchiveFormat::Zip,
                            ArchiveFormat::SevenZ,
                            ArchiveFormat::Rar,
                            ArchiveFormat::TarGz,
                            ArchiveFormat::Tar,
                            ArchiveFormat::Zst,
                        ] {
                            ui.selectable_value(&mut self.create_format, fmt, fmt.label());
                        }
                    });
                    let rar_ready = !self.rar_exe_path.trim().is_empty()
                        && std::path::Path::new(self.rar_exe_path.trim()).is_file();
                    if self.create_format == ArchiveFormat::Rar {
                        if rar_ready {
                            ui.label(
                                RichText::new(i18n::trf(
                                    self.language,
                                    "Using external Rar.exe: {}",
                                    &[self.rar_exe_path.trim()],
                                ))
                                    .small()
                                    .color(Color32::from_rgb(89, 195, 123)),
                            );
                        } else {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(i18n::tr(self.language, "Creating .rar requires WinRAR's external Rar.exe."))
                                        .small()
                                        .color(Color32::from_rgb(245, 158, 11)),
                                );
                                if ui.small_button(i18n::tr(self.language, "Configure in Settings")).clicked() {
                                    self.show_settings = true;
                                }
                            });
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.label(i18n::tr(self.language, "Compression:"));
                        ui.selectable_value(&mut self.create_level, CompressionLevel::Store, i18n::tr(self.language, "Store"));
                        ui.selectable_value(&mut self.create_level, CompressionLevel::Fast, i18n::tr(self.language, "Fast"));
                        ui.selectable_value(&mut self.create_level, CompressionLevel::Normal, i18n::tr(self.language, "Normal"));
                        ui.selectable_value(&mut self.create_level, CompressionLevel::Maximum, i18n::tr(self.language, "Max"));
                    });
                    if self.create_format.supports_encryption() || self.create_format == ArchiveFormat::Rar {
                        ui.horizontal(|ui| {
                            ui.label(i18n::tr(self.language, "Password (optional):"));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.create_password)
                                    .password(true)
                                    .desired_width(220.0),
                            );
                        });
                    }
                    ui.add_space(12.0);
                    let can_go = !self.create_inputs.is_empty()
                        && !busy
                        && (self.create_format != ArchiveFormat::Rar || rar_ready);
                    if ui
                        .add_enabled(
                            can_go,
                            egui::Button::new(RichText::new(i18n::tr(self.language, "Create Archive")).color(Color32::WHITE))
                                .fill(ACCENT),
                        )
                        .clicked()
                    {
                        let ext = self.create_format.extension();
                        let stem = self
                            .create_inputs
                            .first()
                            .and_then(|p| p.file_stem())
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "archive".into());
                        let default_name = format!("{stem}.{ext}");
                        if let Some(out) = dialogs::save_archive_dialog(self.language, &default_name, ext) {
                            let pw = (!self.create_password.is_empty())
                                .then(|| self.create_password.clone());
                            let inputs = self.create_inputs.clone();
                            self.start_create_direct(inputs, out, self.create_format, self.create_level, pw);
                        }
                    }
                });
            self.show_create = open;
        }

        // Settings modal
        if self.show_settings {
            let mut open = self.show_settings;
            egui::Window::new(i18n::tr(self.language, "Settings"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_width(440.0)
                .show(ctx, |ui| {
                    let theme_before = self.theme;
                    ui.horizontal(|ui| {
                        ui.label(i18n::tr(self.language, "Color theme:"));
                        ui.selectable_value(&mut self.theme, ThemeMode::Dark, i18n::tr(self.language, "Dark"));
                        ui.selectable_value(&mut self.theme, ThemeMode::Light, i18n::tr(self.language, "Light"));
                    });
                    if self.theme != theme_before {
                        Self::save_theme(self.theme);
                    }
                    ui.horizontal(|ui| {
                        ui.label(i18n::tr(self.language, "Language:"));
                        let mut chosen = self.language;
                        egui::ComboBox::from_id_salt("language_select")
                            .selected_text(chosen.label())
                            .show_ui(ui, |ui| {
                                for lang in i18n::Language::ALL {
                                    ui.selectable_value(&mut chosen, lang, lang.label());
                                }
                            });
                        if chosen != self.language {
                            self.language = chosen;
                            Self::save_language(chosen);
                        }
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.strong(i18n::tr(self.language, "External RAR Encoder (optional, Total Commander style)"));
                    ui.label(
                        RichText::new(i18n::tr(self.language, "Point to WinRAR's Rar.exe to enable creating .rar archives without bundling proprietary code."))
                            .small()
                            .weak(),
                    );
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut self.rar_exe_path)
                                    .desired_width(260.0)
                                    .hint_text(r"C:\Program Files\WinRAR\Rar.exe"),
                            )
                            .changed()
                        {
                            Self::save_rar_exe_path(&self.rar_exe_path);
                        }
                        if ui.button(i18n::tr(self.language, "Browse...")).clicked() {
                            if let Some(p) = dialogs::pick_rar_exe_dialog(self.language) {
                                self.rar_exe_path = p.to_string_lossy().into_owned();
                                Self::save_rar_exe_path(&self.rar_exe_path);
                            }
                        }
                        if ui.button(i18n::tr(self.language, "Auto-detect")).clicked() {
                            if let Some(p) = Self::detect_rar_exe() {
                                self.rar_exe_path = p.to_string_lossy().into_owned();
                                Self::save_rar_exe_path(&self.rar_exe_path);
                                self.toast = Some(i18n::trf(
                                    self.language,
                                    "Found Rar.exe: {}",
                                    &[&self.rar_exe_path],
                                ));
                            } else {
                                self.last_error = Some(i18n::tr(self.language, "Rar.exe not found in default WinRAR paths or PATH.").to_owned());
                            }
                        }
                    });
                    let rar_ok = !self.rar_exe_path.trim().is_empty()
                        && std::path::Path::new(self.rar_exe_path.trim()).is_file();
                    ui.label(
                        RichText::new(if rar_ok {
                            i18n::tr(self.language, "Status: Rar.exe found — creating .rar archives is enabled.")
                        } else {
                            i18n::tr(self.language, "Status: Not configured (extracting .rar still works built-in).")
                        })
                        .small()
                        .color(if rar_ok {
                            Color32::from_rgb(89, 195, 123)
                        } else {
                            Color32::GRAY
                        }),
                    );
                    ui.separator();
                    #[cfg(windows)]
                    {
                        let mut enabled = self.ctx_menu_enabled;
                        if ui
                            .checkbox(&mut enabled, i18n::tr(self.language, "Windows Explorer right-click menu (HKCU, no admin)"))
                            .changed()
                        {
                            match context_menu::set_enabled(enabled, self.language) {
                                Ok(st) => self.ctx_menu_enabled = st.enabled,
                                Err(e) => self.last_error = Some(e),
                            }
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.strong(i18n::tr(self.language, "Updates"));
                            ui.label(RichText::new(i18n::trf(self.language, "Current: v{}", &[APP_VERSION])).weak());
                            if ui
                                .add_enabled(!self.update_checking, egui::Button::new(i18n::tr(self.language, "Check now")))
                                .clicked()
                            {
                                self.trigger_update_check(ctx.clone());
                            }
                        });
                        if self.update_checking {
                            ui.label(RichText::new(i18n::tr(self.language, "Checking GitHub Releases...")).weak());
                        } else if let Some(err) = &self.update_error {
                            ui.label(RichText::new(err).color(Color32::from_rgb(248, 113, 113)).small());
                        } else if let Some(info) = self.update_info.clone() {
                            if info.update_available {
                                ui.label(
                                    RichText::new(i18n::trf(
                                        self.language,
                                        "New version v{} available!",
                                        &[&info.latest_version],
                                    ))
                                        .color(ACCENT)
                                        .strong(),
                                );
                                if let (Some(url), Some(name)) = (info.installer_url, info.installer_name) {
                                    if ui.button(i18n::tr(self.language, "Download & Install Update")).clicked() {
                                        if let Err(e) = updater::download_and_launch_installer(&url, &name) {
                                            self.update_error = Some(e);
                                        } else {
                                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                        }
                                    }
                                }
                            } else {
                                ui.label(
                                    RichText::new(i18n::tr(self.language, "You are on the latest version."))
                                        .color(Color32::from_rgb(89, 195, 123)),
                                );
                            }
                        }
                        ui.separator();
                    }
                    ui.horizontal(|ui| {
                        ui.label(i18n::tr(self.language, "About RustyRAR by Sujalx7 —"));
                        ui.hyperlink_to("github.com/Sujalx77/Rustyrar", GITHUB_URL);
                    });
                });
            self.show_settings = open;
        }
    }
}

impl eframe::App for RustyRarApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.apply_theme(ctx);
        self.poll_shared();
        match self.mode {
            LaunchMode::QuickExtract { .. } | LaunchMode::QuickCreate { .. } => {
                self.draw_quick_mode(ctx);
            }
            LaunchMode::Normal(_) => {
                self.draw_main_ui(ctx);
            }
        }
    }
}

fn main() -> eframe::Result<()> {
    let mode = parse_launch_mode();
    let is_quick = matches!(
        mode,
        LaunchMode::QuickExtract { .. } | LaunchMode::QuickCreate { .. }
    );
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(APP_TITLE)
        .with_app_id("dev.rustyrar.app")
        .with_inner_size(if is_quick {
            [500.0, 300.0]
        } else {
            [1040.0, 680.0]
        })
        .with_min_inner_size(if is_quick {
            [440.0, 240.0]
        } else {
            [720.0, 460.0]
        });
    if let Some(icon) = load_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        APP_TITLE,
        options,
        Box::new(move |cc| Ok(Box::new(RustyRarApp::new(cc, mode)))),
    )
}

#[derive(Debug, Clone)]
struct DisplayRow {
    display_name: String,
    full_path: String,
    is_dir: bool,
    size: u64,
    compressed_size: Option<u64>,
    ratio: Option<f64>,
    modified: Option<String>,
    method: Option<String>,
    encrypted: bool,
}

fn normalize_archive_path(path: &str) -> String {
    path.replace('\\', "/")
        .split('/')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

fn parent_dir(current_dir: &str) -> String {
    match current_dir.rsplit_once('/') {
        Some((parent, _)) => parent.to_owned(),
        None => String::new(),
    }
}

fn build_dir_view(entries: &[ArchiveEntry], current_dir: &str, filter_lower: &str) -> Vec<DisplayRow> {
    if !filter_lower.is_empty() {
        let mut out: Vec<DisplayRow> = entries
            .iter()
            .filter(|e| e.path.to_lowercase().contains(filter_lower))
            .map(|e| {
                let norm = normalize_archive_path(&e.path);
                DisplayRow {
                    display_name: norm.clone(),
                    full_path: norm,
                    is_dir: e.is_dir,
                    size: e.size,
                    compressed_size: e.compressed_size,
                    ratio: e.ratio,
                    modified: e.modified.clone(),
                    method: e.method.clone(),
                    encrypted: e.encrypted,
                }
            })
            .collect();
        out.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()))
        });
        return out;
    }

    let prefix = if current_dir.is_empty() {
        String::new()
    } else {
        format!("{current_dir}/")
    };

    let mut folders: std::collections::BTreeMap<String, DisplayRow> =
        std::collections::BTreeMap::new();
    let mut files: Vec<DisplayRow> = Vec::new();

    for e in entries {
        let norm = normalize_archive_path(&e.path);
        if norm.is_empty() {
            continue;
        }
        let rest = if prefix.is_empty() {
            norm.as_str()
        } else if let Some(r) = norm.strip_prefix(&prefix) {
            r
        } else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }

        if let Some((dir_name, _)) = rest.split_once('/') {
            let full = if prefix.is_empty() {
                dir_name.to_owned()
            } else {
                format!("{prefix}{dir_name}")
            };
            folders.entry(dir_name.to_lowercase()).or_insert_with(|| DisplayRow {
                display_name: dir_name.to_owned(),
                full_path: full,
                is_dir: true,
                size: 0,
                compressed_size: None,
                ratio: None,
                modified: None,
                method: None,
                encrypted: false,
            });
        } else if e.is_dir {
            let full = if prefix.is_empty() {
                rest.to_owned()
            } else {
                format!("{prefix}{rest}")
            };
            let entry = folders.entry(rest.to_lowercase()).or_insert_with(|| DisplayRow {
                display_name: rest.to_owned(),
                full_path: full.clone(),
                is_dir: true,
                size: 0,
                compressed_size: None,
                ratio: None,
                modified: None,
                method: None,
                encrypted: e.encrypted,
            });
            entry.modified = e.modified.clone().or_else(|| entry.modified.clone());
            entry.method = e.method.clone().or_else(|| entry.method.clone());
            entry.encrypted |= e.encrypted;
        } else {
            files.push(DisplayRow {
                display_name: rest.to_owned(),
                full_path: norm,
                is_dir: false,
                size: e.size,
                compressed_size: e.compressed_size,
                ratio: e.ratio,
                modified: e.modified.clone(),
                method: e.method.clone(),
                encrypted: e.encrypted,
            });
        }
    }

    let mut out: Vec<DisplayRow> = folders.into_values().collect();
    files.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));
    out.extend(files);
    out
}

#[cfg(test)]
mod dir_view_tests {
    use super::*;

    fn mk(path: &str, is_dir: bool, size: u64) -> ArchiveEntry {
        ArchiveEntry {
            path: path.to_owned(),
            name: path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned(),
            is_dir,
            size,
            compressed_size: (!is_dir).then_some(size / 2),
            ratio: (!is_dir).then_some(50.0),
            modified: Some("2026-11-20T16:10:00".to_owned()),
            method: Some(if is_dir { "Stored" } else { "Deflated" }.to_owned()),
            encrypted: false,
            parent: String::new(),
            crc32: None,
        }
    }

    #[test]
    fn root_shows_only_top_level_and_synthesizes_virtual_dirs() {
        let entries = vec![
            mk("TryLook.app/Contents/MacOS/app", false, 100),
            mk("TryLook.app/Contents/Info.plist", false, 20),
            mk("README.md", false, 10),
        ];
        let rows = build_dir_view(&entries, "", "");
        assert_eq!(rows.len(), 2);
        assert!(rows[0].is_dir);
        assert_eq!(rows[0].display_name, "TryLook.app");
        assert!(!rows[1].is_dir);
        assert_eq!(rows[1].display_name, "README.md");
    }

    #[test]
    fn subfolder_shows_direct_children_folders_first() {
        let entries = vec![
            mk("TryLook.app/Contents/", true, 0),
            mk("TryLook.app/Contents/MacOS/app", false, 100),
            mk("TryLook.app/Contents/Resources/icon.icns", false, 40),
            mk("TryLook.app/Contents/Info.plist", false, 20),
            mk("README.md", false, 10),
        ];
        let rows = build_dir_view(&entries, "TryLook.app/Contents", "");
        let names: Vec<&str> = rows.iter().map(|r| r.display_name.as_str()).collect();
        assert_eq!(names, vec!["MacOS", "Resources", "Info.plist"]);
    }

    #[test]
    fn filter_searches_across_all_levels() {
        let entries = vec![
            mk("TryLook.app/Contents/Resources/icon.icns", false, 40),
            mk("README.md", false, 10),
        ];
        let rows = build_dir_view(&entries, "TryLook.app", "icon");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].display_name, "TryLook.app/Contents/Resources/icon.icns");
    }
}
