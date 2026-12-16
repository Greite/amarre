//! NFSv3 server over `RemoteFs`: handles and file ids are inos.
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::SystemTime;

use bytes::Bytes;
use nfs3_server::nfs3_types::nfs3::{
    Nfs3Option, createverf3, fattr3, filename3, ftype3, nfspath3, nfsstat3, nfstime3, sattr3,
    set_atime, set_mtime, specdata3, stable_how,
};
use nfs3_server::nfs3_types::rpc::auth_unix;
use nfs3_server::tcp::{Builder, NFSTcp};
use nfs3_server::vfs::{
    DirEntryPlus, FileHandleU64, NextResult, NfsFileSystem, NfsReadFileSystem, ReadDirPlusIterator,
    VFSCapabilities,
};
use tokio::task::JoinHandle;

use crate::config::{DEFAULT_DIR_PERM, DEFAULT_FILE_PERM, EXCLUSIVE_CREATE_PERM, NFS_IO_MAX};
use crate::error::{Error, ErrorKind};
use crate::fs::inodes::ROOT;
use crate::fs::{Attr, FileKind, Listing, RemoteFs, SetAttr};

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
        ErrorKind::NoSpace | ErrorKind::DiskFull => nfsstat3::NFS3ERR_NOSPC,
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

/// Write path (spec §3): beyond a refused permission or a full in-memory overlay or remote disk,
/// every failure is an I/O error.
fn write_err(e: Error) -> nfsstat3 {
    match e.kind() {
        ErrorKind::PermissionDenied => nfsstat3::NFS3ERR_ACCES,
        ErrorKind::NoSpace | ErrorKind::DiskFull => nfsstat3::NFS3ERR_NOSPC,
        _ => nfsstat3::NFS3ERR_IO,
    }
}

/// Permission bits of a `sattr3`, `default` when it sets none.
fn perm(attrs: &sattr3, default: u16) -> u16 {
    match attrs.mode {
        Nfs3Option::Some(m) => (m & 0o7777) as u16,
        Nfs3Option::None => default,
    }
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

    /// Without `fsync@openssh.com` no write can be made durable: the mount is read-only.
    /// Checked by every writing method, COMMIT included, whatever nfs3_server filters itself.
    fn ensure_writable(&self) -> Result<(), nfsstat3> {
        if self.fs.can_fsync() {
            Ok(())
        } else {
            Err(nfsstat3::NFS3ERR_ROFS)
        }
    }

    fn created(&self, a: crate::error::Result<Attr>) -> Result<(FileHandleU64, fattr3), nfsstat3> {
        let a = a.map_err(nfs_err)?;
        Ok((FileHandleU64::new(a.ino), self.owner().fattr(&a)))
    }
}

