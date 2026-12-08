//! Remote filesystem over the SFTP session: inodes, caches and metadata operations.

pub mod attr;
pub mod cache;
pub mod handles;
pub mod inodes;
mod io;
mod overlay;
pub mod readahead;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use russh_sftp::client::error::Error as SftpError;
use russh_sftp::protocol::{File, FileAttributes, OpenFlags, StatusCode};
use tokio::sync::{broadcast, oneshot};

use attr::sftp_time;
pub use attr::{Attr, DirEntry, FileKind, Listing, SetAttr, StatFs};
use cache::TtlCache;
use handles::{HandleCache, OpenHandle, OpenMode};
use inodes::{Ino, InodeTable};
use io::{ReadBuffers, Unsynced};
use overlay::Overlay;

use crate::config::{CACHE_TTL, HANDLE_CACHE_CAP, HANDLE_IDLE, WRITE_ERROR_BACKLOG};
use crate::error::{Error, ErrorKind, Result};
use crate::ssh::{Extensions, Session, SftpChannels};

// One deadline for a filesystem operation, including a queued Win32 handle lock and
// nested calls (size-dependent mutations, path lookups, retries). A spawned read-ahead
// task starts its own operation.
tokio::task_local! {
    static OPERATION: (tokio::time::Instant, bool);
}

async fn operation_scope<T>(
    start: impl FnOnce() -> (tokio::time::Instant, bool),
    f: impl Future<Output = T>,
) -> T {
    if OPERATION.try_with(|_| ()).is_ok() {
        f.await
    } else {
        OPERATION.scope(start(), f).await
    }
}

struct State {
    inodes: InodeTable,
    attrs: TtlCache<Ino, Attr>,
    listings: TtlCache<Ino, Arc<Listing>>,
    /// Relative paths known not to exist.
    negative: TtlCache<Vec<u8>, ()>,
    /// Bumped by every invalidation: a fetch that started before a bump does not cache
    /// its result, which a concurrent mutation may have made stale.
    epoch: u64,
    handles: HandleCache,
    /// Out of the cache (evicted, replaced, or of a removed file): closed by the sweeper once
    /// no caller holds them.
    released: Vec<Arc<OpenHandle>>,
    buffers: ReadBuffers,
    /// Session generation of the cached handles and read-ahead buffers.
    generation: u64,
    /// Acknowledged writes not yet made durable by a successful fsync.
    unsynced: HashMap<Ino, Unsynced>,
    /// Acknowledged writes so far.
    writes: u64,
    /// `writes` at each inode's last acknowledged write: a fetch that started before it does
    /// not cache that inode's attributes, which the write may have made stale.
    // ponytail: one entry per written inode still present, pruned with `unsynced` on remove
    // and rename-over; bounded by the inode table.
    written: HashMap<Ino, u64>,
    /// Hidden macOS metadata files, with `hide_macos_metadata`.
    overlay: Overlay,
    /// Test hook of `pause_next_fetch`.
    pause: Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>,
}

impl State {
    /// Start of a fetch, for `settle`.
    fn since(&self) -> (u64, u64) {
        (self.epoch, self.writes)
    }

    /// Settles `attr`, fetched by a fetch that started at `since`: returns the attributes to
    /// use and whether they are cached. One of our writes to that inode since makes the cached
    /// attributes newer: they win, when still cached. Any other invalidation since leaves the
    /// fetched attributes right but uncached, as the mutation may have made them stale.
    fn settle(&mut self, since: (u64, u64), attr: Attr, now: Instant) -> (Attr, bool) {
        if self.written.get(&attr.ino).is_some_and(|&w| w > since.1) {
            return (self.attrs.get(&attr.ino, now).unwrap_or(attr), false);
        }
        if self.epoch != since.0 {
            return (attr, false);
        }
        self.attrs.insert(attr.ino, attr, now);
        (attr, true)
    }
}

pub struct RemoteFs {
    session: Arc<Session>,
    /// Absolute remote path of the mount root, raw bytes.
    root: Vec<u8>,
    follow_symlinks: bool,
    hide_macos_metadata: bool,
    ext: Extensions,
    requests: AtomicU64,
    write_errors: broadcast::Sender<(Vec<u8>, ErrorKind)>,
    // Sync lock: never held across an `.await`.
    state: Mutex<State>,
    // ponytail: Win32-OpenSSH only, serialize handle use and path mutations for its
    // incompatible sharing modes. If Windows-server throughput matters, shard by inode
    // (including aliases and directory descendants for mutations). Unix servers never lock.
    restricted_io: Option<tokio::sync::Mutex<()>>,
}

