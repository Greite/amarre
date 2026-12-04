//! Hidden macOS metadata files (`hide_macos_metadata`): kept in memory, never sent to the
//! server. macOS stores extended attributes on NFSv3 in `._*` AppleDouble files and turns any
//! refusal to create them into EPERM, so they must be accepted somewhere.

use std::collections::HashMap;
use std::time::SystemTime;

use super::inodes::{Ino, InodeTable, strip};
use super::{Attr, FileKind, RemoteFs, SetAttr, State};
use crate::config::HIDDEN_OVERLAY_MAX;
use crate::error::{Error, Result};

struct Phantom {
    data: Vec<u8>,
    perm: u16,
    atime: SystemTime,
    mtime: SystemTime,
    /// Value of `Overlay::clock` at the last data change: the eviction order.
    modified: u64,
}

impl Phantom {
    fn attr(&self, ino: Ino) -> Attr {
        Attr {
            ino,
            kind: FileKind::File,
            size: self.data.len() as u64,
            perm: self.perm,
            mtime: self.mtime,
            atime: self.atime,
        }
    }
}

/// Phantom files by path relative to the root.
// ponytail: at most HIDDEN_OVERLAY_MAX bytes for a whole mount (AppleDouble files weigh a few
// KiB); growing past it evicts the least recently modified files, found by a linear scan.
// The content is lost at unmount, like macFUSE's `noappledouble`.
#[derive(Default)]
pub(super) struct Overlay {
    files: HashMap<Vec<u8>, Phantom>,
    bytes: u64,
    clock: u64,
}

impl Overlay {
    /// Drops `path` and what lies below it (a removed or overwritten directory).
    pub(super) fn forget(&mut self, path: &[u8]) {
        let bytes = &mut self.bytes;
        self.files.retain(|p, f| {
            let keep = strip(p, path).is_none();
            if !keep {
                *bytes -= f.data.len() as u64;
            }
            keep
        });
    }

    /// Moves what lies below `from` under `to` (a renamed directory), after dropping `to`'s.
    pub(super) fn rename(&mut self, from: &[u8], to: &[u8]) {
        if self.files.is_empty() || from == to {
            return;
        }
        self.forget(to);
        let moved: Vec<Vec<u8>> = self
            .files
            .keys()
            .filter(|p| strip(p, from).is_some())
            .cloned()
            .collect();
        for old in moved {
            let file = self.files.remove(&old).unwrap();
            let new = [to, strip(&old, from).unwrap()].concat();
            self.files.insert(new, file);
        }
    }

    /// Resizes `path`'s file to `size`. Past the mount's budget, first evicts the other files
    /// modified least recently (and their inos); `NoSpace` only when `size` alone exceeds it.
    fn resize(&mut self, inodes: &mut InodeTable, path: &[u8], size: u64) -> Result<()> {
        if size > HIDDEN_OVERLAY_MAX {
            return Err(Error::NoSpace);
        }
        let len = self.files[path].data.len() as u64;
        // The other files hold the excess, so the scan always finds one.
        while self.bytes - len + size > HIDDEN_OVERLAY_MAX {
            let oldest = self
                .files
                .iter()
                .filter(|(p, _)| p.as_slice() != path)
                .min_by_key(|(_, f)| f.modified)
                .map(|(p, _)| p.clone())
                .unwrap();
            self.bytes -= self.files.remove(&oldest).unwrap().data.len() as u64;
            inodes.forget(&oldest);
        }
        let data = &mut self.files.get_mut(path).unwrap().data;
        data.resize(size as usize, 0);
        if size < len {
            data.shrink_to_fit();
        }
        self.bytes = self.bytes - len + size;
        Ok(())
    }

    /// `path`'s file, marked as modified now.
    fn touch(&mut self, path: &[u8]) -> &mut Phantom {
        self.clock += 1;
        let file = self.files.get_mut(path).unwrap();
        file.modified = self.clock;
        file.mtime = SystemTime::now();
        file
    }
}

impl RemoteFs {
    /// Runs `f` on the state and `ino`'s path when `ino` is a phantom; `None` otherwise.
    fn with_phantom<T>(&self, ino: Ino, f: impl FnOnce(&mut State, &[u8]) -> T) -> Option<T> {
        if !self.hide_macos_metadata {
            return None;
        }
        let mut st = self.state();
        let path = st.inodes.path(ino)?;
        if !st.overlay.files.contains_key(&*path) {
            return None;
        }
        Some(f(&mut st, &path))
    }

