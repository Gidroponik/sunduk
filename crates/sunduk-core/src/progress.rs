use serde::{Deserialize, Serialize};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::SundukError;

/// Cooperative cancellation and pause token shared by the worker threads and the caller.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            paused: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn cancel(&self) {
        self.paused.store(false, Ordering::SeqCst);
        self.cancelled.store(true, Ordering::SeqCst);
    }

    /// The flag itself, for encoders that poll it on their own threads.
    pub(crate) fn cancel_flag(&self) -> Arc<AtomicBool> {
        self.cancelled.clone()
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub fn pause(&self) {
        self.paused.store(true, Ordering::SeqCst);
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn wait_if_paused(&self) -> Result<(), SundukError> {
        while self.is_paused() {
            if self.is_cancelled() {
                return Err(SundukError::Cancelled);
            }
            std::thread::sleep(Duration::from_millis(35));
        }
        if self.is_cancelled() {
            Err(SundukError::Cancelled)
        } else {
            Ok(())
        }
    }

    pub fn check(&self) -> Result<(), SundukError> {
        if self.is_cancelled() {
            Err(SundukError::Cancelled)
        } else {
            self.wait_if_paused()
        }
    }
}

/// Live progress snapshot emitted to CLI or Desktop UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressEvent {
    pub operation: String,
    pub current_file: String,
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub elapsed_ms: u64,
    pub eta_ms: Option<u64>,
    pub speed_mb_s: f64,
    pub percent: f64,
    pub paused: bool,
}

/// Thread-safe progress tracker with throttled callback emission.
pub struct ProgressTracker {
    operation: String,
    started: Instant,
    files_done: AtomicU64,
    files_total: AtomicU64,
    bytes_done: AtomicU64,
    bytes_total: AtomicU64,
    /// Position in the archive, for formats that do not say how much data they hold.
    input_done: Arc<AtomicU64>,
    input_total: AtomicU64,
    last_emit_ms: AtomicU64,
    paused: AtomicBool,
    current_file: std::sync::Mutex<String>,
    callback: Arc<dyn Fn(ProgressEvent) + Send + Sync>,
}

impl ProgressTracker {
    pub fn new(
        operation: impl Into<String>,
        files_total: u64,
        bytes_total: u64,
        callback: impl Fn(ProgressEvent) + Send + Sync + 'static,
    ) -> Self {
        Self {
            operation: operation.into(),
            started: Instant::now(),
            files_done: AtomicU64::new(0),
            files_total: AtomicU64::new(files_total),
            bytes_done: AtomicU64::new(0),
            bytes_total: AtomicU64::new(bytes_total),
            input_done: Arc::new(AtomicU64::new(0)),
            input_total: AtomicU64::new(0),
            last_emit_ms: AtomicU64::new(0),
            paused: AtomicBool::new(false),
            current_file: std::sync::Mutex::new(String::new()),
            callback: Arc::new(callback),
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
        self.maybe_emit(true);
    }

    pub fn noop(operation: impl Into<String>) -> Self {
        Self::new(operation, 0, 0, |_| {})
    }

    pub fn set_totals(&self, files_total: u64, bytes_total: u64) {
        self.files_total.store(files_total, Ordering::Relaxed);
        self.bytes_total.store(bytes_total, Ordering::Relaxed);
    }

    /// Measures the progress by how much of the archive has been read. Used while the number of
    /// unpacked bytes is unknown. The reader adds to the returned counter.
    pub(crate) fn track_input(&self, total: u64) -> Arc<AtomicU64> {
        self.input_total.store(total, Ordering::Relaxed);
        self.input_done.clone()
    }

    pub fn set_current_file(&self, name: impl AsRef<str>) {
        // Several threads report names. Skipping one is better than waiting for its turn.
        if let Ok(mut guard) = self.current_file.try_lock() {
            guard.clear();
            guard.push_str(name.as_ref());
        }
        self.maybe_emit(false);
    }

    pub fn inc_files(&self, delta: u64) {
        self.files_done.fetch_add(delta, Ordering::Relaxed);
        self.maybe_emit(false);
    }

    pub fn inc_bytes(&self, delta: u64) {
        self.bytes_done.fetch_add(delta, Ordering::Relaxed);
        self.maybe_emit(false);
    }

    pub fn finish(&self) {
        self.maybe_emit(true);
    }

    pub fn snapshot(&self) -> ProgressEvent {
        let elapsed = self.started.elapsed();
        let elapsed_ms = elapsed.as_millis() as u64;
        let bytes_done = self.bytes_done.load(Ordering::Relaxed);
        let bytes_total = self.bytes_total.load(Ordering::Relaxed);
        let files_done = self.files_done.load(Ordering::Relaxed);
        let files_total = self.files_total.load(Ordering::Relaxed);
        let secs = elapsed.as_secs_f64();
        let speed_mb_s = if secs > 0.001 {
            (bytes_done as f64 / (1024.0 * 1024.0)) / secs
        } else {
            0.0
        };
        let input_done = self.input_done.load(Ordering::Relaxed);
        let input_total = self.input_total.load(Ordering::Relaxed);
        let (done, total) = if bytes_total > 0 {
            (bytes_done, bytes_total)
        } else if input_total > 0 {
            (input_done, input_total)
        } else {
            (files_done, files_total)
        };
        let fraction = if total > 0 { (done as f64 / total as f64).min(1.0) } else { 0.0 };
        let percent = fraction * 100.0;
        let paused = self.paused.load(Ordering::Relaxed);
        let eta_ms = (fraction > 0.0 && fraction < 1.0)
            .then(|| (secs * 1000.0 * (1.0 - fraction) / fraction).round() as u64);
        let current_file = self
            .current_file
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();

        ProgressEvent {
            operation: self.operation.clone(),
            current_file,
            files_done,
            files_total,
            bytes_done,
            bytes_total,
            elapsed_ms,
            eta_ms,
            speed_mb_s,
            percent,
            paused,
        }
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    fn maybe_emit(&self, force: bool) {
        let now_ms = self.started.elapsed().as_millis() as u64;
        if !force {
            let prev = self.last_emit_ms.load(Ordering::Relaxed);
            if now_ms.saturating_sub(prev) < 60 {
                return;
            }
            if self
                .last_emit_ms
                .compare_exchange(prev, now_ms, Ordering::Relaxed, Ordering::Relaxed)
                .is_err()
            {
                return;
            }
        }
        (self.callback)(self.snapshot());
    }
}

/// Reader wrapper that tracks processed bytes and aborts promptly on cancellation.
pub struct TrackedReader<'a, R> {
    inner: R,
    tracker: &'a ProgressTracker,
    cancel: &'a CancelToken,
}

impl<'a, R> TrackedReader<'a, R> {
    pub fn new(inner: R, tracker: &'a ProgressTracker, cancel: &'a CancelToken) -> Self {
        Self {
            inner,
            tracker,
            cancel,
        }
    }
}

impl<R: Read> Read for TrackedReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.cancel
            .wait_if_paused()
            .map_err(|_| cancelled_io_error())?;
        let n = self.inner.read(buf)?;
        if n > 0 {
            self.tracker.inc_bytes(n as u64);
        }
        Ok(n)
    }
}

