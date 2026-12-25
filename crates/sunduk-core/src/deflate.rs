//! Deflate on many threads, as one standard stream.
//!
//! The input is cut into chunks. Each chunk is compressed on its own, with the 32 KB in front of it
//! as the dictionary, and ends on a byte boundary. The pieces in order are one valid deflate
//! stream, which every ZIP and gzip reader understands.

use crc32fast::Hasher;
use flate2::{Compress, Compression, FlushCompress, Status};
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::parallel::lock;

pub const CHUNK_SIZE: usize = 512 * 1024;
const WINDOW: usize = 32 * 1024;

/// Compresses buffers one after another, and keeps its memory between them.
pub struct ChunkCompressor {
    level: u32,
    inner: Compress,
}

impl ChunkCompressor {
    pub fn new(level: u32) -> Self {
        Self { level, inner: Compress::new(Compression::new(level), false) }
    }

    /// Appends the compressed form of `data` to `out`. `dict` is the data in front of it.
    pub fn compress(
        &mut self,
        dict: &[u8],
        data: &[u8],
        last: bool,
        out: &mut Vec<u8>,
    ) -> io::Result<()> {
        let start = out.len();
        // A quick attempt shows whether data that looks packed already is worth a real search.
        let quick = self.level > 1 && looks_random(data);
        self.compress_at(if quick { 1 } else { self.level }, dict, data, last, out)?;
        if out.len() - start >= data.len() && self.level > 0 {
            // It grew, so store it as it is.
            out.truncate(start);
            self.compress_at(0, dict, data, last, out)?;
        } else if quick {
            out.truncate(start);
            self.compress_at(self.level, dict, data, last, out)?;
        }
        Ok(())
    }

    fn compress_at(
        &mut self,
        level: u32,
        dict: &[u8],
        data: &[u8],
        last: bool,
        out: &mut Vec<u8>,
    ) -> io::Result<()> {
        self.inner.reset();
        self.inner.set_level(Compression::new(level)).map_err(io::Error::other)?;
        if !dict.is_empty() {
            let start = dict.len().saturating_sub(WINDOW);
            self.inner.set_dictionary(&dict[start..]).map_err(io::Error::other)?;
        }

        let flush = if last { FlushCompress::Finish } else { FlushCompress::Sync };
        out.reserve(data.len() / 2 + 1024);
        let mut used = 0;
        loop {
            let before = self.inner.total_in();
            let status = self
                .inner
                .compress_vec(&data[used..], out, flush)
                .map_err(io::Error::other)?;
            used += (self.inner.total_in() - before) as usize;
            let done = match status {
                Status::StreamEnd => true,
                // A flush is complete when it leaves room in the output.
                _ => !last && used == data.len() && out.len() < out.capacity(),
            };
            if done {
                return Ok(());
            }
            out.reserve((data.len() - used) / 2 + 64 * 1024);
        }
    }
}

/// True when the bytes are spread so evenly that a strong search is not worth its time.
fn looks_random(data: &[u8]) -> bool {
    if data.len() < 16 * 1024 {
        return false;
    }
    let mut counts = [0u32; 256];
    for byte in data {
        counts[*byte as usize] += 1;
    }
    let total = data.len() as f64;
    let entropy: f64 = counts
        .iter()
        .filter(|count| **count > 0)
        .map(|count| {
            let p = f64::from(*count) / total;
            -p * p.log2()
        })
        .sum();
    entropy > 7.95
}

struct Job {
    dict: Option<Arc<Vec<u8>>>,
    data: Arc<Vec<u8>>,
    last: bool,
    reply: SyncSender<io::Result<Chunk>>,
}

struct Chunk {
    compressed: Vec<u8>,
    crc: Hasher,
}

/// What went through a [`ParallelDeflate`].
pub struct DeflateTotals {
    pub crc32: u32,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

/// Writer that compresses on worker threads and passes one deflate stream on to `out`.
pub struct ParallelDeflate<W: Write> {
    out: W,
    level: u32,
    threads: usize,
    buf: Vec<u8>,
    prev: Option<Arc<Vec<u8>>>,
    jobs: Option<Sender<Job>>,
    workers: Vec<JoinHandle<()>>,
    pending: VecDeque<Receiver<io::Result<Chunk>>>,
    crc: Hasher,
    bytes_in: u64,
    bytes_out: u64,
}

impl<W: Write> ParallelDeflate<W> {
    pub fn new(out: W, level: u32, threads: usize) -> Self {
        Self {
            out,
            level,
            threads: threads.max(1),
            buf: Vec::new(),
            prev: None,
            jobs: None,
            workers: Vec::new(),
            pending: VecDeque::new(),
            crc: Hasher::new(),
            bytes_in: 0,
            bytes_out: 0,
        }
    }

    /// Compresses everything that `reader` returns.
    pub fn copy_from(&mut self, reader: &mut impl Read) -> io::Result<()> {
        loop {
            self.buf.reserve_exact(CHUNK_SIZE - self.buf.len());
            let room = (CHUNK_SIZE - self.buf.len()) as u64;
            let read = reader.by_ref().take(room).read_to_end(&mut self.buf)?;
            if (read as u64) < room {
                return Ok(());
            }
            self.submit(false)?;
        }
    }

    /// Ends the stream and gives the inner writer back.
    pub fn finish(mut self) -> io::Result<(W, DeflateTotals)> {
        self.submit(true)?;
        while !self.pending.is_empty() {
            self.write_oldest()?;
        }
        self.jobs = None;
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
        let totals = DeflateTotals {
            bytes_in: self.bytes_in,
            crc32: self.crc.finalize(),
            bytes_out: self.bytes_out,
        };
        Ok((self.out, totals))
    }

