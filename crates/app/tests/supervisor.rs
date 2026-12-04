#[path = "../../engine/tests/support/mod.rs"]
mod support;

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use amarre::supervisor::{Effect, Key, QUIT_GRACE, Run, Supervisor, WorkerMsg};
use amarre::vault::{Identity, Slot};
use engine::error::ErrorKind;
use engine::profile::{Auth, MountTarget, Profile, Secret};
use engine::worker::protocol::{Event, MountState, PromptAnswer, PromptKind};
use futures::StreamExt;
use futures::channel::mpsc::UnboundedReceiver;
use support::{PASSWORD, TestServer};
use tempfile::TempDir;
use uuid::Uuid;

const TIMEOUT: Duration = Duration::from_secs(30);

/// Blocking view of the supervisor channel.
fn blocking(mut rx: UnboundedReceiver<(Key, WorkerMsg)>) -> mpsc::Receiver<(Key, WorkerMsg)> {
    let (tx, out) = mpsc::channel();
    std::thread::spawn(move || {
        futures::executor::block_on(async {
            while let Some(msg) = rx.next().await {
                if tx.send(msg).is_err() {
                    break;
                }
            }
        })
    });
    out
}

struct Harness {
    sup: Supervisor,
    rx: mpsc::Receiver<(Key, WorkerMsg)>,
    _home: TempDir,
}

impl Harness {
    fn new() -> Self {
        Self::with_exe(PathBuf::from(env!("CARGO_BIN_EXE_amarre")))
    }

    fn with_exe(exe: PathBuf) -> Self {
        let home = tempfile::tempdir().unwrap();
        let (mut sup, rx) = Supervisor::new(exe);
        // Neither the real known_hosts nor the real data folder is touched.
        sup.env("HOME", home.path());
        sup.env("USERPROFILE", home.path());
        sup.env("XDG_DATA_HOME", home.path().join("data"));
        Self {
            sup,
            rx: blocking(rx),
            _home: home,
        }
    }

    /// Next non-Log message, applied: `None` for `Exited`.
    fn next(&mut self, key: Key) -> (Option<Event>, Vec<Effect>) {
        loop {
            let (k, msg) = self.rx.recv_timeout(TIMEOUT).expect("supervisor channel");
            assert_eq!(k, key);
            let event = match &msg {
                WorkerMsg::Event(Event::Log { .. }) => None,
                WorkerMsg::Event(e) => Some(Some(e.clone())),
                WorkerMsg::Exited => Some(None),
            };
            let effects = self.sup.apply(key, msg);
            if let Some(event) = event {
                return (event, effects);
            }
        }
    }

    fn state(&mut self, key: Key) -> (MountState, Vec<Effect>) {
        match self.next(key) {
            (Some(Event::State { state }), effects) => (state, effects),
            other => panic!("expected a state: {other:?}"),
        }
    }

    fn prompt(&mut self, key: Key) -> (u32, PromptKind) {
        match self.next(key) {
            (Some(Event::Prompt { id, kind }), effects) => {
                assert!(
                    matches!(effects.as_slice(), [Effect::Prompt { prompt, .. }] if *prompt == id)
                );
                (id, kind)
            }
            other => panic!("expected a prompt: {other:?}"),
        }
    }

    /// Connecting, then the host-key prompt, accepted.
    fn accept_host_key(&mut self, key: Key) {
        assert_eq!(self.state(key), (MountState::Connecting, vec![]));
        let (id, kind) = self.prompt(key);
        assert!(matches!(kind, PromptKind::HostKey { .. }));
        self.sup.reply(key, id, PromptAnswer::Accept, false);
    }

    fn exited(&mut self, key: Key) -> Vec<Effect> {
        match self.next(key) {
            (None, effects) => effects,
            other => panic!("expected Exited: {other:?}"),
        }
    }
}

fn profile(port: u16) -> Profile {
    Profile {
        id: Uuid::new_v4(),
        name: "test".into(),
        host: "127.0.0.1".into(),
        port,
        user: "test".into(),
        remote_path: "/".into(),
        mount_point: MountTarget::Drive('Z'),
        auth: Auth::Password,
        auto_mount: false,
        hide_macos_metadata: false,
    }
}

fn test_key(p: &Profile) -> Key {
    Key {
        id: p.id,
        run: Run::Test,
    }
}

