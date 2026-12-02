#![cfg(windows)]

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr;

use winfsp_ffi::sys::*;
use winfsp_ffi::{LoadError, api, load_from};

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain([0]).collect()
}

#[test]
fn bogus_install_dir_is_dll_not_found() {
    assert!(matches!(
        load_from(Path::new(r"C:\amarre-no-winfsp")),
        Err(LoadError::DllNotFound(_))
    ));
}

#[test]
fn relative_install_dir_is_not_installed() {
    assert_eq!(
        load_from(Path::new("WinFsp")).unwrap_err(),
        LoadError::NotInstalled
    );
}

#[test]
fn create_and_delete_without_mount() {
    let api = api().expect("WinFsp installed");
    // SAFETY: plain-old-data C structs; all-zero is their documented default.
    let mut params: FSP_FSCTL_VOLUME_PARAMS = unsafe { std::mem::zeroed() };
    params.Version = size_of::<FSP_FSCTL_VOLUME_PARAMS>() as u16;
    params.SectorSize = 4096;
    params.SectorsPerAllocationUnit = 1;
    params.FileInfoTimeout = 5000;
    params.Flags = CASE_SENSITIVE_SEARCH
        | CASE_PRESERVED_NAMES
        | UNICODE_ON_DISK
        | UM_FILE_CONTEXT_IS_USER_CONTEXT2;
    for (dst, src) in params
        .FileSystemName
        .iter_mut()
        .zip("amarre-smoke".encode_utf16())
    {
        *dst = src;
    }
    // SAFETY: an all-None interface (no callbacks) is valid.
    let iface: FSP_FILE_SYSTEM_INTERFACE = unsafe { std::mem::zeroed() };
    let mut device = wide(DISK_DEVICE_NAME);
    let mut fs: *mut FSP_FILE_SYSTEM = ptr::null_mut();
    // SAFETY: valid pointers for the duration of the call; fs freed below.
    unsafe {
        let st = (api.FspFileSystemCreate)(device.as_mut_ptr(), &params, &iface, &mut fs);
        assert_eq!(st, 0, "FspFileSystemCreate: {st:#x}");
        assert!(!fs.is_null());
        assert!((*fs).Interface == &raw const iface);
        assert_eq!((*fs).UmFileContextIsUserContext2, 1);
        let marker = 0x5eed_usize as PVOID;
        (*fs).UserContext = marker;
        assert_eq!((*fs).UserContext, marker);
        (api.FspFileSystemDelete)(fs);
    }
}
