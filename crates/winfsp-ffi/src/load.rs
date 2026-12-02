//! Run-time loading of `winfsp-x64.dll` from WinFsp's registered install directory.

use std::ffi::OsStr;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::LazyLock;

use windows_sys::Win32::Foundation::{ERROR_SUCCESS, GetLastError};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};

use crate::sys::*;

/// Functions exported by `winfsp-x64.dll` (all `FSP_API`).
#[derive(Debug, Clone, Copy)]
#[allow(non_snake_case)]
pub struct Api {
    // winfsp v2.1, winfsp.h:1157
    pub FspFileSystemCreate: unsafe extern "C" fn(
        PWSTR,
        *const FSP_FSCTL_VOLUME_PARAMS,
        *const FSP_FILE_SYSTEM_INTERFACE,
        *mut *mut FSP_FILE_SYSTEM,
    ) -> NTSTATUS,
    // winfsp v2.1, winfsp.h:1167
    pub FspFileSystemDelete: unsafe extern "C" fn(*mut FSP_FILE_SYSTEM),
    // winfsp v2.1, winfsp.h:1187
    pub FspFileSystemSetMountPoint: unsafe extern "C" fn(*mut FSP_FILE_SYSTEM, PWSTR) -> NTSTATUS,
    // winfsp v2.1, winfsp.h:1196
    pub FspFileSystemRemoveMountPoint: unsafe extern "C" fn(*mut FSP_FILE_SYSTEM),
    // winfsp v2.1, winfsp.h:1212
    pub FspFileSystemStartDispatcher: unsafe extern "C" fn(*mut FSP_FILE_SYSTEM, ULONG) -> NTSTATUS,
    // winfsp v2.1, winfsp.h:1219
    pub FspFileSystemStopDispatcher: unsafe extern "C" fn(*mut FSP_FILE_SYSTEM),
    // winfsp v2.1, winfsp.h:1811
    pub FspFileSystemAcquireDirectoryBuffer:
        unsafe extern "C" fn(*mut PVOID, BOOLEAN, *mut NTSTATUS) -> BOOLEAN,
    // winfsp v2.1, winfsp.h:1813
    pub FspFileSystemFillDirectoryBuffer:
        unsafe extern "C" fn(*mut PVOID, *mut FSP_FSCTL_DIR_INFO, *mut NTSTATUS) -> BOOLEAN,
    // winfsp v2.1, winfsp.h:1815
    pub FspFileSystemReleaseDirectoryBuffer: unsafe extern "C" fn(*mut PVOID),
    // winfsp v2.1, winfsp.h:1816
    pub FspFileSystemReadDirectoryBuffer:
        unsafe extern "C" fn(*mut PVOID, PWSTR, PVOID, ULONG, *mut ULONG),
    // winfsp v2.1, winfsp.h:1819
    pub FspFileSystemDeleteDirectoryBuffer: unsafe extern "C" fn(*mut PVOID),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// No `InstallDir` under `HKLM\SOFTWARE\WOW6432Node\WinFsp`.
    NotInstalled,
    /// `LoadLibraryW` failed; carries `GetLastError`.
    DllNotFound(u32),
    MissingSymbol(&'static str),
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

/// Loads `<install_dir>\bin\winfsp-x64.dll` by absolute path. The module is never freed.
// The transmute target is the `Api` field type, inferred at each `sym!` use.
#[allow(clippy::missing_transmute_annotations)]
pub fn load_from(install_dir: &Path) -> Result<Api, LoadError> {
    if !install_dir.is_absolute() {
        // A relative path would go through the DLL search path.
        return Err(LoadError::NotInstalled);
    }
    let dll = wide(install_dir.join("bin").join(DLL_NAME).as_os_str());
    // SAFETY: `dll` is a NUL-terminated wide string.
    let module = unsafe { LoadLibraryW(dll.as_ptr()) };
    if module.is_null() {
        // SAFETY: no precondition.
        return Err(LoadError::DllNotFound(unsafe { GetLastError() }));
    }
    macro_rules! sym {
        ($name:ident) => {{
            // SAFETY: `module` is loaded; the name is NUL-terminated ASCII.
            let f = unsafe { GetProcAddress(module, concat!(stringify!($name), "\0").as_ptr()) }
                .ok_or(LoadError::MissingSymbol(stringify!($name)))?;
            // SAFETY: the export has the C signature declared in `Api` (winfsp.h).
            unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, _>(f) }
        }};
    }
    Ok(Api {
        FspFileSystemCreate: sym!(FspFileSystemCreate),
        FspFileSystemDelete: sym!(FspFileSystemDelete),
        FspFileSystemSetMountPoint: sym!(FspFileSystemSetMountPoint),
        FspFileSystemRemoveMountPoint: sym!(FspFileSystemRemoveMountPoint),
        FspFileSystemStartDispatcher: sym!(FspFileSystemStartDispatcher),
        FspFileSystemStopDispatcher: sym!(FspFileSystemStopDispatcher),
        FspFileSystemAcquireDirectoryBuffer: sym!(FspFileSystemAcquireDirectoryBuffer),
        FspFileSystemFillDirectoryBuffer: sym!(FspFileSystemFillDirectoryBuffer),
        FspFileSystemReleaseDirectoryBuffer: sym!(FspFileSystemReleaseDirectoryBuffer),
        FspFileSystemReadDirectoryBuffer: sym!(FspFileSystemReadDirectoryBuffer),
        FspFileSystemDeleteDirectoryBuffer: sym!(FspFileSystemDeleteDirectoryBuffer),
    })
}

/// `InstallDir` from the registry, like `FspLoad` (winfsp.h:2216). Unlike `FspLoad`
/// (winfsp.h:2212) the bare DLL name is never tried: no DLL search-path hijack.
fn install_dir() -> Option<PathBuf> {
    let key = wide(OsStr::new(REG_KEY));
    let value = wide(OsStr::new(REG_VALUE));
    let mut buf = [0u16; 260];
    let mut size = size_of_val(&buf) as u32;
    // SAFETY: NUL-terminated strings; `size` is the byte length of `buf`.
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if rc != ERROR_SUCCESS {
        return None;
    }
    // Up to the first NUL (RRF_RT_REG_SZ guarantees one).
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(std::ffi::OsString::from_wide(&buf[..len]).into())
}

/// The process-wide WinFsp API, loaded once.
pub fn api() -> Result<&'static Api, LoadError> {
    static API: LazyLock<Result<Api, LoadError>> =
        LazyLock::new(|| load_from(&install_dir().ok_or(LoadError::NotInstalled)?));
    API.as_ref().map_err(Clone::clone)
}