#[test]
fn unreachable_host_fails() {
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let p = profile(port);
    let key = test_key(&p);
    let mut h = Harness::new();
    h.sup.start(Run::Test, &p, None).unwrap();
    assert_eq!(h.state(key), (MountState::Connecting, vec![]));
    let (state, effects) = h.state(key);
    assert!(matches!(
        state,
        MountState::Failed {
            error: ErrorKind::Unreachable,
            ..
        }
    ));
    assert_eq!(
        effects,
        [Effect::Tested {
            id: p.id,
            result: Err(ErrorKind::Unreachable)
        }]
    );
    assert_eq!(h.exited(key), [Effect::PromptsClosed { key }]);
    assert!(!h.sup.is_running(key));
}

#[test]
fn shutdown_ends_connecting_worker() {
    // Accepts TCP, never sends an SSH banner: the worker stays Connecting.
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let p = profile(listener.local_addr().unwrap().port());
    let key = test_key(&p);
    let mut h = Harness::new();
    h.sup.start(Run::Test, &p, None).unwrap();
    assert_eq!(h.state(key), (MountState::Connecting, vec![]));
    let start = Instant::now();
    h.sup.shutdown().wait(QUIT_GRACE);
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
    // The run stays readable until its reader thread reports the closed stdout.
    assert!(h.sup.is_running(key));
    // A dead process closes its stdout: the reader thread sends `Exited`.
    while h.next(key).0.is_some() {}
    assert!(!h.sup.is_running(key));
}

#[cfg(unix)]
#[test]
fn unread_events_never_block_worker() {
    use std::os::unix::fs::PermissionsExt;

    const LINES: usize = 200_000;
    let dir = tempfile::tempdir().unwrap();
    let done = dir.path().join("done");
    let exe = dir.path().join("worker.sh");
    std::fs::write(
        &exe,
        format!(
            "#!/bin/sh\nyes '{{\"type\":\"log\",\"level\":\"info\",\"msg\":\"x\"}}' | head -n {LINES}\n: > '{}'\n",
            done.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (mut sup, rx) = Supervisor::new(exe);
    let p = profile(22);
    let key = test_key(&p);
    sup.start(Run::Test, &p, None).unwrap();
    // The channel is not read until the worker has written everything.
    let deadline = Instant::now() + TIMEOUT;
    while !done.exists() {
        assert!(Instant::now() < deadline, "worker blocked on its stdout");
        std::thread::sleep(Duration::from_millis(50));
    }
    let rx = blocking(rx);
    let mut logs = 0;
    loop {
        match rx.recv_timeout(TIMEOUT).expect("supervisor channel") {
            (k, WorkerMsg::Event(Event::Log { .. })) if k == key => logs += 1,
            (k, WorkerMsg::Exited) if k == key => break,
            _ => panic!("unexpected message"),
        }
    }
    assert_eq!(logs, LINES);
    sup.apply(key, WorkerMsg::Exited);
}

#[test]
fn remembered_only_after_success() {
    let server = TestServer::start();
    let p = server.profile(Auth::Password);
    let key = test_key(&p);
    let mut h = Harness::new();
    h.sup.start(Run::Test, &p, None).unwrap();
    h.accept_host_key(key);
    let (id, kind) = h.prompt(key);
    assert_eq!(kind, PromptKind::Password);
    let secret = Secret::new(PASSWORD.into());
    h.sup.reply(
        key,
        id,
        PromptAnswer::Secret {
            value: secret.clone(),
        },
        true,
    );
    let (state, effects) = h.state(key);
    assert_eq!(state, MountState::Tested);
    assert_eq!(
        effects,
        [
            Effect::Tested {
                id: p.id,
                result: Ok(())
            },
            Effect::StoreSecret {
                id: p.id,
                identity: Identity::of(&p),
                slot: Slot::Password,
                secret
            }
        ]
    );
    assert_eq!(h.exited(key), [Effect::PromptsClosed { key }]);
}

#[test]
fn stale_vault_secret_is_forgotten() {
    let server = TestServer::start();
    let p = server.profile(Auth::Password);
    let key = test_key(&p);
    let mut h = Harness::new();
    h.sup
        .start(Run::Test, &p, Some(Secret::new("wrong".into())))
        .unwrap();
    h.accept_host_key(key);
    let (state, effects) = h.state(key);
    assert!(matches!(
        state,
        MountState::Failed {
            error: ErrorKind::AuthRejected,
            ..
        }
    ));
    assert_eq!(
        effects,
        [
            Effect::Tested {
                id: p.id,
                result: Err(ErrorKind::AuthRejected)
            },
            Effect::ForgetSecret {
                id: p.id,
                identity: Identity::of(&p)
            }
        ]
    );
    assert_eq!(h.exited(key), [Effect::PromptsClosed { key }]);
}
