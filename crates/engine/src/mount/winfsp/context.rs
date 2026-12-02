//! Per-open file context, listing buffer, and conversions between WinFsp and `RemoteFs` values.

use std::cell::UnsafeCell;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::STATUS_OBJECT_NAME_INVALID;
use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use winfsp_ffi::Api;
use winfsp_ffi::sys::{FSP_FSCTL_DIR_INFO, FSP_FSCTL_FILE_INFO, NTSTATUS, PVOID, PWSTR};

use super::SECTOR_SIZE;
use crate::fs::inodes::Ino;
use crate::fs::{Attr, FileKind};

/// One open handle (`UM_FILE_CONTEXT_IS_USER_CONTEXT2`): boxed by `Open`/`Create`, freed by
/// `Close` or by adapter teardown. The ino survives renames, unlike a stored path.
pub(super) struct FileContext {
    pub ino: Ino,
    pub dir_buffer: DirBuffer,
}

impl FileContext {
    pub fn new(api: &'static Api, attr: &Attr) -> FileContext {
        FileContext {
            ino: attr.ino,
            dir_buffer: DirBuffer {
                api,
                buf: UnsafeCell::new(std::ptr::null_mut()),
            },
        }
    }
}

/// WinFsp's directory buffer of a handle, which has its own lock.
pub(super) struct DirBuffer {
    api: &'static Api,
    buf: UnsafeCell<PVOID>,
}

impl DirBuffer {
    pub fn get(&self) -> *mut PVOID {
        self.buf.get()
    }
}

impl Drop for DirBuffer {
    fn drop(&mut self) {
        // SAFETY: the buffer is null or WinFsp's, and no callback uses this handle any more
        // (`Close` is its last one).
        unsafe { (self.api.FspFileSystemDeleteDirectoryBuffer)(self.buf.get()) }
    }
}

/// The NUL-terminated wide string at `p`.
///
/// # Safety
/// `p` points to a NUL-terminated UTF-16 string that outlives `'a`.
pub(super) unsafe fn wide<'a>(p: PWSTR) -> &'a [u16] {
    let mut n = 0;
    // SAFETY: the string is NUL-terminated (caller).
    while unsafe { *p.add(n) } != 0 {
        n += 1;
    }
    // SAFETY: `n` units are readable (caller).
    unsafe { std::slice::from_raw_parts(p, n) }
}

/// A remote component that a Windows caller can round-trip through a Win32 path.
pub(super) fn windows_component(s: &str) -> bool {
    if s.is_empty()
        || s.ends_with(['.', ' '])
        || s.chars().any(|c| {
            c < '\u{20}' || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
        || s.encode_utf16().count() > NAME_MAX
    {
        return false;
    }
    // DOS device names are reserved even with an extension. Windows recognizes ¹²³
    // as digits in COM/LPT device names as well.
    let stem = s.split('.').next().unwrap().trim_end_matches(' ');
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"]
        .iter()
        .any(|d| stem.eq_ignore_ascii_case(d))
    {
        return false;
    }
    if let Some(prefix) = stem.get(..3)
        && (prefix.eq_ignore_ascii_case("COM") || prefix.eq_ignore_ascii_case("LPT"))
        && matches!(
            &stem[3..],
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
        )
    {
        return false;
    }
    true
}

/// `\a\b` → `a/b`, relative to the mount root (`\` → empty). `.` and `..` are resolved here,
/// never passed to `RemoteFs`.
pub(super) fn remote_path(name: &[u16]) -> Result<Vec<u8>, NTSTATUS> {
    let s = String::from_utf16(name).map_err(|_| STATUS_OBJECT_NAME_INVALID)?;
    let mut parts = Vec::new();
    for c in s.split('\\') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            c if !windows_component(c) => return Err(STATUS_OBJECT_NAME_INVALID),
            c => parts.push(c),
        }
    }
    Ok(parts.join("/").into_bytes())
}

