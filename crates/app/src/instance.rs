//! Single instance: an exclusive lock on `<data_dir>/amarre/app.lock`.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::Path;

/// Opens `<dir>/app.lock` and takes `File::try_lock`. `Ok(None)` if another instance holds it.
/// The lock lives as long as the returned file.
pub fn acquire(dir: &Path) -> io::Result<Option<File>> {
    fs::create_dir_all(dir)?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("app.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_lock_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let first = acquire(dir.path()).unwrap().expect("first lock");
        assert!(acquire(dir.path()).unwrap().is_none());
        drop(first);
        assert!(acquire(dir.path()).unwrap().is_some());
    }
}
