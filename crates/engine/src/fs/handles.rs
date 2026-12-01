use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub use russh_sftp::protocol::SftpHandle;

use super::inodes::Ino;

#[derive(Hash, Eq, PartialEq, Clone, Copy, Debug)]
pub enum OpenMode {
    Read,
    Write,
}

/// An SFTP handle, the data channel that opened it (handles are per `sftp-server` process)
/// and the session generation of that channel.
#[derive(Debug)]
pub struct OpenHandle {
    pub chan: usize,
    pub generation: u64,
    pub handle: SftpHandle,
}

/// LRU + idle-timeout cache of open handles. Entries whose `Arc` is held
/// elsewhere (in use) are never expired nor evicted, so `cap` may be exceeded.
pub struct HandleCache {
    cap: usize,
    idle: Duration,
    map: HashMap<(Ino, OpenMode), (Arc<OpenHandle>, Instant)>,
}

fn idle(h: &Arc<OpenHandle>) -> bool {
    Arc::strong_count(h) == 1
}

impl HandleCache {
    pub fn new(cap: usize, idle: Duration) -> Self {
        Self {
            cap,
            idle,
            map: HashMap::new(),
        }
    }

    pub fn get(&mut self, ino: Ino, mode: OpenMode, now: Instant) -> Option<Arc<OpenHandle>> {
        let (h, used) = self.map.get_mut(&(ino, mode))?;
        *used = now;
        Some(h.clone())
    }

    /// Returns the evicted handles; the caller closes them on their `chan`.
    /// A replaced handle (same ino and mode) is returned too, but may still be in use by a
    /// concurrent caller: after opening, callers must `get` first under the same lock.
    pub fn insert(
        &mut self,
        ino: Ino,
        mode: OpenMode,
        h: Arc<OpenHandle>,
        now: Instant,
    ) -> Vec<Arc<OpenHandle>> {
        let mut out: Vec<_> = self
            .map
            .insert((ino, mode), (h, now))
            .map(|(old, _)| old)
            .into_iter()
            .collect();
        // Never the entry just inserted. ponytail: O(n) scan for the oldest idle entry; fine at cap 256.
        while self.map.len() > self.cap {
            let Some(k) = self
                .map
                .iter()
                .filter(|(k, (h, _))| **k != (ino, mode) && idle(h))
                .min_by_key(|(_, (_, used))| *used)
                .map(|(k, _)| *k)
            else {
                break;
            };
            out.extend(self.map.remove(&k).map(|(h, _)| h));
        }
        out
    }

    pub fn expire(&mut self, now: Instant) -> Vec<Arc<OpenHandle>> {
        let ttl = self.idle;
        self.extract(|_, (h, used)| idle(h) && now.duration_since(*used) >= ttl)
    }

    pub fn take(&mut self, ino: Ino) -> Vec<Arc<OpenHandle>> {
        self.extract(|k, _| k.0 == ino)
    }

    pub fn drain(&mut self) -> Vec<Arc<OpenHandle>> {
        self.map.drain().map(|(_, (h, _))| h).collect()
    }

    fn extract(
        &mut self,
        f: impl Fn(&(Ino, OpenMode), &(Arc<OpenHandle>, Instant)) -> bool,
    ) -> Vec<Arc<OpenHandle>> {
        self.map
            .extract_if(|k, v| f(k, v))
            .map(|(_, (h, _))| h)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    const S: fn(u64) -> Duration = Duration::from_secs;

    fn h(chan: usize, b: &[u8]) -> Arc<OpenHandle> {
        Arc::new(OpenHandle {
            chan,
            generation: 0,
            handle: SftpHandle::from(b),
        })
    }

    fn names(v: &[Arc<OpenHandle>]) -> Vec<&[u8]> {
        v.iter().map(|h| h.handle.as_ref()).collect()
    }

    #[test]
    fn handle_lru_evicts_least_recent() {
        let mut c = HandleCache::new(2, S(5));
        let t0 = Instant::now();
        assert!(c.insert(1, OpenMode::Read, h(0, b"h1"), t0).is_empty());
        assert!(
            c.insert(2, OpenMode::Read, h(0, b"h2"), t0 + S(1))
                .is_empty()
        );
        drop(c.get(1, OpenMode::Read, t0 + S(2)));
        let ev = c.insert(3, OpenMode::Read, h(1, b"h3"), t0 + S(3));
        assert_eq!(names(&ev), vec![b"h2".as_slice()]);
    }

    #[test]
    fn handle_idle_expiry() {
        let mut c = HandleCache::new(256, S(5));
        let t0 = Instant::now();
        c.insert(1, OpenMode::Write, h(0, b"h"), t0);
        assert!(c.expire(t0 + S(4)).is_empty());
        assert_eq!(names(&c.expire(t0 + S(5))), vec![b"h".as_slice()]);
        assert!(c.get(1, OpenMode::Write, t0 + S(5)).is_none());
    }

    #[test]
    fn lru_skips_held_handle() {
        let mut c = HandleCache::new(2, S(5));
        let t0 = Instant::now();
        c.insert(1, OpenMode::Read, h(0, b"h1"), t0);
        let _held = c.get(1, OpenMode::Read, t0).unwrap();
        c.insert(2, OpenMode::Read, h(0, b"h2"), t0 + S(1));
        let ev = c.insert(3, OpenMode::Read, h(0, b"h3"), t0 + S(2));
        assert_eq!(names(&ev), vec![b"h2".as_slice()]);
    }

    #[test]
    fn replace_returns_old_handle() {
        let mut c = HandleCache::new(256, S(5));
        let t0 = Instant::now();
        c.insert(1, OpenMode::Read, h(0, b"old"), t0);
        let ev = c.insert(1, OpenMode::Read, h(0, b"new"), t0);
        assert_eq!(names(&ev), vec![b"old".as_slice()]);
    }

    #[test]
    fn take_returns_both_modes() {
        let mut c = HandleCache::new(256, S(5));
        let t0 = Instant::now();
        c.insert(7, OpenMode::Read, h(0, b"r"), t0);
        c.insert(7, OpenMode::Write, h(1, b"w"), t0);
        c.insert(8, OpenMode::Read, h(0, b"o"), t0);
        assert_eq!(c.take(7).len(), 2);
        assert_eq!(c.drain().len(), 1);
        assert!(c.drain().is_empty());
    }

    #[test]
    fn in_use_handle_is_neither_expired_nor_evicted() {
        let mut c = HandleCache::new(1, S(5));
        let t0 = Instant::now();
        c.insert(1, OpenMode::Read, h(0, b"busy"), t0);
        let held = c.get(1, OpenMode::Read, t0).unwrap();
        assert!(c.expire(t0 + S(10)).is_empty());
        assert!(
            c.insert(2, OpenMode::Read, h(0, b"other"), t0 + S(10))
                .is_empty()
        );
        drop(held);
        let ev = c.expire(t0 + S(20));
        assert_eq!(ev.len(), 2);
        assert!(names(&ev).contains(&b"busy".as_slice()));
    }
}