/// Rejects names that are not a single path component.
fn check_name(name: &[u8]) -> Result<()> {
    if name.is_empty() || name == b"." || name == b".." || name.contains(&b'/') || name.contains(&0)
    {
        return Err(Error::Io("invalid file name".into()));
    }
    Ok(())
}

/// `.DS_Store`, or a name that starts with `._` (exact bytes, no normalization).
pub fn is_macos_metadata(name: &[u8]) -> bool {
    name == b".DS_Store" || name.starts_with(b"._")
}

fn join(dir: &[u8], name: &[u8]) -> Vec<u8> {
    if dir.is_empty() {
        name.to_vec()
    } else {
        [dir, b"/", name].concat()
    }
}

/// Parent directory of a relative path (`b""` for a top-level entry).
fn parent_of(path: &[u8]) -> &[u8] {
    path.iter()
        .rposition(|&b| b == b'/')
        .map_or(&[], |i| &path[..i])
}

fn is_eof(e: &SftpError) -> bool {
    matches!(e, SftpError::Status(s) if s.status_code == StatusCode::Eof)
}

impl RemoteFs {
    /// Spawns the handle sweeper: call inside a Tokio runtime.
    pub fn new(
        session: Arc<Session>,
        root: Vec<u8>,
        follow_symlinks: bool,
        hide_macos_metadata: bool,
    ) -> Arc<RemoteFs> {
        let ext = session.extensions();
        let restricted_io = session
            .restricted_handles()
            .then(tokio::sync::Mutex::default);
        let fs = Arc::new(RemoteFs {
            session,
            root,
            follow_symlinks,
            hide_macos_metadata,
            ext,
            requests: AtomicU64::new(0),
            write_errors: broadcast::channel(WRITE_ERROR_BACKLOG).0,
            restricted_io,
            state: Mutex::new(State {
                inodes: InodeTable::new(),
                attrs: TtlCache::new(CACHE_TTL),
                listings: TtlCache::new(CACHE_TTL),
                negative: TtlCache::new(CACHE_TTL),
                epoch: 0,
                handles: HandleCache::new(HANDLE_CACHE_CAP, HANDLE_IDLE),
                released: Vec::new(),
                buffers: ReadBuffers::default(),
                generation: 0,
                unsynced: HashMap::new(),
                writes: 0,
                written: HashMap::new(),
                overlay: Overlay::default(),
                pause: None,
            }),
        });
        tokio::spawn(io::sweep(Arc::downgrade(&fs)));
        fs
    }

    /// SFTP requests sent so far.
    pub fn request_count(&self) -> u64 {
        self.requests.load(Ordering::Relaxed)
    }

    /// Test hook: the attribute, listing and negative caches behave as if `CACHE_TTL` had
    /// passed, without waiting for it.
    #[doc(hidden)]
    pub fn expire_metadata(&self) {
        let mut st = self.state();
        st.attrs.clear();
        st.listings.clear();
        st.negative.clear();
    }

