//! ZIP container writer for data that worker threads have packed already.
//!
//! The `zip` crate compresses inside its writer, one file after another. This one only puts the
//! headers around finished data, so the packing itself can run in parallel.

use aes::Aes256;
use aes::cipher::{BlockCipherEncrypt, KeyInit};
use chrono::{DateTime, Datelike, Local, Timelike};
use hmac::{Hmac, Mac};
use sha1::Sha1;
use std::fs::File;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::time::SystemTime;

use crate::SundukError;

pub const STORED: u16 = 0;
pub const DEFLATED: u16 = 8;
const AES_METHOD: u16 = 99;
const MAX_U32: u64 = u32::MAX as u64;
/// Files from this size on get 64-bit size fields. It leaves room for data that grows.
const ZIP64_FROM: u64 = 0xF000_0000;

/// What the headers say about one entry.
pub struct ZipMeta {
    pub name: String,
    pub is_dir: bool,
    pub modified: Option<SystemTime>,
}

/// Sizes and checksum of packed data.
#[derive(Clone, Copy, Default)]
pub struct Packed {
    pub method: u16,
    pub crc32: u32,
    pub size: u64,
    pub compressed_size: u64,
    pub encrypted: bool,
}

struct Entry {
    name: String,
    is_dir: bool,
    dos_time: u32,
    offset: u64,
    zip64: bool,
    packed: Packed,
}

pub struct ZipFileWriter {
    out: BufWriter<File>,
    entries: Vec<Entry>,
    /// Central directory records of entries that come from another archive.
    copied: Vec<u8>,
    copied_count: u64,
    comment: Vec<u8>,
}

/// An entry whose data is still being written.
pub struct OpenEntry(Entry);

impl ZipFileWriter {
    pub fn new(file: File) -> Self {
        Self {
            out: BufWriter::with_capacity(1024 * 1024, file),
            entries: Vec::new(),
            copied: Vec::new(),
            copied_count: 0,
            comment: Vec::new(),
        }
    }

    pub fn set_comment(&mut self, comment: &[u8]) {
        self.comment = comment.to_vec();
    }

    /// Takes over an entry of another archive as it is. `data` starts at its local header.
    pub fn copy_entry(
        &mut self,
        record: &CentralRecord,
        data: &mut impl io::Read,
    ) -> Result<(), SundukError> {
        let offset = self.out.stream_position()?;
        let copied = io::copy(data, &mut self.out)?;
        if copied != record.span {
            return Err(damaged());
        }
        self.copied.extend(record.moved_to(offset)?);
        self.copied_count += 1;
        Ok(())
    }

    /// Writes an entry whose data is complete.
    pub fn add(&mut self, meta: ZipMeta, packed: Packed, data: &[u8]) -> Result<(), SundukError> {
        let zip64 = packed.size.max(packed.compressed_size) >= ZIP64_FROM;
        let entry = self.new_entry(meta, zip64, packed)?;
        write_local_header(&mut self.out, &entry)?;
        self.out.write_all(data)?;
        self.entries.push(entry);
        Ok(())
    }

    /// Starts an entry whose sizes are not known yet. `size_hint` picks the header format.
    pub fn begin(
        &mut self,
        meta: ZipMeta,
        size_hint: u64,
        encrypted: bool,
    ) -> Result<OpenEntry, SundukError> {
        let packed = Packed { method: DEFLATED, encrypted, ..Packed::default() };
        let entry = self.new_entry(meta, size_hint >= ZIP64_FROM, packed)?;
        write_local_header(&mut self.out, &entry)?;
        Ok(OpenEntry(entry))
    }

