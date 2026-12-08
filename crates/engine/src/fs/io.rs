//! File I/O: cached handles, parallel reads with read-ahead, acknowledged writes, fsync.

use std::collections::VecDeque;
use std::ops::Range;
use std::pin::pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::future::{Shared, join_all, try_join_all};
use futures::{FutureExt, StreamExt, stream};
use russh_sftp::protocol::{FileAttributes, OpenFlags};
use tokio::sync::{broadcast, oneshot};

use super::attr::sftp_time;
use super::handles::{OpenHandle, OpenMode};
use super::inodes::Ino;
use super::readahead::ReadAhead;
use super::{Attr, RemoteFs, is_eof, parent_of};
use crate::config::{HANDLE_SWEEP, READ_INFLIGHT, READAHEAD_BUFFERS, READAHEAD_TTL};
use crate::error::{Error, ErrorKind, Result};
use crate::ssh::SftpChannels;

/// SSH_FXP_WRITE bytes around the data and the handle: length 4 + type 1 + id 4
/// + handle length 4 + offset 8 + data length 4.
const WRITE_FRAMING: u64 = 25;

/// One inode's read-ahead: its sequential-read detector, then one contiguous buffer
/// (`chunks` cover `start..end`) followed by at most one fetch in flight (`end..stop`).
#[derive(Default)]
pub(super) struct Prefetch {
    ra: ReadAhead,
    start: u64,
    end: u64,
    /// SFTP DATA payloads as received, each stamped with the end of its fetch.
    chunks: VecDeque<(Instant, Vec<u8>)>,
    /// The file ended at `end` when it was fetched.
    eof: bool,
    inflight: Option<InFlight>,
}

struct InFlight {
    id: u64,
    stop: u64,
    /// Resolves when the fetch is over, whatever its outcome.
    done: Shared<oneshot::Receiver<()>>,
}

impl Prefetch {
    /// Appends the buffered bytes of `pos..end` to `out`; returns the position reached.
    fn copy(&self, mut pos: u64, end: u64, out: &mut Vec<u8>) -> u64 {
        let mut at = self.start;
        for (_, c) in &self.chunks {
            let next = at + c.len() as u64;
            if at <= pos && pos < next && pos < end {
                let stop = end.min(next);
                out.extend_from_slice(&c[(pos - at) as usize..(stop - at) as usize]);
                pos = stop;
            }
            at = next;
        }
        pos
    }

    /// Drops the chunks fetched `READAHEAD_TTL` ago or more: each chunk's own age, so a
    /// buffer kept fed by later fetches never serves an old head.
    /// Chunks are appended in fetch order: the stale ones are a prefix, the rest stays
    /// contiguous. A slow reader then refetches what it had not reached yet.
    fn drop_stale(&mut self, now: Instant) {
        let mut dropped = false;
        while let Some((at, c)) = self.chunks.front()
            && now.duration_since(*at) >= READAHEAD_TTL
        {
            self.start += c.len() as u64;
            self.chunks.pop_front();
            dropped = true;
        }
        if dropped && self.chunks.is_empty() {
            self.eof = false;
        }
    }

    /// The fetch in flight that will hold byte `pos`.
    fn pending(&self, pos: u64) -> Option<Shared<oneshot::Receiver<()>>> {
        let f = self.inflight.as_ref()?;
        (self.end <= pos && pos < f.stop).then(|| f.done.clone())
    }

    /// Empties the buffer, now starting at `at`; a fetch in flight is forgotten.
    fn reset(&mut self, at: u64) {
        (self.start, self.end, self.eof, self.inflight) = (at, at, false, None);
        self.chunks.clear();
    }

