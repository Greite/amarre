mod support;

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use engine::error::{Error, ErrorKind};
use engine::profile::{Auth, Secret};
use engine::ssh::{ConnectOptions, Prompter, SecretKind, connect, reconnect};
use russh::keys::{HashAlg, PublicKey};
use support::{AutoPrompter, PASSWORD, TestServer, fixture_key, private_key_copy};
use tempfile::TempDir;

/// Options with a fresh, empty `known_hosts` in `dir`.
fn opts(dir: &TempDir) -> ConnectOptions {
    ConnectOptions {
        known_hosts: dir.path().join("known_hosts"),
        ..ConnectOptions::default_paths()
    }
}

fn fingerprint(pub_file: &str) -> String {
    PublicKey::read_openssh_file(fixture_key(pub_file))
        .unwrap()
        .fingerprint(HashAlg::Sha256)
        .to_string()
}

fn pub_key_line(pub_file: &str) -> String {
    std::fs::read_to_string(fixture_key(pub_file)).unwrap()
}

/// Accepts the bench host key once, so later connects do not prompt.
fn trusted(server: &TestServer, dir: &TempDir) -> ConnectOptions {
    let opts = opts(dir);
    seed_principal_for(server, &opts.known_hosts);
    opts
}

/// `known_hosts` claiming the alt server presents the principal key.
fn seed_principal_for(server: &TestServer, path: &Path) {
    std::fs::write(
        path,
        format!(
            "[127.0.0.1]:{} {}",
            server.port,
            pub_key_line("ssh_host_ed25519_key.pub")
        ),
    )
    .unwrap();
}

#[tokio::test]
async fn password_auth() {
    let server = TestServer::start();
    let dir = TempDir::new().unwrap();
    let opts = trusted(&server, &dir);
    let prompter = AutoPrompter::new(true, None);
    let p = server.profile(Auth::Password);
    connect(&p, Some(Secret::new(PASSWORD.into())), &opts, &prompter)
        .await
        .unwrap();
    assert_eq!(prompter.secret_calls(), 0);
}

#[tokio::test]
async fn password_prompted_when_missing() {
    let server = TestServer::start();
    let dir = TempDir::new().unwrap();
    let opts = trusted(&server, &dir);
    let prompter = AutoPrompter::new(true, Some(PASSWORD));
    connect(&server.profile(Auth::Password), None, &opts, &prompter)
        .await
        .unwrap();
    assert_eq!(
        *prompter.secret_prompts.lock().unwrap(),
        vec![SecretKind::Password]
    );
}

#[tokio::test]
async fn key_auth_plain() {
    let server = TestServer::start();
    let dir = TempDir::new().unwrap();
    let opts = trusted(&server, &dir);
    let prompter = AutoPrompter::new(true, None);
    let auth = Auth::Key {
        path: fixture_key("id_ed25519"),
    };
    connect(&server.profile(auth), None, &opts, &prompter)
        .await
        .unwrap();
    assert_eq!(prompter.secret_calls(), 0);
}

#[tokio::test]
async fn key_auth_encrypted_prompts_passphrase() {
    let server = TestServer::start();
    let dir = TempDir::new().unwrap();
    let opts = trusted(&server, &dir);
    let prompter = AutoPrompter::new(true, Some("passphrase"));
    let key_path = fixture_key("id_ed25519_enc");
    let auth = Auth::Key {
        path: key_path.clone(),
    };
    let (_handle, creds) = connect(&server.profile(auth.clone()), None, &opts, &prompter)
        .await
        .unwrap();
    assert_eq!(
        *prompter.secret_prompts.lock().unwrap(),
        vec![SecretKind::Passphrase { key_path }]
    );
    // The decrypted key is kept: reconnecting asks nothing.
    reconnect(&server.profile(auth), &creds, &opts)
        .await
        .unwrap();
    assert_eq!(format!("{creds:?}"), "Credentials(***)");
}

