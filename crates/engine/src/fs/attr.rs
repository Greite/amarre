use std::time::{Duration, SystemTime, UNIX_EPOCH};

use russh_sftp::protocol::{FileAttributes, FileType};

use super::inodes::Ino;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileKind {
    File,
    Dir,
    Symlink,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Attr {
    pub ino: Ino,
    pub kind: FileKind,
    pub size: u64,
    pub perm: u16,
    pub mtime: SystemTime,
    pub atime: SystemTime,
}

#[derive(Clone, Debug)]
pub struct DirEntry {
    pub name: Vec<u8>,
    pub attr: Attr,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct SetAttr {
    pub size: Option<u64>,
    pub perm: Option<u16>,
    pub atime: Option<SystemTime>,
    pub mtime: Option<SystemTime>,
}

#[derive(Clone, Copy, Debug)]
pub struct StatFs {
    pub total: u64,
    pub free: u64,
    pub block_size: u32,
}

/// A directory's entries sorted by ino. Inos are assigned in increasing order and never
/// reused, so an ino is a READDIRPLUS cookie that stays meaningful when its entry goes.
#[derive(Debug)]
pub struct Listing {
    pub entries: Vec<DirEntry>,
}

impl Attr {
    /// Devices, FIFOs and sockets show up as plain files.
    pub(crate) fn from_sftp(ino: Ino, a: &FileAttributes) -> Attr {
        let time = |t: Option<u32>| UNIX_EPOCH + Duration::from_secs(t.unwrap_or(0).into());
        Attr {
            ino,
            kind: match a.file_type() {
                FileType::Dir => FileKind::Dir,
                FileType::Symlink => FileKind::Symlink,
                _ => FileKind::File,
            },
            size: a.size.unwrap_or(0),
            perm: (a.permissions.unwrap_or(0) & 0o7777) as u16,
            mtime: time(a.mtime),
            atime: time(a.atime),
        }
    }
}

/// SFTP v3 times are u32 seconds: earlier than the epoch clamps to 0, past 2106 to `u32::MAX`.
pub(crate) fn sftp_time(t: SystemTime) -> u32 {
    let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    u32::try_from(secs).unwrap_or(u32::MAX)
}