    /// Fills in the header of an entry after its data was written.
    pub fn end(&mut self, open: OpenEntry, packed: Packed) -> Result<(), SundukError> {
        let mut entry = open.0;
        entry.packed = packed;
        if !entry.zip64 && packed.size.max(packed.compressed_size) >= MAX_U32 {
            return Err(SundukError::Other(format!("'{}' grew while it was packed", entry.name)));
        }
        let end = self.out.stream_position()?;
        self.out.seek(SeekFrom::Start(entry.offset))?;
        write_local_header(&mut self.out, &entry)?;
        self.out.seek(SeekFrom::Start(end))?;
        self.entries.push(entry);
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<()> {
        let out = &mut self.out;
        let start = out.stream_position()?;
        out.write_all(&self.copied)?;
        for entry in &self.entries {
            write_central_header(out, entry)?;
        }
        let end = out.stream_position()?;
        let size = end - start;
        let count = self.copied_count + self.entries.len() as u64;

        if count >= 0xFFFF || start >= MAX_U32 || size >= MAX_U32 {
            out.write_all(b"PK\x06\x06")?;
            out.write_all(&44u64.to_le_bytes())?;
            for version in [45u16, 45] {
                out.write_all(&version.to_le_bytes())?;
            }
            out.write_all(&[0; 8])?; // disk numbers
            for value in [count, count, size, start] {
                out.write_all(&value.to_le_bytes())?;
            }
            out.write_all(b"PK\x06\x07\0\0\0\0")?;
            out.write_all(&end.to_le_bytes())?;
            out.write_all(&1u32.to_le_bytes())?;
        }

        out.write_all(b"PK\x05\x06\0\0\0\0")?;
        let count = count.min(0xFFFF) as u16;
        out.write_all(&count.to_le_bytes())?;
        out.write_all(&count.to_le_bytes())?;
        out.write_all(&(size.min(MAX_U32) as u32).to_le_bytes())?;
        out.write_all(&(start.min(MAX_U32) as u32).to_le_bytes())?;
        out.write_all(&(self.comment.len() as u16).to_le_bytes())?;
        out.write_all(&self.comment)?;
        out.flush()
    }

    fn new_entry(
        &mut self,
        meta: ZipMeta,
        zip64: bool,
        packed: Packed,
    ) -> Result<Entry, SundukError> {
        let mut name = meta.name;
        if meta.is_dir {
            name.push('/');
        }
        if name.len() > 0xFFFF {
            return Err(SundukError::InvalidInput(format!("name is too long for ZIP: {name}")));
        }
        let offset = self.out.stream_position()?;
        let dos_time = meta.modified.map_or(DOS_EPOCH, dos_time);
        Ok(Entry { name, is_dir: meta.is_dir, dos_time, offset, zip64, packed })
    }
}

fn damaged() -> SundukError {
    SundukError::Other("the ZIP directory is damaged".to_owned())
}

/// One record of a central directory, byte for byte.
pub struct CentralRecord {
    bytes: Vec<u8>,
    /// Where the local header starts.
    pub offset: u64,
    /// Bytes from there to the next entry: header, data and what may follow it.
    pub span: u64,
    /// Position of a 64-bit offset in `bytes`.
    zip64_offset: Option<usize>,
}

impl CentralRecord {
    /// Splits a central directory. `end` is where the entries end and the directory starts.
    pub fn parse_all(directory: &[u8], end: u64) -> Result<Vec<Self>, SundukError> {
        let mut records = Vec::new();
        let mut rest = directory;
        while rest.starts_with(b"PK\x01\x02") {
            let u16_at = |at: usize| {
                rest.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)
            };
            let len = [28, 30, 32]
                .into_iter()
                .try_fold(46, |sum, at| Some(sum + u16_at(at)?))
                .ok_or_else(damaged)?;
            let extra = 46 + u16_at(28).ok_or_else(damaged)?;
            let extra_end = extra + u16_at(30).ok_or_else(damaged)?;
            let bytes = rest.get(..len).ok_or_else(damaged)?.to_vec();
            rest = &rest[len..];
            records.push(Self::parse(bytes, extra, extra_end)?);
        }

        // Entries usually lie in the order of the directory, but nothing demands it.
        let mut order: Vec<usize> = (0..records.len()).collect();
        order.sort_by_key(|i| records[*i].offset);
        let mut next = end;
        for (n, i) in order.iter().enumerate().rev() {
            let offset = records[*i].offset;
            // Two records may share one entry.
            if n + 1 < order.len() && records[order[n + 1]].offset == offset {
                records[*i].span = records[order[n + 1]].span;
                continue;
            }
            records[*i].span = next.checked_sub(offset).ok_or_else(damaged)?;
            next = offset;
        }
        Ok(records)
    }

