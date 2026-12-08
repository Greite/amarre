//! Windows mount: a WinFsp volume over `RemoteFs`, through Amarre's own bindings
//! (`winfsp-ffi`, `winfsp-x64.dll` loaded at run time).

mod callbacks;
mod context;

use std::collections::HashSet;
use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::{Arc, Mutex};

use windows_sys::Win32::Foundation::{
    STATUS_ACCESS_DENIED, STATUS_DIRECTORY_NOT_EMPTY, STATUS_DISK_FULL, STATUS_NOT_SUPPORTED,
    STATUS_OBJECT_NAME_COLLISION, STATUS_OBJECT_NAME_NOT_FOUND, STATUS_SHARING_VIOLATION,
    STATUS_UNEXPECTED_IO_ERROR,
};
use windows_sys::Win32::Storage::FileSystem::GetLogicalDrives;
use winfsp_ffi::sys::*;
use winfsp_ffi::{Api, LoadError};

use crate::config::{KERNEL_ATTR_TTL, WINFSP_DISPATCHER_THREADS};
use crate::error::{Error, ErrorKind, Result};
use crate::fs::RemoteFs;
use crate::profile::MountTarget;
use context::FileContext;

/// Sector and allocation unit size of the volume.
const SECTOR_SIZE: u16 = 4096;
/// `VolumeLabel` capacity, in UTF-16 units (fsctl.h:273).
const LABEL_MAX: usize = 32;

/// Task 5 table, for every callback but `Write` and `Flush`.
pub fn to_ntstatus(e: &Error) -> NTSTATUS {
    match e.kind() {
        ErrorKind::NotFound => STATUS_OBJECT_NAME_NOT_FOUND,
        ErrorKind::PermissionDenied => STATUS_ACCESS_DENIED,
        ErrorKind::AlreadyExists => STATUS_OBJECT_NAME_COLLISION,
        ErrorKind::NotEmpty => STATUS_DIRECTORY_NOT_EMPTY,
        ErrorKind::Unsupported => STATUS_NOT_SUPPORTED,
        ErrorKind::NoSpace | ErrorKind::DiskFull => STATUS_DISK_FULL,
        ErrorKind::MountPointBusy => STATUS_SHARING_VIOLATION,
        ErrorKind::Io
        | ErrorKind::SessionLost
        | ErrorKind::AuthRejected
        | ErrorKind::HostKeyUnknown
        | ErrorKind::HostKeyChanged
        | ErrorKind::Unreachable
        | ErrorKind::RemotePathMissing
        | ErrorKind::WinFspMissing => STATUS_UNEXPECTED_IO_ERROR,
    }
}

/// The highest letter from `Z` down to `D` that is not `in_use`.
pub fn first_free_drive_letter(in_use: impl Fn(char) -> bool) -> Option<char> {
    ('D'..='Z').rev().find(|&c| !in_use(c))
}

/// `MountPointBusy` when `letter` is not a free drive letter.
pub fn check_drive_free(letter: char) -> Result<()> {
    let letter = letter.to_ascii_uppercase();
    // SAFETY: no precondition.
    let drives = unsafe { GetLogicalDrives() };
    if drives != 0
        && letter.is_ascii_uppercase()
        && drives & (1 << (letter as u32 - 'A' as u32)) == 0
    {
        Ok(())
    } else {
        Err(Error::MountPointBusy(format!("{letter}:")))
    }
}

/// WinFsp mounts on an absolute directory it creates: the parent must exist, an empty directory
/// is removed, anything else at `target` is `MountPointBusy`.
pub fn prepare_dir_target(target: &Path) -> Result<()> {
    let busy = || Error::MountPointBusy(target.display().to_string());
    if !target.is_absolute() || !target.parent().is_some_and(Path::is_dir) {
        return Err(busy());
    }
    match std::fs::symlink_metadata(target) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        // Fails on a non-empty directory.
        Ok(m) if m.is_dir() => std::fs::remove_dir(target).map_err(|_| busy()),
        _ => Err(busy()),
    }
}

pub fn preflight(target: &MountTarget) -> Result<()> {
    match target {
        MountTarget::Drive(letter) => check_drive_free(*letter),
        MountTarget::Path(path) => prepare_dir_target(path),
    }
}

impl From<LoadError> for Error {
    fn from(e: LoadError) -> Self {
        tracing::warn!("WinFsp unavailable: {e:?}");
        Error::WinFspMissing
    }
}

/// What the callbacks reach through the volume's `UserContext`.
struct WinFspAdapter {
    api: &'static Api,
    fs: Arc<RemoteFs>,
    rt: tokio::runtime::Handle,
    /// At most `LABEL_MAX` units.
    label: Vec<u16>,
    read_only: bool,
    /// Outstanding raw boxes owned by this adapter: Close may not be delivered on unmount.
    /// Addresses are exposed pointers from Box::into_raw and reconstructed only by their owner.
    contexts: Mutex<HashSet<usize>>,
    /// Serializes the adapter's app writes, truncation and allocation-size decisions.
    mutations: tokio::sync::Mutex<()>,
}

