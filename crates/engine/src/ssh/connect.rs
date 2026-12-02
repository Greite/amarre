use std::fmt;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::client;
use russh::keys::agent::AgentIdentity;
use russh::keys::agent::client::{AgentClient, AgentStream};
use russh::keys::known_hosts::{known_host_keys_path, learn_known_hosts_path};
use russh::keys::{
    HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate,
    check_known_hosts_path, load_secret_key,
};

use super::known_hosts::{self, io_err};
use super::prompt::{Prompter, SecretKind};
use crate::config;
use crate::error::{Error, Result};
use crate::profile::{Auth, Profile, Secret};

pub struct SshHandle {
    inner: client::Handle<ClientHandler>,
    pub(super) windows_server: bool,
}

impl Deref for SshHandle {
    type Target = client::Handle<ClientHandler>;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl DerefMut for SshHandle {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TransportConfig {
    pub keepalive: Duration,
    pub keepalive_max: usize,
    pub window: u32,
}

impl Default for TransportConfig {
    fn default() -> Self {
        Self {
            keepalive: config::KEEPALIVE,
            keepalive_max: config::KEEPALIVE_MAX,
            window: config::WINDOW_SIZE,
        }
    }
}

#[derive(Clone)]
pub struct ConnectOptions {
    pub known_hosts: PathBuf,
    /// `None`: `SSH_AUTH_SOCK` on Unix, the OpenSSH pipe then Pageant on Windows.
    pub agent_socket: Option<PathBuf>,
    pub transport: TransportConfig,
}

impl ConnectOptions {
    pub fn default_paths() -> Self {
        Self {
            known_hosts: std::env::home_dir()
                .unwrap_or_default()
                .join(".ssh")
                .join("known_hosts"),
            agent_socket: None,
            transport: TransportConfig::default(),
        }
    }
}

/// What `connect` authenticated with, kept so `reconnect` never prompts.
#[derive(Clone)]
pub struct Credentials(Creds);

#[derive(Clone)]
enum Creds {
    Password(Secret),
    /// Already decrypted: no passphrase needed again.
    Key(Arc<PrivateKey>),
    Agent,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Credentials(***)")
    }
}

/// Host key the handler refused, for `connect` to ask about.
enum Rejected {
    Unknown(PublicKey),
    Changed { key: PublicKey, line: usize },
}

impl Rejected {
    /// The error to report if the key is not (or cannot be) trusted.
    fn into_error(self, p: &Profile, known_hosts: &Path) -> Result<Error> {
        let (fingerprint, previous) = self.fingerprints(p, known_hosts)?;
        Ok(match previous {
            Some(previous) => Error::HostKeyChanged {
                fingerprint,
                previous,
            },
            None => Error::HostKeyUnknown { fingerprint },
        })
    }

    /// `SHA256:` fingerprints of the presented key and, if it changed, of the recorded one.
    fn fingerprints(&self, p: &Profile, known_hosts: &Path) -> Result<(String, Option<String>)> {
        Ok(match self {
            Rejected::Unknown(key) => (fingerprint(key), None),
            Rejected::Changed { key, line } => {
                let previous = known_host_keys_path(&p.host, p.port, known_hosts)
                    .map_err(io_err)?
                    .into_iter()
                    .find(|(l, _)| l == line)
                    .ok_or_else(|| Error::Io("known_hosts changed while connecting".into()))?;
                (fingerprint(key), Some(fingerprint(&previous.1)))
            }
        })
    }
}

fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

pub struct ClientHandler {
    host: String,
    port: u16,
    known_hosts: PathBuf,
    rejected: Arc<Mutex<Option<Rejected>>>,
    windows_server: Arc<AtomicBool>,
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn kex_done(
        &mut self,
        _shared_secret: Option<&[u8]>,
        _names: &russh::Names,
        session: &mut client::Session,
    ) -> std::result::Result<(), Self::Error> {
        // Win32-OpenSSH's software version in the authenticated SSH identification.
        let windows = session
            .remote_sshid()
            .starts_with(b"SSH-2.0-OpenSSH_for_Windows_");
        self.windows_server.store(windows, Ordering::Relaxed);
        Ok(())
    }

