use std::ffi::CString;
use std::fs::File;
use std::io::Write;
use std::ops::ControlFlow;
use std::os::raw::c_int;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use unrar_sys as sys;

use crate::SundukError;
use crate::formats::{Selection, build_listing, make_entry, summary, test_summary};
use crate::model::{ArchiveFormat, ArchiveListing, OperationSummary, PreviewContent, TestSummary};
use crate::parallel::{ordered_parallel, worker_count};
use crate::preview::{build_preview, max_preview_bytes_for_entry};
use crate::progress::{CancelToken, ProgressTracker};
use crate::security::normalize_archive_entry_path;
use crate::sink::{ExtractRoot, FileSink, SMALL_FILE};

// UnRAR uses the registry and the system's random numbers, but its crate does not say so.
#[link(name = "advapi32")]
unsafe extern "C" {}

/// Below this size, more archive handles cost more than they save.
const PARALLEL_FROM: u64 = 1024 * 1024;

/// Header fields of one RAR entry, copied out of the C header struct.
struct RarEntry {
    /// Position in the archive, counted from zero.
    index: usize,
    raw_name: String,
    is_dir: bool,
    encrypted: bool,
    size: u64,
    packed_size: u64,
    crc32: u32,
    dos_time: u32,
}

/// An open archive. Closes the handle when it goes out of scope.
struct RarArchive {
    handle: *const sys::Handle,
    flags: u32,
    next_index: usize,
}

impl Drop for RarArchive {
    fn drop(&mut self) {
        // SAFETY: the handle came from `RAROpenArchiveEx` and is closed only here.
        unsafe {
            sys::RARCloseArchive(self.handle);
        }
    }
}

impl RarArchive {
    fn open(path: &Path, password: Option<&str>, mode: u32) -> Result<Self, SundukError> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: the struct is plain data for which zero is valid, and `wide` outlives the call.
        // UnRAR writes its results into the struct, although the binding takes a const pointer.
        let (handle, open) = unsafe {
            let mut open: sys::OpenArchiveDataEx = std::mem::zeroed();
            open.open_mode = mode;
            open.archive_name_w = wide.as_ptr();
            (sys::RAROpenArchiveEx((&raw mut open).cast_const()), open)
        };
        let (result, flags) = (open.open_result, open.flags);
        if handle.is_null() {
            return Err(map_code(result as c_int));
        }
        let archive = Self { handle, flags, next_index: 0 };
        if result != sys::ERAR_SUCCESS as u32 {
            return Err(map_code(result as c_int));
        }
        if let Some(password) = password {
            let password = CString::new(password)
                .map_err(|_| SundukError::InvalidInput("password has a null byte".to_owned()))?;
            // SAFETY: the handle is open, and UnRAR copies the password.
            unsafe {
                sys::RARSetPassword(archive.handle, password.as_ptr());
            }
        }
        Ok(archive)
    }

    /// True if each entry can be unpacked without the ones before it.
    fn has_independent_entries(&self) -> bool {
        self.flags & (sys::ROADF_SOLID | sys::ROADF_VOLUME) == 0
    }

    /// Reads the next header. The entry must be skipped or unpacked before the next call.
    fn next(&mut self) -> Result<Option<RarEntry>, SundukError> {
        // SAFETY: the struct is plain data for which zero is valid, and the handle is open.
        let (code, header) = unsafe {
            let mut header: Box<sys::HeaderDataEx> = Box::new(std::mem::zeroed());
            (sys::RARReadHeaderEx(self.handle, (&raw mut *header).cast_const()), header)
        };
        match code {
            sys::ERAR_SUCCESS => {}
            sys::ERAR_END_ARCHIVE => return Ok(None),
            other => return Err(map_code(other)),
        }
        let name: Vec<u16> =
            header.filename_w.iter().take_while(|c| **c != 0).copied().collect();
        let join = |low: u32, high: u32| u64::from(low) | (u64::from(high) << 32);
        let index = self.next_index;
        self.next_index += 1;
        Ok(Some(RarEntry {
            index,
            raw_name: String::from_utf16_lossy(&name),
            is_dir: header.flags & sys::RHDF_DIRECTORY != 0,
            encrypted: header.flags & sys::RHDF_ENCRYPTED != 0,
            size: join(header.unp_size, header.unp_size_high),
            packed_size: join(header.pack_size, header.pack_size_high),
            crc32: header.file_crc,
            dos_time: header.file_time,
        }))
    }

    /// Steps over the current entry.
    fn skip(&self) -> Result<(), SundukError> {
        // SAFETY: the handle is open. Null means that no file is written.
        let code = unsafe {
            sys::RARProcessFileW(self.handle, sys::RAR_SKIP, std::ptr::null(), std::ptr::null())
        };
        if code == sys::ERAR_SUCCESS { Ok(()) } else { Err(map_code(code)) }
    }

    /// Unpacks the current entry and passes the data to `on_data`, until it returns `Break`.
    ///
    /// Test mode verifies the CRC and hands every block to the callback, so UnRAR itself never
    /// writes a file.
    fn unpack(
        &self,
        mut on_data: impl FnMut(&[u8]) -> Result<ControlFlow<()>, SundukError>,
    ) -> Result<(), SundukError> {
        let mut state = CallbackState { on_data: &mut on_data, stop: None };
        // SAFETY: UnRAR calls back on this thread only, before `RARProcessFileW` returns, so the
        // pointer to `state` is valid for all of these calls. It is taken back afterwards.
        let code = unsafe {
            let user = &raw mut state as sys::LPARAM;
            sys::RARSetCallback(self.handle, Some(on_unrar_event), user);
            let code = sys::RARProcessFileW(
                self.handle,
                sys::RAR_TEST,
                std::ptr::null(),
                std::ptr::null(),
            );
            sys::RARSetCallback(self.handle, None, 0);
            code
        };
        match state.stop {
            Some(result) => result,
            None if code == sys::ERAR_SUCCESS => Ok(()),
            None => Err(map_code(code)),
        }
    }
}

