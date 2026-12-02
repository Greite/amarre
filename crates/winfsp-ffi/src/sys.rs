//! Declarations transcribed from WinFsp's C headers, tag `v2.1`
//! (github.com/winfsp/winfsp, commit `ddca7bd`): `inc/winfsp/fsctl.h` and
//! `inc/winfsp/winfsp.h`. Field names and order follow the C.
#![allow(non_snake_case, non_camel_case_types)]

use std::ffi::c_void;
use std::mem::{offset_of, size_of};

pub use windows_sys::Win32::Foundation::{HANDLE, NTSTATUS};

pub type BOOLEAN = u8;
pub type ULONG = u32;
pub type SIZE_T = usize;
pub type PWSTR = *mut u16;
pub type PVOID = *mut c_void;

/// Untyped C function pointer: a table slot Amarre never sets or calls (any signature,
/// `NTSTATUS`- or `VOID`-returning).
pub type RawFn = Option<unsafe extern "C" fn()>;

// winfsp v2.1, fsctl.h:52
pub const DISK_DEVICE_NAME: &str = "WinFsp.Disk";
// winfsp v2.1, fsctl.h:48 and 77 (FSP_DLLNAME, winfsp.h:2189)
pub const DLL_NAME: &str = "winfsp-x64.dll";
// winfsp v2.1, fsctl.h:75-77 (FSP_FSCTL_PRODUCT_FULL_REGKEY, read by FspLoad winfsp.h:2216)
pub const REG_KEY: &str = r"SOFTWARE\WOW6432Node\WinFsp";
// winfsp v2.1, winfsp.h:2216
pub const REG_VALUE: &str = "InstallDir";
// winfsp v2.1, winfsp.h:151
pub const CLEANUP_DELETE: u32 = 0x01;

// FSP_FSCTL_VOLUME_PARAMS bit-fields (fsctl.h:206-236), packed by MSVC from the low bit.
// winfsp v2.1, fsctl.h:206
pub const CASE_SENSITIVE_SEARCH: u32 = 1 << 0;
// winfsp v2.1, fsctl.h:207
pub const CASE_PRESERVED_NAMES: u32 = 1 << 1;
// winfsp v2.1, fsctl.h:208
pub const UNICODE_ON_DISK: u32 = 1 << 2;
// winfsp v2.1, fsctl.h:209
pub const PERSISTENT_ACLS: u32 = 1 << 3;
// winfsp v2.1, fsctl.h:210
pub const REPARSE_POINTS: u32 = 1 << 4;
// winfsp v2.1, fsctl.h:211
pub const REPARSE_POINTS_ACCESS_CHECK: u32 = 1 << 5;
// winfsp v2.1, fsctl.h:212
pub const NAMED_STREAMS: u32 = 1 << 6;
// winfsp v2.1, fsctl.h:213
pub const HARD_LINKS: u32 = 1 << 7;
// winfsp v2.1, fsctl.h:214
pub const EXTENDED_ATTRIBUTES: u32 = 1 << 8;
// winfsp v2.1, fsctl.h:215
pub const READ_ONLY_VOLUME: u32 = 1 << 9;
// winfsp v2.1, fsctl.h:217
pub const POST_CLEANUP_WHEN_MODIFIED_ONLY: u32 = 1 << 10;
// winfsp v2.1, fsctl.h:218
pub const PASS_QUERY_DIRECTORY_PATTERN: u32 = 1 << 11;
// winfsp v2.1, fsctl.h:219
pub const ALWAYS_USE_DOUBLE_BUFFERING: u32 = 1 << 12;
// winfsp v2.1, fsctl.h:220
pub const PASS_QUERY_DIRECTORY_FILE_NAME: u32 = 1 << 13;
// winfsp v2.1, fsctl.h:221
pub const FLUSH_AND_PURGE_ON_CLEANUP: u32 = 1 << 14;
// winfsp v2.1, fsctl.h:222
pub const DEVICE_CONTROL: u32 = 1 << 15;
// winfsp v2.1, fsctl.h:224
pub const UM_FILE_CONTEXT_IS_USER_CONTEXT2: u32 = 1 << 16;
// winfsp v2.1, fsctl.h:225
pub const UM_FILE_CONTEXT_IS_FULL_CONTEXT: u32 = 1 << 17;
// winfsp v2.1, fsctl.h:226
pub const UM_NO_REPARSE_POINTS_DIR_CHECK: u32 = 1 << 18;
// winfsp v2.1, fsctl.h:227 (5 bits)
pub const UM_RESERVED_FLAGS: u32 = 0x1f << 19;
// winfsp v2.1, fsctl.h:229
pub const ALLOW_OPEN_IN_KERNEL_MODE: u32 = 1 << 24;
// winfsp v2.1, fsctl.h:230
pub const CASE_PRESERVED_EXTENDED_ATTRIBUTES: u32 = 1 << 25;
// winfsp v2.1, fsctl.h:231
pub const WSL_FEATURES: u32 = 1 << 26;
// winfsp v2.1, fsctl.h:232
pub const DIRECTORY_MARKER_AS_NEXT_OFFSET: u32 = 1 << 27;
// winfsp v2.1, fsctl.h:233
pub const REJECT_IRP_PRIOR_TO_TRANSACT0: u32 = 1 << 28;
// winfsp v2.1, fsctl.h:234
pub const SUPPORTS_POSIX_UNLINK_RENAME: u32 = 1 << 29;
// winfsp v2.1, fsctl.h:235
pub const POST_DISPOSITION_WHEN_NECESSARY_ONLY: u32 = 1 << 30;
// winfsp v2.1, fsctl.h:236
pub const KM_RESERVED_FLAGS: u32 = 1 << 31;