    async fn check_server_key(
        &mut self,
        server_key: &PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Self::Error> {
        // ponytail: host certificates are refused; add CA checks when someone needs them.
        let PublicKeyOrCertificate::PublicKey { key, .. } = server_key else {
            return Ok(false);
        };
        let rejected = match check_known_hosts_path(&self.host, self.port, key, &self.known_hosts) {
            Ok(true) => return Ok(true),
            Ok(false) => Rejected::Unknown(key.clone()),
            Err(russh::keys::Error::KeyChanged { line }) => Rejected::Changed {
                key: key.clone(),
                line,
            },
            Err(e) => return Err(e.into()),
        };
        *self.rejected.lock().unwrap() = Some(rejected);
        Ok(false)
    }
}

fn ssh_err(e: russh::Error) -> Error {
    match e {
        russh::Error::IO(e) => Error::Unreachable(e.to_string()),
        russh::Error::ConnectionTimeout => Error::Unreachable(e.to_string()),
        e => Error::Io(e.to_string()),
    }
}

fn russh_config(t: &TransportConfig) -> Arc<client::Config> {
    Arc::new(client::Config {
        window_size: t.window,
        // russh refuses larger packets.
        maximum_packet_size: 65535,
        keepalive_interval: Some(t.keepalive),
        keepalive_max: t.keepalive_max,
        nodelay: true,
        ..Default::default()
    })
}

/// Opens the transport. `Ok(Err(_))`: the host key is unknown or changed.
async fn dial(
    p: &Profile,
    opts: &ConnectOptions,
) -> Result<std::result::Result<SshHandle, Rejected>> {
    let rejected = Arc::default();
    let windows_server = Arc::new(AtomicBool::new(false));
    let handler = ClientHandler {
        host: p.host.clone(),
        port: p.port,
        known_hosts: opts.known_hosts.clone(),
        rejected: Arc::clone(&rejected),
        windows_server: Arc::clone(&windows_server),
    };
    match client::connect(
        russh_config(&opts.transport),
        (p.host.as_str(), p.port),
        handler,
    )
    .await
    {
        Ok(h) => Ok(Ok(SshHandle {
            inner: h,
            windows_server: windows_server.load(Ordering::Relaxed),
        })),
        Err(e) => match rejected.lock().unwrap().take() {
            Some(r) => Ok(Err(r)),
            None => Err(ssh_err(e)),
        },
    }
}

/// Dial with no prompt: an untrusted host key is an error.
async fn dial_trusted(p: &Profile, opts: &ConnectOptions) -> Result<SshHandle> {
    match dial(p, opts).await? {
        Ok(h) => Ok(h),
        Err(r) => Err(r.into_error(p, &opts.known_hosts)?),
    }
}

pub async fn connect(
    p: &Profile,
    secret: Option<Secret>,
    opts: &ConnectOptions,
    prompter: &impl Prompter,
) -> Result<(SshHandle, Credentials)> {
    let mut handle = match dial(p, opts).await? {
        Ok(h) => h,
        Err(rejected) => {
            let (fp, previous) = rejected.fingerprints(p, &opts.known_hosts)?;
            if !prompter
                .confirm_host_key(&p.host, &fp, previous.as_deref())
                .await
            {
                return Err(rejected.into_error(p, &opts.known_hosts)?);
            }
            match rejected {
                Rejected::Unknown(key) => {
                    learn_known_hosts_path(&p.host, p.port, &key, &opts.known_hosts)
                        .map_err(io_err)?
                }
                Rejected::Changed { key, line } => {
                    known_hosts::replace(&opts.known_hosts, line, &p.host, p.port, &key)?
                }
            }
            // The refused handshake is gone: one more, now trusted.
            dial_trusted(p, opts).await?
        }
    };
    let creds = credentials(p, secret, prompter).await?;
    authenticate(&mut handle, &p.user, &creds, opts).await?;
    Ok((handle, creds))
}

/// Never prompts: an unknown or changed host key is returned as the error.
pub async fn reconnect(
    p: &Profile,
    creds: &Credentials,
    opts: &ConnectOptions,
) -> Result<SshHandle> {
    let mut handle = dial_trusted(p, opts).await?;
    authenticate(&mut handle, &p.user, creds, opts).await?;
    Ok(handle)
}

/// A provided secret, else the user's answer; a cancelled prompt rejects the login.
async fn secret_or_ask(
    secret: Option<Secret>,
    kind: SecretKind,
    prompter: &impl Prompter,
) -> Result<Secret> {
    match secret {
        Some(s) => Ok(s),
        None => prompter.ask_secret(kind).await.ok_or(Error::AuthRejected),
    }
}

async fn credentials(
    p: &Profile,
    secret: Option<Secret>,
    prompter: &impl Prompter,
) -> Result<Credentials> {
    Ok(Credentials(match &p.auth {
        Auth::Password => {
            Creds::Password(secret_or_ask(secret, SecretKind::Password, prompter).await?)
        }
        Auth::Key { path } => Creds::Key(Arc::new(match load_secret_key(path, None) {
            Ok(k) => k,
            Err(russh::keys::Error::KeyIsEncrypted) => {
                let kind = SecretKind::Passphrase {
                    key_path: path.clone(),
                };
                let pass = secret_or_ask(secret, kind, prompter).await?;
                // The file just loaded: failing now means a wrong passphrase.
                load_secret_key(path, Some(pass.expose())).map_err(|_| Error::AuthRejected)?
            }
            Err(e) => return Err(io_err(e)),
        })),
        Auth::Agent => Creds::Agent,
    }))
}

async fn authenticate(
    h: &mut SshHandle,
    user: &str,
    creds: &Credentials,
    opts: &ConnectOptions,
) -> Result<()> {
    let ok = match &creds.0 {
        Creds::Password(s) => h
            .authenticate_password(user, s.expose())
            .await
            .map_err(ssh_err)?
            .success(),
        Creds::Key(k) => {
            let hash = rsa_hash(h, k.public_key()).await;
            h.authenticate_publickey(user, PrivateKeyWithHashAlg::new(Arc::clone(k), hash))
                .await
                .map_err(ssh_err)?
                .success()
        }
        Creds::Agent => agent_auth(h, user, opts.agent_socket.as_deref()).await?,
    };
    if ok { Ok(()) } else { Err(Error::AuthRejected) }
}

/// Hash for RSA signatures: the server's best, SHA-512 if it did not say.
async fn rsa_hash(h: &SshHandle, key: &PublicKey) -> Option<HashAlg> {
    if !key.algorithm().is_rsa() {
        return None;
    }
    match h.best_supported_rsa_hash().await {
        Ok(Some(hash)) => hash,
        _ => Some(HashAlg::Sha512),
    }
}

type Agent = AgentClient<Box<dyn AgentStream + Send + Unpin>>;

#[cfg(unix)]
async fn agent_client(sock: Option<&Path>) -> std::result::Result<Agent, russh::keys::Error> {
    match sock {
        Some(s) => AgentClient::connect_uds(s).await,
        None => AgentClient::connect_env().await,
    }
    .map(AgentClient::dynamic)
}

#[cfg(windows)]
async fn agent_client(sock: Option<&Path>) -> std::result::Result<Agent, russh::keys::Error> {
    if let Some(s) = sock {
        return AgentClient::connect_named_pipe(s)
            .await
            .map(AgentClient::dynamic);
    }
    match AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await {
        Ok(a) => Ok(a.dynamic()),
        Err(_) => AgentClient::connect_pageant()
            .await
            .map(AgentClient::dynamic),
    }
}

/// Tries each agent identity in turn; `false` when none is accepted.
async fn agent_auth(h: &mut SshHandle, user: &str, sock: Option<&Path>) -> Result<bool> {
    let agent_err = |e| Error::Io(format!("ssh agent: {e}"));
    let mut agent = agent_client(sock).await.map_err(agent_err)?;
    let identities = agent.request_identities().await.map_err(agent_err)?;
    for id in identities {
        let AgentIdentity::PublicKey { key, .. } = id else {
            continue;
        };
        let hash = rsa_hash(h, &key).await;
        match h
            .authenticate_publickey_with(user, key, hash, &mut agent)
            .await
        {
            Ok(r) if r.success() => return Ok(true),
            // The agent may decline one key (e.g. confirmation refused): try the next.
            Ok(_) | Err(russh::AgentAuthError::Key(_)) => {}
            Err(russh::AgentAuthError::Send(e)) => {
                tracing::warn!(error = %e, "SSH agent authentication transport failed");
                return Err(Error::SessionLost);
            }
        }
    }
    Ok(false)
}