type OnData<'a> = dyn FnMut(&[u8]) -> Result<ControlFlow<()>, SundukError> + 'a;

struct CallbackState<'a> {
    on_data: &'a mut OnData<'a>,
    /// Set when `on_data` wanted to stop.
    stop: Option<Result<(), SundukError>>,
}

/// Called by UnRAR for every block of unpacked data. Returning -1 stops the operation.
extern "C" fn on_unrar_event(
    msg: sys::UINT,
    user: sys::LPARAM,
    data: sys::LPARAM,
    len: sys::LPARAM,
) -> c_int {
    if msg != sys::UCM_PROCESSDATA {
        // Other events ask for a password or the next volume. Zero means "not handled".
        return 0;
    }
    // SAFETY: `unpack` passes a live `CallbackState`, and UnRAR a buffer of `len` bytes.
    let (state, data) = unsafe {
        let data = std::slice::from_raw_parts(data as *const u8, len as usize);
        (&mut *(user as *mut CallbackState<'_>), data)
    };
    let result = match (state.on_data)(data) {
        Ok(ControlFlow::Continue(())) => return 0,
        Ok(ControlFlow::Break(())) => Ok(()),
        Err(error) => Err(error),
    };
    state.stop = Some(result);
    -1
}

/// All headers of an archive, and whether the entries can be unpacked in parallel.
struct RarIndex {
    entries: Vec<RarEntry>,
    independent: bool,
}

fn read_index(path: &Path, password: Option<&str>) -> Result<RarIndex, SundukError> {
    let mut archive = RarArchive::open(path, password, sys::RAR_OM_LIST)?;
    let mut entries = Vec::new();
    while let Some(entry) = archive.next()? {
        entries.push(entry);
        archive.skip()?;
    }
    Ok(RarIndex { entries, independent: archive.has_independent_entries() })
}

pub fn list_rar(path: &Path, password: Option<&str>) -> Result<ArchiveListing, SundukError> {
    let index = read_index(path, password)?;
    let mut entries = Vec::with_capacity(index.entries.len());
    for entry in &index.entries {
        let Ok(norm) = normalize_archive_entry_path(&entry.raw_name) else {
            continue;
        };
        if norm.is_empty() {
            continue;
        }
        entries.push(make_entry(
            norm,
            entry.is_dir,
            entry.size,
            Some(entry.packed_size),
            format_dos_time(entry.dos_time),
            entry.encrypted,
            Some("RAR".to_owned()),
            Some(entry.crc32),
        ));
    }
    build_listing(path, ArchiveFormat::Rar, entries)
}

/// Unpacks the wanted entries, on several threads when the archive allows it.
///
/// Each thread opens the archive itself and works on one continuous part of it. The entries of a
/// solid archive depend on each other, so there one thread does all the work.
fn unpack_entries(
    path: &Path,
    password: Option<&str>,
    index: &RarIndex,
    wanted: &[bool],
    threads: usize,
    visit: impl Fn(&RarArchive, &RarEntry) -> Result<(), SundukError> + Sync,
) -> Result<(), SundukError> {
    let cost = |i: usize| if wanted[i] { index.entries[i].size + 16 * 1024 } else { 0 };
    let total: u64 = (0..wanted.len()).map(cost).sum();
    let parts = if index.independent && total >= PARALLEL_FROM {
        (worker_count(threads) as u64).min(total / (PARALLEL_FROM / 2)).max(1)
    } else {
        1
    };

    // Cut the list into ranges with about the same amount of data.
    let mut ranges = Vec::new();
    let (mut start, mut sum) = (0, 0);
    for i in 0..wanted.len() {
        sum += cost(i);
        if sum >= (total / parts).max(1) || i + 1 == wanted.len() {
            ranges.push(start..i + 1);
            (start, sum) = (i + 1, 0);
        }
    }
    ranges.retain(|range| wanted[range.clone()].contains(&true));

    ordered_parallel(
        ranges.len(),
        ranges.len(),
        u64::MAX,
        |_| 0,
        |n| {
            let range = ranges[n].clone();
            let last = range.clone().rev().find(|i| wanted[*i]).unwrap_or(range.start);
            let mut archive = RarArchive::open(path, password, sys::RAR_OM_EXTRACT)?;
            while let Some(entry) = archive.next()? {
                if range.contains(&entry.index) && wanted[entry.index] {
                    visit(&archive, &entry)?;
                } else {
                    archive.skip()?;
                }
                if entry.index >= last {
                    break;
                }
            }
            Ok(())
        },
        |_, ()| Ok(()),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn extract_rar(
    archive_path: &Path,
    dest_dir: &Path,
    password: Option<&str>,
    selected: &[String],
    overwrite: bool,
    threads: usize,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<OperationSummary, SundukError> {
    cancel.check()?;
    let index = read_index(archive_path, password)?;
    let root = ExtractRoot::new(dest_dir, overwrite)?;
    let selection = Selection::new(selected);

    // Check every name before the first file is written.
    let mut wanted = vec![false; index.entries.len()];
    let mut dirs: Vec<PathBuf> = Vec::new();
    let (mut files, mut bytes) = (0, 0u64);
    for entry in &index.entries {
        let norm = normalize_archive_entry_path(&entry.raw_name)?;
        if norm.is_empty() || !selection.contains(&norm) {
            continue;
        }
        let target = root.target(&entry.raw_name)?;
        if entry.is_dir {
            dirs.push(target);
            continue;
        }
        wanted[entry.index] = true;
        files += 1;
        bytes = bytes.saturating_add(entry.size);
    }
    tracker.set_totals(files, bytes);
    for dir in &dirs {
        root.ensure_dir(dir)?;
    }

    FileSink::run(&root, worker_count(threads), tracker, cancel, |sink| {
        unpack_entries(archive_path, password, &index, &wanted, threads, |archive, entry| {
            tracker.set_current_file(&entry.raw_name);
            let target = root.target(&entry.raw_name)?;
            if entry.size <= SMALL_FILE {
                let mut data = Vec::with_capacity(entry.size as usize);
                archive.unpack(|block| {
                    cancel.check()?;
                    if (data.len() + block.len()) as u64 > SMALL_FILE {
                        return Err(SundukError::Rar(format!(
                            "'{}' is larger than its header says",
                            entry.raw_name
                        )));
                    }
                    data.extend_from_slice(block);
                    Ok(ControlFlow::Continue(()))
                })?;
                return sink.submit(target, data);
            }
            sink.write_with(&target, |file: &mut File| {
                archive.unpack(|block| {
                    cancel.check()?;
                    file.write_all(block)?;
                    tracker.inc_bytes(block.len() as u64);
                    Ok(ControlFlow::Continue(()))
                })
            })
        })
    })?;
    Ok(summary(dest_dir, ArchiveFormat::Rar, tracker))
}

pub fn test_rar(
    archive_path: &Path,
    password: Option<&str>,
    threads: usize,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<TestSummary, SundukError> {
    cancel.check()?;
    let index = read_index(archive_path, password)?;
    let mut wanted = Vec::with_capacity(index.entries.len());
    for entry in &index.entries {
        normalize_archive_entry_path(&entry.raw_name)?;
        wanted.push(!entry.is_dir);
    }
    let files = wanted.iter().filter(|wanted| **wanted).count() as u64;
    tracker.set_totals(files, index.entries.iter().map(|e| e.size).fold(0, u64::saturating_add));

    unpack_entries(archive_path, password, &index, &wanted, threads, |archive, entry| {
        tracker.set_current_file(&entry.raw_name);
        archive.unpack(|block| {
            cancel.check()?;
            tracker.inc_bytes(block.len() as u64);
            Ok(ControlFlow::Continue(()))
        })?;
        tracker.inc_files(1);
        Ok(())
    })?;
    Ok(test_summary(archive_path, ArchiveFormat::Rar, tracker))
}

pub fn preview_rar(
    archive_path: &Path,
    entry_path: &str,
    password: Option<&str>,
) -> Result<PreviewContent, SundukError> {
    let wanted = normalize_archive_entry_path(entry_path)?;
    let limit = max_preview_bytes_for_entry(&wanted) + 1;
    let mut archive = RarArchive::open(archive_path, password, sys::RAR_OM_EXTRACT)?;
    while let Some(entry) = archive.next()? {
        let found = !entry.is_dir
            && normalize_archive_entry_path(&entry.raw_name).is_ok_and(|norm| norm == wanted);
        if !found {
            archive.skip()?;
            continue;
        }
        if entry.encrypted && password.is_none() {
            return Err(SundukError::PasswordRequired);
        }
        let mut data = Vec::new();
        archive.unpack(|block| {
            let room = limit - data.len();
            data.extend_from_slice(&block[..block.len().min(room)]);
            // The rest of a large file is not needed.
            Ok(if data.len() == limit { ControlFlow::Break(()) } else { ControlFlow::Continue(()) })
        })?;
        return Ok(build_preview(&wanted, &data, entry.size));
    }
    Err(SundukError::EntryNotFound(entry_path.to_owned()))
}

/// UnRAR reports the time in MS-DOS format (local time), not as Unix seconds.
fn format_dos_time(dos: u32) -> Option<String> {
    let date = chrono::NaiveDate::from_ymd_opt(
        1980 + (dos >> 25) as i32,
        (dos >> 21) & 0x0F,
        (dos >> 16) & 0x1F,
    )?;
    let time = date.and_hms_opt((dos >> 11) & 0x1F, (dos >> 5) & 0x3F, (dos & 0x1F) * 2)?;
    Some(time.format("%Y-%m-%d %H:%M:%S").to_string())
}

/// Turns an UnRAR result code into our error type.
fn map_code(code: c_int) -> SundukError {
    match code {
        sys::ERAR_MISSING_PASSWORD => SundukError::PasswordRequired,
        sys::ERAR_BAD_PASSWORD => SundukError::InvalidPassword,
        sys::ERAR_BAD_DATA => {
            SundukError::Rar("RAR data is damaged, or the password is wrong".to_owned())
        }
        sys::ERAR_BAD_ARCHIVE => SundukError::Rar("not a valid RAR archive".to_owned()),
        sys::ERAR_EOPEN => SundukError::Rar("cannot open the archive file".to_owned()),
        sys::ERAR_ECREATE => SundukError::Rar("cannot create the output file".to_owned()),
        sys::ERAR_EWRITE => SundukError::Rar("cannot write the output file".to_owned()),
        other => SundukError::Rar(format!("UnRAR error code {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::format_dos_time;

    #[test]
    fn dos_time_is_decoded() {
        let dos = (46 << 25) | (12 << 21) | (23 << 16) | (14 << 11) | (45 << 5) | 15;
        assert_eq!(format_dos_time(dos).as_deref(), Some("2026-12-23 14:45:30"));
        assert_eq!(format_dos_time(0), None);
    }
}