    /// Test hook: the next attribute or listing fetch signals the returned receiver once its
    /// SFTP replies are in, then waits for the returned sender before caching them.
    #[doc(hidden)]
    pub fn pause_next_fetch(&self) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
        let (reached, on_reached) = oneshot::channel();
        let (go, on_go) = oneshot::channel();
        self.state().pause = Some((reached, on_go));
        (on_reached, go)
    }

    async fn fetch_paused(&self) {
        let pause = self.state().pause.take();
        if let Some((reached, go)) = pause {
            let _ = reached.send(());
            let _ = go.await;
        }
    }

    pub fn can_fsync(&self) -> bool {
        self.ext.fsync
    }

    /// Counts one SFTP request; call right before sending it.
    fn tick(&self) {
        self.requests.fetch_add(1, Ordering::Relaxed);
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// `name` is hidden by the profile's `hide_macos_metadata`.
    fn hidden(&self, name: &[u8]) -> bool {
        self.hide_macos_metadata && is_macos_metadata(name)
    }

    pub(crate) fn operation_deadline(&self) -> tokio::time::Instant {
        OPERATION
            .try_with(|(deadline, _)| *deadline)
            .unwrap_or_else(|_| self.session.reconnect_deadline())
    }

    pub(crate) async fn with_operation<T>(&self, f: impl Future<Output = T>) -> T {
        operation_scope(
            || (self.session.reconnect_deadline(), self.session.is_up()),
            f,
        )
        .await
    }

    /// The session's channels. A new session's make the previous one's handles go, dropped
    /// and never closed (the new server may give their ids to other files), and the read-ahead
    /// buffers with them.
    async fn channels(&self) -> Result<Arc<SftpChannels>> {
        self.channels_until(self.operation_deadline()).await
    }

    /// `channels`, waiting for a reconnection until `deadline` at most.
    async fn channels_until(&self, deadline: tokio::time::Instant) -> Result<Arc<SftpChannels>> {
        let ch = self.session.channels_until(deadline).await?;
        let mut st = self.state();
        if ch.generation > st.generation {
            st.generation = ch.generation;
            st.handles.drain();
            st.released.clear();
            st.buffers.clear();
        }
        Ok(ch)
    }

    /// Runs `op`. A transport error reports the session lost; an idempotent `op` (`retry`) then
    /// runs once more, whole, on the new session: its checks (fsync's continuity) see the new
    /// generation. Not when `op` started during a reconnection, which it already waited for.
    /// The retry waits for the reconnection until `reconnect_window` after the start: one
    /// window per operation, as NFS timeouts expect (spec §3).
    /// Nested operations keep the entry deadline, even across the retry's own channel waits.
    async fn run<T, F>(&self, retry: bool, op: impl Fn() -> F) -> Result<T>
    where
        F: Future<Output = Result<T>>,
    {
        self.with_operation(async {
            let (deadline, started_up) = OPERATION.get();
            let mut generation = self.session.generation();
            let mut retry = retry && started_up && self.session.is_up();
            loop {
                let r = op().await;
                if !matches!(r, Err(Error::SessionLost)) {
                    return r;
                }
                self.session.lost(generation);
                if !std::mem::take(&mut retry) {
                    return r;
                }
                generation = self.channels_until(deadline).await?.generation;
            }
        })
        .await
    }

    async fn run_serial<T, F>(&self, retry: bool, op: impl Fn() -> F) -> Result<T>
    where
        F: Future<Output = Result<T>>,
    {
        self.with_operation(async {
            let _serial = self.serial_io().await?;
            self.run(retry, op).await
        })
        .await
    }

    fn remote(&self, rel: &[u8]) -> Vec<u8> {
        match (rel.is_empty(), self.root.last()) {
            (true, _) => self.root.clone(),
            (false, Some(b'/')) => [&self.root[..], rel].concat(),
            (false, _) => [&self.root[..], b"/", rel].concat(),
        }
    }

    fn path_of(&self, ino: Ino) -> Result<Arc<[u8]>> {
        self.state().inodes.path(ino).ok_or(Error::NotFound)
    }

    /// Relative path of `name` in `parent`.
    fn child(&self, parent: Ino, name: &[u8]) -> Result<Vec<u8>> {
        check_name(name)?;
        Ok(join(&self.path_of(parent)?, name))
    }

    async fn lstat_remote(&self, remote: &[u8]) -> Result<FileAttributes> {
        let ch = self.channels().await?;
        self.tick();
        Ok(ch.meta.lstat(remote.to_vec()).await?.attrs)
    }

    /// `lstat`, then `stat` for a link when following symlinks; a dangling link keeps its
    /// own attributes.
    async fn fetch(&self, rel: &[u8]) -> Result<FileAttributes> {
        let remote = self.remote(rel);
        let l = self.lstat_remote(&remote).await?;
        if !self.follow_symlinks || !l.is_symlink() {
            return Ok(l);
        }
        let ch = self.channels().await?;
        self.tick();
        match ch.meta.stat(remote).await.map_err(Error::from) {
            Ok(a) => Ok(a.attrs),
            Err(Error::SessionLost) => Err(Error::SessionLost),
            Err(_) => Ok(l),
        }
    }

    /// Fresh attributes of `rel`, cached; a missing path goes to the negative cache.
    async fn load(&self, rel: &[u8]) -> Result<Attr> {
        let since = self.state().since();
        let r = self.fetch(rel).await;
        self.fetch_paused().await;
        let mut st = self.state();
        match r {
            Ok(a) => {
                let attr = Attr::from_sftp(st.inodes.ino(rel), &a);
                let (attr, _) = st.settle(since, attr, Instant::now());
                st.negative.remove(&rel.to_vec());
                Ok(attr)
            }
            Err(Error::NotFound) => {
                if st.epoch == since.0 && !rel.is_empty() {
                    st.negative.insert(rel.to_vec(), (), Instant::now());
                }
                Err(Error::NotFound)
            }
            Err(e) => Err(e),
        }
    }

    /// Cached attributes of `rel`: `Some(Err(NotFound))` on a negative hit, `None` on a miss.
    fn cached(&self, rel: &[u8]) -> Option<Result<Attr>> {
        let st = self.state();
        let now = Instant::now();
        if st.negative.get(&rel.to_vec(), now).is_some() {
            return Some(Err(Error::NotFound));
        }
        let ino = st.inodes.get(rel)?;
        st.attrs.get(&ino, now).map(Ok)
    }

    async fn lookup_rel(&self, rel: &[u8]) -> Result<Attr> {
        match self.cached(rel) {
            Some(r) => r,
            None => self.load(rel).await,
        }
    }

    /// Drops what a mutation of `rel` makes stale: its attributes and listing, its parent's
    /// attributes (mtime) and listing, its negative entry.
    fn invalidate(st: &mut State, rel: &[u8]) {
        if let Some(ino) = st.inodes.get(rel) {
            st.attrs.remove(&ino);
            st.listings.remove(&ino);
            st.buffers.remove(ino);
        }
        if let Some(parent) = st.inodes.get(parent_of(rel)) {
            st.listings.remove(&parent);
            st.attrs.remove(&parent);
        }
        st.negative.remove(&rel.to_vec());
        // ponytail: one global epoch; under bursts of concurrent mutations listings stop
        // being cached (READDIRPLUS pages re-list). Scope it per directory if that hurts.
        st.epoch += 1;
    }

    /// After a rename or symlink to `rel`. A success can make paths below `rel` appear (a
    /// directory moved or linked there), and negative entries are per path: they all go.
    fn mutated(st: &mut State, rel: &[u8], ok: bool) {
        Self::invalidate(st, rel);
        if ok {
            st.negative.clear();
        }
    }

    /// `SSH_FX_FAILURE` is ambiguous: refines an `Io` error to `AlreadyExists` when `rel` exists.
    async fn exists_or(&self, e: Error, rel: &[u8]) -> Error {
        match e {
            Error::Io(_) if self.lstat_remote(&self.remote(rel)).await.is_ok() => {
                Error::AlreadyExists
            }
            e => e,
        }
    }

    pub async fn lookup(&self, parent: Ino, name: &[u8]) -> Result<Attr> {
        self.run(true, || self.lookup_once(parent, name)).await
    }

    async fn lookup_once(&self, parent: Ino, name: &[u8]) -> Result<Attr> {
        let rel = self.child(parent, name)?;
        if self.hidden(name) {
            return self.phantom_lookup(&rel);
        }
        self.lookup_rel(&rel).await
    }

    /// `path` is relative to the root, components separated by `/`.
    pub async fn lookup_path(&self, path: &[u8]) -> Result<Attr> {
        self.run(true, || async move {
            let mut attr = self.getattr_once(inodes::ROOT).await?;
            for name in path.split(|&b| b == b'/').filter(|c| !c.is_empty()) {
                attr = self.lookup_once(attr.ino, name).await?;
            }
            Ok(attr)
        })
        .await
    }

    /// Ino of `ino`'s parent directory; the root is its own parent.
    pub fn parent(&self, ino: Ino) -> Result<Ino> {
        let mut st = self.state();
        let rel = st.inodes.path(ino).ok_or(Error::NotFound)?;
        Ok(st.inodes.ino(parent_of(&rel)))
    }

    pub async fn getattr(&self, ino: Ino) -> Result<Attr> {
        self.run(true, || self.getattr_once(ino)).await
    }

    /// Size-sensitive WinFsp operations must bypass the attribute cache.
    #[cfg(windows)]
    pub(crate) async fn getattr_fresh(&self, ino: Ino) -> Result<Attr> {
        self.run(true, || async {
            if let Some(a) = self.phantom_attr(ino) {
                return Ok(a);
            }
            let rel = self.path_of(ino)?;
            self.load(&rel).await
        })
        .await
    }

    /// Actual type of a file, even when the mount follows symlinks. Do not cache this in
    /// the followed attribute cache. WinFsp uses it to select unlink vs rmdir.
    #[cfg(windows)]
    pub(crate) async fn lstat_kind(&self, ino: Ino) -> Result<FileKind> {
        self.run(true, || async {
            if self.phantom_attr(ino).is_some() {
                return Ok(FileKind::File);
            }
            let rel = self.path_of(ino)?;
            let attr = self.lstat_remote(&self.remote(&rel)).await?;
            Ok(Attr::from_sftp(ino, &attr).kind)
        })
        .await
    }

    async fn getattr_once(&self, ino: Ino) -> Result<Attr> {
        if let Some(a) = self.state().attrs.get(&ino, Instant::now()) {
            return Ok(a);
        }
        if let Some(a) = self.phantom_attr(ino) {
            return Ok(a);
        }
        let rel = self.path_of(ino)?;
        self.load(&rel).await
    }

    pub async fn readdir(&self, ino: Ino) -> Result<Arc<Listing>> {
        self.run_serial(true, || self.readdir_once(ino)).await
    }

    async fn readdir_once(&self, ino: Ino) -> Result<Arc<Listing>> {
        if let Some(l) = self.state().listings.get(&ino, Instant::now()) {
            return Ok(l);
        }
        let dir = self.path_of(ino)?;
        let since = self.state().since();
        let ch = self.channels().await?;
        let mut files = self.list_remote(&ch, self.remote(&dir)).await?;
        files.retain(|f| !self.hidden(f.filename.as_bytes()));
        if self.follow_symlinks {
            for f in files.iter_mut().filter(|f| f.attrs.is_symlink()) {
                let target = self.remote(&join(&dir, f.filename.as_bytes()));
                self.tick();
                match ch.meta.stat(target).await.map_err(Error::from) {
                    Ok(a) => f.attrs = a.attrs,
                    Err(Error::SessionLost) => return Err(Error::SessionLost),
                    Err(_) => {} // dangling link: keep the lstat attributes
                }
            }
        }
        self.fetch_paused().await;

        let now = Instant::now();
        let mut st = self.state();
        // Cached only when every entry's fetched attributes are: never under a new stamp with
        // attributes from one of our writes, or after an invalidation.
        let mut fresh = st.epoch == since.0;
        let mut entries = Vec::with_capacity(files.len());
        for f in files {
            let rel = join(&dir, f.filename.as_bytes());
            let attr = Attr::from_sftp(st.inodes.ino(&rel), &f.attrs);
            let (attr, cached) = st.settle(since, attr, now);
            fresh &= cached;
            st.negative.remove(&rel);
            entries.push(DirEntry {
                name: f.filename.into_bytes(),
                attr,
            });
        }
        entries.sort_unstable_by_key(|e| e.attr.ino);
        let listing = Arc::new(Listing { entries });
        if fresh {
            st.listings.insert(ino, listing.clone(), now);
        }
        Ok(listing)
    }

    /// Entries of the remote directory `remote`, without `.` and `..`.
    async fn list_remote(&self, ch: &SftpChannels, remote: Vec<u8>) -> Result<Vec<File>> {
        self.tick();
        let handle = ch.meta.opendir(remote).await?.handle;
        let mut files = Vec::new();
        let read = loop {
            self.tick();
            match ch.meta.readdir(handle.clone()).await {
                Ok(name) => files.extend(name.files),
                Err(e) if is_eof(&e) => break Ok(()),
                Err(e) => break Err(Error::from(e)),
            }
        };
        self.tick();
        let closed = ch.meta.close(handle).await;
        read?;
        closed?;
        files.retain(|f| f.filename.as_bytes() != b"." && f.filename.as_bytes() != b"..");
        Ok(files)
    }

    pub async fn readlink(&self, ino: Ino) -> Result<Vec<u8>> {
        self.run(true, || self.readlink_once(ino)).await
    }

    async fn readlink_once(&self, ino: Ino) -> Result<Vec<u8>> {
        let remote = self.remote(&self.path_of(ino)?);
        let ch = self.channels().await?;
        self.tick();
        let name = ch.meta.readlink(remote).await?;
        let file = name.files.into_iter().next();
        Ok(file
            .ok_or_else(|| Error::Io("empty readlink reply".into()))?
            .filename
            .into_bytes())
    }

    /// `Unsupported` when the server does not announce `statvfs@openssh.com`.
    pub async fn statfs(&self) -> Result<StatFs> {
        self.run(true, || self.statfs_once()).await
    }

    async fn statfs_once(&self) -> Result<StatFs> {
        let ch = self.channels().await?;
        if !ch.ext.statvfs {
            return Err(Error::Unsupported);
        }
        self.tick();
        let v = ch.meta.statvfs(self.root.clone()).await?;
        Ok(StatFs {
            total: v.blocks.saturating_mul(v.fragment_size),
            free: v.blocks_avail.saturating_mul(v.fragment_size),
            block_size: u32::try_from(v.block_size).unwrap_or(u32::MAX),
        })
    }

    pub async fn setattr(&self, ino: Ino, set: SetAttr) -> Result<Attr> {
        self.run_serial(true, || self.setattr_once(ino, set)).await
    }

    async fn setattr_once(&self, ino: Ino, set: SetAttr) -> Result<Attr> {
        if let Some(r) = self.phantom_setattr(ino, set) {
            return r;
        }
        let rel = self.path_of(ino)?;
        // SFTP v3 sets atime and mtime together: the missing one keeps its current value.
        let (atime, mtime) = match (set.atime, set.mtime) {
            (None, None) => (None, None),
            (Some(a), Some(m)) => (Some(a), Some(m)),
            (a, m) => {
                let cur = self.getattr_once(ino).await?;
                (Some(a.unwrap_or(cur.atime)), Some(m.unwrap_or(cur.mtime)))
            }
        };
        let attrs = FileAttributes {
            size: set.size,
            permissions: set.perm.map(u32::from),
            atime: atime.map(sftp_time),
            mtime: mtime.map(sftp_time),
            ..FileAttributes::empty()
        };
        let ch = self.channels().await?;
        self.close_conflicts(&ch).await?;
        self.tick();
        let r = ch.meta.setstat(self.remote(&rel), attrs).await;
        Self::invalidate(&mut self.state(), &rel);
        r?;
        self.load(&rel).await
    }

    pub async fn create(
        &self,
        parent: Ino,
        name: &[u8],
        perm: u16,
        exclusive: bool,
        truncate: bool,
    ) -> Result<Attr> {
        self.run_serial(false, || {
            self.create_once(parent, name, perm, exclusive, truncate)
        })
        .await
    }

    async fn create_once(
        &self,
        parent: Ino,
        name: &[u8],
        perm: u16,
        exclusive: bool,
        truncate: bool,
    ) -> Result<Attr> {
        let rel = self.child(parent, name)?;
        if self.hidden(name) {
            return self.phantom_create(&rel, perm, exclusive, truncate);
        }
        let remote = self.remote(&rel);
        let mut flags = OpenFlags::CREATE | OpenFlags::WRITE;
        if exclusive {
            flags |= OpenFlags::EXCLUDE;
        } else if truncate {
            flags |= OpenFlags::TRUNCATE;
        }
        let attrs = FileAttributes {
            permissions: Some(perm.into()),
            ..FileAttributes::empty()
        };
        let ino = self.state().inodes.ino(&rel);
        let ch = self.channels().await?;
        self.close_conflicts(&ch).await?;
        let chan = ch.chan_for(ino);
        self.tick();
        let opened = ch.data[chan]
            .open(remote, flags, attrs)
            .await
            .map_err(Error::from);
        {
            let mut st = self.state();
            Self::invalidate(&mut st, &rel);
            // A successful exclusive create proves any handle cached for `ino`, in either
            // mode, belongs to a file removed behind our back.
            if exclusive && opened.is_ok() {
                let stale = st.handles.take(ino);
                st.released.extend(stale);
                // Their unsynced writes went with that file: no false alarm on the next fsync.
                st.unsynced.remove(&ino);
            }
        }
        let handle = match opened {
            Ok(h) => h.handle,
            Err(e) if exclusive => return Err(self.exists_or(e, &rel).await),
            Err(e) => return Err(e),
        };
        // Kept as the inode's write handle: NFS has no open, and a file created read-only
        // (git: O_CREAT | O_WRONLY, 0444) must stay writable by its creator. Moved meanwhile:
        // released, and the attributes below say what `rel` is now.
        // ponytail: only while the handle stays cached: after HANDLE_IDLE without a write, or
        // once evicted (over HANDLE_CACHE_CAP handles, e.g. more than 256 creates before their
        // first write), the reopen fails PermissionDenied (mode set read-only later, long-idle
        // writers).
        let _ = self.cache_handle(
            ino,
            OpenMode::Write,
            &rel,
            Arc::new(OpenHandle {
                chan,
                generation: ch.generation,
                handle,
            }),
        );
        self.load(&rel).await
    }

    pub async fn mkdir(&self, parent: Ino, name: &[u8], perm: u16) -> Result<Attr> {
        self.run_serial(false, || self.mkdir_once(parent, name, perm))
            .await
    }

    async fn mkdir_once(&self, parent: Ino, name: &[u8], perm: u16) -> Result<Attr> {
        let rel = self.child(parent, name)?;
        if self.hidden(name) {
            return Err(Error::PermissionDenied);
        }
        let attrs = FileAttributes {
            permissions: Some(perm.into()),
            ..FileAttributes::empty()
        };
        let ch = self.channels().await?;
        self.close_conflicts(&ch).await?;
        self.tick();
        let r = ch.meta.mkdir(self.remote(&rel), attrs).await;
        Self::invalidate(&mut self.state(), &rel);
        if let Err(e) = r {
            return Err(self.exists_or(e.into(), &rel).await);
        }
        self.load(&rel).await
    }

    pub async fn symlink(&self, parent: Ino, name: &[u8], target: &[u8]) -> Result<Attr> {
        self.run_serial(false, || self.symlink_once(parent, name, target))
            .await
    }

    async fn symlink_once(&self, parent: Ino, name: &[u8], target: &[u8]) -> Result<Attr> {
        let rel = self.child(parent, name)?;
        if self.hidden(name) {
            return Err(Error::PermissionDenied);
        }
        let ch = self.channels().await?;
        self.close_conflicts(&ch).await?;
        self.tick();
        // OpenSSH's sftp-server reads SSH_FXP_SYMLINK's two paths in reverse order
        // (target first), contrary to the draft; russh-sftp sends them in draft order.
        let r = ch.meta.symlink(target.to_vec(), self.remote(&rel)).await;
        Self::mutated(&mut self.state(), &rel, r.is_ok());
        if let Err(e) = r {
            return Err(self.exists_or(e.into(), &rel).await);
        }
        self.load(&rel).await
    }

    pub async fn remove(&self, parent: Ino, name: &[u8]) -> Result<()> {
        self.run_serial(false, || self.remove_once(parent, name))
            .await
    }

    async fn remove_once(&self, parent: Ino, name: &[u8]) -> Result<()> {
        let rel = self.child(parent, name)?;
        if self.hidden(name) {
            return self.phantom_remove(&rel);
        }
        let ch = self.channels().await?;
        self.close_conflicts(&ch).await?;
        self.tick();
        let mut r = ch
            .meta
            .remove(self.remote(&rel))
            .await
            .map(drop)
            .map_err(Error::from);
        if self.restricted_io.is_some() && matches!(r, Err(Error::Io(_) | Error::PermissionDenied))
        {
            // Win32 OpenSSH's REMOVE calls _wunlink (DeleteFileW), which refuses directory
            // symlinks. RMDIR calls _wrmdir (RemoveDirectoryW), which unlinks a directory
            // symlink, not its target. Only retry this case, with fresh nonfollowing and
            // following metadata from these same channels; never recursively delete.
            let remote = self.remote(&rel);
            let directory_symlink = async {
                self.tick();
                let actual = ch.meta.lstat(remote.clone()).await?.attrs;
                if !actual.is_symlink() {
                    return Ok::<_, Error>(false);
                }
                self.tick();
                Ok(ch.meta.stat(remote.clone()).await?.attrs.is_dir())
            }
            .await;
            match directory_symlink {
                Ok(true) => {
                    self.tick();
                    r = ch.meta.rmdir(remote).await.map(drop).map_err(Error::from);
                }
                Err(Error::SessionLost) => r = Err(Error::SessionLost),
                _ => {}
            }
        }
        self.removed(&rel, r)
    }

    pub async fn rmdir(&self, parent: Ino, name: &[u8]) -> Result<()> {
        self.run_serial(false, || self.rmdir_once(parent, name))
            .await
    }

    async fn rmdir_once(&self, parent: Ino, name: &[u8]) -> Result<()> {
        let rel = self.child(parent, name)?;
        if self.hidden(name) {
            return Err(Error::NotFound);
        }
        let ch = self.channels().await?;
        self.close_conflicts(&ch).await?;
        let r = self.rmdir_remote(&ch, &rel).await;
        // Hidden leftovers (`._*` written by the Finder) would make an empty-looking directory
        // impossible to remove: drop them, only when nothing else remains, and retry once.
        if !(self.hide_macos_metadata && matches!(r, Err(Error::NotEmpty))) {
            return r;
        }
        if !self.clear_metadata(&ch, &rel).await? {
            return r;
        }
        self.rmdir_remote(&ch, &rel).await
    }

    async fn rmdir_remote(&self, ch: &SftpChannels, rel: &[u8]) -> Result<()> {
        self.tick();
        let r = ch.meta.rmdir(self.remote(rel)).await;
        match self.removed(rel, r.map(drop).map_err(Error::from)) {
            Err(e) => Err(match self.exists_or(e, rel).await {
                Error::AlreadyExists => Error::NotEmpty,
                e => e,
            }),
            ok => ok,
        }
    }

    /// Removes the entries of directory `rel` if they are all macOS metadata; `false`, removing
    /// nothing, otherwise.
    // ponytail: removes files only; a metadata-named directory fails the removal (`Io`).
    async fn clear_metadata(&self, ch: &SftpChannels, rel: &[u8]) -> Result<bool> {
        let remote = self.remote(rel);
        let files = self.list_remote(ch, remote.clone()).await?;
        if !files
            .iter()
            .all(|f| is_macos_metadata(f.filename.as_bytes()))
        {
            return Ok(false);
        }
        for f in files {
            self.tick();
            ch.meta.remove(join(&remote, f.filename.as_bytes())).await?;
        }
        Ok(true)
    }

    /// Removal done (or already done: `NotFound`): `rel` and its subtree lose their inos, and
    /// its unsynced writes are beyond reach. Refused: the entry still exists, only its caches go.
    fn removed(&self, rel: &[u8], r: Result<()>) -> Result<()> {
        let mut st = self.state();
        Self::invalidate(&mut st, rel);
        if matches!(r, Ok(()) | Err(Error::NotFound)) {
            if let Some(ino) = st.inodes.get(rel) {
                let gone = st.handles.take(ino);
                st.released.extend(gone);
                st.unsynced.remove(&ino);
                st.written.remove(&ino);
            }
            st.inodes.forget(rel);
            st.overlay.forget(rel);
        }
        r
    }

    pub async fn rename(
        &self,
        from_parent: Ino,
        from_name: &[u8],
        to_parent: Ino,
        to_name: &[u8],
    ) -> Result<()> {
        self.run_serial(false, || {
            self.rename_once(from_parent, from_name, to_parent, to_name)
        })
        .await
    }

    async fn rename_once(
        &self,
        from_parent: Ino,
        from_name: &[u8],
        to_parent: Ino,
        to_name: &[u8],
    ) -> Result<()> {
        let from = self.child(from_parent, from_name)?;
        let to = self.child(to_parent, to_name)?;
        match (self.hidden(from_name), self.hidden(to_name)) {
            (true, true) => return self.phantom_rename(&from, &to),
            (true, false) | (false, true) => return Err(Error::PermissionDenied),
            (false, false) => {}
        }
        let (rfrom, rto) = (self.remote(&from), self.remote(&to));
        let ch = self.channels().await?;
        self.close_conflicts(&ch).await?;
        let r = if ch.ext.posix_rename {
            self.tick();
            ch.meta
                .posix_rename(rfrom, rto)
                .await
                .map(drop)
                .map_err(Error::from)
        } else if from == to {
            return Ok(());
        } else {
            // Plain SFTP rename refuses an existing target with SSH_FX_FAILURE (`Io`), its only
            // "target exists" signal: only then, and if the target does exist, remove it and
            // retry. Any other error (missing source, denied) leaves the target alone.
            self.tick();
            match ch
                .meta
                .rename(rfrom.clone(), rto.clone())
                .await
                .map_err(Error::from)
            {
                Err(e @ Error::Io(_)) => {
                    if self.lstat_remote(&rto).await.is_err() {
                        return Err(e);
                    }
                    self.tick();
                    ch.meta.remove(rto.clone()).await?;
                    self.tick();
                    ch.meta
                        .rename(rfrom, rto)
                        .await
                        .map(drop)
                        .map_err(Error::from)
                }
                r => r.map(drop),
            }
        };
        let mut st = self.state();
        // Before `InodeTable::rename`, which drops the overwritten target's ino.
        Self::mutated(&mut st, &to, r.is_ok());
        Self::invalidate(&mut st, &from);
        if r.is_ok() {
            // The overwritten target's handles and unsynced writes: its ino goes with
            // `InodeTable::rename`.
            if from != to
                && let Some(target) = st.inodes.get(&to)
            {
                let gone = st.handles.take(target);
                st.released.extend(gone);
                st.unsynced.remove(&target);
                st.written.remove(&target);
            }
            st.inodes.rename(&from, &to);
            st.overlay.rename(&from, &to);
        }
        drop(st);
        r
    }
}

