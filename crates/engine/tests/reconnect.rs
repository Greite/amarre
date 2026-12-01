mod support;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use engine::config::SessionConfig;
use engine::error::ErrorKind;
use engine::fs::RemoteFs;
use engine::fs::inodes::ROOT;
use engine::ssh::{Session, SessionState, TransportConfig};
use support::{TestServer, open_reconnecting};

/// Keepalive 1 s: a frozen server is cut after about 4 s. About 12 s of attempts, enough to
/// cover a container restart.
async fn mount(server: &TestServer) -> (Arc<Session>, Arc<RemoteFs>) {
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
    let session = open_reconnecting(server, transport, cfg).await;
    let root = session.resolve_root("/home/test").await.unwrap();
    (session.clone(), RemoteFs::new(session, root, false))
}

/// Every state the session goes through from now on.
fn record(session: &Session) -> Arc<Mutex<Vec<SessionState>>> {
    let mut rx = session.state();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let out = seen.clone();
    tokio::spawn(async move {
        while rx.changed().await.is_ok() {
            let state = *rx.borrow_and_update();
            out.lock().unwrap().push(state);
        }
    });
    seen
}

/// Ends the SSH connection of `test` server-side; sshd keeps listening. The sole command: sh
/// then execs pkill, which spares itself, where a compound command's sh would match too.
fn kill_session(server: &TestServer) {
    server.exec("pkill -f 'sshd-session: test@'");
}

#[tokio::test]
async fn restart_is_transparent_for_reads() {
    let server = TestServer::start();
    server.exec("printf hello > f");
    let (session, fs) = mount(&server).await;
    let seen = record(&session);
    let ino = fs.lookup(ROOT, b"f").await.unwrap().ino;
    assert_eq!(fs.read(ino, 0, 64).await.unwrap().0, b"hello");
    server.restart();
    assert_eq!(fs.read(ino, 0, 64).await.unwrap().0, b"hello");
    assert!(session.generation() > 0);
    assert_eq!(
        *seen.lock().unwrap(),
        [SessionState::Reconnecting { attempt: 1 }, SessionState::Up]
    );
}

#[tokio::test]
async fn pause_shorter_than_window_recovers() {
    let server = TestServer::start();
    let (_session, fs) = mount(&server).await;
    server.pause();
    let unpause = server.unpause_after(Duration::from_secs(5));
    // Nothing cached yet: the request waits on the frozen server.
    let r = fs.getattr(ROOT).await;
    unpause.join().unwrap();
    r.unwrap();
}

#[tokio::test]
async fn non_idempotent_ops_fail_instead_of_retrying() {
    let server = TestServer::start();
    server.exec("printf x > a");
    let (_session, fs) = mount(&server).await;
    fs.lookup(ROOT, b"a").await.unwrap();
    server.pause();
    let sent = fs.request_count();
    let t0 = Instant::now();
    let r = fs.rename(ROOT, b"a", ROOT, b"b").await;
    let (requests, elapsed) = (fs.request_count() - sent, t0.elapsed());
    server.unpause();
    assert_eq!(r.unwrap_err().kind(), ErrorKind::SessionLost);
    assert_eq!(requests, 1, "the rename was sent again");
    assert!(
        elapsed < Duration::from_secs(15),
        "failed after {elapsed:?}"
    );
}

#[tokio::test]
async fn dead_after_max_attempts() {
    let server = TestServer::start();
    let (session, fs) = mount(&server).await;
    let seen = record(&session);
    server.stop();
    // Never cached: meets the lost session, then waits for the reconnection to give up.
    assert_eq!(
        fs.statfs().await.unwrap_err().kind(),
        ErrorKind::SessionLost
    );
    assert_eq!(
        *session.state().borrow(),
        SessionState::Dead(ErrorKind::SessionLost)
    );
    let attempts: Vec<u32> = seen
        .lock()
        .unwrap()
        .iter()
        .filter_map(|s| match s {
            SessionState::Reconnecting { attempt } => Some(*attempt),
            _ => None,
        })
        .collect();
    assert_eq!(attempts, (1..=8).collect::<Vec<_>>());
    assert_eq!(
        session.channels().await.err().map(|e| e.kind()),
        Some(ErrorKind::SessionLost)
    );
}

