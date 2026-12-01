//! SFTP channel pool: one metadata channel plus `data_channels` bulk channels, reopened on a
//! new connection when the session is lost.

use std::pin::Pin;
use std::sync::{Arc, Mutex, Weak};

use russh_sftp::client::RawSftpSession;
use russh_sftp::client::rawsession::Limits;
use russh_sftp::extensions;
use tokio::sync::watch;

use super::SshHandle;
use crate::config::{DEFAULT_IO_CHUNK, MAX_READ_LEN, SessionConfig};
use crate::error::{Error, ErrorKind, Result};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
/// Opens a fresh SSH connection, for reconnections.
pub type Reconnector = Box<dyn Fn() -> BoxFuture<'static, Result<SshHandle>> + Send + Sync>;

#[derive(Clone, Copy, Debug)]
pub struct Extensions {
    pub posix_rename: bool,
    pub fsync: bool,
    pub statvfs: bool,
    pub read_len: u32,
    pub write_len: u32,
    /// `limits@openssh.com` max packet length, framing included.
    pub packet_len: Option<u64>,
}

pub struct SftpChannels {
    pub meta: RawSftpSession,
    pub data: Vec<RawSftpSession>,
    pub ext: Extensions,
    /// Connection count before this one: 0 for the first, then one more per reconnection.
    pub generation: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SessionState {
    Up,
    Reconnecting { attempt: u32 },
    Dead(ErrorKind),
}

impl SftpChannels {
    /// Index of the data channel for an inode, so one file's I/O stays ordered on one channel.
    pub fn chan_for(&self, ino: u64) -> usize {
        (ino % self.data.len() as u64) as usize
    }

    pub fn data_for(&self, ino: u64) -> &RawSftpSession {
        &self.data[self.chan_for(ino)]
    }

    async fn open(handle: &SshHandle, cfg: &SessionConfig, generation: u64) -> Result<Self> {
        let (mut meta, version) = open_channel(handle, cfg).await?;
        let mut data = Vec::with_capacity(cfg.data_channels);
        for _ in 0..cfg.data_channels {
            data.push(open_channel(handle, cfg).await?.0);
        }
        let has = |name| version.extensions.contains_key(name);
        let (mut read_len, mut write_len, mut packet_len) =
            (DEFAULT_IO_CHUNK, DEFAULT_IO_CHUNK, None);
        if has(extensions::LIMITS) {
            let l = meta.limits().await?;
            let clamp = |v: u64| {
                if v == 0 {
                    DEFAULT_IO_CHUNK
                } else {
                    u32::try_from(v).unwrap_or(u32::MAX)
                }
            };
            read_len = clamp(l.max_read_len).min(MAX_READ_LEN);
            write_len = clamp(l.max_write_len);
            let limits = Limits::from(l);
            packet_len = limits.packet_len;
            for s in std::iter::once(&mut meta).chain(data.iter_mut()) {
                s.set_limits(limits);
            }
        }
        let ext = Extensions {
            posix_rename: has(extensions::POSIX_RENAME),
            fsync: has(extensions::FSYNC),
            statvfs: has(extensions::STATVFS),
            read_len,
            write_len,
            packet_len,
        };
        Ok(Self {
            meta,
            data,
            ext,
            generation,
        })
    }
}

async fn open_channel(
    handle: &SshHandle,
    cfg: &SessionConfig,
) -> Result<(RawSftpSession, russh_sftp::protocol::Version)> {
    // ponytail: russh's error text is dropped (SessionLost has no payload); log it once tracing lands (Task 21).
    let lost = |_| Error::SessionLost;
    let channel = handle.channel_open_session().await.map_err(lost)?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(lost)?;
    let sftp = RawSftpSession::new(channel.into_stream());
    let version = sftp.init().await?;
    sftp.set_timeout(cfg.request_timeout.as_secs().max(1));
    Ok((sftp, version))
}

/// What a reconnection replaces.
struct Conn {
    // Kept alive: dropping the handle closes the connection.
    handle: SshHandle,
    channels: Arc<SftpChannels>,
}

pub struct Session {
    /// For `lost` to hand the reconnection task an `Arc`.
    me: Weak<Session>,
    // Sync lock: never held across an `.await`, nor while taking `state`'s lock.
    conn: Mutex<Conn>,
    /// Also the reconnection lock: only `lost` leaves `Up`.
    state: watch::Sender<SessionState>,
    cfg: SessionConfig,
    reconnector: Reconnector,
}

impl Session {
    pub async fn open(
        handle: SshHandle,
        cfg: SessionConfig,
        reconnector: Reconnector,
    ) -> Result<Arc<Session>> {
        let channels = Arc::new(SftpChannels::open(&handle, &cfg, 0).await?);
        Ok(Arc::new_cyclic(|me| Session {
            me: me.clone(),
            conn: Mutex::new(Conn { handle, channels }),
            state: watch::Sender::new(SessionState::Up),
            cfg,
            reconnector,
        }))
    }

