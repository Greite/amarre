mod support;

use std::sync::Arc;
use std::time::{Duration, Instant};

use engine::config::{HANDLE_IDLE, SessionConfig};
use engine::error::ErrorKind;
use engine::fs::RemoteFs;
use engine::fs::inodes::ROOT;
use engine::ssh::TransportConfig;
use sha2::{Digest, Sha256};
use support::{KIB, TestServer, open_session, open_session_with, prime_prefetch};

const MIB: usize = 1 << 20;

async fn mount(server: &TestServer) -> Arc<RemoteFs> {
    let session = open_session(server).await;
    let root = session.resolve_root("/home/test").await.unwrap();
    RemoteFs::new(session, root, true, false)
}

fn sha256(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Deterministic pseudo-random bytes (xorshift64; no RNG crate).
fn pattern(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

#[tokio::test]
async fn disk_full_fails_the_write_call() {
    let server = TestServer::start();
    let fs = mount(&server).await;
    let mut errors = fs.on_write_error();
    let small = fs.lookup(ROOT, b"small").await.unwrap().ino;
    let ino = fs
        .create(small, b"f", 0o644, false, true)
        .await
        .unwrap()
        .ino;
    let mut written = Vec::new();
    let err = loop {
        assert!(
            written.len() < 128 * MIB,
            "the 64 MiB tmpfs never filled up"
        );
        let block = pattern(MIB, written.len() as u64 + 1);
        match fs.write(ino, written.len() as u64, &block).await {
            Ok(_) => written.extend_from_slice(&block),
            Err(e) => break e,
        }
    };
    assert_eq!(err.kind(), ErrorKind::Io);
    assert_eq!(
        errors.try_recv().unwrap(),
        (b"small/f".to_vec(), ErrorKind::Io)
    );
    let n = written.len();
    let on_server = server.exec(&format!("head -c {n} small/f | sha256sum"));
    assert_eq!(
        on_server.split_whitespace().next().unwrap(),
        sha256(&written)
    );
}

#[tokio::test]
async fn permission_revoked_after_handle_expiry() {
    let server = TestServer::start();
    let fs = mount(&server).await;
    let ino = fs.create(ROOT, b"f", 0o644, false, true).await.unwrap().ino;
    fs.write(ino, 0, b"first").await.unwrap();
    server.exec("chmod 0444 f");
    // The cached write handle closes; the next write has to reopen and is refused.
    tokio::time::sleep(HANDLE_IDLE + Duration::from_secs(2)).await;
    let e = fs.write(ino, 5, b"second").await.unwrap_err();
    assert_eq!(e.kind(), ErrorKind::PermissionDenied);
    assert_eq!(server.exec("cat f"), "first");
}

#[tokio::test]
async fn sshd_killed_beyond_window_fails() {
    let server = TestServer::start();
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
    let session = open_session_with(&server, transport, cfg).await;
    let root = session.resolve_root("/home/test").await.unwrap();
    let fs = RemoteFs::new(session, root, false, false);
    let ino = fs.create(ROOT, b"f", 0o644, false, true).await.unwrap().ino;
    server.pause();
    let unpause = server.unpause_after(Duration::from_secs(8));
    let t0 = Instant::now();
    let r = fs.write(ino, 0, &pattern(MIB, 1)).await;
    let elapsed = t0.elapsed();
    unpause.join().unwrap();
    assert_eq!(r.unwrap_err().kind(), ErrorKind::SessionLost);
    assert!(
        elapsed < Duration::from_secs(15),
        "failed after {elapsed:?}"
    );
}

#[tokio::test]
async fn fsync_unadvertised_is_unsupported() {
    let server = TestServer::start_with_sftp_flags("-P fsync");
    let fs = mount(&server).await;
    let mut errors = fs.on_write_error();
    assert!(!fs.can_fsync());
    let ino = fs.create(ROOT, b"f", 0o644, false, true).await.unwrap().ino;
    fs.write(ino, 0, b"x").await.unwrap();
    let e = fs.fsync(ino).await.unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Unsupported);
    assert_eq!(
        errors.try_recv().unwrap(),
        (b"f".to_vec(), ErrorKind::Unsupported)
    );
    assert!(matches!(
        errors.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
}

#[tokio::test]
async fn fsync_refused_is_io_error() {
    let server = TestServer::start();
    let fs = mount(&server).await;
    let mut errors = fs.on_write_error();
    let ino = fs.lookup(ROOT, b"nullf").await.unwrap().ino;
    fs.write(ino, 0, b"x").await.unwrap();
    // fsync(2) on /dev/null: EINVAL, which sftp-server reports as a failure status.
    let e = fs.fsync(ino).await.unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Io);
    assert_eq!(
        errors.try_recv().unwrap(),
        (b"nullf".to_vec(), ErrorKind::Io)
    );
    assert!(matches!(
        errors.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
}

/// Pipelined chunks of a failed write may have landed: nothing cached may hide them.
#[tokio::test]
async fn failed_write_drops_stale_caches() {
    let server = TestServer::start();
    // 1.5 MiB left on the 64 MiB tmpfs, then 1 MiB of zeros in f: 0.5 MiB left.
    server.exec("head -c 65536000 /dev/zero > small/pad && head -c 1048576 /dev/zero > small/f");
    let fs = mount(&server).await;
    let small = fs.lookup(ROOT, b"small").await.unwrap().ino;
    let ino = fs.lookup(small, b"f").await.unwrap().ino;
    prime_prefetch(&fs, ino).await;
    let data = pattern(4 * MIB, 7);
    let e = fs.write(ino, 0, &data).await.unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Io);
    let size: u64 = server.exec("stat -c %s small/f").trim().parse().unwrap();
    assert!(
        size > MIB as u64,
        "no chunk landed past the old end ({size})"
    );
    assert_eq!(fs.getattr(ino).await.unwrap().size, size);
    let (d, _) = fs.read(ino, 512 * KIB, 512 * KIB as u32).await.unwrap();
    assert!(d == data[512 * KIB as usize..MIB], "stale prefetched bytes");
    let n = size as usize;
    let on_server = server.exec(&format!("head -c {n} small/f | sha256sum"));
    assert_eq!(
        on_server.split_whitespace().next().unwrap(),
        sha256(&data[..n])
    );
}

/// Fills the 64 MiB tmpfs mounted as the root; returns the failed write's error.
async fn fill_small(fs: &RemoteFs) -> engine::error::Error {
    let ino = fs.create(ROOT, b"f", 0o644, false, true).await.unwrap().ino;
    let mut at = 0;
    loop {
        assert!(at < 128 * MIB, "the 64 MiB tmpfs never filled up");
        match fs.write(ino, at as u64, &pattern(MIB, at as u64 + 1)).await {
            Ok(_) => at += MIB,
            Err(e) => break e,
        }
    }
}

async fn mount_small(server: &TestServer) -> Arc<RemoteFs> {
    let session = open_session(server).await;
    let root = session.resolve_root("/home/test/small").await.unwrap();
    RemoteFs::new(session, root, true, false)
}

#[tokio::test]
async fn disk_full_is_reported_as_disk_full() {
    let server = TestServer::start();
    let fs = mount_small(&server).await;
    let mut errors = fs.on_write_error();
    assert_eq!(fill_small(&fs).await.kind(), ErrorKind::DiskFull);
    assert_eq!(
        errors.try_recv().unwrap(),
        (b"f".to_vec(), ErrorKind::DiskFull)
    );
}

#[tokio::test]
async fn io_failure_without_statvfs_stays_io() {
    let server = TestServer::start_with_sftp_flags("-P statvfs");
    let fs = mount_small(&server).await;
    let mut errors = fs.on_write_error();
    assert_eq!(fill_small(&fs).await.kind(), ErrorKind::Io);
    assert_eq!(errors.try_recv().unwrap(), (b"f".to_vec(), ErrorKind::Io));
}