/// A mounted WinFsp volume; dropping it unmounts.
pub struct WinFspMount {
    api: &'static Api,
    fs: *mut FSP_FILE_SYSTEM,
    adapter: *mut WinFspAdapter,
}

// SAFETY: both pointers are owned by this value and only used by `Drop`; WinFsp's calls are
// not tied to the creating thread.
unsafe impl Send for WinFspMount {}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

impl WinFspMount {
    /// Mounts `fs` on `target`, which passed `preflight`. `rt` must be a multi-thread
    /// runtime: the callbacks wait on it from WinFsp's threads with `Handle::block_on`.
    pub fn start(
        fs: Arc<RemoteFs>,
        rt: tokio::runtime::Handle,
        target: &MountTarget,
        label: &str,
    ) -> Result<WinFspMount> {
        let api = winfsp_ffi::api()?;
        // Without fsync@openssh.com no write can be made durable: read-only, as on macOS.
        let read_only = !fs.can_fsync();

        // SAFETY: a plain C struct; all-zero is WinFsp's default for every field.
        let mut params: FSP_FSCTL_VOLUME_PARAMS = unsafe { std::mem::zeroed() };
        params.Version = size_of::<FSP_FSCTL_VOLUME_PARAMS>() as u16;
        params.SectorSize = SECTOR_SIZE;
        params.SectorsPerAllocationUnit = 1;
        params.FileInfoTimeout = KERNEL_ATTR_TTL.as_millis() as u32;
        params.Flags = CASE_SENSITIVE_SEARCH
            | CASE_PRESERVED_NAMES
            | UNICODE_ON_DISK
            | FLUSH_AND_PURGE_ON_CLEANUP
            | UM_FILE_CONTEXT_IS_USER_CONTEXT2
            | if read_only { READ_ONLY_VOLUME } else { 0 };
        for (dst, src) in params
            .FileSystemName
            .iter_mut()
            .zip("amarre".encode_utf16())
        {
            *dst = src;
        }

        let adapter = Box::into_raw(Box::new(WinFspAdapter {
            api,
            fs,
            rt,
            label: label.encode_utf16().take(LABEL_MAX).collect(),
            read_only,
            contexts: Mutex::default(),
            mutations: tokio::sync::Mutex::default(),
        }));
        let mut device = wide(OsStr::new(DISK_DEVICE_NAME));
        let mut fsp = std::ptr::null_mut();
        // SAFETY: valid NUL-terminated device name, params and out-pointer; `INTERFACE` is a
        // static, as WinFsp keeps the pointer.
        let rc = unsafe {
            (api.FspFileSystemCreate)(
                device.as_mut_ptr(),
                &params,
                &callbacks::INTERFACE,
                &mut fsp,
            )
        };
        if rc < 0 {
            // SAFETY: from `Box::into_raw` above, never shared.
            drop(unsafe { Box::from_raw(adapter) });
            return Err(step_error("FspFileSystemCreate", rc));
        }
        // SAFETY: `fsp` is the volume just created; no callback runs before the dispatcher.
        unsafe { (*fsp).UserContext = adapter.cast() };
        // From here a failure drops `mount`, which undoes what was done.
        let mount = WinFspMount {
            api,
            fs: fsp,
            adapter,
        };

        let mut point = match target {
            MountTarget::Drive(letter) => wide(OsStr::new(&format!("{letter}:"))),
            MountTarget::Path(path) => wide(path.as_os_str()),
        };
        // SAFETY: live volume; WinFsp copies the NUL-terminated mount point.
        let rc = unsafe { (api.FspFileSystemSetMountPoint)(fsp, point.as_mut_ptr()) };
        if rc < 0 {
            return Err(step_error("FspFileSystemSetMountPoint", rc));
        }
        // SAFETY: live volume with its `UserContext` set.
        let rc = unsafe { (api.FspFileSystemStartDispatcher)(fsp, WINFSP_DISPATCHER_THREADS) };
        if rc < 0 {
            return Err(step_error("FspFileSystemStartDispatcher", rc));
        }
        Ok(mount)
    }

    /// Unmounts; blocks until the callbacks in progress return.
    pub fn stop(self) {
        drop(self);
    }
}

fn step_error(step: &str, status: NTSTATUS) -> Error {
    Error::Io(format!("WinFsp {step}: {status:#010x}"))
}

impl Drop for WinFspMount {
    fn drop(&mut self) {
        // SAFETY: `fs` is the live volume, deleted only here (each call is a no-op for a step
        // `start` never reached). The adapter is freed last: once the dispatcher stopped, no
        // callback can still hold it.
        unsafe {
            (self.api.FspFileSystemRemoveMountPoint)(self.fs);
            (self.api.FspFileSystemStopDispatcher)(self.fs);
            (self.api.FspFileSystemDelete)(self.fs);
            drop(Box::from_raw(self.adapter));
        }
    }
}

