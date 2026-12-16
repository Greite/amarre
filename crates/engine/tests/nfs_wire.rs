#![cfg(unix)]
//! Real NFSv3 RPCs, sent by nfs3_client to the adapter served locally over `TestServer`.
mod support;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use engine::config::SessionConfig;
use engine::fs::RemoteFs;
use engine::nfs::{NfsAdapter, serve};
use engine::ssh::{Session, TransportConfig};
use nfs3_client::tokio::{TokioConnector, TokioIo};
use nfs3_client::{Nfs3Connection, Nfs3ConnectionBuilder};
use nfs3_server::nfs3_types::nfs3::{
    ACCESS3_DELETE, ACCESS3_EXECUTE, ACCESS3_EXTEND, ACCESS3_LOOKUP, ACCESS3_MODIFY, ACCESS3_READ,
    ACCESS3args, COMMIT3args, CREATE3args, FSINFO3args, GETATTR3args, LOOKUP3args, MKDIR3args,
    Nfs3Option, Nfs3Result, READ3args, READDIRPLUS3args, REMOVE3args, RMDIR3args, SETATTR3args,
    WRITE3args, WRITE3resok, cookieverf3, createhow3, createverf3, diropargs3, filename3, nfs_fh3,
    nfsstat3, sattr3, stable_how, writeverf3,
};
use nfs3_server::nfs3_types::rpc::{auth_unix, opaque_auth};
use nfs3_server::nfs3_types::xdr_codec::Opaque;
use support::{TestServer, open_reconnecting, open_session, open_session_with};

type Conn = Nfs3Connection<TokioIo<tokio::net::TcpStream>>;

const EXPORT: &str = "amarre";
/// Passed to `serve`: the write verifier.
const GENERATION: u64 = 0x0123_4567_89ab_cdef;
const LEVELS: [stable_how; 3] = [
    stable_how::UNSTABLE,
    stable_how::DATA_SYNC,
    stable_how::FILE_SYNC,
];

fn ok<T, E>(r: Nfs3Result<T, E>) -> Result<T, nfsstat3> {
    match r {
        Nfs3Result::Ok(t) => Ok(t),
        Nfs3Result::Err((stat, _)) => Err(stat),
    }
}

async fn serve_session(session: Arc<Session>) -> Conn {
    let root = session.resolve_root("/home/test").await.unwrap();
    let adapter = NfsAdapter::new(RemoteFs::new(session, root, false, false));
    let (port, _task) = serve(adapter, EXPORT, GENERATION).await.unwrap();
    // SAFETY: getuid/getgid cannot fail and touch no memory.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    let credential = opaque_auth::auth_unix(&auth_unix {
        uid,
        gid,
        ..auth_unix::default()
    })
    .unwrap();
    Nfs3ConnectionBuilder::new(TokioConnector, "127.0.0.1", format!("/{EXPORT}"))
        .mount_port(port)
        .nfs3_port(port)
        .connect_from_privileged_port(false)
        .credential(credential)
        .mount()
        .await
        .unwrap()
}

async fn wire(server: &TestServer) -> Conn {
    serve_session(open_session(server).await).await
}

fn at<'a>(c: &Conn, name: &'a [u8]) -> diropargs3<'a> {
    diropargs3 {
        dir: c.root_nfs_fh3(),
        name: filename3::from(name),
    }
}

async fn lookup(c: &mut Conn, name: &[u8]) -> nfs_fh3 {
    let what = at(c, name);
    ok(c.lookup(&LOOKUP3args { what }).await.unwrap())
        .unwrap()
        .object
}

async fn write(
    c: &mut Conn,
    file: &nfs_fh3,
    data: &[u8],
    stable: stable_how,
) -> Result<WRITE3resok, nfsstat3> {
    let args = WRITE3args {
        file: file.clone(),
        offset: 0,
        count: data.len() as u32,
        stable,
        data: Opaque::borrowed(data),
    };
    ok(c.write(&args).await.unwrap())
}

async fn commit(c: &mut Conn, file: &nfs_fh3) -> Result<writeverf3, nfsstat3> {
    let args = COMMIT3args {
        file: file.clone(),
        offset: 0,
        count: 0,
    };
    ok(c.commit(&args).await.unwrap()).map(|r| r.verf)
}

