//! The `FSP_FILE_SYSTEM_INTERFACE` callbacks. Each runs on a WinFsp dispatcher thread (not a
//! Tokio one) and waits for `RemoteFs` with `Handle::block_on`.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;

use windows_sys::Wdk::Storage::FileSystem::{FILE_DELETE_ON_CLOSE, FILE_DIRECTORY_FILE};
use windows_sys::Win32::Foundation::{
    STATUS_ACCESS_DENIED, STATUS_DIRECTORY_NOT_EMPTY, STATUS_DISK_FULL, STATUS_END_OF_FILE,
    STATUS_MEDIA_WRITE_PROTECTED, STATUS_OBJECT_NAME_COLLISION, STATUS_SUCCESS,
    STATUS_UNEXPECTED_IO_ERROR,
};
use winfsp_ffi::Api;
use winfsp_ffi::sys::*;

use super::context::{
    DirInfo, FileContext, attributes, file_info, remote_path, split, system_time, wide,
    windows_component,
};
use super::{WinFspAdapter, to_ntstatus};
use crate::config::{DEFAULT_DIR_PERM, DEFAULT_FILE_PERM, WINFSP_READ_MAX};
use crate::error::{Error, ErrorKind};
use crate::fs::inodes::{Ino, ROOT};
use crate::fs::{Attr, FileKind, SetAttr};

type Status = Result<(), NTSTATUS>;

/// Runs a callback body: a panic becomes `STATUS_UNEXPECTED_IO_ERROR`, never an unwind
/// across the C frames.
pub(super) fn guard(f: impl FnOnce() -> Status) -> NTSTATUS {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => STATUS_SUCCESS,
        Ok(Err(status)) => status,
        Err(_) => {
            tracing::error!("panic in a WinFsp callback");
            STATUS_UNEXPECTED_IO_ERROR
        }
    }
}

fn nt(e: Error) -> NTSTATUS {
    to_ntstatus(&e)
}

/// Write path (spec §3): beyond a refused permission or a full in-memory overlay or remote disk,
/// every failure is an I/O error.
fn write_err(e: Error) -> NTSTATUS {
    match e.kind() {
        ErrorKind::PermissionDenied => STATUS_ACCESS_DENIED,
        ErrorKind::NoSpace | ErrorKind::DiskFull => STATUS_DISK_FULL,
        _ => STATUS_UNEXPECTED_IO_ERROR,
    }
}

impl WinFspAdapter {
    fn block<F: Future>(&self, f: F) -> F::Output {
        self.rt.block_on(f)
    }

    fn lookup(&self, path: &[u8]) -> Result<Attr, NTSTATUS> {
        self.block(self.fs.lookup_path(path)).map_err(nt)
    }

    fn getattr(&self, ino: Ino) -> Result<Attr, NTSTATUS> {
        self.block(self.fs.getattr(ino)).map_err(nt)
    }

    /// Keep size-dependent decisions atomic with respect to other app writes and resizes.
    /// ponytail: volume-wide lock; shard by ino if profiling shows contention.
    /// SFTP v3 has no atomic constrained write or conditional truncate, and APPEND cannot
    /// safely be replayed after a lost acknowledgment. Other remote clients can still race.
    fn mutate<T>(
        &self,
        f: impl Future<Output = crate::error::Result<T>>,
    ) -> crate::error::Result<T> {
        self.block(self.fs.with_operation(async {
            let _lock =
                tokio::time::timeout_at(self.fs.operation_deadline(), self.mutations.lock())
                    .await
                    .map_err(|_| Error::Io("waiting for WinFsp mutation timed out".into()))?;
            f.await
        }))
    }

    fn setattr(&self, ino: Ino, set: SetAttr) -> Result<Attr, NTSTATUS> {
        self.mutate(self.fs.setattr(ino, set)).map_err(nt)
    }

    /// The driver does not enforce `READ_ONLY_VOLUME` (it only reports it): we do.
    fn writable(&self) -> Status {
        if self.read_only {
            Err(STATUS_MEDIA_WRITE_PROTECTED)
        } else {
            Ok(())
        }
    }

