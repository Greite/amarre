#[path = "../../engine/tests/support/mod.rs"]
mod support;

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdout, Command as Process, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use engine::error::ErrorKind;
use engine::profile::{Auth, MountTarget, Profile, Secret};
use engine::worker::protocol::{
    Command, Event, MountState, PromptAnswer, PromptKind, decode_event, encode,
};
use support::{PASSWORD, TestServer};
use tempfile::TempDir;
use uuid::Uuid;

struct Worker {
    child: Child,
    out: mpsc::Receiver<String>,
    home: TempDir,
    lines: String,
}

impl Worker {
    fn spawn(id: Uuid) -> Self {
        Self::spawn_mode("--test", id)
    }

    fn spawn_mode(mode: &str, id: Uuid) -> Self {
        let (mut worker, stdout) = Self::launch(mode, id);
        let stdout = BufReader::new(stdout);
        let (tx, out) = mpsc::channel();
        std::thread::spawn(move || {
            for line in stdout.lines() {
                if tx.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        worker.out = out;
        worker
    }

    fn launch(mode: &str, id: Uuid) -> (Self, ChildStdout) {
        let home = tempfile::tempdir().unwrap();
        let mut child = Process::new(env!("CARGO_BIN_EXE_amarre"))
            .args([mode, &id.to_string()])
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("XDG_DATA_HOME", home.path().join("data"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(std::fs::File::create(home.path().join("stderr")).unwrap())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        (
            Self {
                child,
                out: mpsc::channel().1,
                home,
                lines: String::new(),
            },
            stdout,
        )
    }

    fn send(&mut self, c: Command) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{}", encode(&c)).unwrap();
    }

    fn start(&mut self, profile: Profile, secret: Option<Secret>) {
        self.send(Command::Start { profile, secret });
    }

    fn next(&mut self) -> Event {
        let line = self
            .out
            .recv_timeout(Duration::from_secs(30))
            .unwrap_or_else(|e| panic!("worker stdout: {e}; {}", self.lines));
        self.lines.push_str(&line);
        self.lines.push('\n');
        decode_event(&line).unwrap()
    }

    fn state(&mut self) -> MountState {
        loop {
            match self.next() {
                Event::State { state } => return state,
                Event::Log { .. } | Event::WriteFailed { .. } => {}
                event => panic!("unexpected event: {event:?}"),
            }
        }
    }

    fn stderr(&self) -> String {
        std::fs::read_to_string(self.home.path().join("stderr")).unwrap_or_default()
    }

    fn host_key(&mut self) {
        assert_eq!(self.state(), MountState::Connecting);
        let Event::Prompt {
            id,
            kind: PromptKind::HostKey { previous: None, .. },
        } = self.next()
        else {
            panic!("expected host key prompt");
        };
        self.send(Command::PromptReply {
            id,
            answer: PromptAnswer::Accept,
        });
    }

    fn finish(&mut self, code: i32) {
        // Do not close stdin: a terminal state must exit even while the supervisor holds the pipe.
        loop {
            match self.out.recv_timeout(Duration::from_secs(30)) {
                Ok(line) => {
                    self.lines.push_str(&line);
                    self.lines.push('\n');
                    decode_event(&line).unwrap();
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(e) => panic!("worker did not exit: {e}; {}", self.lines),
            }
        }
        self.wait_exit(code, Duration::from_secs(5));
    }

    fn wait_exit(&mut self, code: i32, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert_eq!(status.code(), Some(code), "{}", self.lines);
                return;
            }
            assert!(
                Instant::now() < deadline,
                "worker did not exit: {}",
                self.lines
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if std::thread::panicking() {
            eprint!("worker stderr:\n{}", self.stderr());
        }
    }
}

fn password() -> Option<Secret> {
    Some(Secret::new(PASSWORD.into()))
}

#[test]
fn test_mode_happy_path() {
    let server = TestServer::start();
    let mut p = server.profile(Auth::Password);
    let mut w = Worker::spawn(p.id);
    let target = w.home.path().join("not-created");
    p.mount_point = MountTarget::Path(target.clone());
    w.start(p, password());
    w.host_key();
    assert_eq!(w.state(), MountState::Tested);
    w.finish(0);
    assert!(!target.exists());
}

#[test]
fn test_mode_missing_remote_path() {
    let server = TestServer::start();
    let mut p = server.profile(Auth::Password);
    p.remote_path = "/nope".into();
    let mut w = Worker::spawn(p.id);
    w.start(p, password());
    w.host_key();
    assert!(matches!(
        w.state(),
        MountState::Failed {
            error: ErrorKind::RemotePathMissing,
            ..
        }
    ));
    w.finish(1);
    let stderr = w.stderr();
    assert!(
        !stderr.contains("Error reading the log directory"),
        "{stderr}"
    );
}

#[test]
fn test_mode_file_is_not_a_root() {
    let server = TestServer::start();
    server.exec("touch file-root");
    let mut p = server.profile(Auth::Password);
    p.remote_path = "file-root".into();
    let mut w = Worker::spawn(p.id);
    w.start(p, password());
    w.host_key();
    assert!(matches!(
        w.state(),
        MountState::Failed {
            error: ErrorKind::RemotePathMissing,
            ..
        }
    ));
    w.finish(1);
}

#[test]
fn secret_never_on_argv_or_stdout() {
    let server = TestServer::start();
    let p = server.profile(Auth::Password);
    let id = p.id;
    let mut w = Worker::spawn(id);
    w.start(p, password());
    assert_eq!(w.state(), MountState::Connecting);
    // The worker is blocked on the host-key prompt, so ps observes a live process after Start.
    #[cfg(unix)]
    {
        let out = Process::new("ps")
            .args(["-o", "args=", "-p", &w.child.id().to_string()])
            .output()
            .unwrap();
        assert!(out.status.success());
        assert!(!out.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&out.stdout).contains(PASSWORD));
    }
    #[cfg(windows)]
    {
        let out = Process::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!(
                    "(Get-CimInstance Win32_Process -Filter 'ProcessId={}').CommandLine",
                    w.child.id()
                ),
            ])
            .output()
            .unwrap();
        assert!(out.status.success());
        assert!(!out.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&out.stdout).contains(PASSWORD));
    }
    let Event::Prompt {
        id: prompt,
        kind: PromptKind::HostKey { .. },
    } = w.next()
    else {
        panic!("expected host key prompt")
    };
    w.send(Command::PromptReply {
        id: prompt,
        answer: PromptAnswer::Accept,
    });
    assert_eq!(w.state(), MountState::Tested);
    w.finish(0);
    assert!(!w.lines.contains(PASSWORD));
    #[cfg(target_os = "macos")]
    let data = w.home.path().join("Library/Application Support");
    #[cfg(all(unix, not(target_os = "macos")))]
    let data = w.home.path().join("data");
    #[cfg(windows)]
    let data = dirs::data_dir().unwrap();
    let mut found = false;
    for entry in std::fs::read_dir(data.join("amarre/logs")).unwrap() {
        let path = entry.unwrap().path();
        if path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(&id.to_string())
        {
            found = true;
            assert!(!std::fs::read_to_string(path).unwrap().contains(PASSWORD));
        }
    }
    assert!(found, "worker log not found");
}

#[test]
fn password_prompt_round_trip() {
    let server = TestServer::start();
    let p = server.profile(Auth::Password);
    let mut w = Worker::spawn(p.id);
    w.start(p, None);
    w.host_key();
    let Event::Prompt {
        id,
        kind: PromptKind::Password,
    } = w.next()
    else {
        panic!("expected password prompt")
    };
    w.send(Command::PromptReply {
        id,
        answer: PromptAnswer::Secret {
            value: password().unwrap(),
        },
    });
    assert_eq!(w.state(), MountState::Tested);
    w.finish(0);
}

#[test]
fn mismatched_id_exits_2() {
    let mut w = Worker::spawn(Uuid::new_v4());
    // No server needed: the mismatch must be rejected before trying to connect.
    let p = Profile {
        id: Uuid::new_v4(),
        name: "test".into(),
        host: "localhost".into(),
        port: 22,
        user: "test".into(),
        remote_path: "/".into(),
        mount_point: MountTarget::Drive('Z'),
        auth: Auth::Password,
        auto_mount: false,
        hide_macos_metadata: false,
    };
    w.start(p, password());
    w.finish(2);
    assert!(w.lines.is_empty());
}

#[test]
fn garbage_first_line_exits_2() {
    let mut w = Worker::spawn(Uuid::new_v4());
    writeln!(w.child.stdin.as_mut().unwrap(), "not json").unwrap();
    w.finish(2);
    assert!(w.lines.is_empty());
}

#[test]
fn mount_preflight_before_connecting() {
    let id = Uuid::new_v4();
    let mut w = Worker::spawn_mode("--mount", id);
    let target = w.home.path().join("busy");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("keep"), "existing data").unwrap();
    let profile = Profile {
        id,
        name: "test".into(),
        host: "localhost".into(),
        port: 22,
        user: "test".into(),
        remote_path: "/".into(),
        mount_point: MountTarget::Path(target.clone()),
        auth: Auth::Password,
        auto_mount: false,
        hide_macos_metadata: false,
    };
    w.start(profile, password());
    #[cfg(any(target_os = "macos", windows))]
    assert!(matches!(
        w.state(),
        MountState::Failed {
            error: ErrorKind::MountPointBusy,
            ..
        }
    ));
    #[cfg(not(any(target_os = "macos", windows)))]
    assert_eq!(
        w.state(),
        MountState::Failed {
            error: ErrorKind::Unsupported,
            detail: "platform".into()
        }
    );
    w.finish(1);
    assert_eq!(
        std::fs::read_to_string(target.join("keep")).unwrap(),
        "existing data"
    );
}