// winfsp v2.1, fsctl.h:192-265
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FSP_FSCTL_VOLUME_PARAMS {
    pub Version: u16,                  // fsctl.h:193
    pub SectorSize: u16,               // fsctl.h:195
    pub SectorsPerAllocationUnit: u16, // fsctl.h:196
    pub MaxComponentLength: u16,       // fsctl.h:197
    pub VolumeCreationTime: u64,       // fsctl.h:198
    pub VolumeSerialNumber: u32,       // fsctl.h:199
    pub TransactTimeout: u32,          // fsctl.h:201
    pub IrpTimeout: u32,               // fsctl.h:202
    pub IrpCapacity: u32,              // fsctl.h:203
    pub FileInfoTimeout: u32,          // fsctl.h:204
    /// The 32 `UINT32 …:1` bit-fields of fsctl.h:206-236; see the constants above.
    pub Flags: u32,
    pub Prefix: [u16; 192],        // fsctl.h:237
    pub FileSystemName: [u16; 16], // fsctl.h:238
    /// V1 bit-fields (fsctl.h:241-246); left 0 so every timeout derives from `FileInfoTimeout`.
    pub AdditionalFlags: u32,
    pub VolumeInfoTimeout: u32, // fsctl.h:247
    pub DirInfoTimeout: u32,    // fsctl.h:248
    pub SecurityTimeout: u32,   // fsctl.h:249
    pub StreamInfoTimeout: u32, // fsctl.h:250
    pub EaTimeout: u32,         // fsctl.h:251
    pub FsextControlCode: u32,  // fsctl.h:252
    pub Reserved32: [u32; 1],   // fsctl.h:253
    pub Reserved64: [u64; 2],   // fsctl.h:254
}

// winfsp v2.1, fsctl.h:268-274
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FSP_FSCTL_VOLUME_INFO {
    pub TotalSize: u64,
    pub FreeSize: u64,
    /// In bytes.
    pub VolumeLabelLength: u16,
    pub VolumeLabel: [u16; 32],
}

// winfsp v2.1, fsctl.h:277-290
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FSP_FSCTL_FILE_INFO {
    pub FileAttributes: u32,
    pub ReparseTag: u32,
    pub AllocationSize: u64,
    pub FileSize: u64,
    pub CreationTime: u64,
    pub LastAccessTime: u64,
    pub LastWriteTime: u64,
    pub ChangeTime: u64,
    pub IndexNumber: u64,
    pub HardLinks: u32,
    pub EaSize: u32,
}