/// Serves `adapter` on 127.0.0.1 (any free port) under `/<export>`. `generation` makes the
/// file handles and the write verifier: fixed once per worker.
pub async fn serve(
    adapter: NfsAdapter,
    export: &str,
    generation: u64,
) -> crate::error::Result<(u16, JoinHandle<io::Result<()>>)> {
    let listener = Builder::new()
        .filesystem(adapter)
        .export_name(export)
        .generation_number(generation)
        .bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .await
        .map_err(|e| Error::Io(format!("NFS listener: {e}")))?;
    let port = listener.get_listen_port();
    Ok((
        port,
        tokio::spawn(async move { listener.handle_forever().await }),
    ))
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

    // AUTH_SYS is a UID filter, not strong authentication of local peers.
    fn authorize(&self, auth: Option<&auth_unix>) -> bool {
        auth.is_some_and(|a| a.uid == self.uid || a.uid == 0)
    }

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
    ) -> Result<(Bytes, bool), nfsstat3> {
        // A count past the advertised rtmax would fan out to as many SFTP reads.
        let (data, eof) = self
            .fs
            .read(id.as_u64(), offset, count.min(NFS_IO_MAX))
            .await
            .map_err(nfs_err)?;
        Ok((data.into(), eof))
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

impl NfsFileSystem for NfsAdapter {
    fn capabilities(&self) -> VFSCapabilities {
        if self.fs.can_fsync() {
            VFSCapabilities::ReadWrite
        } else {
            VFSCapabilities::ReadOnly
        }
    }

    /// uid and gid are ignored: SFTP files belong to the remote user.
    async fn setattr(&self, id: &FileHandleU64, attrs: sattr3) -> Result<fattr3, nfsstat3> {
        self.ensure_writable()?;
        let now = SystemTime::now();
        let set = SetAttr {
            size: match attrs.size {
                Nfs3Option::Some(s) => Some(s),
                Nfs3Option::None => None,
            },
            perm: match attrs.mode {
                Nfs3Option::Some(_) => Some(perm(&attrs, 0)),
                Nfs3Option::None => None,
            },
            atime: match attrs.atime {
                set_atime::DONT_CHANGE => None,
                set_atime::SET_TO_SERVER_TIME => Some(now),
                set_atime::SET_TO_CLIENT_TIME(t) => Some(t.into()),
            },
            mtime: match attrs.mtime {
                set_mtime::DONT_CHANGE => None,
                set_mtime::SET_TO_SERVER_TIME => Some(now),
                set_mtime::SET_TO_CLIENT_TIME(t) => Some(t.into()),
            },
        };
        let a = self.fs.setattr(id.as_u64(), set).await.map_err(nfs_err)?;
        Ok(self.owner().fattr(&a))
    }

    /// Answers once every SFTP write is acknowledged, after an fsync for DATA_SYNC and
    /// FILE_SYNC: never a weaker stability than asked (RFC 1813 §3.3.7). The attributes are
    /// the write's own, with the post-write size, not a possibly stale cached getattr.
    async fn write(
        &self,
        id: &FileHandleU64,
        offset: u64,
        data: Bytes,
        stable: stable_how,
    ) -> Result<(fattr3, stable_how), nfsstat3> {
        self.ensure_writable()?;
        let ino = id.as_u64();
        let a = self.fs.write(ino, offset, &data).await.map_err(write_err)?;
        if stable == stable_how::UNSTABLE {
            return Ok((self.owner().fattr(&a), stable_how::UNSTABLE));
        }
        self.fs.fsync(ino).await.map_err(write_err)?;
        Ok((self.owner().fattr(&a), stable_how::FILE_SYNC))
    }

    async fn create(
        &self,
        dirid: &FileHandleU64,
        filename: &filename3<'_>,
        attrs: sattr3,
    ) -> Result<(FileHandleU64, fattr3), nfsstat3> {
        self.ensure_writable()?;
        let truncate = matches!(attrs.size, Nfs3Option::Some(0));
        let perm = perm(&attrs, DEFAULT_FILE_PERM);
        let a = self
            .fs
            .create(dirid.as_u64(), filename.as_ref(), perm, false, truncate)
            .await;
        self.created(a)
    }

    /// The verifier is not kept: a retransmitted exclusive CREATE that already succeeded
    /// answers NFS3ERR_EXIST.
    async fn create_exclusive(
        &self,
        dirid: &FileHandleU64,
        filename: &filename3<'_>,
        _createverf: createverf3,
    ) -> Result<FileHandleU64, nfsstat3> {
        self.ensure_writable()?;
        let a = self
            .fs
            .create(
                dirid.as_u64(),
                filename.as_ref(),
                EXCLUSIVE_CREATE_PERM,
                true,
                false,
            )
            .await;
        self.created(a).map(|(h, _)| h)
    }

    async fn mkdir(
        &self,
        dirid: &FileHandleU64,
        dirname: &filename3<'_>,
        attrs: sattr3,
    ) -> Result<(FileHandleU64, fattr3), nfsstat3> {
        self.ensure_writable()?;
        let perm = perm(&attrs, DEFAULT_DIR_PERM);
        let a = self.fs.mkdir(dirid.as_u64(), dirname.as_ref(), perm).await;
        self.created(a)
    }

    /// nfs3_server routes RMDIR here too. REMOVE of a directory fails on the server, so
    /// `rmdir` is tried only then, and only for a directory: files pay nothing extra.
    async fn remove(
        &self,
        dirid: &FileHandleU64,
        filename: &filename3<'_>,
    ) -> Result<(), nfsstat3> {
        self.ensure_writable()?;
        let (dir, name) = (dirid.as_u64(), filename.as_ref());
        let Err(e) = self.fs.remove(dir, name).await else {
            return Ok(());
        };
        match self.fs.lookup(dir, name).await {
            Ok(a) if matches!(a.kind, FileKind::Dir) => {
                self.fs.rmdir(dir, name).await.map_err(nfs_err)
            }
            _ => Err(nfs_err(e)),
        }
    }

    async fn rename<'a>(
        &self,
        from_dirid: &FileHandleU64,
        from_filename: &filename3<'a>,
        to_dirid: &FileHandleU64,
        to_filename: &filename3<'a>,
    ) -> Result<(), nfsstat3> {
        self.ensure_writable()?;
        self.fs
            .rename(
                from_dirid.as_u64(),
                from_filename.as_ref(),
                to_dirid.as_u64(),
                to_filename.as_ref(),
            )
            .await
            .map_err(nfs_err)
    }

    async fn symlink<'a>(
        &self,
        dirid: &FileHandleU64,
        linkname: &filename3<'a>,
        symlink: &nfspath3<'a>,
        _attrs: &sattr3,
    ) -> Result<(FileHandleU64, fattr3), nfsstat3> {
        self.ensure_writable()?;
        let a = self
            .fs
            .symlink(dirid.as_u64(), linkname.as_ref(), symlink.as_ref())
            .await;
        self.created(a)
    }

    /// fsync of the whole file, which the RFC allows for any range.
    async fn commit(&self, id: &FileHandleU64, _offset: u64, _count: u32) -> Result<(), nfsstat3> {
        self.ensure_writable()?;
        self.fs
            .fsync(id.as_u64())
            .await
            .map_err(|_| nfsstat3::NFS3ERR_IO)
    }
}
