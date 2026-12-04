#![allow(dead_code)]

use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use engine::error::Error;
use engine::profile::{Auth, MountTarget, Profile, Secret};
use engine::ssh::{
    ConnectOptions, Prompter, Reconnector, SecretKind, Session, SessionConfig, TransportConfig,
    connect, reconnect,
};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/tests/fixtures");
const IMAGE: &str = "amarre-test-sshd";
pub const PASSWORD: &str = "amarre-bench-7f3kq9";

pub fn fixture_key(name: &str) -> PathBuf {
    PathBuf::from(FIXTURES).join("sshd").join(name)
}

/// Copy of a fixture private key with mode 0600, as `ssh-add` demands. `NamedTempFile` creates
/// the file 0600; writing into it keeps that mode (`fs::copy` would copy the checkout's 0644).
pub fn private_key_copy(name: &str) -> tempfile::TempPath {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), std::fs::read(fixture_key(name)).unwrap()).unwrap();
    file.into_temp_path()
}

fn docker(args: &[&str]) -> std::result::Result<String, String> {
    let out = Command::new("docker").args(args).output().unwrap();
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

static IMAGE_BUILT: LazyLock<()> = LazyLock::new(|| {
    let dir = fixture_key("");
    docker(&["build", "-q", "-t", IMAGE, dir.to_str().unwrap()]).expect("docker build");
});

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

pub struct TestServer {
    pub port: u16,
    container: String,
}

impl TestServer {
    pub fn start() -> TestServer {
        Self::start_cmd(&[])
    }

    pub fn start_with_alt_host_key() -> TestServer {
        Self::start_cmd(&[
            "/usr/sbin/sshd",
            "-D",
            "-e",
            "-h",
            "/etc/ssh/ssh_host_ed25519_key_alt",
        ])
    }

    /// sshd whose sftp-server runs with extra `flags` (e.g. `-P <request>` to deny one).
    pub fn start_with_sftp_flags(flags: &str) -> TestServer {
        let subsystem = format!("Subsystem=sftp /usr/lib/ssh/sftp-server {flags}");
        Self::start_cmd(&[
            "/usr/sbin/sshd",
            "-D",
            "-e",
            "-h",
            "/etc/ssh/ssh_host_ed25519_key",
            "-o",
            &subsystem,
        ])
    }

    fn start_cmd(cmd: &[&str]) -> TestServer {
        LazyLock::force(&IMAGE_BUILT);
        let mut last_err = String::new();
        // A second try covers the rare race where another process grabs the reserved port.
        for _ in 0..2 {
            let port = free_port();
            let publish = format!("127.0.0.1:{port}:22");
            let mut args = vec![
                "run",
                "-d",
                "-p",
                &publish,
                "--tmpfs",
                "/home/test/small:size=64m,uid=1000,gid=1000,mode=0755",
                IMAGE,
            ];
            args.extend_from_slice(cmd);
            match docker(&args) {
                Ok(id) => {
                    let server = TestServer {
                        port,
                        container: id.trim().to_owned(),
                    };
                    server.wait_banner();
                    return server;
                }
                Err(e) => last_err = e,
            }
        }
        panic!("docker run failed twice: {last_err}");
    }

    /// Waits for `SSH-2.0`: docker's port proxy accepts connections before sshd listens.
    fn wait_banner(&self) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            if let Ok(mut s) = TcpStream::connect(("127.0.0.1", self.port)) {
                s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut buf = [0u8; 7];
                if s.read_exact(&mut buf).is_ok() && &buf == b"SSH-2.0" {
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("sshd on port {} never sent its banner", self.port);
    }

    pub fn profile(&self, auth: Auth) -> Profile {
        Profile {
            id: uuid::Uuid::new_v4(),
            name: "bench".into(),
            host: "127.0.0.1".into(),
            port: self.port,
            user: "test".into(),
            remote_path: "/home/test".into(),
            mount_point: MountTarget::Path(std::env::temp_dir().join("amarre-bench-mnt")),
            auth,
            auto_mount: false,
            hide_macos_metadata: false,
        }
    }

    /// Runs `cmd` as `test` in `/home/test`; returns stdout.
    pub fn exec(&self, cmd: &str) -> String {
        self.exec_as("test", cmd)
    }

    /// As root: OpenSSH makes its processes non-dumpable, so only root reads their `/proc/<pid>/fd`.
    pub fn exec_root(&self, cmd: &str) -> String {
        self.exec_as("root", cmd)
    }

    fn exec_as(&self, user: &str, cmd: &str) -> String {
        docker(&[
            "exec",
            "-u",
            user,
            "-w",
            "/home/test",
            &self.container,
            "sh",
            "-c",
            cmd,
        ])
        .unwrap_or_else(|e| panic!("exec {cmd:?}: {e}"))
    }

    pub fn pause(&self) {
        docker(&["pause", &self.container]).unwrap();
    }

    pub fn unpause(&self) {
        docker(&["unpause", &self.container]).unwrap();
    }

    /// Unpauses the container from another thread after `delay`, without blocking the runtime.
    pub fn unpause_after(&self, delay: Duration) -> std::thread::JoinHandle<()> {
        let id = self.container.clone();
        std::thread::spawn(move || {
            std::thread::sleep(delay);
            docker(&["unpause", &id]).unwrap();
        })
    }

    pub fn restart(&self) {
        docker(&["restart", &self.container]).unwrap();
        self.wait_banner();
    }

    pub fn stop(&self) {
        docker(&["stop", &self.container]).unwrap();
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        let _ = docker(&["rm", "-f", &self.container]);
    }
}

/// Password-authenticated `Session` on `server`, with a reconnector that always fails.
pub async fn open_session(server: &TestServer) -> Arc<Session> {
    open_session_with(server, TransportConfig::default(), SessionConfig::default()).await
}

pub async fn open_session_with(
    server: &TestServer,
    transport: TransportConfig,
    cfg: SessionConfig,
) -> Arc<Session> {
    open(server, transport, cfg, false).await
}

/// `open_session_with`, with a reconnector that logs in to `server` again.
pub async fn open_reconnecting(
    server: &TestServer,
    transport: TransportConfig,
    cfg: SessionConfig,
) -> Arc<Session> {
    open(server, transport, cfg, true).await
}

async fn open(
    server: &TestServer,
    transport: TransportConfig,
    cfg: SessionConfig,
    reconnecting: bool,
) -> Arc<Session> {
    let dir = tempfile::TempDir::new().unwrap();
    let opts = ConnectOptions {
        known_hosts: dir.path().join("known_hosts"),
        transport,
        ..ConnectOptions::default_paths()
    };
    let profile = server.profile(Auth::Password);
    let prompter = AutoPrompter::new(true, None);
    let (handle, creds) = connect(
        &profile,
        Some(Secret::new(PASSWORD.into())),
        &opts,
        &prompter,
    )
    .await
    .unwrap();
    let reconnector: Reconnector = if reconnecting {
        Box::new(move || {
            // The known_hosts file lives as long as the reconnector.
            let _ = &dir;
            let (p, c, o) = (profile.clone(), creds.clone(), opts.clone());
            Box::pin(async move { reconnect(&p, &c, &o).await })
        })
    } else {
        Box::new(|| Box::pin(async { Err(Error::SessionLost) }))
    };
    Session::open(handle, cfg, reconnector).await.unwrap()
}

/// Answers prompts with fixed values and records every call.
pub struct AutoPrompter {
    pub accept_host: bool,
    pub secret: Option<&'static str>,
    /// `(fingerprint, previous)` of each `confirm_host_key` call.
    pub host_prompts: Mutex<Vec<(String, Option<String>)>>,
    pub secret_prompts: Mutex<Vec<SecretKind>>,
}

impl AutoPrompter {
    pub fn new(accept_host: bool, secret: Option<&'static str>) -> Self {
        Self {
            accept_host,
            secret,
            host_prompts: Mutex::default(),
            secret_prompts: Mutex::default(),
        }
    }

    pub fn host_calls(&self) -> usize {
        self.host_prompts.lock().unwrap().len()
    }

    pub fn secret_calls(&self) -> usize {
        self.secret_prompts.lock().unwrap().len()
    }
}

impl Prompter for AutoPrompter {
    async fn confirm_host_key(
        &self,
        _host: &str,
        fingerprint: &str,
        previous: Option<&str>,
    ) -> bool {
        self.host_prompts
            .lock()
            .unwrap()
            .push((fingerprint.to_owned(), previous.map(str::to_owned)));
        self.accept_host
    }

    async fn ask_secret(&self, kind: SecretKind) -> Option<Secret> {
        self.secret_prompts.lock().unwrap().push(kind);
        self.secret.map(|s| Secret::new(s.to_owned()))
    }
}

pub const KIB: u64 = 1024;

/// Four sequential 128 KiB reads from offset 0, then a pause: the inode's read-ahead buffer
/// then holds bytes from 384 KiB to past 768 KiB, fetched before the pause.
pub async fn prime_prefetch(fs: &Arc<engine::fs::RemoteFs>, ino: u64) {
    for i in 0..4 {
        fs.read(ino, i * 128 * KIB, 128 * KIB as u32).await.unwrap();
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
}