// winfsp v2.1, fsctl.h:299-310
#[repr(C)]
pub struct FSP_FSCTL_DIR_INFO {
    pub Size: u16,
    pub FileInfo: FSP_FSCTL_FILE_INFO,
    /// Union `NextOffset: UINT64` / `Padding: UINT8[24]`.
    pub Padding: [u8; 24],
    /// Flexible array member.
    pub FileNameBuf: [u16; 0],
}

type Fs = *mut FSP_FILE_SYSTEM;
type FileInfo = *mut FSP_FSCTL_FILE_INFO;

// winfsp v2.1, winfsp.h:193-1093
#[repr(C)]
pub struct FSP_FILE_SYSTEM_INTERFACE {
    // winfsp v2.1, winfsp.h:206
    pub GetVolumeInfo: Option<unsafe extern "C" fn(Fs, *mut FSP_FSCTL_VOLUME_INFO) -> NTSTATUS>,
    pub SetVolumeLabel: RawFn, // winfsp.h:221
    // winfsp v2.1, winfsp.h:252
    pub GetSecurityByName:
        Option<unsafe extern "C" fn(Fs, PWSTR, *mut u32, PVOID, *mut SIZE_T) -> NTSTATUS>,
    // winfsp v2.1, winfsp.h:291
    pub Create: Option<
        unsafe extern "C" fn(
            Fs,
            PWSTR,
            u32,
            u32,
            u32,
            PVOID,
            u64,
            *mut PVOID,
            FileInfo,
        ) -> NTSTATUS,
    >,
    // winfsp v2.1, winfsp.h:322
    pub Open: Option<unsafe extern "C" fn(Fs, PWSTR, u32, u32, *mut PVOID, FileInfo) -> NTSTATUS>,
    // winfsp v2.1, winfsp.h:345
    pub Overwrite: Option<unsafe extern "C" fn(Fs, PVOID, u32, BOOLEAN, u64, FileInfo) -> NTSTATUS>,
    // winfsp v2.1, winfsp.h:410
    pub Cleanup: Option<unsafe extern "C" fn(Fs, PVOID, PWSTR, ULONG)>,
    // winfsp v2.1, winfsp.h:420
    pub Close: Option<unsafe extern "C" fn(Fs, PVOID)>,
    // winfsp v2.1, winfsp.h:441
    pub Read: Option<unsafe extern "C" fn(Fs, PVOID, PVOID, u64, ULONG, *mut ULONG) -> NTSTATUS>,
    // winfsp v2.1, winfsp.h:471
    pub Write: Option<
        unsafe extern "C" fn(
            Fs,
            PVOID,
            PVOID,
            u64,
            ULONG,
            BOOLEAN,
            BOOLEAN,
            *mut ULONG,
            FileInfo,
        ) -> NTSTATUS,
    >,
    // winfsp v2.1, winfsp.h:491
    pub Flush: Option<unsafe extern "C" fn(Fs, PVOID, FileInfo) -> NTSTATUS>,
    // winfsp v2.1, winfsp.h:507
    pub GetFileInfo: Option<unsafe extern "C" fn(Fs, PVOID, FileInfo) -> NTSTATUS>,
    // winfsp v2.1, winfsp.h:538
    pub SetBasicInfo:
        Option<unsafe extern "C" fn(Fs, PVOID, u32, u64, u64, u64, u64, FileInfo) -> NTSTATUS>,
    // winfsp v2.1, winfsp.h:576
    pub SetFileSize: Option<unsafe extern "C" fn(Fs, PVOID, u64, BOOLEAN, FileInfo) -> NTSTATUS>,
    pub CanDelete: RawFn, // winfsp.h:607
    // winfsp v2.1, winfsp.h:632
    pub Rename: Option<unsafe extern "C" fn(Fs, PVOID, PWSTR, PWSTR, BOOLEAN) -> NTSTATUS>,
    pub GetSecurity: RawFn, // winfsp.h:652
    pub SetSecurity: RawFn, // winfsp.h:673
    // winfsp v2.1, winfsp.h:703
    pub ReadDirectory:
        Option<unsafe extern "C" fn(Fs, PVOID, PWSTR, PWSTR, PVOID, ULONG, *mut ULONG) -> NTSTATUS>,
    pub ResolveReparsePoints: RawFn, // winfsp.h:747
    pub GetReparsePoint: RawFn,      // winfsp.h:770
    pub SetReparsePoint: RawFn,      // winfsp.h:792
    pub DeleteReparsePoint: RawFn,   // winfsp.h:811
    pub GetStreamInfo: RawFn,        // winfsp.h:832
    pub GetDirInfoByName: RawFn,     // winfsp.h:852
    pub Control: RawFn,              // winfsp.h:880
    // winfsp v2.1, winfsp.h:916
    pub SetDelete: Option<unsafe extern "C" fn(Fs, PVOID, PWSTR, BOOLEAN) -> NTSTATUS>,
    pub CreateEx: RawFn,          // winfsp.h:965
    pub OverwriteEx: RawFn,       // winfsp.h:998
    pub GetEa: RawFn,             // winfsp.h:1021
    pub SetEa: RawFn,             // winfsp.h:1043
    pub Obsolete0: RawFn,         // winfsp.h:1048
    pub DispatcherStopped: RawFn, // winfsp.h:1085
    pub Reserved: [RawFn; 31],    // winfsp.h:1092
}