async fn create(c: &mut Conn, name: &[u8], attrs: sattr3) -> Result<nfs_fh3, nfsstat3> {
    let args = CREATE3args {
        where_: at(c, name),
        how: createhow3::UNCHECKED(attrs),
    };
    let r = ok(c.create(&args).await.unwrap())?;
    match r.obj {
        Nfs3Option::Some(fh) => Ok(fh),
        Nfs3Option::None => panic!("CREATE without a handle"),
    }
}

async fn setattr(c: &mut Conn, file: &nfs_fh3, attrs: sattr3) -> Result<(), nfsstat3> {
    let args = SETATTR3args {
        object: file.clone(),
        new_attributes: attrs,
        guard: Nfs3Option::None,
    };
    ok(c.setattr(&args).await.unwrap()).map(drop)
}

fn mode(m: u32) -> sattr3 {
    sattr3 {
        mode: Nfs3Option::Some(m),
        ..sattr3::default()
    }
}

/// Printable, so `cat` compares it.
fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| b'a' + (i % 26) as u8).collect()
}

#[tokio::test]
async fn write_honours_each_stable_level() {
    let server = TestServer::start();
    let mut c = wire(&server).await;
    let data = pattern(4096);
    for (i, stable) in LEVELS.into_iter().enumerate() {
        let name = format!("f{i}");
        let fh = create(&mut c, name.as_bytes(), mode(0o644)).await.unwrap();
        let r = write(&mut c, &fh, &data, stable).await.unwrap();
        let want = if stable == stable_how::UNSTABLE {
            stable_how::UNSTABLE
        } else {
            stable_how::FILE_SYNC
        };
        assert_eq!(r.committed, want, "{stable}");
        assert_eq!(r.count, 4096);
        // M5: the reply carries the post-write size.
        match r.file_wcc.after {
            Nfs3Option::Some(a) => assert_eq!(a.size, 4096),
            Nfs3Option::None => panic!("WRITE without post-op attributes"),
        }
        assert_eq!(
            server.exec(&format!("cat {name}")).as_bytes(),
            &data[..],
            "{stable}"
        );
    }
}

#[tokio::test]
async fn commit_keeps_verifier() {
    let server = TestServer::start();
    let mut c = wire(&server).await;
    let fh = create(&mut c, b"f", mode(0o644)).await.unwrap();
    let w = write(&mut c, &fh, b"data", stable_how::UNSTABLE)
        .await
        .unwrap();
    // nfs3_server's verifier: the generation, little-endian.
    let generation = writeverf3(GENERATION.to_le_bytes());
    assert_eq!(w.verf, generation);
    assert_eq!(commit(&mut c, &fh).await.unwrap(), generation);
    assert_eq!(commit(&mut c, &fh).await.unwrap(), generation);
}

#[tokio::test]
async fn readdirplus_pagination_yields_each_entry_once() {
    let server = TestServer::start();
    server.exec("mkdir big && cd big && seq 1 10001 | xargs touch");
    let mut c = wire(&server).await;
    let dir = lookup(&mut c, b"big").await;
    let mut names = HashSet::new();
    let (mut cookie, mut cookieverf) = (0, cookieverf3::default());
    loop {
        let args = READDIRPLUS3args {
            dir: dir.clone(),
            cookie,
            cookieverf,
            dircount: 8192,
            maxcount: 8192,
        };
        let r = ok(c.readdirplus(&args).await.unwrap()).unwrap();
        cookieverf = r.cookieverf;
        for e in &r.reply.entries.0 {
            assert!(names.insert(e.name.as_ref().to_vec()), "duplicate {e:?}");
            cookie = e.cookie;
        }
        if r.reply.eof {
            break;
        }
    }
    let want: HashSet<Vec<u8>> = (1..=10001).map(|i| i.to_string().into_bytes()).collect();
    assert_eq!(names, want);
}

