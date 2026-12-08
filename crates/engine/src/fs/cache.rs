use std::collections::HashMap;
use std::hash::Hash;
use std::time::{Duration, Instant};

const SWEEP_MIN: usize = 64;

/// Map whose entries vanish `ttl` after insertion. Time is passed in.
pub struct TtlCache<K, V> {
    ttl: Duration,
    sweep_at: usize,
    map: HashMap<K, (V, Instant)>,
}

impl<K: Hash + Eq, V: Clone> TtlCache<K, V> {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            sweep_at: SWEEP_MIN,
            map: HashMap::new(),
        }
    }

    pub fn get(&self, k: &K, now: Instant) -> Option<V> {
        let (v, at) = self.map.get(k)?;
        (now.duration_since(*at) < self.ttl).then(|| v.clone())
    }

    /// Expired entries are swept when the map doubles past the last live size.
    pub fn insert(&mut self, k: K, v: V, now: Instant) {
        self.map.insert(k, (v, now));
        if self.map.len() > self.sweep_at {
            let ttl = self.ttl;
            self.map.retain(|_, (_, at)| now.duration_since(*at) < ttl);
            self.sweep_at = SWEEP_MIN.max(2 * self.map.len());
        }
    }

    /// Changes a live entry in place and returns it. Its insertion time stays: it still
    /// expires `ttl` after it was inserted.
    pub fn update(&mut self, k: &K, now: Instant, f: impl FnOnce(&mut V)) -> Option<V> {
        let (v, at) = self.map.get_mut(k)?;
        if now.duration_since(*at) >= self.ttl {
            return None;
        }
        f(v);
        Some(v.clone())
    }

    pub fn remove(&mut self, k: &K) {
        self.map.remove(k);
    }

    pub fn clear(&mut self) {
        self.map.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn ttl_expires() {
        let mut c = TtlCache::new(Duration::from_secs(5));
        let t0 = Instant::now();
        c.insert(1, "a", t0);
        assert_eq!(c.get(&1, t0 + Duration::from_secs(4)), Some("a"));
        assert_eq!(c.get(&1, t0 + Duration::from_secs(5)), None);
        c.insert(2, "b", t0);
        c.remove(&2);
        assert_eq!(c.get(&2, t0), None);
        c.insert(3, "c", t0);
        c.clear();
        assert_eq!(c.get(&3, t0), None);
    }

    #[test]
    fn update_keeps_the_insertion_time() {
        let mut c = TtlCache::new(Duration::from_secs(5));
        let t0 = Instant::now();
        c.insert(1, 1, t0);
        assert_eq!(
            c.update(&1, t0 + Duration::from_secs(4), |v| *v = 2),
            Some(2)
        );
        assert_eq!(c.get(&1, t0 + Duration::from_secs(4)), Some(2));
        assert_eq!(c.get(&1, t0 + Duration::from_secs(5)), None);
        assert_eq!(c.update(&1, t0 + Duration::from_secs(5), |v| *v = 3), None);
        assert_eq!(c.update(&9, t0, |v| *v = 3), None);
    }

    #[test]
    fn expired_entries_are_swept() {
        let mut c = TtlCache::new(Duration::from_secs(5));
        let t0 = Instant::now();
        for i in 0..64 {
            c.insert(i, i, t0);
        }
        assert_eq!(c.map.len(), 64);
        c.insert(999, 0, t0 + Duration::from_secs(5));
        assert_eq!(c.map.len(), 1);
    }
}
