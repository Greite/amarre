#![cfg(unix)]
mod support;

use engine::error::Error;
use engine::fs::RemoteFs;
use engine::fs::inodes::ROOT;
use engine::nfs::{NfsAdapter, to_nfsstat};
use nfs3_server::nfs3_types::nfs3::{fattr3, ftype3, nfsstat3};
use nfs3_server::nfs3_types::rpc::auth_unix;
use nfs3_server::vfs::{
    DirEntryPlus, FileHandleU64, NextResult, NfsReadFileSystem, ReadDirPlusIterator,
};
use support::{TestServer, open_session};

async fn adapter(server: &TestServer) -> NfsAdapter {
    let session = open_session(server).await;
    let root = session.resolve_root("/home/test").await.unwrap();
    NfsAdapter::new(RemoteFs::new(session, root, false, false))
}

#[tokio::test]
async fn authorization_requires_owner_or_root() {
    let server = TestServer::start();
    let a = adapter(&server).await;
    // SAFETY: getuid cannot fail and touches no memory.
    let uid = unsafe { libc::getuid() };
    let mut auth = auth_unix {
        uid,
        ..auth_unix::default()
    };
    assert!(a.authorize(Some(&auth)));
    auth.uid = 0;
    assert!(a.authorize(Some(&auth)));
    auth.uid = if uid == 1 { 2 } else { 1 };
    assert!(!a.authorize(Some(&auth)));
    assert!(!a.authorize(None));
}

async fn list(
    a: &NfsAdapter,
    dir: u64,
    cookie: u64,
) -> Result<Vec<DirEntryPlus<FileHandleU64>>, nfsstat3> {
    let dir = FileHandleU64::new(dir);
    let mut it = a.readdirplus(&dir, cookie).await?;
    let mut out = Vec::new();
    loop {
        match it.next().await {
            NextResult::Ok(e) => out.push(e),
            NextResult::Eof => return Ok(out),
            NextResult::Err(e) => return Err(e),
        }
    }
}

fn write_bits(a: &fattr3) -> u32 {
    a.mode & 0o222
}

#[test]
fn error_mapping() {
    use nfsstat3::*;
    let cases = [
        (Error::NotFound, NFS3ERR_NOENT),
        (Error::PermissionDenied, NFS3ERR_ACCES),
        (Error::AlreadyExists, NFS3ERR_EXIST),
        (Error::NotEmpty, NFS3ERR_NOTEMPTY),
        (Error::Unsupported, NFS3ERR_NOTSUPP),
        (Error::NoSpace, NFS3ERR_NOSPC),
        (Error::DiskFull, NFS3ERR_NOSPC),
        (Error::MountPointBusy("m".into()), NFS3ERR_IO),
        (Error::Io("x".into()), NFS3ERR_IO),
        (Error::SessionLost, NFS3ERR_IO),
        (Error::AuthRejected, NFS3ERR_IO),
        (
            Error::HostKeyUnknown {
                fingerprint: "f".into(),
            },
            NFS3ERR_IO,
        ),
        (
            Error::HostKeyChanged {
                fingerprint: "f".into(),
                previous: "p".into(),
            },
            NFS3ERR_IO,
        ),
        (Error::Unreachable("h".into()), NFS3ERR_IO),
        (Error::RemotePathMissing("p".into()), NFS3ERR_IO),
        (Error::WinFspMissing, NFS3ERR_IO),
    ];
    for (e, want) in cases {
        assert_eq!(to_nfsstat(&e), want, "{e:?}");
    }
}

#[tokio::test]
async fn readdirplus_resumes_after_cookie() {
    let server = TestServer::start();
    server.exec("mkdir d && touch d/a d/b d/c d/e d/f");
    let a = adapter(&server).await;
    let d = a.lookup(&ROOT.into(), &b"d"[..].into()).await.unwrap();
    let all = list(&a, d.as_u64(), 0).await.unwrap();
    assert_eq!(all.len(), 5);
    for e in &all {
        assert_eq!(e.cookie, e.fileid);
        assert_eq!(e.name_handle.unwrap().as_u64(), e.fileid);
        let attr = e.name_attributes.as_ref().unwrap();
        assert_eq!(attr.fileid, e.fileid);
        assert!(matches!(attr.type_, ftype3::NF3REG));
    }
    let rest = list(&a, d.as_u64(), all[1].cookie).await.unwrap();
    let ids = |v: &[DirEntryPlus<FileHandleU64>]| v.iter().map(|e| e.fileid).collect::<Vec<_>>();
    assert_eq!(ids(&rest), ids(&all[2..]));
}