    /// After a sequential read at `offset`, ReadAhead `want`s a range starting at the read's
    /// end. Keeps the buffer if it reaches that start, drops the chunks before `offset`, and
    /// returns the part to fetch beyond what is buffered or in flight: one fetch at a time, in
    /// whole `step`s (SFTP reads) unless it ends the file. At the cap each sequential read adds
    /// only its length to the tail: small reads are batched until the tail is worth a `step`.
    // ponytail: a reader slower than about READAHEAD_MAX / READAHEAD_TTL (1.6 MiB/s) sees the
    // head expire before it gets there: `want.start < self.start` then resets the buffer and
    // its fresh tail goes too. Each byte is fetched 1 + (READAHEAD_MAX / READAHEAD_TTL) / rate
    // times: 2 at 1.6 MiB/s, 2.6 at 1 MiB/s, unbounded as the reader slows. Shrink the window
    // when unread chunks expire if such readers matter.
    fn plan(&mut self, offset: u64, want: Range<u64>, step: u64, size: u64) -> Option<Range<u64>> {
        let covered = self.inflight.as_ref().map_or(self.end, |f| f.stop);
        if want.start < self.start || want.start > covered {
            self.reset(want.start);
        }
        while let Some((_, c)) = self.chunks.front()
            && self.start + c.len() as u64 <= offset
        {
            self.start += c.len() as u64;
            self.chunks.pop_front();
        }
        if self.eof || self.inflight.is_some() || want.end <= self.end {
            return None;
        }
        let stop = if want.end >= size {
            want.end
        } else {
            self.end + (want.end - self.end) / step * step
        };
        (stop > self.end).then_some(self.end..stop)
    }
}

/// Read-ahead state of the inodes read last, most recent last.
// ponytail: bounded by buffer count, not bytes: READAHEAD_BUFFERS × (READAHEAD_MAX + the last
// read's length + one SFTP read), about 150 MiB at worst with 1 MiB reads; bound it by bytes
// if the worker's memory matters.
#[derive(Default)]
pub(super) struct ReadBuffers {
    lru: Vec<(Ino, Prefetch)>,
    fetches: u64,
}

impl ReadBuffers {
    fn touch(&mut self, ino: Ino) -> &mut Prefetch {
        let entry = match self.lru.iter().position(|(i, _)| *i == ino) {
            Some(k) => self.lru.remove(k),
            None => {
                if self.lru.len() >= READAHEAD_BUFFERS {
                    self.lru.remove(0);
                }
                (ino, Prefetch::default())
            }
        };
        self.lru.push(entry);
        &mut self.lru.last_mut().unwrap().1
    }

    fn get(&mut self, ino: Ino) -> Option<&mut Prefetch> {
        self.lru.iter_mut().find(|(i, _)| *i == ino).map(|(_, b)| b)
    }

    pub(super) fn remove(&mut self, ino: Ino) {
        self.lru.retain(|(i, _)| *i != ino);
    }

    /// Drops every buffer; the fetches in flight find theirs gone.
    pub(super) fn clear(&mut self) {
        self.lru.clear();
    }
}

/// An inode's acknowledged writes, in the server's page cache only until an fsync: after a
/// reconnection the server may have restarted and lost them (spec §3, continuity).
pub(super) struct Unsynced {
    /// Session generation of the oldest.
    generation: u64,
    /// `State::writes` at the latest.
    write: u64,
}

/// Every `HANDLE_SWEEP`, closes the idle cached handles and the released ones nobody holds any
/// more. Ends with the `RemoteFs`.
pub(super) async fn sweep(fs: Weak<RemoteFs>) {
    let mut tick = tokio::time::interval(HANDLE_SWEEP);
    loop {
        tick.tick().await;
        let Some(fs) = fs.upgrade() else { return };
        fs.close_idle().await;
    }
}

/// Appends `parts` to `out`, moving the first one in when `out` is empty.
fn append(out: &mut Vec<u8>, parts: Vec<Vec<u8>>) {
    let mut parts = parts.into_iter();
    if out.is_empty()
        && let Some(first) = parts.next()
    {
        *out = first;
    }
    out.reserve(parts.as_slice().iter().map(Vec::len).sum());
    parts.for_each(|p| out.extend_from_slice(&p));
}

impl RemoteFs {
    /// Up to `len` bytes at `offset`; a short read comes with `eof = true`.
    pub async fn read(
        self: &Arc<Self>,
        ino: Ino,
        offset: u64,
        len: u32,
    ) -> Result<(Vec<u8>, bool)> {
        if let Some(r) = self.phantom_read(ino, offset, len) {
            return Ok(r);
        }
        self.run(true, || self.read_once(ino, offset, len)).await
    }