#[tokio::test]
async fn no_fsync_ext_means_read_only() {
    use nfsstat3::NFS3ERR_ROFS;
    let server = TestServer::start_with_sftp_flags("-P fsync");
    server.exec("printf hello > f");
    let mut c = wire(&server).await;
    let fh = lookup(&mut c, b"f").await;
    let args = READ3args {
        file: fh.clone(),
        offset: 0,
        count: 64,
    };
    let r = ok(c.read(&args).await.unwrap()).unwrap();
    assert_eq!(r.data.as_ref(), b"hello");
    for stable in LEVELS {
        let e = write(&mut c, &fh, b"x", stable).await.unwrap_err();
        assert_eq!(e, NFS3ERR_ROFS, "{stable}");
    }
    assert_eq!(create(&mut c, b"g", mode(0o644)).await, Err(NFS3ERR_ROFS));
    assert_eq!(setattr(&mut c, &fh, mode(0o600)).await, Err(NFS3ERR_ROFS));
    assert_eq!(
        setattr(&mut c, &fh, sattr3::default()).await,
        Err(NFS3ERR_ROFS)
    );
    assert_eq!(commit(&mut c, &fh).await, Err(NFS3ERR_ROFS));
    // ACCESS masks the write rights: set by `capabilities()`, nfs3_server filters by it.
    let all = ACCESS3_READ
        | ACCESS3_LOOKUP
        | ACCESS3_MODIFY
        | ACCESS3_EXTEND
        | ACCESS3_DELETE
        | ACCESS3_EXECUTE;
    for object in [fh.clone(), c.root_nfs_fh3()] {
        let args = ACCESS3args {
            object,
            access: all,
        };
        let granted = ok(c.access(&args).await.unwrap()).unwrap().access;
        assert_eq!(
            granted & (ACCESS3_MODIFY | ACCESS3_EXTEND | ACCESS3_DELETE),
            0
        );
        assert_ne!(granted & ACCESS3_READ, 0);
    }
    let a = ok(c.getattr(&GETATTR3args { object: fh }).await.unwrap()).unwrap();
    assert_eq!(a.obj_attributes.mode & 0o222, 0);
    assert_eq!(server.exec("cat f"), "hello");
}

#[tokio::test]
async fn stable_write_and_commit_fail_when_session_dies() {
    let server = TestServer::start();
    server.exec("touch f");
    let transport = TransportConfig {
        keepalive: Duration::from_secs(1),
        ..TransportConfig::default()
    };
    let cfg = SessionConfig {
        reconnect_window: Duration::from_secs(3),
        max_attempts: 2,
        backoff_base: Duration::from_millis(100),
        ..SessionConfig::default()
    };
    let mut c = serve_session(open_session_with(&server, transport, cfg).await).await;
    let fh = lookup(&mut c, b"f").await;
    server.pause();
    let unpause = server.unpause_after(Duration::from_secs(8));
    let w = write(&mut c, &fh, b"data", stable_how::FILE_SYNC).await;
    let cm = commit(&mut c, &fh).await;
    unpause.join().unwrap();
    assert_eq!(w.unwrap_err(), nfsstat3::NFS3ERR_IO);
    assert_eq!(cm.unwrap_err(), nfsstat3::NFS3ERR_IO);
}

/// Reconnecting session, keepalive 1 s (as in tests/reconnect.rs).
async fn wire_reconnecting(server: &TestServer) -> Conn {
    let transport = TransportConfig {
        keepalive: Duration::from_secs(1),
        ..TransportConfig::default()
    };
    let cfg = SessionConfig {
        max_attempts: 8,
        backoff_base: Duration::from_millis(250),
        backoff_max: Duration::from_secs(2),
        reconnect_window: Duration::from_secs(30),
        ..SessionConfig::default()
    };
    serve_session(open_reconnecting(server, transport, cfg).await).await
}

/// `name` held "AAAA"; "BBBB" is written UNSTABLE and acknowledged, then the server loses its
/// page cache and the connection drops. The sole command: sh then execs pkill, which spares
/// itself, where a compound command's sh would match too.
async fn lost_cache(server: &TestServer, c: &mut Conn, name: &str) -> nfs_fh3 {
    server.exec(&format!("printf AAAA > {name}"));
    let fh = lookup(c, name.as_bytes()).await;
    write(c, &fh, b"BBBB", stable_how::UNSTABLE).await.unwrap();
    server.exec(&format!("printf AAAA > {name}"));
    server.exec("pkill -f 'sshd-session: test@'");
    fh
}