impl Drop for WinFspAdapter {
    fn drop(&mut self) {
        // WinFsp may discard queued Close requests on shutdown. Only the remaining boxes
        // are ours, and no callback can hold a reference after StopDispatcher.
        for addr in self
            .contexts
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .drain()
        {
            // SAFETY: this address came from Box::into_raw and has not been removed by Close.
            drop(unsafe { Box::from_raw(addr as *mut FileContext) });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use windows_sys::Win32::Foundation::STATUS_OBJECT_NAME_INVALID;

    use super::callbacks::guard;
    use super::context::windows_component;
    use super::context::{filetime, remote_path};
    use super::*;

    #[test]
    fn drive_letter_picks_highest_free() {
        assert_eq!(first_free_drive_letter(|c| c == 'Z'), Some('Y'));
        assert_eq!(first_free_drive_letter(|_| true), None);
    }

    #[test]
    fn busy_drive_letter_is_mount_point_busy() {
        assert_eq!(
            check_drive_free('C').unwrap_err().kind(),
            ErrorKind::MountPointBusy
        );
    }

    #[test]
    fn dir_target_rules() {
        let t = tempfile::tempdir().unwrap();
        let busy =
            |p: &Path| prepare_dir_target(p).unwrap_err().kind() == ErrorKind::MountPointBusy;

        let absent = t.path().join("absent");
        prepare_dir_target(&absent).unwrap();
        assert!(!absent.exists());

        let empty = t.path().join("empty");
        std::fs::create_dir(&empty).unwrap();
        prepare_dir_target(&empty).unwrap();
        assert!(!empty.exists());

        let full = t.path().join("full");
        std::fs::create_dir(&full).unwrap();
        std::fs::write(full.join("f"), b"x").unwrap();
        assert!(busy(&full));
        assert!(full.join("f").exists());

        let file = t.path().join("file");
        std::fs::write(&file, b"x").unwrap();
        assert!(busy(&file));
        assert!(file.exists());

        assert!(busy(&t.path().join("x").join("y")));

        let relative = tempfile::tempdir_in(".").unwrap();
        let path = Path::new(".").join(relative.path().file_name().unwrap());
        assert!(busy(&path));
        assert!(
            path.is_dir(),
            "unmountable relative target must not be removed"
        );
    }

    #[test]
    fn ntstatus_mapping() {
        let s = String::new;
        let io = STATUS_UNEXPECTED_IO_ERROR;
        let cases = [
            (Error::NotFound, STATUS_OBJECT_NAME_NOT_FOUND),
            (Error::PermissionDenied, STATUS_ACCESS_DENIED),
            (Error::AlreadyExists, STATUS_OBJECT_NAME_COLLISION),
            (Error::NotEmpty, STATUS_DIRECTORY_NOT_EMPTY),
            (Error::Unsupported, STATUS_NOT_SUPPORTED),
            (Error::NoSpace, STATUS_DISK_FULL),
            (Error::DiskFull, STATUS_DISK_FULL),
            (Error::MountPointBusy(s()), STATUS_SHARING_VIOLATION),
            (Error::Io(s()), io),
            (Error::SessionLost, io),
            (Error::AuthRejected, io),
            (Error::HostKeyUnknown { fingerprint: s() }, io),
            (
                Error::HostKeyChanged {
                    fingerprint: s(),
                    previous: s(),
                },
                io,
            ),
            (Error::Unreachable(s()), io),
            (Error::RemotePathMissing(s()), io),
            (Error::WinFspMissing, io),
        ];
        for (e, status) in cases {
            assert_eq!(to_ntstatus(&e), status, "{e:?}");
        }
    }

    #[test]
    fn load_error_is_winfsp_missing() {
        assert_eq!(
            Error::from(LoadError::NotInstalled).kind(),
            ErrorKind::WinFspMissing
        );
    }

    #[test]
    fn panic_in_callback_is_unexpected_io_error() {
        assert_eq!(guard(|| panic!("boom")), STATUS_UNEXPECTED_IO_ERROR);
    }

    #[test]
    fn windows_path_to_remote() {
        let w = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        assert_eq!(remote_path(&w("\\")).unwrap(), b"");
        assert_eq!(remote_path(&w("\\a\\b")).unwrap(), b"a/b");
        assert_eq!(remote_path(&w("\\a\\.\\..\\b")).unwrap(), b"b");
        let mut lone = w("\\a");
        lone.push(0xD800);
        assert_eq!(remote_path(&lone), Err(STATUS_OBJECT_NAME_INVALID));
    }

    #[test]
    fn filetime_conversion() {
        assert_eq!(filetime(UNIX_EPOCH), 116_444_736_000_000_000);
        assert_eq!(
            filetime(UNIX_EPOCH + Duration::from_secs(1)),
            116_444_736_000_000_000 + 10_000_000
        );
    }

    #[test]
    fn unrepresentable_names_are_omitted() {
        for name in [
            "a\\b",
            "a/b",
            "a:b",
            "a*b",
            "a?b",
            "a<b",
            "a>b",
            "a\"b",
            "a|b",
            "a\u{1F}b",
            "trailing.",
            "trailing ",
            "CON",
            "nul.txt",
            "COM1",
            "LPT³.txt",
        ] {
            assert!(!windows_component(name), "{name:?}");
        }
        for name in ["résumé.txt", "a.b", ".hidden", "COM0", "normal space", "a²"] {
            assert!(windows_component(name), "{name:?}");
        }
    }
}