    async fn read_once(
        self: &Arc<Self>,
        ino: Ino,
        offset: u64,
        len: u32,
    ) -> Result<(Vec<u8>, bool)> {
        let end = offset.saturating_add(len.into());
        let mut out = Vec::new();
        let mut pos = offset;
        // Buffered bytes first, waiting (once) for the fetch in flight that holds the next one.
        let mut waited = false;
        loop {
            let pending = {
                let mut st = self.state();
                let b = st.buffers.touch(ino);
                b.drop_stale(Instant::now());
                pos = b.copy(pos, end, &mut out);
                if pos == end || waited {
                    None
                } else {
                    b.pending(pos)
                }
            };
            let Some(done) = pending else { break };
            let _ = tokio::time::timeout_at(self.operation_deadline(), done).await;
            waited = true;
        }
        let mut eof = false;
        if pos < end {
            let (parts, e) = self.read_at(ino, pos..end).await?;
            append(&mut out, parts);
            eof = e;
        }
        self.read_ahead(ino, offset, len, eof);
        Ok((out, eof))
    }

    /// Feeds the read to the inode's ReadAhead and starts the fetch it calls for.
    fn read_ahead(self: &Arc<Self>, ino: Ino, offset: u64, len: u32, eof: bool) {
        let step = u64::from(self.session.extensions().read_len);
        let mut st = self.state();
        let size = st
            .attrs
            .get(&ino, Instant::now())
            .map_or(u64::MAX, |a| a.size);
        st.buffers.fetches += 1;
        let id = st.buffers.fetches;
        let b = st.buffers.touch(ino);
        let range = match b.ra.on_read(offset, len, size) {
            Some(want) if !eof => b.plan(offset, want, step, size),
            // A random read or the end of the file: nothing worth keeping.
            _ => {
                b.reset(0);
                None
            }
        };
        let Some(range) = range else { return };
        let (tx, rx) = oneshot::channel();
        b.inflight = Some(InFlight {
            id,
            stop: range.end,
            done: rx.shared(),
        });
        drop(st);
        let fs = self.clone();
        tokio::spawn(async move {
            let r = fs.read_at(ino, range).await;
            let mut st = fs.state();
            if let Some(b) = st.buffers.get(ino)
                && b.inflight.as_ref().is_some_and(|f| f.id == id)
            {
                b.inflight = None;
                // A failed fetch leaves the bytes to the reads, which report the error.
                if let Ok((parts, eof)) = r {
                    let now = Instant::now();
                    for p in parts {
                        b.end += p.len() as u64;
                        b.chunks.push_back((now, p));
                    }
                    b.eof = eof;
                }
            }
            drop(st);
            drop(tx);
        });
    }

    async fn read_at(&self, ino: Ino, r: Range<u64>) -> Result<(Vec<Vec<u8>>, bool)> {
        self.with_operation(async {
            let _serial = self.serial_io().await?;
            let ch = self.channels().await?;
            let h = self.handle(&ch, ino, OpenMode::Read).await?;
            self.read_range(&ch, &h, r).await
        })
        .await
    }

    /// Reads `r` with `read_len` requests, `READ_INFLIGHT` at a time; returns the DATA
    /// payloads in order, and `true` when the file ends first.
    async fn read_range(
        &self,
        ch: &SftpChannels,
        h: &OpenHandle,
        r: Range<u64>,
    ) -> Result<(Vec<Vec<u8>>, bool)> {
        let sftp = &ch.data[h.chan];
        let step = u64::from(ch.ext.read_len);
        let end = r.end;
        let mut parts = Vec::new();
        let mut pos = r.start;
        while pos < end {
            let reads = stream::iter((pos..end).step_by(step as usize))
                .map(|o| {
                    let len = step.min(end - o) as u32;
                    self.tick();
                    async move {
                        match sftp.read(h.handle.clone(), o, len).await {
                            // A reply longer than asked is the server's bug: never past `end`.
                            Ok(mut d) => {
                                d.data.truncate(len as usize);
                                Ok((!d.data.is_empty()).then_some(d.data))
                            }
                            Err(e) if is_eof(&e) => Ok(None),
                            Err(e) => Err(Error::from(e)),
                        }
                    }
                })
                .buffered(READ_INFLIGHT)
                .peekable();
            let mut reads = pin!(reads);
            while let Some(part) = reads.next().await {
                let Some(data) = part? else {
                    return Ok((parts, true));
                };
                let short = (data.len() as u64) < step.min(end - pos);
                pos += data.len() as u64;
                parts.push(data);
                if short {
                    // The file ends here if the next request says so; else ask again from `pos`.
                    if matches!(reads.as_mut().peek().await, Some(Ok(None))) {
                        return Ok((parts, true));
                    }
                    break;
                }
            }
        }
        Ok((parts, false))
    }