// winfsp v2.1, winfsp.h:1096-1117
#[repr(C)]
pub struct FSP_FILE_SYSTEM {
    pub Version: u16,
    pub UserContext: PVOID,
    pub VolumeName: [u16; 256],
    pub VolumeHandle: HANDLE,
    pub EnterOperation: RawFn,
    pub LeaveOperation: RawFn,
    pub Operations: [RawFn; 22],
    pub Interface: *const FSP_FILE_SYSTEM_INTERFACE,
    pub DispatcherThread: HANDLE,
    pub DispatcherThreadCount: ULONG,
    pub DispatcherResult: NTSTATUS,
    pub MountPoint: PWSTR,
    pub MountHandle: HANDLE,
    pub DebugLog: u32,
    pub OpGuardStrategy: i32,
    /// `SRWLOCK`.
    pub OpGuardLock: PVOID,
    pub UmFileContextIsUserContext2: BOOLEAN,
    pub UmFileContextIsFullContext: BOOLEAN,
    /// Bit-fields `UmNoReparsePointsDirCheck:1, UmReservedFlags:14, DispatcherStopping:1`.
    pub UmFlags: u16,
}

const _: () = assert!(size_of::<FSP_FSCTL_VOLUME_PARAMS>() == 504); // fsctl.h:266
const _: () = assert!(offset_of!(FSP_FSCTL_VOLUME_PARAMS, Flags) == 36);
const _: () = assert!(offset_of!(FSP_FSCTL_VOLUME_PARAMS, FileSystemName) == 424);
const _: () = assert!(offset_of!(FSP_FSCTL_VOLUME_PARAMS, AdditionalFlags) == 456); // sizeof V0, fsctl.h:259
const _: () = assert!(size_of::<FSP_FSCTL_VOLUME_INFO>() == 88); // fsctl.h:275
const _: () = assert!(size_of::<FSP_FSCTL_FILE_INFO>() == 72); // fsctl.h:291
const _: () = assert!(size_of::<FSP_FSCTL_DIR_INFO>() == 104); // fsctl.h:311
const _: () = assert!(offset_of!(FSP_FSCTL_DIR_INFO, FileNameBuf) == 104);
const _: () = assert!(size_of::<FSP_FILE_SYSTEM_INTERFACE>() == 64 * size_of::<usize>()); // winfsp.h:1094
const _: () =
    assert!(offset_of!(FSP_FILE_SYSTEM_INTERFACE, ReadDirectory) == 18 * size_of::<usize>());
const _: () = assert!(offset_of!(FSP_FILE_SYSTEM_INTERFACE, SetDelete) == 26 * size_of::<usize>());
const _: () = assert!(size_of::<FSP_FILE_SYSTEM>() == 792); // winfsp.h:1118-1121
const _: () = assert!(offset_of!(FSP_FILE_SYSTEM, UserContext) == 8);
