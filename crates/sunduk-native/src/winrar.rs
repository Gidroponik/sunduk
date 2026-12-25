//! Creating and changing `.rar` files with the user's own copy of WinRAR.

use sunduk_core::{
    ArchiveFormat, CancelToken, CompressionLevel, CreateOptions, OperationSummary,
    ProgressTracker, SundukError, UpdateOptions,
};
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use windows_sys::Win32::Globalization::{CP_OEMCP, MultiByteToWideChar};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// What only the RAR format has.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RarExtras {
    /// Size of one volume, in megabytes.
    pub volume_mb: Option<u32>,
    pub solid: bool,
    pub recovery: bool,
    pub self_extracting: bool,
    pub lock: bool,
    /// Rar.exe reads the archive back when it is ready.
    pub test: bool,
}

/// Looks for Rar.exe where WinRAR installs it, then in `PATH`.
pub fn find() -> Option<PathBuf> {
    let installed = ["ProgramFiles", "ProgramFiles(x86)"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|dir| PathBuf::from(dir).join("WinRAR").join("Rar.exe"));
    let in_path = std::env::var_os("PATH").unwrap_or_default();
    let in_path: Vec<_> = std::env::split_paths(&in_path).map(|dir| dir.join("rar.exe")).collect();
    installed.chain(in_path).find(|path| path.is_file())
}

fn switches(level: CompressionLevel, password: Option<&str>, threads: usize) -> Vec<OsString> {
    let level = match level {
        CompressionLevel::Store => "-m0",
        CompressionLevel::Fast => "-m1",
        CompressionLevel::Normal => "-m3",
        CompressionLevel::Maximum => "-m5",
    };
    let mut switches: Vec<OsString> = ["-r", "-ep1", "-y", "-scul", level].map(Into::into).into();
    if let Some(password) = password.filter(|password| !password.is_empty()) {
        switches.push(format!("-p{password}").into());
    }
    if threads > 0 {
        switches.push(format!("-mt{threads}").into());
    }
    switches
}