    /// Fills a reset directory buffer: `.` and `..` outside the root, then the listing.
    fn fill_dir(&self, c: &FileContext, buf: *mut PVOID) -> Status {
        let listing = self.block(self.fs.readdir(c.ino)).map_err(nt)?;
        // Not UTF-8, or longer than a Windows name: omitted.
        let mut omitted = 0;
        let mut add = |name: Option<&str>, attr: &Attr| {
            let Some(mut d) = name.and_then(|n| DirInfo::new(n, file_info(attr))) else {
                omitted += 1;
                return Ok(());
            };
            let mut status = STATUS_SUCCESS;
            // SAFETY: `buf` was acquired by this thread; `d` is a complete entry.
            if unsafe {
                (self.api.FspFileSystemFillDirectoryBuffer)(buf, d.as_mut_ptr(), &mut status)
            } == 0
            {
                return Err(status);
            }
            Ok(())
        };
        if c.ino != ROOT {
            let parent = self.fs.parent(c.ino).map_err(nt)?;
            add(Some("."), &self.getattr(c.ino)?)?;
            add(Some(".."), &self.getattr(parent)?)?;
        }
        for e in &listing.entries {
            add(
                std::str::from_utf8(&e.name)
                    .ok()
                    .filter(|n| windows_component(n)),
                &e.attr,
            )?;
        }
        if omitted > 0 {
            tracing::warn!(
                ino = c.ino,
                omitted,
                "names not representable on Windows omitted"
            );
        }
        Ok(())
    }
}

/// # Safety
/// `fs` is the mounted volume: its `UserContext` is the adapter, set before the dispatcher
/// starts and freed after it stops. Use the reference within the callback only.
unsafe fn adapter<'a>(fs: *mut FSP_FILE_SYSTEM) -> &'a WinFspAdapter {
    // SAFETY: see above.
    unsafe { &*(*fs).UserContext.cast::<WinFspAdapter>() }
}

/// # Safety
/// `ctx` is a `FileContext` boxed by `opened` and not yet closed.
unsafe fn file<'a>(ctx: PVOID) -> &'a FileContext {
    // SAFETY: see above.
    unsafe { &*ctx.cast::<FileContext>() }
}

/// Converts WinFsp's `FileName`.
///
/// # Safety
/// `name` is a NUL-terminated wide string valid for the callback.
unsafe fn path(name: PWSTR) -> Result<Vec<u8>, NTSTATUS> {
    // SAFETY: see above.
    remote_path(unsafe { wide(name) })
}

/// # Safety
/// `pctx` and `info` are the callback's valid out-pointers.
unsafe fn opened(a: &WinFspAdapter, attr: &Attr, pctx: *mut PVOID, info: *mut FSP_FSCTL_FILE_INFO) {
    let mut contexts = a.contexts.lock().unwrap();
    let ctx = Box::into_raw(Box::new(FileContext::new(a.api, attr)));
    contexts.insert(ctx as usize);
    // SAFETY: see above; Close or adapter teardown frees the box.
    unsafe {
        *pctx = ctx.cast();
        *info = file_info(attr);
    }
}