#[tokio::test]
async fn commit_refused_after_reconnect_with_lost_cache() {
    let server = TestServer::start();
    let mut c = wire_reconnecting(&server).await;
    let f = lost_cache(&server, &mut c, "f").await;
    assert_eq!(commit(&mut c, &f).await, Err(nfsstat3::NFS3ERR_IO));
    let g = lost_cache(&server, &mut c, "g").await;
    let e = write(&mut c, &g, b"CCCC", stable_how::FILE_SYNC)
        .await
        .unwrap_err();
    assert_eq!(e, nfsstat3::NFS3ERR_IO);
    // The write landed: the IO comes from the refused fsync.
    assert_eq!(server.exec("cat g"), "CCCC");
}

#[tokio::test]
async fn commit_refused_is_nfs3err_io() {
    let server = TestServer::start();
    let mut c = wire(&server).await;
    let fh = lookup(&mut c, b"nullf").await;
    write(&mut c, &fh, b"x", stable_how::UNSTABLE)
        .await
        .unwrap();
    assert_eq!(commit(&mut c, &fh).await, Err(nfsstat3::NFS3ERR_IO));
    for stable in [stable_how::DATA_SYNC, stable_how::FILE_SYNC] {
        let e = write(&mut c, &fh, b"x", stable).await.unwrap_err();
        assert_eq!(e, nfsstat3::NFS3ERR_IO, "{stable}");
    }
}

/// SETATTR size and mode reach the server; an EXCLUSIVE CREATE, without attributes, is private.
#[tokio::test]
async fn setattr_and_exclusive_create_reach_the_server() {
    let server = TestServer::start();
    server.exec("printf hello > f");
    let mut c = wire(&server).await;
    let fh = lookup(&mut c, b"f").await;
    let attrs = sattr3 {
        size: Nfs3Option::Some(2),
        ..mode(0o640)
    };
    setattr(&mut c, &fh, attrs).await.unwrap();
    assert_eq!(server.exec("stat -c '%s %a' f").trim(), "2 640");
    let args = CREATE3args {
        where_: at(&c, b"x"),
        how: createhow3::EXCLUSIVE(createverf3([7; 8])),
    };
    ok(c.create(&args).await.unwrap()).unwrap();
    assert_eq!(server.exec("stat -c %a x").trim(), "600");
}

/// A READ of u32::MAX bytes is served as one of rtmax bytes, not fanned out to the server.
#[tokio::test]
async fn read_count_is_clamped_to_rtmax() {
    let server = TestServer::start();
    server.exec("head -c 3145728 /dev/zero > big");
    let mut c = wire(&server).await;
    let fsroot = c.root_nfs_fh3();
    let info = ok(c.fsinfo(&FSINFO3args { fsroot }).await.unwrap()).unwrap();
    let file = lookup(&mut c, b"big").await;
    let args = READ3args {
        file,
        offset: 0,
        count: u32::MAX,
    };
    let r = ok(c.read(&args).await.unwrap()).unwrap();
    assert_eq!(r.count, info.rtmax);
    assert!(!r.eof);
}

/// CREATE with size 0 truncates; RMDIR reaches the adapter as a remove and empties a directory.
#[tokio::test]
async fn create_truncates_and_remove_handles_directories() {
    let server = TestServer::start();
    server.exec("printf old > f && mkdir d");
    let mut c = wire(&server).await;
    let attrs = sattr3 {
        size: Nfs3Option::Some(0),
        ..mode(0o600)
    };
    create(&mut c, b"f", attrs).await.unwrap();
    assert_eq!(server.exec("stat -c %s f").trim(), "0");
    let object = at(&c, b"d");
    ok(c.rmdir(&RMDIR3args { object }).await.unwrap()).unwrap();
    let object = at(&c, b"f");
    ok(c.remove(&REMOVE3args { object }).await.unwrap()).unwrap();
    let gone = server.exec("test ! -e d && test ! -e f && echo gone");
    assert_eq!(gone.trim(), "gone");
}

/// MKDIR creates with the requested mode: a private folder is never readable by others.
#[tokio::test]
async fn mkdir_keeps_the_requested_mode() {
    let server = TestServer::start();
    let mut c = wire(&server).await;
    let args = MKDIR3args {
        where_: at(&c, b"private"),
        attributes: mode(0o700),
    };
    ok(c.mkdir(&args).await.unwrap()).unwrap();
    // The home's setgid bit is inherited on top: only the permission bits are compared.
    let mode = server.exec("stat -c %a private");
    assert!(mode.trim().ends_with("700"), "{mode}");
}