    fn parse(bytes: Vec<u8>, extra: usize, extra_end: usize) -> Result<Self, SundukError> {
        let u32_at = |at: usize| {
            u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        let mut record = Self {
            offset: u32_at(42).into(),
            span: 0,
            zip64_offset: None,
            bytes: Vec::new(),
        };
        if u32_at(42) == u32::MAX {
            // The 64-bit field holds only those values that do not fit, in a fixed order.
            let skip = [24, 20].into_iter().filter(|at| u32_at(*at) == u32::MAX).count() * 8;
            let mut at = extra;
            while at + 4 <= extra_end {
                let id = u16::from_le_bytes([bytes[at], bytes[at + 1]]);
                let len = u16::from_le_bytes([bytes[at + 2], bytes[at + 3]]) as usize;
                if id == 1 && skip + 8 <= len && at + 4 + len <= extra_end {
                    let field = at + 4 + skip;
                    let value = bytes[field..field + 8].try_into().map_err(|_| damaged())?;
                    record.offset = u64::from_le_bytes(value);
                    record.zip64_offset = Some(field);
                }
                at += 4 + len;
            }
        }
        record.bytes = bytes;
        Ok(record)
    }

    /// The record for the same entry at another place.
    fn moved_to(&self, offset: u64) -> Result<Vec<u8>, SundukError> {
        let mut bytes = self.bytes.clone();
        if let Some(at) = self.zip64_offset {
            bytes[at..at + 8].copy_from_slice(&offset.to_le_bytes());
        } else if offset < MAX_U32 {
            bytes[42..46].copy_from_slice(&(offset as u32).to_le_bytes());
        } else {
            // Entries only move towards the start when others are taken out.
            return Err(damaged());
        }
        Ok(bytes)
    }
}

impl Write for ZipFileWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.out.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

const DOS_EPOCH: u32 = (1 << 21) | (1 << 16);

fn dos_time(time: SystemTime) -> u32 {
    let time: DateTime<Local> = time.into();
    let Some(year) = u32::try_from(time.year() - 1980).ok().filter(|year| *year < 128) else {
        return DOS_EPOCH;
    };
    let date = (year << 9) | (time.month() << 5) | time.day();
    let clock = (time.hour() << 11) | (time.minute() << 5) | (time.second() / 2);
    (date << 16) | clock
}

impl Entry {
    /// The part that both headers share: from "version needed" to the plain sizes.
    fn common_fields(&self) -> Vec<u8> {
        let packed = &self.packed;
        let version: u16 = match (packed.encrypted, self.zip64) {
            (true, _) => 51,
            (false, true) => 45,
            (false, false) => 20,
        };
        let utf8 = if self.name.is_ascii() { 0 } else { 1 << 11 };
        let flags: u16 = utf8 | u16::from(packed.encrypted);
        let method = if packed.encrypted { AES_METHOD } else { packed.method };
        // The checksum of encrypted data would reveal something about it, so AE-2 leaves it out.
        let crc = if packed.encrypted { 0 } else { packed.crc32 };
        let size32 = |size: u64| if self.zip64 { u32::MAX } else { size as u32 };

        let mut out = Vec::with_capacity(22);
        out.extend(version.to_le_bytes());
        out.extend(flags.to_le_bytes());
        out.extend(method.to_le_bytes());
        out.extend(self.dos_time.to_le_bytes());
        out.extend(crc.to_le_bytes());
        out.extend(size32(packed.compressed_size).to_le_bytes());
        out.extend(size32(packed.size).to_le_bytes());
        out
    }