#[tokio::test]
async fn wrong_password_is_auth_rejected() {
    let server = TestServer::start();
    let dir = TempDir::new().unwrap();
    let opts = trusted(&server, &dir);
    let prompter = AutoPrompter::new(true, None);
    let err = connect(
        &server.profile(Auth::Password),
        Some(Secret::new("wrong".into())),
        &opts,
        &prompter,
    )
    .await
    .err()
    .expect("must fail");
    assert_eq!(err.kind(), ErrorKind::AuthRejected);
}

#[tokio::test]
async fn unreachable_port() {
    let dir = TempDir::new().unwrap();
    let server = TestServer::start();
    let mut p = server.profile(Auth::Password);
    drop(server);
    p.port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let err = connect(&p, None, &opts(&dir), &AutoPrompter::new(true, None))
        .await
        .err()
        .expect("must fail");
    assert_eq!(err.kind(), ErrorKind::Unreachable);
}

struct Agent(Child);

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
async fn agent_auth() {
    let server = TestServer::start();
    let dir = TempDir::new().unwrap();
    let mut opts = trusted(&server, &dir);
    let sock: PathBuf = dir.path().join("s.sock");
    let _agent = Agent(
        Command::new("ssh-agent")
            .arg("-a")
            .arg(&sock)
            .arg("-D")
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while !sock.exists() {
        assert!(Instant::now() < deadline, "ssh-agent socket never appeared");
        std::thread::sleep(Duration::from_millis(50));
    }
    let key = private_key_copy("id_ed25519");
    let added = Command::new("ssh-add")
        .arg(&*key)
        .env("SSH_AUTH_SOCK", &sock)
        .output()
        .unwrap();
    assert!(added.status.success(), "{added:?}");
    opts.agent_socket = Some(sock);
    let prompter = AutoPrompter::new(true, None);
    connect(&server.profile(Auth::Agent), None, &opts, &prompter)
        .await
        .unwrap();
}

#[tokio::test]
async fn unknown_host_accepted_is_learned() {
    let server = TestServer::start();
    let dir = TempDir::new().unwrap();
    let opts = opts(&dir);
    let prompter = AutoPrompter::new(true, None);
    let p = server.profile(Auth::Password);
    let secret = Some(Secret::new(PASSWORD.into()));
    connect(&p, secret.clone(), &opts, &prompter).await.unwrap();
    assert_eq!(
        *prompter.host_prompts.lock().unwrap(),
        vec![(fingerprint("ssh_host_ed25519_key.pub"), None)]
    );
    let known = std::fs::read_to_string(&opts.known_hosts).unwrap();
    let entry = format!("[127.0.0.1]:{} ssh-ed25519 ", server.port);
    assert!(known.lines().any(|l| l.starts_with(&entry)), "{known}");
    connect(&p, secret, &opts, &prompter).await.unwrap();
    assert_eq!(prompter.host_calls(), 1);
}

#[tokio::test]
async fn unknown_host_rejected() {
    let server = TestServer::start();
    let dir = TempDir::new().unwrap();
    let opts = opts(&dir);
    let prompter = AutoPrompter::new(false, None);
    let err = connect(
        &server.profile(Auth::Password),
        Some(Secret::new(PASSWORD.into())),
        &opts,
        &prompter,
    )
    .await
    .err()
    .expect("must fail");
    assert_eq!(err.kind(), ErrorKind::HostKeyUnknown);
    assert!(!opts.known_hosts.exists());
}

#[tokio::test]
async fn changed_host_key_shows_previous() {
    let server = TestServer::start_with_alt_host_key();
    let dir = TempDir::new().unwrap();
    let opts = opts(&dir);
    seed_principal_for(&server, &opts.known_hosts);
    let principal = fingerprint("ssh_host_ed25519_key.pub");
    let alt = fingerprint("ssh_host_ed25519_key_alt.pub");
    let p = server.profile(Auth::Password);
    let secret = Some(Secret::new(PASSWORD.into()));

    let refuse = AutoPrompter::new(false, None);
    let err = connect(&p, secret.clone(), &opts, &refuse)
        .await
        .err()
        .expect("must fail");
    assert_eq!(
        *refuse.host_prompts.lock().unwrap(),
        vec![(alt.clone(), Some(principal.clone()))]
    );
    match err {
        Error::HostKeyChanged {
            fingerprint,
            previous,
        } => {
            assert_eq!(fingerprint, alt);
            assert_eq!(previous, principal);
        }
        e => panic!("expected HostKeyChanged, got {e:?}"),
    }

    let accept = AutoPrompter::new(true, None);
    connect(&p, secret, &opts, &accept).await.unwrap();
    let known = std::fs::read_to_string(&opts.known_hosts).unwrap();
    let key_b64 = |f: &str| pub_key_line(f).split(' ').nth(1).unwrap().to_owned();
    assert!(known.contains(&key_b64("ssh_host_ed25519_key_alt.pub")));
    assert!(!known.contains(&key_b64("ssh_host_ed25519_key.pub")));
}

#[tokio::test]
async fn changed_host_key_edit_during_prompt_is_not_overwritten() {
    struct EditDuringPrompt {
        path: PathBuf,
        edited: String,
    }

    impl Prompter for EditDuringPrompt {
        async fn confirm_host_key(
            &self,
            _host: &str,
            _fingerprint: &str,
            previous: Option<&str>,
        ) -> bool {
            assert_eq!(
                previous,
                Some(fingerprint("ssh_host_ed25519_key.pub").as_str())
            );
            std::fs::write(&self.path, &self.edited).unwrap();
            true
        }

        async fn ask_secret(&self, _: SecretKind) -> Option<Secret> {
            panic!("unexpected secret prompt")
        }
    }

    let server = TestServer::start_with_alt_host_key();
    let dir = TempDir::new().unwrap();
    let opts = opts(&dir);
    seed_principal_for(&server, &opts.known_hosts);
    let original = std::fs::read_to_string(&opts.known_hosts).unwrap();
    let edited = format!(
        "unrelated.example {}{original}",
        pub_key_line("id_ed25519.pub")
    );
    let prompter = EditDuringPrompt {
        path: opts.known_hosts.clone(),
        edited: edited.clone(),
    };

    let err = connect(
        &server.profile(Auth::Password),
        Some(Secret::new(PASSWORD.into())),
        &opts,
        &prompter,
    )
    .await
    .err()
    .expect("must fail after a concurrent edit");
    assert_eq!(err.kind(), ErrorKind::Io);
    assert!(err.to_string().contains("known_hosts changed"), "{err}");
    assert_eq!(std::fs::read_to_string(&opts.known_hosts).unwrap(), edited);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[tokio::test]
async fn reconnect_never_prompts() {
    let server = TestServer::start_with_alt_host_key();
    let dir = TempDir::new().unwrap();
    let opts = opts(&dir);
    let prompter = AutoPrompter::new(true, None);
    let p = server.profile(Auth::Password);
    // Get real credentials against an accepted key, then swap known_hosts to the principal key.
    let (_h, creds) = connect(&p, Some(Secret::new(PASSWORD.into())), &opts, &prompter)
        .await
        .unwrap();
    seed_principal_for(&server, &opts.known_hosts);
    let calls = prompter.host_calls();
    let err = reconnect(&p, &creds, &opts).await.err().expect("must fail");
    match err {
        Error::HostKeyChanged { previous, .. } => {
            assert_eq!(previous, fingerprint("ssh_host_ed25519_key.pub"))
        }
        e => panic!("expected HostKeyChanged, got {e:?}"),
    }
    assert_eq!(prompter.host_calls(), calls);
    assert_eq!(prompter.secret_calls(), 0);
}
