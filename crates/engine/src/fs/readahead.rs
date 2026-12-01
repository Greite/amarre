//! Sequential read-ahead heuristic.
//!
//! A read is sequential when its offset equals the end of the previous read.
//! The first read and any non-contiguous read return `None` and reset the
//! window; each sequential read returns `end..end + window` (clamped to
//! `file_size`) and then doubles the window, from `READAHEAD_MIN` up to
//! `READAHEAD_MAX`.
//!
//! The returned range always starts at the end of the current read and may
//! overlap a range returned earlier: the caller (the read path) keeps track of
//! what is already buffered or in flight and fetches only the part beyond it.

use std::ops::Range;

use crate::config::{READAHEAD_MAX, READAHEAD_MIN};

#[derive(Debug)]
pub struct ReadAhead {
    /// End of the previous read; `None` before the first read.
    next: Option<u64>,
    window: u32,
}

impl Default for ReadAhead {
    fn default() -> Self {
        Self::new()
    }
}

impl ReadAhead {
    pub fn new() -> Self {
        Self {
            next: None,
            window: READAHEAD_MIN,
        }
    }

    /// Records a read of `len` bytes at `offset` and returns the range to
    /// prefetch, never past `file_size`.
    pub fn on_read(&mut self, offset: u64, len: u32, file_size: u64) -> Option<Range<u64>> {
        let end = offset.saturating_add(u64::from(len));
        let sequential = self.next == Some(offset);
        self.next = Some(end);
        if !sequential {
            self.window = READAHEAD_MIN;
            return None;
        }
        let window = self.window;
        self.window = window.saturating_mul(2).min(READAHEAD_MAX);
        let stop = end.saturating_add(u64::from(window)).min(file_size);
        (end < stop).then_some(end..stop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;
    const KIB: u64 = 1024;

    #[test]
    fn first_read_no_prefetch() {
        assert_eq!(ReadAhead::new().on_read(0, 4096, GIB), None);
    }

    #[test]
    fn sequential_grows_window() {
        let mut r = ReadAhead::new();
        r.on_read(0, 4096, GIB);
        assert_eq!(r.on_read(4096, 4096, GIB), Some(8192..8192 + 128 * KIB));
        let mut offset = 8192;
        for want in [256, 512, 1024, 2048, 4096, 8192, 8192] {
            let end = offset + 4096;
            assert_eq!(r.on_read(offset, 4096, GIB), Some(end..end + want * KIB));
            offset = end;
        }
    }

    #[test]
    fn window_caps_at_8mib() {
        let mut r = ReadAhead::new();
        let mut last = None;
        for i in 0..20 {
            last = r.on_read(i * 4096, 4096, GIB);
        }
        let range = last.unwrap();
        assert_eq!(range.end - range.start, 8 * 1024 * KIB);
    }

    #[test]
    fn random_read_resets() {
        let mut r = ReadAhead::new();
        for i in 0..5 {
            r.on_read(i * 4096, 4096, GIB);
        }
        assert_eq!(r.on_read(1 << 20, 4096, GIB), None);
        let end = (1 << 20) + 8192;
        assert_eq!(
            r.on_read((1 << 20) + 4096, 4096, GIB),
            Some(end..end + 128 * KIB)
        );
    }

    #[test]
    fn clamps_to_eof() {
        let mut r = ReadAhead::new();
        r.on_read(0, 4096, 100_000);
        assert_eq!(r.on_read(4096, 4096, 100_000), Some(8192..100_000));
        assert_eq!(r.on_read(8192, 91_808, 100_000), None);
    }
}