    /// Current channels. A closed connection starts a reconnection; during one, waits up to
    /// `reconnect_window` for its outcome. `SessionLost` when it fails or takes longer.
    pub async fn channels(&self) -> Result<Arc<SftpChannels>> {
        let mut rx = self.state.subscribe();
        let wait = async {
            loop {
                // Copied out: `lost` takes the state's write lock.
                let state = *rx.borrow_and_update();
                match state {
                    SessionState::Up => {
                        let (closed, ch) = {
                            let c = self.conn.lock().unwrap();
                            (c.handle.is_closed(), c.channels.clone())
                        };
                        if !closed {
                            return Ok(ch);
                        }
                        self.lost(ch.generation);
                    }
                    SessionState::Reconnecting { .. } => {}
                    SessionState::Dead(_) => return Err(Error::SessionLost),
                }
                // The sender lives as long as `self`; every way out of `Up` changes the state.
                let _ = rx.changed().await;
            }
        };
        tokio::time::timeout(self.cfg.reconnect_window, wait)
            .await
            .unwrap_or(Err(Error::SessionLost))
    }

    /// Latest known extensions, refreshed by each reconnection.
    pub fn extensions(&self) -> Extensions {
        self.conn.lock().unwrap().channels.ext
    }

    pub fn generation(&self) -> u64 {
        self.conn.lock().unwrap().channels.generation
    }

    pub fn state(&self) -> watch::Receiver<SessionState> {
        self.state.subscribe()
    }

    /// A transport error on `generation`'s channels: starts a reconnection, unless one runs
    /// already or `generation` was replaced meanwhile.
    pub(crate) fn lost(&self, generation: u64) {
        let start = self.state.send_if_modified(|s| {
            let current = *s == SessionState::Up && self.generation() == generation;
            if current {
                *s = SessionState::Reconnecting { attempt: 1 };
            }
            current
        });
        if start && let Some(me) = self.me.upgrade() {
            tokio::spawn(me.reconnect());
        }
    }

    /// Attempts `1..=max_attempts`, each after a backoff doubling from `backoff_base` up to
    /// `backoff_max`: `Up` on a new generation, else `Dead`.
    async fn reconnect(self: Arc<Self>) {
        let cfg = &self.cfg;
        let generation = self.generation() + 1;
        for attempt in 1..=cfg.max_attempts {
            if attempt > 1 {
                self.state
                    .send_replace(SessionState::Reconnecting { attempt });
            }
            let backoff = cfg
                .backoff_base
                .saturating_mul(2u32.saturating_pow(attempt - 1));
            tokio::time::sleep(backoff.min(cfg.backoff_max)).await;
            // Bounded: a frozen server can hold a handshake forever.
            let opened = tokio::time::timeout(cfg.request_timeout, async {
                let handle = (self.reconnector)().await?;
                let channels = SftpChannels::open(&handle, cfg, generation).await?;
                Ok((handle, channels))
            })
            .await
            .unwrap_or(Err(Error::SessionLost));
            match opened {
                Ok((handle, channels)) => {
                    let channels = Arc::new(channels);
                    *self.conn.lock().unwrap() = Conn { handle, channels };
                    self.state.send_replace(SessionState::Up);
                    return;
                }
                // Final answers: more logins would not change them, and could get the
                // account locked.
                Err(
                    e @ (Error::AuthRejected
                    | Error::HostKeyUnknown { .. }
                    | Error::HostKeyChanged { .. }),
                ) => {
                    self.state.send_replace(SessionState::Dead(e.kind()));
                    return;
                }
                Err(_) => {}
            }
        }
        self.state
            .send_replace(SessionState::Dead(ErrorKind::SessionLost));
    }

    /// Absolute remote root as raw bytes. `~` and `~/x` are relative to the login directory.
    pub async fn resolve_root(&self, remote_path: &str) -> Result<Vec<u8>> {
        let rel = match remote_path {
            "~" => "",
            p => p.strip_prefix("~/").unwrap_or(p),
        };
        let rel = if rel.is_empty() { "." } else { rel };
        let missing = |e: russh_sftp::client::error::Error| match Error::from(e) {
            Error::NotFound => Error::RemotePathMissing(remote_path.to_owned()),
            e => e,
        };
        let ch = self.channels().await?;
        let name = ch.meta.realpath(rel).await.map_err(missing)?;
        let path = name
            .files
            .into_iter()
            .next()
            .ok_or_else(|| Error::Io("empty realpath reply".into()))?
            .filename;
        ch.meta.stat(path.clone()).await.map_err(missing)?;
        Ok(path.into_bytes())
    }
}
