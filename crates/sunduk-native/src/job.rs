//! One long operation: it runs on its own thread, the interface only reads its state.

use crate::i18n::Language;
use crate::sysops;
use crate::winrar::{self, RarExtras};
use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter};
use sunduk_core::{
    ArchiveFormat, CancelToken, CreateOptions, ExtractOptions, OperationSummary, ProgressEvent,
    ProgressTracker, SundukError, UpdateOptions, create_archive, extract_archive,
    resolve_extract_destination, test_archive, update_archive,
};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// How often the progress on screen is updated.
const TICK: Duration = Duration::from_millis(100);

#[derive(Debug, Clone)]
pub struct Task {
    pub work: Work,
    pub after: After,
}

#[derive(Debug, Clone)]
pub enum Work {
    Extract(ExtractOptions),
    Create { options: CreateOptions, rar_exe: Option<PathBuf>, extras: RarExtras },
    Update { options: UpdateOptions, rar_exe: Option<PathBuf> },
    Test { archive: PathBuf, password: Option<String> },
}

/// What follows a successful operation.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct After {
    /// Reads the new archive back.
    pub test: bool,
    /// Packed files, or an unpacked archive, go to the Recycle Bin.
    pub delete_source: bool,
    pub open_folder: bool,
    pub email: bool,
}

impl From<Work> for Task {
    fn from(work: Work) -> Self {
        Self { work, after: After::default() }
    }
}

impl Task {
    /// The archive that is read or written.
    pub fn archive(&self) -> &Path {
        match &self.work {
            Work::Extract(options) => &options.archive_path,
            Work::Create { options, .. } => &options.output_path,
            Work::Update { options, .. } => &options.archive_path,
            Work::Test { archive, .. } => archive,
        }
    }

    /// Where the result goes.
    pub fn destination(&self) -> Option<PathBuf> {
        match &self.work {
            Work::Extract(options) => {
                Some(resolve_extract_destination(&options.archive_path, &options.target))
            }
            Work::Create { options, .. } => Some(options.output_path.clone()),
            Work::Update { .. } | Work::Test { .. } => None,
        }
    }

    pub fn password(&self) -> Option<&String> {
        match &self.work {
            Work::Extract(ExtractOptions { password, .. })
            | Work::Create { options: CreateOptions { password, .. }, .. }
            | Work::Update { options: UpdateOptions { password, .. }, .. }
            | Work::Test { password, .. } => password.as_ref(),
        }
    }

    pub fn with_password(mut self, new: String) -> Self {
        match &mut self.work {
            Work::Extract(ExtractOptions { password, .. })
            | Work::Create { options: CreateOptions { password, .. }, .. }
            | Work::Update { options: UpdateOptions { password, .. }, .. }
            | Work::Test { password, .. } => *password = Some(new),
        }
        self
    }

    pub fn replacing_files(mut self) -> Self {
        if let Work::Extract(options) = &mut self.work {
            options.overwrite = true;
        }
        self
    }

    /// Rar.exe is a separate program and does not know about our pause.
    fn runs_rar(&self) -> bool {
        match &self.work {
            Work::Create { options, .. } => options.format == ArchiveFormat::Rar,
            Work::Update { rar_exe, .. } => rar_exe.is_some(),
            _ => false,
        }
    }

