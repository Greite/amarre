//! NFSv3 read side over `RemoteFs`: handles and file ids are inos.
use std::sync::Arc;
use std::time::SystemTime;

use nfs3_server::nfs3_types::nfs3::{
    fattr3, filename3, ftype3, nfspath3, nfsstat3, nfstime3, specdata3,
};
use nfs3_server::vfs::{
    DirEntryPlus, FileHandleU64, NextResult, NfsReadFileSystem, ReadDirPlusIterator,
};

use crate::error::{Error, ErrorKind};
use crate::fs::inodes::ROOT;
use crate::fs::{Attr, FileKind, Listing, RemoteFs};

pub struct NfsAdapter {
    fs: Arc<RemoteFs>,
    uid: u32,
    gid: u32,
}

/// Task 5 table, for metadata operations.
pub fn to_nfsstat(e: &Error) -> nfsstat3 {
    match e.kind() {
        ErrorKind::NotFound => nfsstat3::NFS3ERR_NOENT,
        ErrorKind::PermissionDenied => nfsstat3::NFS3ERR_ACCES,
        ErrorKind::AlreadyExists => nfsstat3::NFS3ERR_EXIST,
        ErrorKind::NotEmpty => nfsstat3::NFS3ERR_NOTEMPTY,
        ErrorKind::Unsupported => nfsstat3::NFS3ERR_NOTSUPP,
        ErrorKind::MountPointBusy
        | ErrorKind::Io
        | ErrorKind::SessionLost
        | ErrorKind::AuthRejected
        | ErrorKind::HostKeyUnknown
        | ErrorKind::HostKeyChanged
        | ErrorKind::Unreachable
        | ErrorKind::RemotePathMissing
        | ErrorKind::WinFspMissing => nfsstat3::NFS3ERR_IO,
    }
}

fn nfs_err(e: Error) -> nfsstat3 {
    to_nfsstat(&e)
}

/// Converts attributes, dropping write bits on a read-only mount.
#[derive(Clone, Copy)]
struct Owner {
    uid: u32,
    gid: u32,
    read_only: bool,
}

impl Owner {
    fn fattr(self, a: &Attr) -> fattr3 {
        let (type_, nlink) = match a.kind {
            FileKind::File => (ftype3::NF3REG, 1),
            FileKind::Dir => (ftype3::NF3DIR, 2),
            FileKind::Symlink => (ftype3::NF3LNK, 1),
        };
        // RFC 1813 mode3: permission bits only, the type travels in `type_`.
        let mut perm = u32::from(a.perm);
        if self.read_only {
            perm &= !0o222;
        }
        let time = |t: SystemTime| nfstime3::try_from(t).unwrap_or_default();
        fattr3 {
            type_,
            mode: perm,
            nlink,
            uid: self.uid,
            gid: self.gid,
            size: a.size,
            used: a.size,
            rdev: specdata3::default(),
            fsid: 0,
            fileid: a.ino,
            atime: time(a.atime),
            mtime: time(a.mtime),
            ctime: time(a.mtime),
        }
    }
}

impl NfsAdapter {
    pub fn new(fs: Arc<RemoteFs>) -> Self {
        // SAFETY: getuid/getgid cannot fail and touch no memory.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        Self { fs, uid, gid }
    }

    fn owner(&self) -> Owner {
        Owner {
            uid: self.uid,
            gid: self.gid,
            read_only: !self.fs.can_fsync(),
        }
    }
}

struct DirIter {
    listing: Arc<Listing>,
    next: usize,
    owner: Owner,
}

impl ReadDirPlusIterator<FileHandleU64> for DirIter {
    async fn next(&mut self) -> NextResult<DirEntryPlus<FileHandleU64>> {
        let Some(e) = self.listing.entries.get(self.next) else {
            return NextResult::Eof;
        };
        self.next += 1;
        NextResult::Ok(DirEntryPlus {
            fileid: e.attr.ino,
            name: filename3::from(e.name.clone()),
            cookie: e.attr.ino,
            name_attributes: Some(self.owner.fattr(&e.attr)),
            name_handle: Some(FileHandleU64::new(e.attr.ino)),
        })
    }
}

impl NfsReadFileSystem for NfsAdapter {
    type Handle = FileHandleU64;

    fn root_dir(&self) -> FileHandleU64 {
        FileHandleU64::new(ROOT)
    }

    async fn lookup(
        &self,
        dirid: &FileHandleU64,
        filename: &filename3<'_>,
    ) -> Result<FileHandleU64, nfsstat3> {
        let dir = dirid.as_u64();
        // RemoteFs refuses `.` and `..`: resolved here from the inode table.
        let ino = match filename.as_ref() {
            b"." => dir,
            b".." => self.fs.parent(dir).map_err(nfs_err)?,
            name => self.fs.lookup(dir, name).await.map_err(nfs_err)?.ino,
        };
        Ok(FileHandleU64::new(ino))
    }

    async fn getattr(&self, id: &FileHandleU64) -> Result<fattr3, nfsstat3> {
        let a = self.fs.getattr(id.as_u64()).await.map_err(nfs_err)?;
        Ok(self.owner().fattr(&a))
    }

    async fn read(
        &self,
        id: &FileHandleU64,
        offset: u64,
        count: u32,
    ) -> Result<(Vec<u8>, bool), nfsstat3> {
        self.fs
            .read(id.as_u64(), offset, count)
            .await
            .map_err(nfs_err)
    }

    /// Cookie = the ino of the last entry returned, 0 = start. Entries are sorted by ino, so
    /// a cookie whose entry has gone still resumes in place: never NFS3ERR_BAD_COOKIE, which
    /// the macOS client takes for a silent end of listing. The cookie verifier is set by
    /// nfs3_server from the directory's attributes and never checked.
    async fn readdirplus(
        &self,
        dirid: &FileHandleU64,
        cookie: u64,
    ) -> Result<impl ReadDirPlusIterator<FileHandleU64>, nfsstat3> {
        let listing = self.fs.readdir(dirid.as_u64()).await.map_err(nfs_err)?;
        let next = listing.entries.partition_point(|e| e.attr.ino <= cookie);
        Ok(DirIter {
            listing,
            next,
            owner: self.owner(),
        })
    }

    async fn readlink(&self, id: &FileHandleU64) -> Result<nfspath3<'_>, nfsstat3> {
        let target = self.fs.readlink(id.as_u64()).await.map_err(nfs_err)?;
        Ok(nfspath3::from(target))
    }
}