/// `(parent, name)` of a non-root path.
pub(super) fn split(path: &[u8]) -> Result<(&[u8], &[u8]), NTSTATUS> {
    match path.iter().rposition(|&b| b == b'/') {
        Some(i) => Ok((&path[..i], &path[i + 1..])),
        None if path.is_empty() => Err(STATUS_OBJECT_NAME_INVALID),
        None => Ok((b"", path)),
    }
}

/// 1970-01-01 as a FILETIME (100 ns units since 1601).
const UNIX_EPOCH_FILETIME: u64 = 116_444_736_000_000_000;
const TICKS_PER_SEC: u64 = 10_000_000;

pub(super) fn filetime(t: SystemTime) -> u64 {
    let ticks = |d: Duration| u64::try_from(d.as_nanos() / 100).unwrap_or(u64::MAX);
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => UNIX_EPOCH_FILETIME.saturating_add(ticks(d)),
        Err(e) => UNIX_EPOCH_FILETIME.saturating_sub(ticks(e.duration())),
    }
}

/// A time from `SetBasicInfo`: `None` for 0 (unchanged) and for the negative values of
/// `FILE_BASIC_INFORMATION` (-1/-2 suspend/resume automatic updates, never a date).
pub(super) fn system_time(ft: u64) -> Option<SystemTime> {
    if ft == 0 || ft > i64::MAX as u64 {
        return None;
    }
    let since_unix = |t: u64| Duration::new(t / TICKS_PER_SEC, (t % TICKS_PER_SEC * 100) as u32);
    Some(match ft.checked_sub(UNIX_EPOCH_FILETIME) {
        Some(t) => UNIX_EPOCH + since_unix(t),
        None => UNIX_EPOCH - since_unix(UNIX_EPOCH_FILETIME - ft),
    })
}

pub(super) fn attributes(a: &Attr) -> u32 {
    match a.kind {
        FileKind::Dir => FILE_ATTRIBUTE_DIRECTORY,
        FileKind::File | FileKind::Symlink => FILE_ATTRIBUTE_NORMAL,
    }
}

pub(super) fn file_info(a: &Attr) -> FSP_FSCTL_FILE_INFO {
    let unit = u64::from(SECTOR_SIZE);
    let mtime = filetime(a.mtime);
    FSP_FSCTL_FILE_INFO {
        FileAttributes: attributes(a),
        ReparseTag: 0,
        AllocationSize: a.size.div_ceil(unit).saturating_mul(unit),
        FileSize: a.size,
        CreationTime: mtime,
        LastAccessTime: filetime(a.atime),
        LastWriteTime: mtime,
        ChangeTime: mtime,
        IndexNumber: a.ino,
        HardLinks: 0,
        EaSize: 0,
    }
}

/// Longest name a listing entry carries (WinFsp's default `MaxComponentLength`).
const NAME_MAX: usize = 255;

/// An `FSP_FSCTL_DIR_INFO` followed by room for its name: 8-byte aligned, 104 + 2 × 255 bytes.
#[repr(C)]
pub(super) struct DirInfo {
    head: FSP_FSCTL_DIR_INFO,
    name: [u16; NAME_MAX],
}

impl DirInfo {
    /// `None` when `name` is longer than `NAME_MAX` UTF-16 units.
    pub fn new(name: &str, info: FSP_FSCTL_FILE_INFO) -> Option<DirInfo> {
        let mut d = DirInfo {
            head: FSP_FSCTL_DIR_INFO {
                Size: 0,
                FileInfo: info,
                Padding: [0; 24],
                FileNameBuf: [],
            },
            name: [0; NAME_MAX],
        };
        let mut n = 0;
        for u in name.encode_utf16() {
            *d.name.get_mut(n)? = u;
            n += 1;
        }
        d.head.Size = (size_of::<FSP_FSCTL_DIR_INFO>() + 2 * n) as u16;
        Some(d)
    }

    /// The whole entry: WinFsp reads `Size` bytes, name included.
    pub fn as_mut_ptr(&mut self) -> *mut FSP_FSCTL_DIR_INFO {
        (self as *mut DirInfo).cast()
    }
}

const _: () = assert!(std::mem::offset_of!(DirInfo, name) == size_of::<FSP_FSCTL_DIR_INFO>());
