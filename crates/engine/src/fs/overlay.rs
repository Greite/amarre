//! Hidden macOS metadata files (`hide_macos_metadata`): kept in memory, never sent to the
//! server. macOS stores extended attributes on NFSv3 in `._*` AppleDouble files and turns any
//! refusal to create them into EPERM, so they must be accepted somewhere.

use std::collections::HashMap;
use std::time::SystemTime;

use super::inodes::{Ino, strip};
use super::{Attr, FileKind, RemoteFs, SetAttr};
use crate::config::HIDDEN_OVERLAY_MAX;
use crate::error::{Error, Result};

struct Phantom {
    data: Vec<u8>,
    perm: u16,
    atime: SystemTime,
    mtime: SystemTime,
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
// KiB); beyond, a write fails NoSpace. The content is lost at unmount, like macFUSE's
// `noappledouble`.
#[derive(Default)]
pub(super) struct Overlay {
    files: HashMap<Vec<u8>, Phantom>,
    bytes: u64,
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

    /// Resizes `file` to `size`, within the mount's budget.
    fn resize(bytes: &mut u64, file: &mut Phantom, size: u64) -> Result<()> {
        let len = file.data.len() as u64;
        let total = (*bytes - len).saturating_add(size);
        if size > len && total > HIDDEN_OVERLAY_MAX {
            return Err(Error::NoSpace);
        }
        file.data.resize(size as usize, 0);
        *bytes = total;
        Ok(())
    }
}

impl RemoteFs {
    /// Runs `f` on `ino`'s phantom; `None` when `ino` is not one.
    fn with_phantom<T>(&self, ino: Ino, f: impl FnOnce(&mut Phantom, &mut u64) -> T) -> Option<T> {
        if !self.hide_macos_metadata {
            return None;
        }
        let mut guard = self.state();
        let st = &mut *guard;
        let path = st.inodes.path(ino)?;
        let file = st.overlay.files.get_mut(&*path)?;
        Some(f(file, &mut st.overlay.bytes))
    }

    pub(super) fn phantom_attr(&self, ino: Ino) -> Option<Attr> {
        self.with_phantom(ino, |file, _| file.attr(ino))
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
        let now = SystemTime::now();
        match overlay.files.get_mut(rel) {
            Some(_) if exclusive => Err(Error::AlreadyExists),
            Some(file) => {
                if truncate {
                    Overlay::resize(&mut overlay.bytes, file, 0)?;
                    file.mtime = now;
                }
                Ok(file.attr(ino))
            }
            None => {
                let file = Phantom {
                    data: Vec::new(),
                    perm,
                    atime: now,
                    mtime: now,
                };
                let attr = file.attr(ino);
                overlay.files.insert(rel.to_vec(), file);
                Ok(attr)
            }
        }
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
        self.with_phantom(ino, |file, bytes| {
            if let Some(size) = set.size {
                Overlay::resize(bytes, file, size)?;
                file.mtime = SystemTime::now();
            }
            file.perm = set.perm.unwrap_or(file.perm);
            file.atime = set.atime.unwrap_or(file.atime);
            file.mtime = set.mtime.unwrap_or(file.mtime);
            Ok(file.attr(ino))
        })
    }

    /// Up to `len` bytes at `offset`, and whether the file ends there.
    pub(super) fn phantom_read(&self, ino: Ino, offset: u64, len: u32) -> Option<(Vec<u8>, bool)> {
        self.with_phantom(ino, |file, _| {
            let size = file.data.len() as u64;
            let start = offset.min(size);
            let end = offset.saturating_add(len.into()).min(size);
            (
                file.data[start as usize..end as usize].to_vec(),
                end == size,
            )
        })
    }

    pub(super) fn phantom_write(&self, ino: Ino, offset: u64, data: &[u8]) -> Option<Result<Attr>> {
        self.with_phantom(ino, |file, bytes| {
            let end = offset
                .checked_add(data.len() as u64)
                .ok_or_else(|| Error::Io("write past the largest file offset".into()))?;
            if end > file.data.len() as u64 {
                Overlay::resize(bytes, file, end)?;
            }
            file.data[offset as usize..end as usize].copy_from_slice(data);
            file.mtime = SystemTime::now();
            Ok(file.attr(ino))
        })
    }
}
