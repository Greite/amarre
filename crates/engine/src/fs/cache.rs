use std::collections::HashMap;
use std::hash::Hash;
use std::time::{Duration, Instant};

/// Map whose entries vanish `ttl` after insertion. Time is passed in.
pub struct TtlCache<K, V> {
    ttl: Duration,
    map: HashMap<K, (V, Instant)>,
}

impl<K: Hash + Eq, V: Clone> TtlCache<K, V> {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            map: HashMap::new(),
        }
    }

    pub fn get(&self, k: &K, now: Instant) -> Option<V> {
        let (v, at) = self.map.get(k)?;
        (now.duration_since(*at) < self.ttl).then(|| v.clone())
    }

    // ponytail: stale entries are only dropped on overwrite/remove/clear; add a sweep if memory grows.
    pub fn insert(&mut self, k: K, v: V, now: Instant) {
        self.map.insert(k, (v, now));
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
}
