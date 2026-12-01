mod support;

use std::sync::Arc;
use std::time::Instant;

use engine::config::{DEFAULT_IO_CHUNK, MAX_READ_LEN};
use engine::error::{Error, ErrorKind};
use engine::profile::{Auth, Secret};
use engine::ssh::{ConnectOptions, Session, SessionConfig, connect};
use russh_sftp::protocol::{FileAttributes, OpenFlags};
use support::{AutoPrompter, PASSWORD, TestServer};
use tempfile::TempDir;

async fn open(server: &TestServer) -> Arc<Session> {
    let dir = TempDir::new().unwrap();
    let opts = ConnectOptions {
        known_hosts: dir.path().join("known_hosts"),
        ..ConnectOptions::default_paths()
    };
    let prompter = AutoPrompter::new(true, None);
    let (handle, _) = connect(
        &server.profile(Auth::Password),
        Some(Secret::new(PASSWORD.into())),
        &opts,
        &prompter,
    )
    .await
    .unwrap();
    Session::open(
        handle,
        SessionConfig::default(),
        Box::new(|| Box::pin(async { Err(Error::SessionLost) })),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn opens_meta_and_three_data_channels() {
    let server = TestServer::start();
    let s = open(&server).await;
    let ch = s.channels().await.unwrap();
    assert_eq!(ch.data.len(), 3);
    assert!(ch.ext.posix_rename && ch.ext.fsync);
    assert!(ch.ext.statvfs);
    assert!(ch.ext.read_len > DEFAULT_IO_CHUNK && ch.ext.write_len > DEFAULT_IO_CHUNK);
    assert!(ch.ext.read_len <= MAX_READ_LEN);
    assert_eq!(s.generation(), 0);
}

#[tokio::test]
async fn meta_not_blocked_by_bulk_read() {
    let server = TestServer::start();
    server.exec("dd if=/dev/urandom of=/home/test/big bs=1M count=256 2>/dev/null");
    let s = open(&server).await;
    let ch = s.channels().await.unwrap();
    let len = ch.ext.read_len;
    let h = ch.data[0]
        .open("/home/test/big", OpenFlags::READ, FileAttributes::empty())
        .await
        .unwrap()
        .handle;
    let mut reads = tokio::task::JoinSet::new();
    for i in 0..64u64 {
        let (ch, h) = (ch.clone(), h.clone());
        reads.spawn(async move {
            ch.data[0].read(h, i * u64::from(len), len).await.unwrap();
            Instant::now()
        });
    }
    // Let the reads get on the wire first.
    tokio::task::yield_now().await;
    ch.meta.stat("/home/test").await.unwrap();
    let stat_done = Instant::now();
    let last_read = reads.join_all().await.into_iter().max().unwrap();
    assert!(stat_done < last_read, "stat waited behind the bulk reads");
}

#[tokio::test]
async fn remote_path_resolution() {
    let server = TestServer::start();
    let s = open(&server).await;
    assert_eq!(s.resolve_root("").await.unwrap(), b"/home/test");
    assert_eq!(s.resolve_root("~").await.unwrap(), b"/home/test");
    assert_eq!(
        s.resolve_root("~/small").await.unwrap(),
        b"/home/test/small"
    );
    assert_eq!(s.resolve_root("small").await.unwrap(), b"/home/test/small");
    assert_eq!(
        s.resolve_root("/nope").await.unwrap_err().kind(),
        ErrorKind::RemotePathMissing
    );
    assert_eq!(
        s.resolve_root("/nope/deeper").await.unwrap_err().kind(),
        ErrorKind::RemotePathMissing
    );
}