pub fn create(
    rar_exe: &Path,
    options: &CreateOptions,
    extras: &RarExtras,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<OperationSummary, SundukError> {
    let started = Instant::now();
    let output = &options.output_path;
    // Rar.exe adds to an existing archive; the new one must hold only the chosen files.
    // Volumes of an older one would be taken for a part of it.
    let old = if extras.volume_mb.is_some() { volumes(output) } else { Vec::new() };
    for path in old.iter().chain([output]).filter(|path| path.exists()) {
        fs::remove_file(path)?;
    }
    let mut command = vec!["a".into()];
    command.extend(switches(options.level, options.password.as_deref(), options.threads));
    let mut add = |on: bool, switch: &str| {
        if on {
            command.push(switch.into());
        }
    };
    add(extras.solid, "-s");
    add(extras.recovery, "-rr3p");
    add(extras.self_extracting, "-sfx");
    add(extras.lock, "-k");
    add(extras.test, "-t");
    if let Some(size) = extras.volume_mb {
        add(true, &format!("-v{size}m"));
    }
    let list = ListFile::new(options.inputs.iter().map(|path| path.as_os_str().encode_wide()))?;
    let files = measure(&options.inputs, tracker);
    let result = run(rar_exe, command, output, &list, tracker, cancel);
    let written = match extras.volume_mb {
        // Everything may have fitted into one file.
        Some(_) => Some(volumes(output)).filter(|found| !found.is_empty()),
        None => None,
    };
    let written = written.unwrap_or_else(|| vec![output.clone()]);
    if let Err(error) = result {
        for path in written {
            let _ = fs::remove_file(path);
        }
        return Err(error);
    }
    let first = written.first().unwrap_or(output).clone();
    Ok(summary(first, files, tracker, started))
}

pub fn update(
    rar_exe: &Path,
    options: &UpdateOptions,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<OperationSummary, SundukError> {
    let started = Instant::now();
    let archive = &options.archive_path;
    if !options.delete.is_empty() {
        let names: Vec<String> = options.delete.iter().map(|name| name.replace('/', "\\")).collect();
        let list = ListFile::new(names.iter().map(|name| name.encode_utf16()))?;
        let mut command: Vec<OsString> = ["d", "-y", "-scul"].map(Into::into).into();
        if let Some(password) = options.password.as_deref().filter(|text| !text.is_empty()) {
            command.push(format!("-p{password}").into());
        }
        run(rar_exe, command, archive, &list, tracker, cancel)?;
    }
    let mut files = 0;
    if !options.inputs.is_empty() {
        let mut command = vec!["a".into()];
        command.extend(switches(options.level, options.password.as_deref(), options.threads));
        if !options.folder.is_empty() {
            command.push(format!("-ap{}", options.folder.replace('/', "\\")).into());
        }
        let list = ListFile::new(options.inputs.iter().map(|path| path.as_os_str().encode_wide()))?;
        files = measure(&options.inputs, tracker);
        run(rar_exe, command, archive, &list, tracker, cancel)?;
    }
    Ok(summary(archive.clone(), files, tracker, started))
}

fn summary(
    output_path: PathBuf,
    files: u64,
    tracker: &ProgressTracker,
    started: Instant,
) -> OperationSummary {
    let elapsed = started.elapsed();
    let bytes = tracker.snapshot().bytes_total;
    OperationSummary {
        output_path,
        format: ArchiveFormat::Rar,
        files_processed: files,
        bytes_processed: bytes,
        elapsed_ms: elapsed.as_millis() as u64,
        average_speed_mb_s: bytes as f64 / (1024.0 * 1024.0) / elapsed.as_secs_f64().max(0.001),
    }
}

/// Whether the new archive would replace volumes of another one.
pub fn has_volumes(output: &Path, extras: &RarExtras) -> bool {
    extras.volume_mb.is_some() && !volumes(output).is_empty()
}

/// All files of an archive, which may be only the first of its volumes.
pub fn all_parts(archive: &Path) -> Vec<PathBuf> {
    let stem = archive.file_stem().unwrap_or_default().to_string_lossy();
    let name = stem.rsplit_once('.').filter(|(_, part)| {
        let number = part.get(..4).filter(|text| text.eq_ignore_ascii_case("part"));
        number.is_some() && part.len() > 4 && part[4..].bytes().all(|byte| byte.is_ascii_digit())
    });
    let parts = name.map(|(name, _)| volumes(&archive.with_file_name(format!("{name}.rar"))));
    match parts {
        Some(parts) if parts.iter().any(|part| part == archive) => parts,
        _ => vec![archive.to_path_buf()],
    }
}

/// `name.part1.rar`, `name.part2.rar` and so on, in order.
fn volumes(output: &Path) -> Vec<PathBuf> {
    let stem = output.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    let folder = output.parent().unwrap_or(Path::new("."));
    let mut found: Vec<(u32, PathBuf)> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            let rest = name.strip_prefix(&stem)?.strip_prefix(".part")?;
            let number = rest.strip_suffix(".rar").or(rest.strip_suffix(".exe"))?.parse().ok()?;
            Some((number, entry.path()))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, path)| path).collect()
}

/// Counts the files and tells the progress how much there is to do.
fn measure(inputs: &[PathBuf], tracker: &ProgressTracker) -> u64 {
    let (mut files, mut bytes) = (0, 0);
    let mut open = inputs.to_vec();
    while let Some(path) = open.pop() {
        let Ok(meta) = fs::symlink_metadata(&path) else { continue };
        if meta.is_dir() {
            open.extend(fs::read_dir(&path).into_iter().flatten().flatten().map(|entry| entry.path()));
        } else {
            files += 1;
            bytes += meta.len();
        }
    }
    tracker.set_totals(files, bytes);
    files
}

/// Names for Rar.exe. A command line would be too short for many of them.
struct ListFile(PathBuf);

impl ListFile {
    fn new(
        names: impl Iterator<Item = impl Iterator<Item = u16>>,
    ) -> Result<Self, SundukError> {
        static NUMBER: AtomicU32 = AtomicU32::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let folder = crate::drag::temp_root();
        fs::create_dir_all(&folder)?;
        let mut text = vec![0xFEFFu16];
        for name in names {
            text.extend(name);
            text.extend([u16::from(b'\r'), u16::from(b'\n')]);
        }
        let path = folder.join(format!("{}-{number}.lst", std::process::id()));
        let bytes: Vec<u8> = text.into_iter().flat_map(u16::to_le_bytes).collect();
        fs::write(&path, bytes)?;
        Ok(Self(path))
    }
}

