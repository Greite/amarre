//! SFTP channel pool: one metadata channel plus `data_channels` bulk channels.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use russh_sftp::client::RawSftpSession;
use russh_sftp::client::rawsession::Limits;
use russh_sftp::extensions;

use super::SshHandle;
use crate::config::{DEFAULT_IO_CHUNK, MAX_READ_LEN, SessionConfig};
use crate::error::{Error, Result};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
/// Opens a fresh SSH connection; used by reconnection (Task 15).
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
}

impl SftpChannels {
    /// Index of the data channel for an inode, so one file's I/O stays ordered on one channel.
    pub fn chan_for(&self, ino: u64) -> usize {
        (ino % self.data.len() as u64) as usize
    }

    pub fn data_for(&self, ino: u64) -> &RawSftpSession {
        &self.data[self.chan_for(ino)]
    }

    async fn open(handle: &SshHandle, cfg: &SessionConfig) -> Result<Self> {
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
        Ok(Self { meta, data, ext })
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

pub struct Session {
    // Kept alive: dropping the handle closes the connection.
    _handle: Mutex<SshHandle>,
    channels: Mutex<Arc<SftpChannels>>,
    generation: u64,
    _cfg: SessionConfig,
    _reconnector: Reconnector,
}

impl Session {
    pub async fn open(
        handle: SshHandle,
        cfg: SessionConfig,
        reconnector: Reconnector,
    ) -> Result<Arc<Session>> {
        let channels = SftpChannels::open(&handle, &cfg).await?;
        Ok(Arc::new(Session {
            _handle: Mutex::new(handle),
            channels: Mutex::new(Arc::new(channels)),
            generation: 0,
            _cfg: cfg,
            _reconnector: reconnector,
        }))
    }

    /// Current channels. Waiting for an ongoing reconnection comes with Task 15.
    pub async fn channels(&self) -> Result<Arc<SftpChannels>> {
        Ok(self.channels.lock().unwrap().clone())
    }

    pub fn extensions(&self) -> Extensions {
        self.channels.lock().unwrap().ext
    }

    pub fn generation(&self) -> u64 {
        self.generation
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
