//! Stable path <-> inode table. Paths are raw bytes relative to the mount root (`b""`).
use std::collections::HashMap;
use std::sync::Arc;

pub type Ino = u64;
pub const ROOT: Ino = 1;

// ponytail: rename/forget scan every entry (O(n)); switch to a path tree if profiling shows it.
pub struct InodeTable {
    by_path: HashMap<Arc<[u8]>, Ino>,
    by_ino: HashMap<Ino, Arc<[u8]>>,
    next: Ino,
}

/// Suffix of `p` after `base` when `p` is `base` or a descendant of it (component-aware).
pub(super) fn strip<'a>(p: &'a [u8], base: &[u8]) -> Option<&'a [u8]> {
    if base.is_empty() {
        return Some(p);
    }
    let rest = p.strip_prefix(base)?;
    (rest.is_empty() || rest[0] == b'/').then_some(rest)
}

impl Default for InodeTable {
    fn default() -> Self {
        Self::new()
    }
}

impl InodeTable {
    pub fn new() -> Self {
        let root: Arc<[u8]> = Arc::from(&b""[..]);
        Self {
            by_path: HashMap::from([(root.clone(), ROOT)]),
            by_ino: HashMap::from([(ROOT, root)]),
            next: ROOT + 1,
        }
    }

    pub fn ino(&mut self, path: &[u8]) -> Ino {
        if let Some(&i) = self.by_path.get(path) {
            return i;
        }
        let i = self.next;
        self.next += 1;
        let p: Arc<[u8]> = Arc::from(path);
        self.by_path.insert(p.clone(), i);
        self.by_ino.insert(i, p);
        i
    }

    /// Ino already assigned to `path`, without assigning one.
    pub fn get(&self, path: &[u8]) -> Option<Ino> {
        self.by_path.get(path).copied()
    }

    pub fn path(&self, ino: Ino) -> Option<Arc<[u8]>> {
        self.by_ino.get(&ino).cloned()
    }

    /// Moves `from` and its subtree to `to`, keeping inos; whatever lived at `to` is dropped.
    pub fn rename(&mut self, from: &[u8], to: &[u8]) {
        debug_assert!(!from.is_empty() && !to.is_empty(), "cannot rename the root");
        if from == to {
            return;
        }
        self.forget(to);
        let moved: Vec<(Arc<[u8]>, Ino)> = self
            .by_path
            .iter()
            .filter(|(p, _)| strip(p, from).is_some())
            .map(|(p, &i)| (p.clone(), i))
            .collect();
        for (old, i) in moved {
            self.by_path.remove(&old);
            let new: Arc<[u8]> = [to, strip(&old, from).unwrap()].concat().into();
            self.by_path.insert(new.clone(), i);
            self.by_ino.insert(i, new);
        }
    }

    /// Drops `path` and its subtree.
    pub fn forget(&mut self, path: &[u8]) {
        debug_assert!(!path.is_empty(), "cannot forget the root");
        let by_ino = &mut self.by_ino;
        self.by_path.retain(|p, i| {
            let keep = strip(p, path).is_none();
            if !keep {
                by_ino.remove(i);
            }
            keep
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_is_one_and_ids_are_stable() {
        let mut t = InodeTable::new();
        assert_eq!(t.ino(b""), ROOT);
        let a = t.ino(b"a");
        assert_eq!(t.ino(b"a"), a);
        assert_ne!(a, ROOT);
    }

    #[test]
    fn rename_moves_subtree_and_keeps_inos() {
        let mut t = InodeTable::new();
        let d = t.ino(b"d");
        let f = t.ino(b"d/x/f");
        t.rename(b"d", b"e");
        assert_eq!(t.path(d).as_deref(), Some(&b"e"[..]));
        assert_eq!(t.path(f).as_deref(), Some(&b"e/x/f"[..]));
        assert_ne!(t.ino(b"d"), d);
    }

    #[test]
    fn rename_over_existing_drops_target_ino() {
        let mut t = InodeTable::new();
        let tgt = t.ino(b"t");
        let s = t.ino(b"s");
        t.rename(b"s", b"t");
        assert_eq!(t.path(tgt), None);
        assert_eq!(t.ino(b"t"), s);
    }

    #[test]
    fn rename_over_dir_drops_its_subtree() {
        let mut t = InodeTable::new();
        let child = t.ino(b"t/old");
        let s = t.ino(b"s");
        t.rename(b"s", b"t");
        assert_eq!(t.path(child), None);
        assert_eq!(t.ino(b"t"), s);
    }

    #[test]
    fn prefix_is_component_aware() {
        let mut t = InodeTable::new();
        let dd = t.ino(b"dd/f");
        t.ino(b"d");
        t.rename(b"d", b"e");
        assert_eq!(t.path(dd).as_deref(), Some(&b"dd/f"[..]));
    }

    #[test]
    fn forget_drops_ino_and_next_lookup_is_new() {
        let mut t = InodeTable::new();
        let a = t.ino(b"a");
        t.forget(b"a");
        assert_eq!(t.path(a), None);
        assert_ne!(t.ino(b"a"), a);
    }
}
