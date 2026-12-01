//! Fixed values from the spec. Nowhere else as literals.

use std::time::Duration;

/// SSH keepalive interval.
pub const KEEPALIVE: Duration = Duration::from_secs(15);
/// Missed keepalive replies before the session is cut.
pub const KEEPALIVE_MAX: usize = 3;
/// SSH channel window.
pub const WINDOW_SIZE: u32 = 16 * 1024 * 1024;
