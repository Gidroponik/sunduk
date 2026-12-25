//! Readers that cut down on system calls and on waiting for the disk.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::windows::fs::FileExt;
use std::path::Path;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

pub const COPY_BUFFER: usize = 512 * 1024;
const CACHE_SIZE: usize = 256 * 1024;

/// Buffered file reader that keeps its buffer when it seeks.
///
/// `BufReader` drops the buffer on each seek, so an archive with many small entries is read again
/// and again. Here neighbouring entries are served from one read.
pub struct CachedReader {
    file: File,
    size: u64,
    pos: u64,
    buf: Vec<u8>,
    buf_start: u64,
    buf_len: usize,
}

impl CachedReader {
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        Ok(Self { file, size, pos: 0, buf: Vec::new(), buf_start: 0, buf_len: 0 })
    }
}

impl Read for CachedReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        let buffered = self.buf_start..self.buf_start + self.buf_len as u64;
        if !buffered.contains(&self.pos) {
            if out.len() >= CACHE_SIZE {
                let n = self.file.seek_read(out, self.pos)?;
                self.pos += n as u64;
                return Ok(n);
            }
            self.buf.resize(CACHE_SIZE, 0);
            self.buf_len = 0;
            self.buf_len = self.file.seek_read(&mut self.buf, self.pos)?;
            self.buf_start = self.pos;
        }
        let start = (self.pos - self.buf_start) as usize;
        let n = out.len().min(self.buf_len - start);
        out[..n].copy_from_slice(&self.buf[start..start + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for CachedReader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::End(delta) => self.size.checked_add_signed(delta),
            SeekFrom::Current(delta) => self.pos.checked_add_signed(delta),
        };
        self.pos = target
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before the start"))?;
        Ok(self.pos)
    }
}

/// Runs a reader (usually a decoder) on its own thread, so unpacking and writing overlap.
pub struct ReadAhead {
    full: Receiver<io::Result<Vec<u8>>>,
    empty: SyncSender<Vec<u8>>,
    current: Vec<u8>,
    pos: usize,
    done: bool,
}

impl ReadAhead {
    pub fn new(mut reader: impl Read + Send + 'static) -> Self {
        const DEPTH: usize = 4;
        let (full_tx, full) = sync_channel::<io::Result<Vec<u8>>>(DEPTH);
        let (empty, empty_rx) = sync_channel::<Vec<u8>>(DEPTH + 2);
        std::thread::spawn(move || {
            loop {
                let mut buf = empty_rx.try_recv().unwrap_or_default();
                buf.resize(COPY_BUFFER, 0);
                let mut filled = 0;
                let result = loop {
                    match reader.read(&mut buf[filled..]) {
                        Ok(0) => break Ok(true),
                        Ok(n) => {
                            filled += n;
                            if filled == buf.len() {
                                break Ok(false);
                            }
                        }
                        Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                        Err(err) => break Err(err),
                    }
                };
                buf.truncate(filled);
                // The data in front of an error is still good. An empty buffer marks the end.
                if !buf.is_empty() && full_tx.send(Ok(buf)).is_err() {
                    return;
                }
                if !matches!(result, Ok(false)) {
                    let _ = full_tx.send(result.map(|_| Vec::new()));
                    return;
                }
            }
        });
        Self { full, empty, current: Vec::new(), pos: 0, done: false }
    }
}

impl Read for ReadAhead {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.pos == self.current.len() {
            if self.done {
                return Ok(0);
            }
            let next = self
                .full
                .recv()
                .unwrap_or_else(|_| Err(io::Error::other("the decoder thread failed")));
            if !matches!(&next, Ok(buf) if !buf.is_empty()) {
                self.done = true;
            }
            let used = std::mem::replace(&mut self.current, next?);
            let _ = self.empty.try_send(used);
            self.pos = 0;
        }
        let n = out.len().min(self.current.len() - self.pos);
        out[..n].copy_from_slice(&self.current[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_reader_matches_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data");
        let data: Vec<u8> = (0..1_000_000u32).map(|i| (i * 7 / 3) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        let mut reader = CachedReader::open(&path).unwrap();
        for (start, len) in [(0, 10), (5, 300_000), (999_990, 10), (400_000, 600_000), (3, 50)] {
            reader.seek(SeekFrom::Start(start as u64)).unwrap();
            let mut out = vec![0; len];
            reader.read_exact(&mut out).unwrap();
            assert!(out == data[start..start + len]);
        }
        reader.seek(SeekFrom::End(-1)).unwrap();
        assert_eq!(reader.read(&mut [0; 8]).unwrap(), 1);
        assert_eq!(reader.read(&mut [0; 8]).unwrap(), 0);
        assert!(reader.seek(SeekFrom::Current(-2_000_000)).is_err());
    }

    #[test]
    fn read_ahead_passes_data_and_errors() {
        struct Failing(usize);
        impl Read for Failing {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                if self.0 == 0 {
                    return Err(io::Error::other("broken"));
                }
                let n = out.len().min(self.0);
                out[..n].fill(9);
                self.0 -= n;
                Ok(n)
            }
        }
        for len in [0, 1, COPY_BUFFER, COPY_BUFFER * 9 + 5] {
            let mut good = Vec::new();
            ReadAhead::new(io::repeat(3).take(len as u64)).read_to_end(&mut good).unwrap();
            assert!(good == vec![3; len]);

            let mut partial = Vec::new();
            let err = ReadAhead::new(Failing(len)).read_to_end(&mut partial).unwrap_err();
            assert_eq!(err.to_string(), "broken");
            assert_eq!(partial.len(), len);
        }
        // Dropping the reader early must not hang.
        let mut early = ReadAhead::new(io::repeat(1));
        early.read_exact(&mut [0; 100]).unwrap();
    }
}