    /// Writes `data` at `offset` and returns once the server acknowledged every request.
    /// A failure is also published on `on_write_error`, once the retry failed too: a write
    /// replayed on a new session raises no false alarm.
    pub async fn write(&self, ino: Ino, offset: u64, data: &[u8]) -> Result<Attr> {
        if let Some(r) = self.phantom_write(ino, offset, data) {
            return r;
        }
        self.with_operation(async {
            let _serial = match self.serial_io().await {
                Ok(lock) => lock,
                Err(e) => {
                    self.report_write_error(ino, &e);
                    return Err(e);
                }
            };
            self.write_serialized(ino, offset, data).await
        })
        .await
    }

    async fn write_serialized(&self, ino: Ino, offset: u64, data: &[u8]) -> Result<Attr> {
        let rel = self.path_of(ino)?;
        // Generation of the session the first chunks went to: a replayed write keeps it, the
        // cautious choice, since some may have been acknowledged there.
        let generation = &AtomicU64::new(u64::MAX);
        let r = match offset.checked_add(data.len() as u64) {
            Some(end) => match self
                .run(true, move || async move {
                    let ch = self.channels().await?;
                    generation.fetch_min(ch.generation, Ordering::Relaxed);
                    self.write_acked(&ch, ino, offset, data).await
                })
                .await
            {
                Ok(()) => Ok(end),
                Err(e) => Err(self.classify_write_error(e, write_len(data)).await),
            },
            None => Err(Error::Io("write past the largest file offset".into())),
        };
        let end = match r {
            Ok(end) => end,
            Err(e) => {
                // The pipelined chunks before the failed one may have landed: the inode's
                // cached size and bytes go, by ino too since `rel` may have been renamed
                // meanwhile. Failures are rare: the epoch bump of a full invalidation costs
                // nothing and keeps a racing fetch from caching old state.
                let mut st = self.state();
                Self::invalidate(&mut st, &rel);
                st.attrs.remove(&ino);
                st.buffers.remove(ino);
                drop(st);
                // Without a subscriber there is nobody to tell.
                let _ = self.write_errors.send((rel.to_vec(), e.kind()));
                return Err(e);
            }
        };
        let cached = {
            let mut st = self.state();
            let generation = generation.load(Ordering::Relaxed);
            st.writes += 1;
            let write = st.writes;
            let u = st
                .unsynced
                .entry(ino)
                .or_insert(Unsynced { generation, write });
            u.generation = u.generation.min(generation);
            u.write = write;
            st.written.insert(ino, write);
            st.buffers.remove(ino);
            // The parent listing goes directly, without an epoch bump: a write adds or removes
            // no entry, and a bump per write would stop listings being cached during a copy.
            // `written` keeps a fetch racing the write from caching the old size or listing.
            if let Some(parent) = st.inodes.get(parent_of(&rel)) {
                st.listings.remove(&parent);
            }
            // In place, keeping the fetch's stamp: the server's values (mode, owner, a size
            // changed by others) are fetched again `CACHE_TTL` after the last fetch, however
            // often we write.
            st.attrs.update(&ino, Instant::now(), |a| {
                a.size = a.size.max(end);
                // Whole seconds, as the server reports it (SFTP v3).
                a.mtime = UNIX_EPOCH + Duration::from_secs(sftp_time(SystemTime::now()).into());
            })
        };
        match cached {
            Some(a) => Ok(a),
            None => match self.getattr(ino).await {
                Ok(a) => Ok(a),
                Err(e) => {
                    let e = self.classify_write_error(e, write_len(data)).await;
                    let _ = self.write_errors.send((rel.to_vec(), e.kind()));
                    Err(e)
                }
            },
        }
    }

    /// `DiskFull` for an `Io` write failure when the server reports less free space than the
    /// write needed; any other error, or a `statfs` failure (no `statvfs@openssh.com`), keeps `e`.
    // ponytail: server-side write failures only (a local lock-wait timeout or offset overflow is
    // no disk state). `statvfs` is asked about the mount root: a subdirectory on another file
    // system, a quota or inode exhaustion stay `Io`. Ask about the written file's path, or
    // map more statuses, if that ever misleads.
    async fn classify_write_error(&self, e: Error, write_len: u32) -> Error {
        if !matches!(e, Error::Io(_)) {
            return e;
        }
        match self.statfs().await {
            Ok(s) if s.free < u64::from(write_len) => Error::DiskFull,
            _ => e,
        }
    }