impl Drop for ListFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn run(
    rar_exe: &Path,
    command: Vec<OsString>,
    archive: &Path,
    list: &ListFile,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<(), SundukError> {
    let mut names = OsString::from("@");
    names.push(&list.0);
    let mut process = Command::new(rar_exe)
        .args(command)
        .arg("--")
        .arg(archive)
        .arg(names)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;

    // The pipes are read on the side, so that Rar.exe never waits for a full one.
    let mut errors = process.stderr.take().expect("the pipe was asked for");
    let errors = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = errors.read_to_end(&mut text);
        from_oem(&text).trim().to_owned()
    });
    let mut output = process.stdout.take().expect("the pipe was asked for");
    let state = Arc::new(Mutex::new((0u64, String::new())));
    let reader = std::thread::spawn({
        let state = state.clone();
        move || {
            let mut parser = Output::default();
            let mut buf = [0; 4096];
            while let Ok(count @ 1..) = output.read(&mut buf) {
                parser.feed(&buf[..count]);
                *state.lock().unwrap_or_else(PoisonError::into_inner) =
                    (parser.percent, parser.file.clone());
            }
        }
    });

    let total = tracker.snapshot().bytes_total;
    let mut told = 0;
    let status = loop {
        let (percent, file) = state.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let done = (total as u128 * u128::from(percent) / 100) as u64;
        if done > told {
            tracker.inc_bytes(done - told);
            told = done;
        }
        tracker.set_current_file(file);
        if let Some(status) = process.try_wait()? {
            break status;
        }
        if cancel.is_cancelled() {
            let _ = process.kill();
            let _ = process.wait();
            return Err(SundukError::Cancelled);
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = reader.join();
    let errors = errors.join().unwrap_or_default();
    match status.code() {
        Some(0) => Ok(()),
        Some(11) => Err(SundukError::InvalidPassword),
        // Without a console it cannot ask for a password.
        _ if errors.contains("stdin") => Err(SundukError::PasswordRequired),
        _ => {
            let reason = errors.lines().rfind(|line| !line.trim().is_empty()).unwrap_or("Rar.exe");
            Err(SundukError::Other(format!("{} ({status})", reason.trim())))
        }
    }
}

/// Picks the percent and the current file out of what Rar.exe prints for people.
#[derive(Default)]
struct Output {
    line: Vec<u8>,
    percent: u64,
    file: String,
}

impl Output {
    fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            match byte {
                // It takes the last percent back with backspaces and prints the next one.
                b'%' => {
                    let digits = self.line.iter().rev().take_while(|byte| byte.is_ascii_digit());
                    let start = self.line.len() - digits.count();
                    let number = std::str::from_utf8(&self.line[start..]).unwrap_or_default();
                    if let Ok(percent @ 0..=100) = number.parse() {
                        self.percent = percent;
                    }
                }
                8 => {
                    self.name_from_line();
                }
                b'\r' | b'\n' => {
                    self.name_from_line();
                    self.line.clear();
                }
                _ => self.line.push(byte),
            }
        }
    }

    /// `Adding    C:\folder\file     ` with the word in the language of WinRAR.
    fn name_from_line(&mut self) {
        let Some(at) = self.line.windows(4).position(|part| part == b"    ") else { return };
        let name = from_oem(&self.line[at..]);
        let name = name.trim();
        if let Some((_, name)) = name.rsplit_once('\\') {
            let end = name.find("     ").unwrap_or(name.len());
            name[..end].clone_into(&mut self.file);
        }
    }
}