/// `f` holds "AAAA"; "BBBB" is written and acknowledged, then the server loses its page
/// cache (as in a restart) and the connection drops.
async fn lost_cache(
    server: &TestServer,
) -> (
    Arc<Session>,
    Arc<RemoteFs>,
    u64,
    tokio::sync::broadcast::Receiver<(Vec<u8>, ErrorKind)>,
) {
    server.exec("printf AAAA > f");
    let (session, fs) = mount(server).await;
    let errors = fs.on_write_error();
    let ino = fs.lookup(ROOT, b"f").await.unwrap().ino;
    fs.write(ino, 0, b"BBBB").await.unwrap();
    server.exec("printf AAAA > f");
    kill_session(server);
    (session, fs, ino, errors)
}

/// Review Focus 7: without the continuity rule the fsync would succeed on "AAAA".
#[tokio::test]
async fn fsync_refuses_after_reconnect_with_lost_cache() {
    let server = TestServer::start();
    let (session, fs, ino, mut errors) = lost_cache(&server).await;
    // Nothing has reconnected yet: the fsync itself goes through the reconnection.
    assert_eq!(session.generation(), 0);
    assert_eq!(fs.fsync(ino).await.unwrap_err().kind(), ErrorKind::Io);
    assert!(session.generation() > 0);
    assert_eq!(errors.try_recv().unwrap(), (b"f".to_vec(), ErrorKind::Io));
}

#[tokio::test]
async fn continuity_error_is_reported_once() {
    let server = TestServer::start();
    let (_session, fs, ino, _errors) = lost_cache(&server).await;
    assert_eq!(fs.fsync(ino).await.unwrap_err().kind(), ErrorKind::Io);
    fs.fsync(ino).await.unwrap();
}

#[tokio::test]
async fn fsync_after_reconnect_without_pending_writes_is_ok() {
    let server = TestServer::start();
    let (session, fs) = mount(&server).await;
    let mut errors = fs.on_write_error();
    let ino = fs.create(ROOT, b"f", 0o644, false, true).await.unwrap().ino;
    fs.write(ino, 0, b"data").await.unwrap();
    fs.fsync(ino).await.unwrap();
    kill_session(&server);
    fs.fsync(ino).await.unwrap();
    assert!(session.generation() > 0);
    assert!(errors.try_recv().is_err());
}

#[tokio::test]
async fn writes_after_reconnect_sync_normally() {
    let server = TestServer::start();
    let (session, fs) = mount(&server).await;
    let ino = fs.create(ROOT, b"f", 0o644, false, true).await.unwrap().ino;
    fs.write(ino, 0, b"one").await.unwrap();
    fs.fsync(ino).await.unwrap();
    kill_session(&server);
    // Never cached: brings the reconnection about.
    fs.statfs().await.unwrap();
    assert!(session.generation() > 0);
    fs.write(ino, 3, b"two").await.unwrap();
    fs.fsync(ino).await.unwrap();
    assert_eq!(server.exec("cat f"), "onetwo");
}

/// A write cut by the connection's loss and replayed on the new session raises no alarm, but
/// keeps the generation of its first attempt: the fsync then reports the possible loss, once.
#[tokio::test]
async fn replayed_write_succeeds_then_fsync_reports_once() {
    let server = TestServer::start();
    let (session, fs) = mount(&server).await;
    let mut errors = fs.on_write_error();
    let ino = fs.create(ROOT, b"f", 0o644, false, true).await.unwrap().ino;
    fs.write(ino, 0, b"one").await.unwrap();
    fs.fsync(ino).await.unwrap();
    // Frozen rather than killed: the write certainly goes to the first session, cut by the
    // keepalive, before its replay on the next one.
    server.pause();
    let unpause = server.unpause_after(Duration::from_secs(5));
    let written = fs.write(ino, 3, b"two").await;
    unpause.join().unwrap();
    written.unwrap();
    assert!(session.generation() > 0);
    assert!(errors.try_recv().is_err());
    assert_eq!(fs.fsync(ino).await.unwrap_err().kind(), ErrorKind::Io);
    assert_eq!(errors.try_recv().unwrap(), (b"f".to_vec(), ErrorKind::Io));
    assert!(errors.try_recv().is_err());
}