#[tokio::test]
async fn readdirplus_resumes_after_removed_cookie() {
    let server = TestServer::start();
    server.exec("mkdir d && touch d/a d/b d/c d/e d/f");
    let session = open_session(&server).await;
    let root = session.resolve_root("/home/test").await.unwrap();
    let fs = RemoteFs::new(session, root, false, false);
    let a = NfsAdapter::new(fs.clone());
    let d = a.lookup(&ROOT.into(), &b"d"[..].into()).await.unwrap();
    let all = list(&a, d.as_u64(), 0).await.unwrap();
    assert_eq!(all.len(), 5);
    // Page 1 ended on all[1]; that entry goes before page 2 and a new one appears.
    fs.remove(d.as_u64(), all[1].name.as_ref()).await.unwrap();
    server.exec("touch d/z");
    let rest = list(&a, d.as_u64(), all[1].cookie).await.unwrap();
    let names = |v: &[DirEntryPlus<FileHandleU64>]| {
        v.iter()
            .map(|e| e.name.as_ref().to_vec())
            .collect::<Vec<_>>()
    };
    let mut want = names(&all[2..]);
    want.push(b"z".to_vec());
    assert_eq!(names(&rest), want);
}

#[tokio::test]
async fn getattr_reports_local_owner() {
    let server = TestServer::start();
    server.exec("mkdir d && printf abc > f && chmod 640 f");
    let a = adapter(&server).await;
    let f = a.lookup(&ROOT.into(), &b"f"[..].into()).await.unwrap();
    let attr = a.getattr(&f).await.unwrap();
    assert_eq!(attr.uid, unsafe { libc::getuid() });
    assert_eq!(attr.gid, unsafe { libc::getgid() });
    assert!(matches!(attr.type_, ftype3::NF3REG));
    assert_eq!(attr.mode, 0o640);
    assert_eq!((attr.size, attr.nlink, attr.fileid), (3, 1, f.as_u64()));
    let d = a.lookup(&ROOT.into(), &b"d"[..].into()).await.unwrap();
    let dattr = a.getattr(&d).await.unwrap();
    assert!(matches!(dattr.type_, ftype3::NF3DIR));
    assert_eq!(dattr.nlink, 2);
}

#[tokio::test]
async fn lookup_dot_and_dotdot() {
    let server = TestServer::start();
    server.exec("mkdir -p d/e");
    let a = adapter(&server).await;
    let root = a.root_dir();
    assert_eq!(root.as_u64(), ROOT);
    let d = a.lookup(&root, &b"d"[..].into()).await.unwrap();
    let e = a.lookup(&d, &b"e"[..].into()).await.unwrap();
    assert_eq!(a.lookup(&e, &b"."[..].into()).await.unwrap(), e);
    assert_eq!(a.lookup(&e, &b".."[..].into()).await.unwrap(), d);
    assert_eq!(a.lookup(&d, &b".."[..].into()).await.unwrap(), root);
    assert_eq!(a.lookup(&root, &b"."[..].into()).await.unwrap(), root);
    assert_eq!(a.lookup(&root, &b".."[..].into()).await.unwrap(), root);
    assert_eq!(
        a.lookup(&root, &b"absent"[..].into()).await.unwrap_err(),
        nfsstat3::NFS3ERR_NOENT
    );
}

#[tokio::test]
async fn read_and_past_eof() {
    let server = TestServer::start();
    server.exec("printf hello > f && ln -s f l");
    let a = adapter(&server).await;
    let f = a.lookup(&ROOT.into(), &b"f"[..].into()).await.unwrap();
    assert_eq!(
        a.read(&f, 1, 100).await.unwrap(),
        (b"ello"[..].into(), true)
    );
    let (data, eof) = a.read(&f, 10, 4).await.unwrap();
    assert!(data.is_empty() && eof);
    let l = a.lookup(&ROOT.into(), &b"l"[..].into()).await.unwrap();
    assert!(matches!(a.getattr(&l).await.unwrap().type_, ftype3::NF3LNK));
    assert_eq!(a.readlink(&l).await.unwrap().as_ref(), b"f");
}

#[tokio::test]
async fn read_only_strips_write_bits() {
    let server = TestServer::start_with_sftp_flags("-P fsync");
    server.exec("touch f && chmod 666 f");
    let a = adapter(&server).await;
    let f = a.lookup(&ROOT.into(), &b"f"[..].into()).await.unwrap();
    let attr = a.getattr(&f).await.unwrap();
    assert_eq!((write_bits(&attr), attr.mode), (0, 0o444));
    let entries = list(&a, ROOT, 0).await.unwrap();
    assert!(!entries.is_empty());
    for e in entries {
        assert_eq!(write_bits(e.name_attributes.as_ref().unwrap()), 0);
    }
}

#[tokio::test]
async fn writable_keeps_write_bits() {
    let server = TestServer::start();
    server.exec("touch f && chmod 644 f");
    let a = adapter(&server).await;
    let f = a.lookup(&ROOT.into(), &b"f"[..].into()).await.unwrap();
    assert_eq!(write_bits(&a.getattr(&f).await.unwrap()), 0o200);
}