#[test]
fn broken_stdout_when_prompting_exits_with_stdin_open() {
    let server = TestServer::start();
    let profile = server.profile(Auth::Password);
    let (mut w, stdout) = Worker::launch("--test", profile.id);
    server.pause();
    w.start(profile, password());
    let mut stdout = BufReader::new(stdout);
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    assert_eq!(
        decode_event(&line).unwrap(),
        Event::State {
            state: MountState::Connecting
        }
    );
    // Close the actual read end before the SSH server can deliver its host key.
    drop(stdout);
    server.unpause();
    w.wait_exit(0, Duration::from_secs(5));
}

#[test]
fn eof_cancels_test_while_connecting() {
    // Accept TCP but never send an SSH banner. No Docker or timeout-dependent server needed.
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let id = Uuid::new_v4();
    let profile = Profile {
        id,
        name: "test".into(),
        host: "127.0.0.1".into(),
        port: listener.local_addr().unwrap().port(),
        user: "test".into(),
        remote_path: "/".into(),
        mount_point: MountTarget::Drive('Z'),
        auth: Auth::Password,
        auto_mount: false,
        hide_macos_metadata: false,
    };
    let mut w = Worker::spawn(id);
    w.start(profile, password());
    assert_eq!(w.state(), MountState::Connecting);
    drop(w.child.stdin.take());
    assert_eq!(
        w.out.recv_timeout(Duration::from_secs(5)).unwrap(),
        encode(&Event::State {
            state: MountState::Unmounted
        })
    );
    w.finish(0);
}