impl<R: Seek> Seek for TrackedReader<'_, R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.inner.seek(to)
    }
}

/// Counts the bytes that are read, for [`ProgressTracker::track_input`].
pub(crate) struct CountedReader<R> {
    inner: R,
    counter: Arc<AtomicU64>,
}

impl<R> CountedReader<R> {
    pub fn new(inner: R, counter: Arc<AtomicU64>) -> Self {
        Self { inner, counter }
    }
}

impl<R: Read> Read for CountedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.counter.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

/// Must not be `ErrorKind::Interrupted`: `io::copy` and `write_all` retry it forever.
fn cancelled_io_error() -> io::Error {
    io::Error::other(SundukError::Cancelled)
}

/// Writer wrapper that tracks processed bytes and aborts promptly on cancellation.
pub struct TrackedWriter<'a, W> {
    inner: W,
    tracker: &'a ProgressTracker,
    cancel: &'a CancelToken,
}

impl<'a, W> TrackedWriter<'a, W> {
    pub fn new(inner: W, tracker: &'a ProgressTracker, cancel: &'a CancelToken) -> Self {
        Self {
            inner,
            tracker,
            cancel,
        }
    }
}

impl<W: Write> Write for TrackedWriter<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.cancel
            .wait_if_paused()
            .map_err(|_| cancelled_io_error())?;
        let n = self.inner.write(buf)?;
        if n > 0 {
            self.tracker.inc_bytes(n as u64);
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelling_stops_copies() {
        let cancel = CancelToken::new();
        cancel.cancel();
        let tracker = ProgressTracker::noop("test");
        let mut reader = TrackedReader::new(&b"data"[..], &tracker, &cancel);
        assert!(io::copy(&mut reader, &mut io::sink()).is_err());
        let mut writer = TrackedWriter::new(io::sink(), &tracker, &cancel);
        assert!(writer.write_all(b"data").is_err());
    }

    #[test]
    fn pausing_does_not_cancel_copies() {
        let cancel = CancelToken::new();
        cancel.pause();
        let resume = cancel.clone();
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            resume.resume();
        });
        let tracker = ProgressTracker::noop("test");
        let mut reader = TrackedReader::new(&b"data"[..], &tracker, &cancel);
        let started = Instant::now();
        assert_eq!(io::copy(&mut reader, &mut io::sink()).unwrap(), 4);
        assert!(started.elapsed() >= Duration::from_millis(60));
        handle.join().unwrap();
    }
}