    /// `offset + data.len()` must not overflow (checked by `write`).
    async fn write_acked(
        &self,
        ch: &SftpChannels,
        ino: Ino,
        offset: u64,
        data: &[u8],
    ) -> Result<()> {
        let h = self.handle(ch, ino, OpenMode::Write).await?;
        let sftp = &ch.data[h.chan];
        let handle: &[u8] = h.handle.as_ref();
        // russh-sftp refuses a packet over the server's limit, framing and handle included.
        let room = ch.ext.packet_len.map_or(u64::MAX, |p| {
            p.saturating_sub(WRITE_FRAMING + handle.len() as u64)
        });
        let step = u64::from(ch.ext.write_len).min(room).max(1) as usize;
        let acks = data
            .chunks(step)
            .enumerate()
            .map(|(i, c)| {
                self.tick();
                // At most `offset + data.len()`: no overflow.
                sftp.write_nowait(handle, offset + (i * step) as u64, c)
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        try_join_all(acks).await?;
        Ok(())
    }

    /// `fsync@openssh.com` on the inode's write handle; `Unsupported` without the extension,
    /// never a success without a real fsync, except for a hidden file kept in memory. `Io`,
    /// once, when acknowledged writes are from an older session: the server may have lost
    /// them (also published on `on_write_error`).
    pub async fn fsync(&self, ino: Ino) -> Result<()> {
        if self.phantom_attr(ino).is_some() {
            return Ok(());
        }
        self.run_serial(true, || self.fsync_once(ino))
            .await
            .inspect_err(|e| self.report_write_error(ino, e))
    }

    async fn fsync_once(&self, ino: Ino) -> Result<()> {
        let ch = self.channels().await?;
        if !ch.ext.fsync {
            return Err(Error::Unsupported);
        }
        // ponytail: a reconnection without any real loss fails the fsync too. Keeping a copy
        // of the unsynced writes (bounded memory) to replay them after a reconnection, then
        // fsync, would avoid it; add it if these false alarms bother in practice.
        let write = {
            let mut st = self.state();
            match st.unsynced.get(&ino) {
                Some(u) if u.generation != ch.generation => {
                    st.unsynced.remove(&ino);
                    return Err(Error::Io(
                        "writes not made durable before a reconnection: content not guaranteed"
                            .into(),
                    ));
                }
                u => u.map(|u| u.write),
            }
        };
        let h = self.handle(&ch, ino, OpenMode::Write).await?;
        self.tick();
        ch.data[h.chan].fsync(h.handle.clone()).await?;
        // Durable: the writes acknowledged before it was sent. A later one keeps the mark.
        let mut st = self.state();
        if write.is_some() && st.unsynced.get(&ino).map(|u| u.write) == write {
            st.unsynced.remove(&ino);
        }
        Ok(())
    }

    /// Failed writes: path relative to the root, and why.
    pub fn on_write_error(&self) -> broadcast::Receiver<(Vec<u8>, ErrorKind)> {
        self.write_errors.subscribe()
    }

    /// Report a failed write or durability operation with its resolved relative path.
    pub(crate) fn report_write_error(&self, ino: Ino, error: &Error) {
        if let Ok(rel) = self.path_of(ino) {
            let _ = self.write_errors.send((rel.to_vec(), error.kind()));
        }
    }

    /// Cached handle of `ino` in `mode`, else opened on the inode's data channel and cached.
    /// Only one of `ch`'s session: handle ids are per server.
    async fn handle(&self, ch: &SftpChannels, ino: Ino, mode: OpenMode) -> Result<Arc<OpenHandle>> {
        if let Some(h) = self
            .state()
            .handles
            .get(ino, mode, Instant::now())
            .filter(|h| h.generation == ch.generation)
        {
            return Ok(h);
        }
        self.close_conflicts(ch).await?;
        let rel = self.path_of(ino)?;
        let chan = ch.chan_for(ino);
        let flags = match mode {
            OpenMode::Read => OpenFlags::READ,
            OpenMode::Write => OpenFlags::WRITE,
        };
        self.tick();
        let handle = ch.data[chan]
            .open(self.remote(&rel), flags, FileAttributes::empty())
            .await?
            .handle;
        self.cache_handle(
            ino,
            mode,
            &rel,
            Arc::new(OpenHandle {
                chan,
                generation: ch.generation,
                handle,
            }),
        )
    }

    /// Caches `h`, opened on `rel`, as the `mode` handle of `ino`; returns the cached handle.
    pub(super) fn cache_handle(
        &self,
        ino: Ino,
        mode: OpenMode,
        rel: &[u8],
        h: Arc<OpenHandle>,
    ) -> Result<Arc<OpenHandle>> {
        let mut st = self.state();
        // Opened on a session since replaced: dropped, never closed, since the new server may
        // give its id to another file.
        if h.generation != st.generation {
            return Err(Error::SessionLost);
        }
        // Renamed or removed while opening: `h` may be another file's, or none of `ino`'s.
        if st.inodes.path(ino).as_deref() != Some(rel) {
            st.released.push(h);
            return Err(Error::NotFound);
        }
        let now = Instant::now();
        // A concurrent caller cached one meanwhile: use it and release ours. Replacing it
        // would close a handle that caller may be using.
        if let Some(cached) = st.handles.get(ino, mode, now) {
            st.released.push(h);
            return Ok(cached);
        }
        let evicted = st.handles.insert(ino, mode, h.clone(), now);
        st.released.extend(evicted);
        Ok(h)
    }

    async fn close_idle(&self) {
        self.with_operation(async {
            let Ok(_serial) = self.serial_io().await else {
                return;
            };
            self.sweep_idle().await;
        })
        .await;
    }

    pub(super) async fn serial_io(&self) -> Result<Option<tokio::sync::MutexGuard<'_, ()>>> {
        match &self.restricted_io {
            Some(lock) => tokio::time::timeout_at(self.operation_deadline(), lock.lock())
                .await
                .map(Some)
                .map_err(|_| {
                    if self.session.is_up() {
                        // A busy lock alone is not evidence of a lost SSH transport.
                        Error::Io("waiting for serialized SFTP operation timed out".into())
                    } else {
                        Error::SessionLost
                    }
                }),
            None => Ok(None),
        }
    }

    /// Called while `serial_io` is held: Win32-OpenSSH can deny another open, even to
    /// the same SSH user, while a conflicting handle is open. Drain all handles before
    /// a cache miss or a path mutation (including symlink aliases and descendants).
    /// Closing is not fsync: preserve unsynced write marks.
    pub(super) async fn close_conflicts(&self, ch: &SftpChannels) -> Result<()> {
        if self.restricted_io.is_none() {
            return Ok(());
        }
        let handles = {
            let mut st = self.state();
            let cached = st.handles.drain();
            st.released.extend(cached);
            std::mem::take(&mut st.released)
        };
        // The per-server async lock excludes every operation that holds a file handle,
        // including the read-ahead task and sweeper. Use only this connection's IDs.
        for result in join_all(
            handles
                .iter()
                .filter(|h| h.generation == ch.generation)
                .map(|h| {
                    self.tick();
                    ch.data[h.chan].close(h.handle.clone())
                }),
        )
        .await
        {
            result?;
        }
        Ok(())
    }

    async fn sweep_idle(&self) {
        let idle: Vec<_> = {
            let mut st = self.state();
            let expired = st.handles.expire(Instant::now());
            st.released.extend(expired);
            st.released
                .extract_if(.., |h| Arc::strong_count(h) == 1)
                .collect()
        };
        if idle.is_empty() {
            return;
        }
        // Without a session the handles are gone with it.
        let Ok(ch) = self.channels().await else {
            return;
        };
        // Best effort: a failed close leaves nothing to retry. An older session's handles are
        // dropped, never closed on this one, whose server may give their ids to other files.
        join_all(
            idle.iter()
                .filter(|h| h.generation == ch.generation)
                .map(|h| {
                    self.tick();
                    ch.data[h.chan].close(h.handle.clone())
                }),
        )
        .await;
    }
}

fn write_len(data: &[u8]) -> u32 {
    u32::try_from(data.len()).unwrap_or(u32::MAX)
}
