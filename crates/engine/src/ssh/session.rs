//! SFTP channel pool: one metadata channel plus `data_channels` bulk channels, reopened on a
//! new connection when the session is lost.

use std::pin::Pin;
use std::sync::{Arc, Mutex, Weak};

use russh_sftp::client::RawSftpSession;
use russh_sftp::client::rawsession::Limits;
use russh_sftp::extensions;
use tokio::sync::watch;
use tokio::time::Instant;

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
    let lost = |e: russh::Error| {
        tracing::warn!(error = %e, "opening SFTP channel");
        Error::SessionLost
    };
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
    /// For the reconnection task, which must not keep the session alive.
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
        let every = handle.keepalive;
        let session = Arc::new_cyclic(|me| Session {
            me: me.clone(),
            conn: Mutex::new(Conn { handle, channels }),
            state: watch::Sender::new(SessionState::Up),
            cfg,
            reconnector,
        });
        tokio::spawn(Self::watch(Arc::downgrade(&session), every));
        Ok(session)
    }

    /// Every `every`, reports the current connection lost once russh has closed it (missed
    /// keepalives), so an idle session reconnects without waiting for an operation. Ends
    /// with the session.
    async fn watch(me: Weak<Self>, every: std::time::Duration) {
        let mut tick = tokio::time::interval(every);
        loop {
            tick.tick().await;
            let Some(s) = me.upgrade() else { return };
            let (closed, generation) = {
                let c = s.conn.lock().unwrap();
                (c.handle.is_closed(), c.channels.generation)
            };
            if closed {
                // A no-op during a reconnection or once `generation` is replaced.
                s.lost(generation);
            }
        }
    }

    /// Current channels. A closed connection starts a reconnection; during one, waits up to
    /// `reconnect_window` for its outcome. `SessionLost` when it fails or takes longer.
    pub async fn channels(&self) -> Result<Arc<SftpChannels>> {
        self.channels_until(self.reconnect_deadline()).await
    }

    /// `reconnect_window` from now: until when an operation may wait for reconnections.
    pub fn reconnect_deadline(&self) -> Instant {
        Instant::now() + self.cfg.reconnect_window
    }

    /// `channels`, waiting for a reconnection until `deadline` at most.
    pub async fn channels_until(&self, deadline: Instant) -> Result<Arc<SftpChannels>> {
        if self.is_up() {
            let c = self.conn.lock().unwrap();
            if !c.handle.is_closed() {
                return Ok(c.channels.clone());
            }
        }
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
                    SessionState::Dead(kind) => {
                        tracing::warn!(?kind, "session is dead");
                        return Err(Error::SessionLost);
                    }
                }
                // The sender lives as long as `self`; every way out of `Up` changes the state.
                let _ = rx.changed().await;
            }
        };
        tokio::time::timeout_at(deadline, wait)
            .await
            .unwrap_or_else(|e| {
                tracing::warn!(error = %e, "waiting for reconnection timed out");
                Err(Error::SessionLost)
            })
    }

    /// Without a watch receiver, for the paths taken on every operation.
    pub fn is_up(&self) -> bool {
        // Copied out: the state's read lock goes before anything else is locked.
        let state = *self.state.borrow();
        state == SessionState::Up
    }

    /// Latest known extensions, refreshed by each reconnection.
    pub fn extensions(&self) -> Extensions {
        self.conn.lock().unwrap().channels.ext
    }

    /// Win32-OpenSSH does not share write handles with readers, nor handles with path mutations.
    pub(crate) fn restricted_handles(&self) -> bool {
        self.conn.lock().unwrap().handle.windows_server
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
        if start {
            tracing::warn!(generation, "SSH session lost; reconnecting");
            tokio::spawn(Self::reconnect(self.me.clone()));
        }
    }

    /// Attempts `1..=max_attempts`, each after a backoff doubling from `backoff_base` up to
    /// `backoff_max`: `Up` on a new generation, else `Dead`. Holds the session only during an
    /// attempt: once it is dropped (unmount), no further login.
    async fn reconnect(me: Weak<Self>) {
        let mut attempt = 1;
        loop {
            let Some(s) = me.upgrade() else { return };
            let cfg = &s.cfg;
            if attempt > cfg.max_attempts {
                tracing::warn!("reconnection attempts exhausted");
                s.state
                    .send_replace(SessionState::Dead(ErrorKind::SessionLost));
                return;
            }
            if attempt > 1 {
                s.state.send_replace(SessionState::Reconnecting { attempt });
            }
            let backoff = cfg
                .backoff_base
                .saturating_mul(2u32.saturating_pow(attempt - 1))
                .min(cfg.backoff_max);
            drop(s);
            tokio::time::sleep(backoff).await;
            let Some(s) = me.upgrade() else { return };
            match s.attempt().await {
                Ok(()) => return,
                // Final answers: more logins would not change them, and could get the
                // account locked.
                Err(
                    e @ (Error::AuthRejected
                    | Error::HostKeyUnknown { .. }
                    | Error::HostKeyChanged { .. }),
                ) => {
                    tracing::warn!(error = %e, "terminal reconnection failure");
                    s.state.send_replace(SessionState::Dead(e.kind()));
                    return;
                }
                Err(e) => {
                    tracing::warn!(attempt, error = %e, "reconnection failed");
                    attempt += 1;
                }
            }
        }
    }

    /// A new connection and its channels, extensions re-read; `Up` on success.
    async fn attempt(&self) -> Result<()> {
        let generation = self.generation() + 1;
        // Bounded: a frozen server can hold a handshake forever.
        let (handle, channels) = tokio::time::timeout(self.cfg.request_timeout, async {
            let handle = (self.reconnector)().await?;
            let channels = SftpChannels::open(&handle, &self.cfg, generation).await?;
            Ok::<_, Error>((handle, channels))
        })
        .await
        .unwrap_or_else(|e| {
            tracing::warn!(error = %e, "reconnection timed out");
            Err(Error::SessionLost)
        })?;
        let channels = Arc::new(channels);
        *self.conn.lock().unwrap() = Conn { handle, channels };
        self.state.send_replace(SessionState::Up);
        Ok(())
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
        if !ch
            .meta
            .stat(path.clone())
            .await
            .map_err(missing)?
            .attrs
            .is_dir()
        {
            return Err(Error::RemotePathMissing(remote_path.to_owned()));
        }
        Ok(path.into_bytes())
    }
}