    fn run(&self, tracker: &ProgressTracker, cancel: &CancelToken) -> Result<Report, SundukError> {
        let mut report: Report = match &self.work {
            Work::Extract(options) => extract_archive(options, 0, tracker, cancel)?.into(),
            Work::Create { options, rar_exe, extras } if options.format == ArchiveFormat::Rar => {
                let exe = rar_exe.as_deref().ok_or_else(|| {
                    SundukError::UnsupportedFormat("RAR without Rar.exe".to_owned())
                })?;
                let extras = RarExtras { test: self.after.test, ..extras.clone() };
                winrar::create(exe, options, &extras, tracker, cancel)?.into()
            }
            Work::Create { options, .. } => create_archive(options, tracker, cancel)?.into(),
            Work::Update { options, rar_exe: Some(exe) } => {
                winrar::update(exe, options, tracker, cancel)?.into()
            }
            Work::Update { options, rar_exe: None } => {
                update_archive(options, tracker, cancel)?.into()
            }
            Work::Test { archive, password } => {
                let summary = test_archive(archive, password.as_deref(), tracker, cancel)?;
                Report {
                    files: summary.files_tested,
                    bytes: summary.bytes_verified,
                    elapsed_ms: summary.elapsed_ms,
                    output: archive.clone(),
                }
            }
        };
        if let Work::Create { options, .. } = &self.work
            && self.after.test
            && options.format != ArchiveFormat::Rar
        {
            let quiet = ProgressTracker::noop("test");
            test_archive(&report.output, options.password.as_deref(), &quiet, cancel)?;
        }
        report.elapsed_ms = tracker.elapsed().as_millis() as u64;
        if self.after.delete_source {
            let source = match &self.work {
                Work::Create { options, .. } => options.inputs.clone(),
                Work::Extract(options) => winrar::all_parts(&options.archive_path),
                _ => Vec::new(),
            };
            sysops::recycle(&source, false)?;
        }
        Ok(report)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub files: u64,
    pub bytes: u64,
    pub elapsed_ms: u64,
    /// The archive or the folder that was written.
    pub output: PathBuf,
}

impl From<OperationSummary> for Report {
    fn from(summary: OperationSummary) -> Self {
        Self {
            files: summary.files_processed,
            bytes: summary.bytes_processed,
            elapsed_ms: summary.elapsed_ms,
            output: summary.output_path,
        }
    }
}

#[derive(Debug)]
pub enum JobState {
    Running,
    Done(Report),
    Failed(SundukError),
}

/// Sent once, when the operation is over.
pub struct JobFinished;

pub struct Job {
    pub task: Task,
    pub state: JobState,
    progress: Arc<Mutex<Option<ProgressEvent>>>,
    cancel: CancelToken,
    _ticks: gpui_kit::Task<()>,
}

fn internal_error() -> SundukError {
    SundukError::Other("internal error".to_owned())
}

impl EventEmitter<JobFinished> for Job {}

impl Job {
    pub fn start(task: Task, cx: &mut App) -> Entity<Self> {
        let progress = Arc::new(Mutex::new(None));
        let cancel = CancelToken::new();
        let (send, done) = futures_channel::oneshot::channel();

        std::thread::spawn({
            let (task, progress, cancel) = (task.clone(), progress.clone(), cancel.clone());
            move || {
                let tracker = ProgressTracker::new("", 0, 0, move |event| {
                    *progress.lock().unwrap_or_else(PoisonError::into_inner) = Some(event);
                });
                // A crash in a decoder must end as an error and not as an endless progress bar.
                let result = catch_unwind(AssertUnwindSafe(|| task.run(&tracker, &cancel)))
                    .unwrap_or_else(|_| Err(internal_error()));
                let _ = send.send(result);
            }
        });

        cx.new(|cx: &mut Context<Self>| {
            cx.spawn(async move |this, cx| {
                let result = done.await.unwrap_or_else(|_| Err(internal_error()));
                let _ = this.update(cx, |job, cx| {
                    job.state = match result {
                        Ok(report) => JobState::Done(report),
                        Err(error) => JobState::Failed(error),
                    };
                    cx.emit(JobFinished);
                    cx.notify();
                });
            })
            .detach();
            let ticks = cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(TICK).await;
                    let running = this.update(cx, |job: &mut Self, cx| {
                        cx.notify();
                        job.is_running()
                    });
                    if !running.unwrap_or(false) {
                        break;
                    }
                }
            });
            Self { task, state: JobState::Running, progress, cancel, _ticks: ticks }
        })
    }

    pub fn is_cancelled(&self) -> bool {
        matches!(self.state, JobState::Failed(SundukError::Cancelled))
    }

    pub fn is_running(&self) -> bool {
        matches!(self.state, JobState::Running)
    }

    pub fn progress(&self) -> Option<ProgressEvent> {
        self.progress.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn is_paused(&self) -> bool {
        self.cancel.is_paused()
    }

    pub fn toggle_pause(&self) {
        self.cancel.set_paused(!self.cancel.is_paused());
    }

    pub fn can_pause(&self) -> bool {
        !self.task.runs_rar()
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// `Some(true)` for a wrong password and `Some(false)` for a missing one.
pub fn password_problem(error: &SundukError) -> Option<bool> {
    match error {
        SundukError::InvalidPassword => Some(true),
        SundukError::PasswordRequired => Some(false),
        _ => None,
    }
}

/// An error in words the user can act on.
pub fn describe(error: &SundukError, lang: Language) -> String {
    use std::io::ErrorKind;
    match error {
        SundukError::Cancelled => lang.tr("Cancelled").to_owned(),
        SundukError::PasswordRequired => lang.tr("Password required").to_owned(),
        SundukError::InvalidPassword => lang.tr("Incorrect password").to_owned(),
        SundukError::UnsupportedFormat(_) => lang.tr("This is not a supported archive").to_owned(),
        SundukError::UnsafePath { entry, .. } => {
            lang.trf("The archive holds an unsafe path and was not unpacked: {}", &[entry])
        }
        SundukError::AlreadyExists(path) => lang.trf("Already exists: {}", &[path]),
        SundukError::Io(error) => match error.kind() {
            ErrorKind::NotFound => lang.tr("The file was not found").to_owned(),
            ErrorKind::PermissionDenied => {
                lang.tr("Windows denied access. Choose another folder.").to_owned()
            }
            ErrorKind::StorageFull => lang.tr("The disk is full").to_owned(),
            ErrorKind::UnexpectedEof | ErrorKind::InvalidData => {
                lang.trf("The archive is damaged: {}", &[&error.to_string()])
            }
            _ => error.to_string(),
        },
        SundukError::Zip(error) => lang.trf("The archive is damaged: {}", &[&error.to_string()]),
        SundukError::SevenZ(text) | SundukError::Rar(text) => {
            lang.trf("The archive is damaged: {}", &[text])
        }
        _ => error.to_string(),
    }
}