/// Releases an acquired directory buffer on every exit, panic included.
struct Release(&'static Api, *mut PVOID);

impl Drop for Release {
    fn drop(&mut self) {
        // SAFETY: built right after a successful acquire on this buffer.
        unsafe { (self.0.FspFileSystemReleaseDirectoryBuffer)(self.1) }
    }
}

const TIB: u64 = 1 << 40;

unsafe extern "C" fn get_volume_info(
    fs: *mut FSP_FILE_SYSTEM,
    info: *mut FSP_FSCTL_VOLUME_INFO,
) -> NTSTATUS {
    guard(|| {
        // SAFETY: callback contract.
        let a = unsafe { adapter(fs) };
        let (total, free) = match a.block(a.fs.statfs()) {
            Ok(s) => (s.total, s.free),
            Err(Error::Unsupported) => (TIB, TIB),
            Err(e) => return Err(nt(e)),
        };
        // SAFETY: `info` is WinFsp's out-pointer.
        let info = unsafe { &mut *info };
        info.TotalSize = total;
        info.FreeSize = free;
        info.VolumeLabel[..a.label.len()].copy_from_slice(&a.label);
        info.VolumeLabelLength = (2 * a.label.len()) as u16;
        Ok(())
    })
}

unsafe extern "C" fn get_security_by_name(
    fs: *mut FSP_FILE_SYSTEM,
    name: PWSTR,
    pattributes: *mut u32,
    _descriptor: PVOID,
    pdescriptor_size: *mut SIZE_T,
) -> NTSTATUS {
    guard(|| {
        // SAFETY: callback contract.
        let a = unsafe { adapter(fs) };
        // SAFETY: callback contract.
        let attr = a.lookup(&unsafe { path(name) }?)?;
        // SAFETY: each out-pointer is null or valid.
        unsafe {
            if !pattributes.is_null() {
                *pattributes = attributes(&attr);
            }
            // An empty descriptor: WinFsp grants the requested access (spike, Task 3).
            if !pdescriptor_size.is_null() {
                *pdescriptor_size = 0;
            }
        }
        Ok(())
    })
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn create(
    fs: *mut FSP_FILE_SYSTEM,
    name: PWSTR,
    create_options: u32,
    _granted_access: u32,
    _file_attributes: u32,
    _descriptor: PVOID,
    _allocation_size: u64,
    pctx: *mut PVOID,
    info: *mut FSP_FSCTL_FILE_INFO,
) -> NTSTATUS {
    guard(|| {
        // SAFETY: callback contract.
        let a = unsafe { adapter(fs) };
        a.writable()?;
        // SAFETY: callback contract.
        let path = unsafe { path(name) }?;
        let (parent, leaf) = split(&path)?;
        let parent = a.lookup(parent)?.ino;
        let attr = if create_options & FILE_DIRECTORY_FILE != 0 {
            a.block(a.fs.mkdir(parent, leaf, DEFAULT_DIR_PERM))
        } else {
            a.block(a.fs.create(parent, leaf, DEFAULT_FILE_PERM, true, false))
        }
        .map_err(nt)?;
        // SAFETY: callback contract.
        unsafe { opened(a, &attr, pctx, info) };
        Ok(())
    })
}

unsafe extern "C" fn open(
    fs: *mut FSP_FILE_SYSTEM,
    name: PWSTR,
    create_options: u32,
    _granted_access: u32,
    pctx: *mut PVOID,
    info: *mut FSP_FSCTL_FILE_INFO,
) -> NTSTATUS {
    guard(|| {
        // SAFETY: callback contract.
        let a = unsafe { adapter(fs) };
        // FILE_DELETE_ON_CLOSE bypasses SetDelete (winfsp.h).
        if create_options & FILE_DELETE_ON_CLOSE != 0 {
            a.writable()?;
        }
        // SAFETY: callback contract.
        let attr = a.lookup(&unsafe { path(name) }?)?;
        // SAFETY: callback contract.
        unsafe { opened(a, &attr, pctx, info) };
        Ok(())
    })
}

unsafe extern "C" fn overwrite(
    fs: *mut FSP_FILE_SYSTEM,
    ctx: PVOID,
    _file_attributes: u32,
    _replace_attributes: BOOLEAN,
    _allocation_size: u64,
    info: *mut FSP_FSCTL_FILE_INFO,
) -> NTSTATUS {
    guard(|| {
        // SAFETY: callback contract.
        let (a, c) = unsafe { (adapter(fs), file(ctx)) };
        a.writable()?;
        let set = SetAttr {
            size: Some(0),
            ..SetAttr::default()
        };
        let attr = a.setattr(c.ino, set)?;
        // SAFETY: WinFsp's out-pointer.
        unsafe { *info = file_info(&attr) };
        Ok(())
    })
}

unsafe extern "C" fn cleanup(fs: *mut FSP_FILE_SYSTEM, ctx: PVOID, name: PWSTR, flags: ULONG) {
    let _ = guard(|| {
        if flags & CLEANUP_DELETE == 0 || name.is_null() {
            return Ok(());
        }
        // SAFETY: callback contract.
        let (a, c) = unsafe { (adapter(fs), file(ctx)) };
        // SAFETY: callback contract.
        let path = unsafe { path(name) }?;
        let shown = String::from_utf8_lossy(&path);
        // `Cleanup` returns nothing: a failure can only be logged.
        if a.read_only {
            tracing::warn!(path = %shown, "delete on a read-only mount ignored");
            return Ok(());
        }
        let (parent, leaf) = split(&path)?;
        let r = a.block(async {
            let parent = a.fs.lookup_path(parent).await?;
            match a.fs.lstat_kind(c.ino).await? {
                FileKind::Dir => a.fs.rmdir(parent.ino, leaf).await,
                _ => a.fs.remove(parent.ino, leaf).await,
            }
        });
        if let Err(e) = r {
            tracing::warn!(path = %shown, "delete on cleanup failed: {e}");
        }
        Ok(())
    });
}

unsafe extern "C" fn close(fs: *mut FSP_FILE_SYSTEM, ctx: PVOID) {
    let _ = guard(|| {
        // SAFETY: callback contract.
        let a = unsafe { adapter(fs) };
        if a.contexts.lock().unwrap().remove(&(ctx as usize)) {
            // SAFETY: `ctx` was boxed by `opened` and removed from the ownership set;
            // `Close` is its last callback.
            drop(unsafe { Box::from_raw(ctx.cast::<FileContext>()) });
        }
        Ok(())
    });
}

unsafe extern "C" fn read(
    fs: *mut FSP_FILE_SYSTEM,
    ctx: PVOID,
    buffer: PVOID,
    offset: u64,
    length: ULONG,
    transferred: *mut ULONG,
) -> NTSTATUS {
    guard(|| {
        // SAFETY: callback contract.
        let (a, c) = unsafe { (adapter(fs), file(ctx)) };
        let (data, _) = a
            .block(a.fs.read(c.ino, offset, length.min(WINFSP_READ_MAX)))
            .map_err(nt)?;
        if data.is_empty() && length > 0 {
            return Err(STATUS_END_OF_FILE);
        }
        let n = data.len().min(length as usize);
        // SAFETY: `buffer` holds `length` bytes; `transferred` is WinFsp's out-pointer.
        unsafe {
            if n > 0 {
                ptr::copy_nonoverlapping(data.as_ptr(), buffer.cast::<u8>(), n);
            }
            *transferred = n as ULONG;
        }
        Ok(())
    })
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn write(
    fs: *mut FSP_FILE_SYSTEM,
    ctx: PVOID,
    buffer: PVOID,
    offset: u64,
    length: ULONG,
    write_to_end: BOOLEAN,
    constrained_io: BOOLEAN,
    transferred: *mut ULONG,
    info: *mut FSP_FSCTL_FILE_INFO,
) -> NTSTATUS {
    guard(|| {
        // SAFETY: callback contract.
        let (a, c) = unsafe { (adapter(fs), file(ctx)) };
        a.writable()?;
        let data = if length == 0 {
            &[]
        } else {
            // SAFETY: `buffer` holds `length` bytes until this callback returns.
            unsafe { std::slice::from_raw_parts(buffer.cast::<u8>(), length as usize) }
        };
        // RemoteFs::write publishes its own failures; report every preparation
        // failure here instead (mutex timeout, fresh size or zero-length getattr).
        let mut entered_write = false;
        let (attr, len) = a
            .mutate(async {
                let (mut offset, mut data) = (offset, data);
                if write_to_end != 0 || constrained_io != 0 {
                    // Not the five-second attribute cache: external changes may have changed EOF.
                    let cur = a.fs.getattr_fresh(c.ino).await?;
                    if write_to_end != 0 {
                        offset = cur.size;
                    }
                    if constrained_io != 0 {
                        data = &data
                            [..(data.len() as u64).min(cur.size.saturating_sub(offset)) as usize];
                    }
                    if data.is_empty() {
                        return Ok((cur, 0));
                    }
                }
                if data.is_empty() {
                    Ok((a.fs.getattr(c.ino).await?, 0))
                } else {
                    entered_write = true;
                    Ok((a.fs.write(c.ino, offset, data).await?, data.len()))
                }
            })
            .inspect_err(|e| {
                if !entered_write {
                    a.fs.report_write_error(c.ino, e);
                }
            })
            .map_err(write_err)?;
        // SAFETY: WinFsp's out-pointers.
        unsafe {
            *transferred = len as ULONG;
            *info = file_info(&attr);
        }
        Ok(())
    })
}

unsafe extern "C" fn flush(
    fs: *mut FSP_FILE_SYSTEM,
    ctx: PVOID,
    info: *mut FSP_FSCTL_FILE_INFO,
) -> NTSTATUS {
    guard(|| {
        // A null context flushes the volume (winfsp.h:483): every write is already on the server.
        if ctx.is_null() {
            return Ok(());
        }
        // SAFETY: callback contract.
        let (a, c) = unsafe { (adapter(fs), file(ctx)) };
        a.block(a.fs.fsync(c.ino))
            .map_err(|_| STATUS_UNEXPECTED_IO_ERROR)?;
        let attr = a
            .block(a.fs.getattr(c.ino))
            .map_err(|_| STATUS_UNEXPECTED_IO_ERROR)?;
        // SAFETY: WinFsp's out-pointer.
        unsafe { *info = file_info(&attr) };
        Ok(())
    })
}

unsafe extern "C" fn get_file_info(
    fs: *mut FSP_FILE_SYSTEM,
    ctx: PVOID,
    info: *mut FSP_FSCTL_FILE_INFO,
) -> NTSTATUS {
    guard(|| {
        // SAFETY: callback contract.
        let (a, c) = unsafe { (adapter(fs), file(ctx)) };
        let attr = a.getattr(c.ino)?;
        // SAFETY: WinFsp's out-pointer.
        unsafe { *info = file_info(&attr) };
        Ok(())
    })
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn set_basic_info(
    fs: *mut FSP_FILE_SYSTEM,
    ctx: PVOID,
    _file_attributes: u32,
    _creation_time: u64,
    last_access_time: u64,
    last_write_time: u64,
    _change_time: u64,
    info: *mut FSP_FSCTL_FILE_INFO,
) -> NTSTATUS {
    guard(|| {
        // SAFETY: callback contract.
        let (a, c) = unsafe { (adapter(fs), file(ctx)) };
        a.writable()?;
        let set = SetAttr {
            atime: system_time(last_access_time),
            mtime: system_time(last_write_time),
            ..SetAttr::default()
        };
        let attr = if set.atime.is_none() && set.mtime.is_none() {
            a.getattr(c.ino)?
        } else {
            a.setattr(c.ino, set)?
        };
        // SAFETY: WinFsp's out-pointer.
        unsafe { *info = file_info(&attr) };
        Ok(())
    })
}

unsafe extern "C" fn set_file_size(
    fs: *mut FSP_FILE_SYSTEM,
    ctx: PVOID,
    new_size: u64,
    set_allocation_size: BOOLEAN,
    info: *mut FSP_FSCTL_FILE_INFO,
) -> NTSTATUS {
    guard(|| {
        // SAFETY: callback contract.
        let (a, c) = unsafe { (adapter(fs), file(ctx)) };
        a.writable()?;
        let truncate = SetAttr {
            size: Some(new_size),
            ..SetAttr::default()
        };
        // An allocation size below the file size truncates it; above, nothing to do
        // (winfsp.h:550-560).
        let attr = a
            .mutate(async {
                if set_allocation_size == 0 {
                    return a.fs.setattr(c.ino, truncate).await;
                }
                let cur = a.fs.getattr_fresh(c.ino).await?;
                if new_size < cur.size {
                    a.fs.setattr(c.ino, truncate).await
                } else {
                    Ok(cur)
                }
            })
            .map_err(nt)?;
        // SAFETY: WinFsp's out-pointer.
        unsafe { *info = file_info(&attr) };
        Ok(())
    })
}

unsafe extern "C" fn rename(
    fs: *mut FSP_FILE_SYSTEM,
    _ctx: PVOID,
    name: PWSTR,
    new_name: PWSTR,
    replace_if_exists: BOOLEAN,
) -> NTSTATUS {
    guard(|| {
        // SAFETY: callback contract.
        let a = unsafe { adapter(fs) };
        a.writable()?;
        // SAFETY: callback contract.
        let (from, to) = unsafe { (path(name)?, path(new_name)?) };
        if replace_if_exists == 0 {
            match a.block(a.fs.lookup_path(&to)) {
                Ok(_) => return Err(STATUS_OBJECT_NAME_COLLISION),
                Err(Error::NotFound) => {}
                Err(e) => return Err(nt(e)),
            }
        }
        let (from_parent, from_name) = split(&from)?;
        let (to_parent, to_name) = split(&to)?;
        let from_parent = a.lookup(from_parent)?.ino;
        let to_parent = a.lookup(to_parent)?.ino;
        a.block(a.fs.rename(from_parent, from_name, to_parent, to_name))
            .map_err(nt)
    })
}

unsafe extern "C" fn read_directory(
    fs: *mut FSP_FILE_SYSTEM,
    ctx: PVOID,
    _pattern: PWSTR,
    marker: PWSTR,
    buffer: PVOID,
    length: ULONG,
    transferred: *mut ULONG,
) -> NTSTATUS {
    guard(|| {
        // SAFETY: callback contract.
        let (a, c) = unsafe { (adapter(fs), file(ctx)) };
        let buf = c.dir_buffer.get();
        let mut status = STATUS_SUCCESS;
        // A null marker starts a new enumeration: list again.
        // SAFETY: `buf` is this handle's buffer slot.
        if unsafe {
            (a.api.FspFileSystemAcquireDirectoryBuffer)(buf, marker.is_null().into(), &mut status)
        } != 0
        {
            let _release = Release(a.api, buf);
            a.fill_dir(c, buf)?;
        } else if status != STATUS_SUCCESS {
            return Err(status);
        }
        // Sorts, resumes after `marker` and ends the reply.
        // SAFETY: WinFsp's buffer and out-pointer; `marker` is null or NUL-terminated.
        unsafe {
            (a.api.FspFileSystemReadDirectoryBuffer)(buf, marker, buffer, length, transferred)
        };
        Ok(())
    })
}

unsafe extern "C" fn set_delete(
    fs: *mut FSP_FILE_SYSTEM,
    ctx: PVOID,
    _name: PWSTR,
    delete_file: BOOLEAN,
) -> NTSTATUS {
    guard(|| {
        // SAFETY: callback contract.
        let (a, c) = unsafe { (adapter(fs), file(ctx)) };
        a.writable()?;
        if delete_file == 0 {
            return Ok(());
        }
        // Only checked here: `Cleanup` deletes (`CLEANUP_DELETE`).
        if a.block(a.fs.lstat_kind(c.ino)).map_err(nt)? == FileKind::Dir
            && !a.block(a.fs.readdir(c.ino)).map_err(nt)?.entries.is_empty()
        {
            return Err(STATUS_DIRECTORY_NOT_EMPTY);
        }
        Ok(())
    })
}

pub(super) static INTERFACE: FSP_FILE_SYSTEM_INTERFACE = FSP_FILE_SYSTEM_INTERFACE {
    GetVolumeInfo: Some(get_volume_info),
    GetSecurityByName: Some(get_security_by_name),
    Create: Some(create),
    Open: Some(open),
    Overwrite: Some(overwrite),
    Cleanup: Some(cleanup),
    Close: Some(close),
    Read: Some(read),
    Write: Some(write),
    Flush: Some(flush),
    GetFileInfo: Some(get_file_info),
    SetBasicInfo: Some(set_basic_info),
    SetFileSize: Some(set_file_size),
    Rename: Some(rename),
    ReadDirectory: Some(read_directory),
    SetDelete: Some(set_delete),
    // SAFETY: every other slot is an `Option` of a function pointer: all-zero is `None`.
    ..unsafe { std::mem::zeroed() }
};