/// Decodes text in the code page of the console.
fn from_oem(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let mut wide = vec![0u16; bytes.len()];
    let count = unsafe {
        MultiByteToWideChar(
            CP_OEMCP,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            wide.as_mut_ptr(),
            wide.len() as i32,
        )
    };
    String::from_utf16_lossy(&wide[..count.max(0) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;
    use sunduk_core::{list_archive, test_archive};

    #[test]
    fn progress_is_read_from_the_output() {
        let mut output = Output::default();
        output.feed(b"\r\nAdding    C:\\in\\a.txt     \x08\x08\x08\x08 12%\x08\x08");
        assert_eq!((output.percent, output.file.as_str()), (12, "a.txt"));
        output.feed(b"\x08\x08 57%\x08\x08\x08\x08\x08  OK \r\nAdding    C:\\in\\b 5.bin     ");
        output.feed(b"\x08\x08\x08\x08100%");
        assert_eq!((output.percent, output.file.as_str()), (100, "b 5.bin"));
    }

    /// Runs only where WinRAR is installed.
    #[test]
    fn rar_files_are_created_and_changed() {
        let Some(exe) = find() else { return };
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("папка");
        fs::create_dir_all(input.join("sub")).unwrap();
        fs::write(input.join("sub/один [1].txt"), "one").unwrap();
        fs::write(input.join("два.txt"), "two").unwrap();
        let noise: Vec<u8> = (0..1_500_000u64).map(|i| (i.wrapping_mul(i) >> 7) as u8).collect();
        fs::write(input.join("noise.bin"), &noise).unwrap();

        let tracker = ProgressTracker::noop("");
        let cancel = CancelToken::new();
        let mut options = CreateOptions {
            inputs: vec![input.clone()],
            output_path: dir.path().join("a.rar"),
            format: ArchiveFormat::Rar,
            level: CompressionLevel::Fast,
            password: Some("секрет".into()),
            threads: 2,
        };
        let done = create(&exe, &options, &RarExtras::default(), &tracker, &cancel).unwrap();
        assert_eq!((done.files_processed, done.bytes_processed), (3, 1_500_006));
        assert_eq!(tracker.snapshot().bytes_done, 1_500_006);
        assert!(matches!(
            test_archive(&options.output_path, Some("no"), &tracker, &cancel),
            Err(SundukError::InvalidPassword)
        ));

        let change = UpdateOptions {
            archive_path: options.output_path.clone(),
            inputs: vec![input.join("два.txt")],
            folder: "новая/глубже".into(),
            delete: vec!["папка/sub".into(), "папка/noise.bin".into()],
            level: CompressionLevel::Normal,
            password: options.password.clone(),
            threads: 0,
        };
        update(&exe, &change, &tracker, &cancel).unwrap();
        let listing = list_archive(&options.output_path, None).unwrap();
        let mut files: Vec<_> =
            listing.entries.iter().filter(|e| !e.is_dir).map(|e| e.path.as_str()).collect();
        files.sort();
        assert_eq!(files, ["новая/глубже/два.txt", "папка/два.txt"]);

        options.output_path = dir.path().join("v.rar");
        options.password = None;
        options.level = CompressionLevel::Store;
        let extras = RarExtras { volume_mb: Some(1), solid: true, lock: true, ..Default::default() };
        let done = create(&exe, &options, &extras, &tracker, &cancel).unwrap();
        assert_eq!(done.output_path, dir.path().join("v.part1.rar"));
        assert!(test_archive(&done.output_path, None, &tracker, &cancel).unwrap().ok);
        assert!(!list_archive(&done.output_path, None).unwrap().entries.iter().any(|e| e.encrypted));
        assert!(all_parts(&done.output_path).len() > 1);
        assert_eq!(all_parts(&change.archive_path).len(), 1);

        // A new archive in place of the volumes leaves nothing of them.
        assert!(has_volumes(&options.output_path, &extras));
        options.inputs = vec![input.join("два.txt")];
        let extras = RarExtras { self_extracting: true, test: true, ..extras };
        options.output_path = dir.path().join("v.exe");
        let done = create(&exe, &options, &extras, &tracker, &cancel).unwrap();
        assert_eq!(done.output_path, dir.path().join("v.exe"));
        assert!(!has_volumes(&options.output_path, &extras));

        // Rar.exe must not wait for a password that nobody can type.
        let secret = dir.path().join("h.rar");
        let status = Command::new(&exe).args(["a", "-ep", "-hpx"]).arg(&secret).args(&options.inputs)
            .stdout(Stdio::null()).status().unwrap();
        assert!(status.success());
        let mut change = UpdateOptions { archive_path: secret, password: None, ..change };
        change.delete.clear();
        let refused = update(&exe, &change, &tracker, &cancel);
        assert!(matches!(refused, Err(SundukError::PasswordRequired)), "{refused:?}");
        change.password = Some("x".into());
        update(&exe, &change, &tracker, &cancel).unwrap();
        assert_eq!(fs::read_dir(crate::drag::temp_root()).unwrap().flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "lst")).count(), 0);
    }
}
