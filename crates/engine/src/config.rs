//! Fixed values from the spec. Nowhere else as literals.

use std::time::Duration;

/// SSH keepalive interval.
pub const KEEPALIVE: Duration = Duration::from_secs(15);
/// Missed keepalive replies before the session is cut.
pub const KEEPALIVE_MAX: usize = 3;
/// SSH channel window.
pub const WINDOW_SIZE: u32 = 16 * 1024 * 1024;

/// TTL of the attribute, listing and negative caches. A warm `git status` over 10 000 files
/// at 20 ms RTT needs every entry to outlive a whole run (spec §1): at 5 s each one expired
/// and was fetched again, one `lstat` per file (30 s). 60 s is also the macOS NFS client's
/// default `acregmax`/`acdirmax`. Cost: a server-side change shows after up to
/// `CACHE_TTL + KERNEL_ATTR_TTL` (65 s). Our own mutations update or invalidate the caches at
/// once, and a fetch that started before one of them never caches its older reply.
pub const CACHE_TTL: Duration = Duration::from_secs(60);
/// TTL of the kernel's attribute cache (NFS `acregmax`/`acdirmax`, WinFsp `FileInfoTimeout`).
/// Keep it small: it stacks on `CACHE_TTL`, since the kernel caches anew an attribute that
/// `RemoteFs` served near the end of its life. Its refills hit the `RemoteFs` cache, no SFTP.
pub const KERNEL_ATTR_TTL: Duration = Duration::from_secs(5);
/// Age at which a prefetched read-ahead chunk is dropped: a prefetched chunk is never served
/// more than 5 s after its fetch, whatever the metadata TTL.
pub const READAHEAD_TTL: Duration = Duration::from_secs(5);
/// Open handle cache size.
pub const HANDLE_CACHE_CAP: usize = 256;
/// Idle time after which a cached handle is closed.
pub const HANDLE_IDLE: Duration = Duration::from_secs(5);
/// Period of the task closing idle and released handles.
pub const HANDLE_SWEEP: Duration = Duration::from_secs(1);
/// Read-ahead window bounds.
pub const READAHEAD_MIN: u32 = 128 * 1024;
pub const READAHEAD_MAX: u32 = 8 * 1024 * 1024;
/// Inodes keeping a read-ahead buffer (LRU).
pub const READAHEAD_BUFFERS: usize = 16;
/// SFTP READs in flight per read or prefetch. WinFsp without the Cache Manager hands the
/// worker one synchronous read at a time, so the bytes in flight per RTT
/// (`READ_INFLIGHT` × `read_len`, about 255 KiB each with OpenSSH) bound a sequential read:
/// 8 lifts it from 0.64 to 0.83 × `scp` at 21 ms RTT; 16 gained nothing and pushed `stat`
/// during a copy over its threshold. The macOS NFS client already sends several READs in
/// parallel and lost read throughput at 8, so it keeps 4. russh-sftp starts each request's
/// `request_timeout` once it is sent: all of them (8 × ~255 KiB, about 2 MiB) must arrive
/// within it, i.e. a link above ~70 KiB/s at the default 30 s.
#[cfg(windows)]
pub const READ_INFLIGHT: usize = 8;
#[cfg(not(windows))]
pub const READ_INFLIGHT: usize = 4;
/// Write errors kept for a slow `RemoteFs::on_write_error` subscriber.
pub const WRITE_ERROR_BACKLOG: usize = 64;
/// SFTP request size when the server does not announce `limits@openssh.com`.
pub const DEFAULT_IO_CHUNK: u32 = 32 * 1024;
/// Largest NFS READ served: the `rtmax` nfs3_server's default FSINFO advertises (1 MiB,
/// also the `rsize`/`wsize` of the macOS mount). A larger `count` is clamped to it.
pub const NFS_IO_MAX: u32 = 1024 * 1024;
/// Permissions of an NFS-created file whose CREATE carries no mode, and of an NFS-created
/// directory: nfs3_server drops MKDIR's attributes.
pub const DEFAULT_FILE_PERM: u16 = 0o644;
pub const DEFAULT_DIR_PERM: u16 = 0o755;
/// Permissions of an EXCLUSIVE CREATE, which carries no attributes: the client sets the mode
/// with a SETATTR right after (XNU does), and a mkstemp file must not be readable by others
/// meanwhile.
pub const EXCLUSIVE_CREATE_PERM: u16 = 0o600;
/// Total bytes of the hidden macOS metadata files a mount keeps in memory (spec §3).
pub const HIDDEN_OVERLAY_MAX: u64 = 64 * 1024 * 1024;

/// Worker log retention (daily rotation).
pub const LOG_FILES: usize = 7;
/// Time to allow a clean unmount on EOF or terminal session loss.
pub const UNMOUNT_GRACE: Duration = Duration::from_secs(10);
/// Retry a busy clean unmount during the grace period.
pub const UNMOUNT_RETRY: Duration = Duration::from_secs(1);

/// `mount_nfs` options after `vers=3,tcp,port=P,mountport=P`. `locallocks` alone: the only
/// variant where `flock`/`lockf` do not end in `ENOTSUP` (docs/spikes.md). Never `nordirplus`.
/// `rsize`/`wsize` match `NFS_IO_MAX`. `acregmax`/`acdirmax` are `KERNEL_ATTR_TTL` in seconds.
pub const MOUNT_NFS_OPTIONS: &str =
    "locallocks,soft,intr,timeo=400,retrans=2,rsize=1048576,wsize=1048576,acregmax=5,acdirmax=5";

// ponytail: synchronous callbacks suffice (milestone 5 bench: warm git status 1.6 s < 2 s at
// 21 ms RTT); STATUS_PENDING and FspFileSystemSendResponse only if dispatcher threads saturate.
pub const WINFSP_DISPATCHER_THREADS: u32 = 16;
/// Upper bound for the total bytes served in one WinFsp Read callback.
pub const WINFSP_READ_MAX: u32 = 8 * 1024 * 1024;

/// SFTP session settings.
#[derive(Clone, Copy, Debug)]
pub struct SessionConfig {
    pub data_channels: usize,
    pub request_timeout: Duration,
    pub reconnect_window: Duration,
    pub max_attempts: u32,
    pub backoff_base: Duration,
    pub backoff_max: Duration,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            data_channels: 3,
            request_timeout: Duration::from_secs(30),
            reconnect_window: Duration::from_secs(30),
            max_attempts: 5,
            backoff_base: Duration::from_secs(1),
            backoff_max: Duration::from_secs(16),
        }
    }
}
/// Largest SFTP read the client can receive: russh-sftp's inbound packet cap
/// (`client::Config::max_packet_len` = 262144) minus the DATA reply framing
/// (length 4 + type 1 + id 4 + data length 4 = 13 bytes, counted conservatively).
pub const MAX_READ_LEN: u32 = 262_144 - 13;