#[test]
fn eof_cancels_pending_prompt() {
    let server = TestServer::start();
    let profile = server.profile(Auth::Password);
    let mut w = Worker::spawn(profile.id);
    w.start(profile, password());
    assert_eq!(w.state(), MountState::Connecting);
    assert!(matches!(
        w.next(),
        Event::Prompt {
            kind: PromptKind::HostKey { .. },
            ..
        }
    ));
    drop(w.child.stdin.take());
    assert_eq!(w.state(), MountState::Unmounted);
    w.finish(0);
}

#[cfg(target_os = "macos")]
struct MountGuard(std::path::PathBuf);

#[cfg(target_os = "macos")]
impl Drop for MountGuard {
    fn drop(&mut self) {
        if engine::mount::read_mount_table()
            .is_ok_and(|table| table.iter().any(|e| e.target == self.0))
        {
            let _ = Process::new("/sbin/umount")
                .args(["-f"])
                .arg(&self.0)
                .status();
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn mount_rechecks_target_after_prompt() {
    let server = TestServer::start();
    let mut profile = server.profile(Auth::Password);
    let mut w = Worker::spawn_mode("--mount", profile.id);
    let target = w.home.path().canonicalize().unwrap().join("mounted");
    let _guard = MountGuard(target.clone());
    profile.mount_point = MountTarget::Path(target.clone());
    w.start(profile, password());
    assert_eq!(w.state(), MountState::Connecting);
    let Event::Prompt {
        id,
        kind: PromptKind::HostKey { .. },
    } = w.next()
    else {
        panic!("expected host-key prompt")
    };
    std::fs::write(target.join("local-file"), "local data").unwrap();
    w.send(Command::PromptReply {
        id,
        answer: PromptAnswer::Accept,
    });
    assert!(matches!(
        w.state(),
        MountState::Failed {
            error: ErrorKind::MountPointBusy,
            ..
        }
    ));
    w.finish(1);
    assert_eq!(
        std::fs::read_to_string(target.join("local-file")).unwrap(),
        "local data"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn eof_forces_busy_unmount_within_grace() {
    let server = TestServer::start();
    server.exec("printf hello > file");
    let mut profile = server.profile(Auth::Password);
    let mut w = Worker::spawn_mode("--mount", profile.id);
    let target = w.home.path().canonicalize().unwrap().join("mounted");
    let _guard = MountGuard(target.clone());
    profile.mount_point = MountTarget::Path(target.clone());
    w.start(profile, password());
    w.host_key();
    assert!(matches!(w.state(), MountState::Mounted { .. }));
    let file = std::fs::File::open(target.join("file")).unwrap();
    w.send(Command::Unmount { force: false });
    let start = Instant::now();
    drop(w.child.stdin.take());
    let deadline = start + engine::config::UNMOUNT_GRACE + Duration::from_secs(5);
    loop {
        let line = w
            .out
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        match decode_event(&line).unwrap() {
            Event::Log { .. } => (),
            // `umount` can fail on the open file before EOF reaches the worker.
            Event::UnmountFailed {
                error: ErrorKind::MountPointBusy,
                ..
            } => (),
            Event::State {
                state: MountState::Unmounted,
            } => break,
            other => panic!("unexpected event: {other:?}"),
        }
    }
    assert!(
        start.elapsed() >= engine::config::UNMOUNT_GRACE.saturating_sub(Duration::from_secs(1))
    );
    // Keep the file open through the grace deadline; clean unmount cannot succeed.
    assert!(
        !engine::mount::read_mount_table()
            .unwrap()
            .iter()
            .any(|e| e.target == target)
    );
    drop(file);
    w.finish(0);
}
#[cfg(target_os = "macos")]
#[test]
fn busy_unmount_then_eof() {
    use engine::mount::read_mount_table;
    use engine::worker::protocol::LogLevel;
    use std::io::Read;

    let server = TestServer::start();
    server.exec("printf hello > file");
    let mut profile = server.profile(Auth::Password);
    let mut w = Worker::spawn_mode("--mount", profile.id);
    let target = w.home.path().canonicalize().unwrap().join("mounted");
    let _guard = MountGuard(target.clone());
    profile.mount_point = MountTarget::Path(target.clone());
    w.start(profile, password());
    w.host_key();
    assert_eq!(
        w.state(),
        MountState::Mounted {
            path: target.to_string_lossy().into_owned(),
            read_only: false
        }
    );
    let mut file = std::fs::File::open(target.join("file")).unwrap();
    w.send(Command::Unmount { force: false });
    assert!(
        matches!(w.next(), Event::Log { level: LogLevel::Warn, msg } if msg.contains("mount point busy"))
    );
    // Non-terminal: the next event is the failure itself, never a State.
    assert!(matches!(
        w.next(),
        Event::UnmountFailed {
            error: ErrorKind::MountPointBusy,
            ..
        }
    ));
    let mut contents = String::new();
    file.read_to_string(&mut contents).unwrap();
    assert_eq!(contents, "hello");
    // Keep the file open: only a forced unmount can detach the volume now.
    w.send(Command::Unmount { force: true });
    assert_eq!(w.state(), MountState::Unmounted);
    drop(file);
    drop(w.child.stdin.take());
    w.finish(0);
    assert!(
        !read_mount_table()
            .unwrap()
            .iter()
            .any(|e| e.target == target)
    );
}