    fn extra_fields(&self, central: bool) -> Vec<u8> {
        let mut zip64 = Vec::new();
        if self.zip64 {
            zip64.extend(self.packed.size.to_le_bytes());
            zip64.extend(self.packed.compressed_size.to_le_bytes());
        }
        if central && self.offset >= MAX_U32 {
            zip64.extend(self.offset.to_le_bytes());
        }
        let mut out = Vec::new();
        if !zip64.is_empty() {
            out.extend(1u16.to_le_bytes());
            out.extend((zip64.len() as u16).to_le_bytes());
            out.extend(zip64);
        }
        if self.packed.encrypted {
            out.extend(0x9901u16.to_le_bytes());
            out.extend(7u16.to_le_bytes());
            out.extend(2u16.to_le_bytes()); // AE-2
            out.extend(b"AE\x03"); // AES-256
            out.extend(self.packed.method.to_le_bytes());
        }
        out
    }
}

fn write_local_header(out: &mut impl Write, entry: &Entry) -> io::Result<()> {
    let extra = entry.extra_fields(false);
    out.write_all(b"PK\x03\x04")?;
    out.write_all(&entry.common_fields())?;
    out.write_all(&(entry.name.len() as u16).to_le_bytes())?;
    out.write_all(&(extra.len() as u16).to_le_bytes())?;
    out.write_all(entry.name.as_bytes())?;
    out.write_all(&extra)
}

fn write_central_header(out: &mut impl Write, entry: &Entry) -> io::Result<()> {
    let extra = entry.extra_fields(true);
    out.write_all(b"PK\x01\x02")?;
    out.write_all(&63u16.to_le_bytes())?; // made by: version 6.3, DOS attributes
    out.write_all(&entry.common_fields())?;
    out.write_all(&(entry.name.len() as u16).to_le_bytes())?;
    out.write_all(&(extra.len() as u16).to_le_bytes())?;
    out.write_all(&[0; 6])?; // comment length, disk number, internal attributes
    let attributes: u32 = if entry.is_dir { 0x10 } else { 0x20 };
    out.write_all(&attributes.to_le_bytes())?;
    out.write_all(&(entry.offset.min(MAX_U32) as u32).to_le_bytes())?;
    out.write_all(entry.name.as_bytes())?;
    out.write_all(&extra)
}

/// Bytes that encryption adds to an entry: salt, password check and authentication code.
pub const AES_OVERHEAD: u64 = 16 + 2 + 10;

/// AES-256 as WinZip defines it (AE-2): counter mode, then an HMAC over the encrypted data.
pub struct ZipAes {
    cipher: Aes256,
    mac: Hmac<Sha1>,
    counter: u128,
    keystream: [u8; 16 * 8],
    used: usize,
}

impl ZipAes {
    /// Returns the cipher and the bytes that go in front of the encrypted data.
    pub fn new(password: &str) -> Result<(Self, [u8; 18]), SundukError> {
        let mut salt = [0u8; 16];
        getrandom::fill(&mut salt)
            .map_err(|err| SundukError::Other(format!("no random numbers: {err}")))?;
        let mut keys = [0u8; 66];
        pbkdf2::pbkdf2_hmac::<Sha1>(password.as_bytes(), &salt, 1000, &mut keys);
        let bad_key = |_| SundukError::Other("bad AES key length".to_owned());
        let cipher = Aes256::new_from_slice(&keys[..32]).map_err(bad_key)?;
        let mac = <Hmac<Sha1>>::new_from_slice(&keys[32..64]).map_err(bad_key)?;
        let mut header = [0u8; 18];
        header[..16].copy_from_slice(&salt);
        header[16..].copy_from_slice(&keys[64..]);
        Ok((Self { cipher, mac, counter: 1, keystream: [0; 128], used: 128 }, header))
    }

    pub fn encrypt(&mut self, data: &mut [u8]) {
        for byte in data.iter_mut() {
            if self.used == self.keystream.len() {
                self.refill();
            }
            *byte ^= self.keystream[self.used];
            self.used += 1;
        }
        self.mac.update(data);
    }

    /// The code that goes behind the encrypted data.
    pub fn finish(self) -> [u8; 10] {
        let full = self.mac.finalize().into_bytes();
        let mut code = [0u8; 10];
        code.copy_from_slice(&full[..10]);
        code
    }

    fn refill(&mut self) {
        let mut blocks = [aes::Block::default(); 8];
        for block in &mut blocks {
            // WinZip counts up from the first byte, unlike other uses of the counter mode.
            block.copy_from_slice(&self.counter.to_le_bytes());
            self.counter += 1;
        }
        self.cipher.encrypt_blocks(&mut blocks);
        for (out, block) in self.keystream.as_chunks_mut::<16>().0.iter_mut().zip(&blocks) {
            out.copy_from_slice(block);
        }
        self.used = 0;
    }
}

/// Encrypts what is written to it and passes it on.
pub struct AesWriter<W: Write> {
    out: W,
    aes: ZipAes,
    buf: Vec<u8>,
}

impl<W: Write> AesWriter<W> {
    pub fn new(mut out: W, password: &str) -> Result<Self, SundukError> {
        let (aes, header) = ZipAes::new(password)?;
        out.write_all(&header)?;
        Ok(Self { out, aes, buf: Vec::new() })
    }

    pub fn finish(mut self) -> io::Result<()> {
        self.out.write_all(&self.aes.finish())
    }
}

impl<W: Write> Write for AesWriter<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.clear();
        self.buf.extend_from_slice(data);
        self.aes.encrypt(&mut self.buf);
        self.out.write_all(&self.buf)?;
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}