    fn submit(&mut self, last: bool) -> io::Result<()> {
        if self.jobs.is_none() {
            self.start_workers(if last { 1 } else { self.threads });
        }
        if self.pending.len() >= self.threads * 2 {
            self.write_oldest()?;
        }
        let data = Arc::new(std::mem::take(&mut self.buf));
        self.bytes_in += data.len() as u64;
        let (reply, receiver) = sync_channel(1);
        let job = Job { dict: self.prev.replace(data.clone()), data, last, reply };
        self.jobs
            .as_ref()
            .and_then(|jobs| jobs.send(job).ok())
            .ok_or_else(|| io::Error::other("the compression threads stopped"))?;
        self.pending.push_back(receiver);
        Ok(())
    }

    fn write_oldest(&mut self) -> io::Result<()> {
        if let Some(receiver) = self.pending.pop_front() {
            let chunk = receiver
                .recv()
                .map_err(|_| io::Error::other("a compression thread failed"))??;
            self.crc.combine(&chunk.crc);
            self.bytes_out += chunk.compressed.len() as u64;
            self.out.write_all(&chunk.compressed)?;
        }
        Ok(())
    }

    fn start_workers(&mut self, count: usize) {
        let (sender, receiver) = channel::<Job>();
        let receiver = Arc::new(Mutex::new(receiver));
        for _ in 0..count {
            let receiver = receiver.clone();
            let level = self.level;
            self.workers.push(std::thread::spawn(move || {
                let mut compressor = ChunkCompressor::new(level);
                loop {
                    let Ok(job) = lock(&receiver).recv() else {
                        return;
                    };
                    let dict = job.dict.as_ref().map_or(&[][..], |dict| dict.as_slice());
                    let mut compressed = Vec::new();
                    let result = compressor
                        .compress(dict, &job.data, job.last, &mut compressed)
                        .map(|()| {
                            let mut crc = Hasher::new();
                            crc.update(&job.data);
                            Chunk { compressed, crc }
                        });
                    // The receiver is gone when the operation was cancelled.
                    let _ = job.reply.send(result);
                }
            }));
        }
        self.jobs = Some(sender);
    }
}

impl<W: Write> Write for ParallelDeflate<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.buf.capacity() < CHUNK_SIZE {
            self.buf.reserve_exact(CHUNK_SIZE - self.buf.len());
        }
        let taken = data.len().min(CHUNK_SIZE - self.buf.len());
        self.buf.extend_from_slice(&data[..taken]);
        if self.buf.len() == CHUNK_SIZE {
            self.submit(false)?;
        }
        Ok(taken)
    }

    /// Does nothing: the data goes out when its chunk is full, or in [`Self::finish`].
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Writes a gzip file whose data is compressed on many threads.
pub struct ParallelGzip<W: Write>(ParallelDeflate<W>);

impl<W: Write> ParallelGzip<W> {
    pub fn new(mut out: W, level: u32, threads: usize) -> io::Result<Self> {
        // Deflate, no flags, no time, no extra hints, unknown system.
        out.write_all(&[0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 0xFF])?;
        Ok(Self(ParallelDeflate::new(out, level, threads)))
    }

    pub fn copy_from(&mut self, reader: &mut impl Read) -> io::Result<()> {
        self.0.copy_from(reader)
    }

    pub fn finish(self) -> io::Result<W> {
        let (mut out, totals) = self.0.finish()?;
        out.write_all(&totals.crc32.to_le_bytes())?;
        // The gzip trailer holds the size modulo 2^32.
        out.write_all(&(totals.bytes_in as u32).to_le_bytes())?;
        out.flush()?;
        Ok(out)
    }
}

impl<W: Write> Write for ParallelGzip<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(len: usize) -> Vec<u8> {
        let mut seed = 1u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        };
        // Text at first, noise at the end, so both paths of the compressor are used.
        (0..len)
            .map(|i| if i < len / 2 { b"Sunduk compresses in parallel. "[i % 31] } else { noise() })
            .collect()
    }

    #[test]
    fn parallel_gzip_is_one_normal_stream() {
        for len in [0, 1, CHUNK_SIZE - 1, CHUNK_SIZE, CHUNK_SIZE + 1, CHUNK_SIZE * 5 + 77] {
            for level in [0, 1, 6, 9] {
                let data = sample(len);
                let mut gz = ParallelGzip::new(Vec::new(), level, 4).unwrap();
                gz.write_all(&data[..len / 3]).unwrap();
                gz.copy_from(&mut &data[len / 3..]).unwrap();
                let packed = gz.finish().unwrap();

                // `GzDecoder` reads one member only, and checks the CRC and the size.
                let mut unpacked = Vec::new();
                flate2::read::GzDecoder::new(&packed[..]).read_to_end(&mut unpacked).unwrap();
                assert!(unpacked == data, "len {len}, level {level}");
                assert!(packed.len() <= data.len() + data.len() / 1000 + 100, "it grew");
            }
        }
    }

    #[test]
    fn chunks_use_the_data_before_them() {
        let data = sample(CHUNK_SIZE * 2);
        let text = &data[..CHUNK_SIZE];
        let mut gz = ParallelGzip::new(Vec::new(), 6, 2).unwrap();
        gz.write_all(text).unwrap();
        let packed = gz.finish().unwrap();
        assert!(packed.len() < text.len() / 50, "{}", packed.len());
    }
}