#[cfg(test)]
mod deadline_tests {
    use super::*;
    use tokio::time::{Duration, Instant};

    #[tokio::test]
    async fn nested_operation_cannot_restart_expired_lock_budget() {
        let lock = tokio::sync::Mutex::new(());
        let held = lock.lock().await;
        // A reconnect wait already consumed the original deadline. A nested op
        // starting now must not give itself another window while the lock is busy.
        let expired = Instant::now() - Duration::from_secs(1);
        operation_scope(|| (expired, true), async {
            operation_scope(|| (Instant::now() + Duration::from_secs(10), true), async {
                let (deadline, _) = OPERATION.get();
                // An independent watchdog keeps this test fast even if scope resets.
                let result = tokio::time::timeout(
                    Duration::from_millis(100),
                    tokio::time::timeout_at(deadline, lock.lock()),
                )
                .await;
                assert!(matches!(result, Ok(Err(_))));
            })
            .await;
        })
        .await;
        drop(held);
    }
}

#[cfg(test)]
mod tests {
    use super::is_macos_metadata;

    #[test]
    fn hidden_names_rule() {
        for name in [&b".DS_Store"[..], b"._a", b"._"] {
            assert!(
                is_macos_metadata(name),
                "{:?}",
                String::from_utf8_lossy(name)
            );
        }
        for name in [&b".DS_Store2"[..], b"a._b", b"_.a", b".ds_store"] {
            assert!(
                !is_macos_metadata(name),
                "{:?}",
                String::from_utf8_lossy(name)
            );
        }
    }
}