    pub(super) fn phantom_attr(&self, ino: Ino) -> Option<Attr> {
        self.with_phantom(ino, |st, path| st.overlay.files[path].attr(ino))
    }

    pub(super) fn phantom_lookup(&self, rel: &[u8]) -> Result<Attr> {
        let mut guard = self.state();
        let st = &mut *guard;
        let file = st.overlay.files.get(rel).ok_or(Error::NotFound)?;
        Ok(file.attr(st.inodes.ino(rel)))
    }

    pub(super) fn phantom_create(
        &self,
        rel: &[u8],
        perm: u16,
        exclusive: bool,
        truncate: bool,
    ) -> Result<Attr> {
        let mut guard = self.state();
        let st = &mut *guard;
        let ino = st.inodes.ino(rel);
        let overlay = &mut st.overlay;
        if overlay.files.contains_key(rel) {
            if exclusive {
                return Err(Error::AlreadyExists);
            }
            if truncate {
                overlay.resize(&mut st.inodes, rel, 0)?;
                overlay.touch(rel);
            }
            return Ok(overlay.files[rel].attr(ino));
        }
        let now = SystemTime::now();
        overlay.clock += 1;
        let file = Phantom {
            data: Vec::new(),
            perm,
            atime: now,
            mtime: now,
            modified: overlay.clock,
        };
        let attr = file.attr(ino);
        overlay.files.insert(rel.to_vec(), file);
        Ok(attr)
    }

    pub(super) fn phantom_remove(&self, rel: &[u8]) -> Result<()> {
        let mut st = self.state();
        let file = st.overlay.files.remove(rel).ok_or(Error::NotFound)?;
        st.overlay.bytes -= file.data.len() as u64;
        st.inodes.forget(rel);
        Ok(())
    }

    /// `from` replaces `to`, keeping its ino.
    pub(super) fn phantom_rename(&self, from: &[u8], to: &[u8]) -> Result<()> {
        let mut st = self.state();
        let file = st.overlay.files.remove(from).ok_or(Error::NotFound)?;
        if let Some(old) = st.overlay.files.insert(to.to_vec(), file) {
            st.overlay.bytes -= old.data.len() as u64;
        }
        st.inodes.rename(from, to);
        Ok(())
    }

    pub(super) fn phantom_setattr(&self, ino: Ino, set: SetAttr) -> Option<Result<Attr>> {
        self.with_phantom(ino, |st, path| {
            let overlay = &mut st.overlay;
            if let Some(size) = set.size {
                overlay.resize(&mut st.inodes, path, size)?;
                overlay.touch(path);
            }
            let file = overlay.files.get_mut(path).unwrap();
            file.perm = set.perm.unwrap_or(file.perm);
            file.atime = set.atime.unwrap_or(file.atime);
            file.mtime = set.mtime.unwrap_or(file.mtime);
            Ok(file.attr(ino))
        })
    }

    /// Up to `len` bytes at `offset`, and whether the file ends there.
    pub(super) fn phantom_read(&self, ino: Ino, offset: u64, len: u32) -> Option<(Vec<u8>, bool)> {
        self.with_phantom(ino, |st, path| {
            let data = &st.overlay.files[path].data;
            let size = data.len() as u64;
            let start = offset.min(size);
            let end = offset.saturating_add(len.into()).min(size);
            (data[start as usize..end as usize].to_vec(), end == size)
        })
    }

    pub(super) fn phantom_write(&self, ino: Ino, offset: u64, data: &[u8]) -> Option<Result<Attr>> {
        self.with_phantom(ino, |st, path| {
            let end = offset
                .checked_add(data.len() as u64)
                .ok_or_else(|| Error::Io("write past the largest file offset".into()))?;
            let overlay = &mut st.overlay;
            if end > overlay.files[path].data.len() as u64 {
                overlay.resize(&mut st.inodes, path, end)?;
            }
            let file = overlay.touch(path);
            file.data[offset as usize..end as usize].copy_from_slice(data);
            Ok(file.attr(ino))
        })
    }
}
