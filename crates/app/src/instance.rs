//! Single instance: an exclusive lock on `<data_dir>/amarre/app.lock`, and a loopback listener
//! through which a second instance asks the first to show its window.

use std::fs::{self, File, TryLockError};
use std::io;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

/// Holds the port of the owner's listener. Not `app.lock`: Windows locks are mandatory, so a
/// second instance could not read the locked file.
const PORT_FILE: &str = "app.port";

/// Opens `<dir>/app.lock` and takes `File::try_lock`. `Ok(None)` if another instance holds it.
/// The owner also binds `127.0.0.1:0` and writes its port into `<dir>/app.port`; if that fails,
/// it keeps the lock with no listener, and a second instance only loses the wake-up.
/// The lock lives as long as the returned file and, on Unix, any copy of it in a child process
/// that has not exec'd yet (`flock` belongs to the open file description).
pub fn acquire(dir: &Path) -> io::Result<Option<(File, Option<TcpListener>)>> {
    fs::create_dir_all(dir)?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("app.lock"))?;
    match file.try_lock() {
        Ok(()) => {
            let listener = listen(dir)
                .inspect_err(|e| {
                    tracing::warn!("wake listener disabled: {e}");
                    // A port left by a previous run would send a second instance's wake elsewhere.
                    let _ = fs::remove_file(dir.join(PORT_FILE));
                })
                .ok();
            Ok(Some((file, listener)))
        }
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

fn listen(dir: &Path) -> io::Result<TcpListener> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    fs::write(
        dir.join(PORT_FILE),
        listener.local_addr()?.port().to_string(),
    )?;
    Ok(listener)
}

/// Second instance: connects to the owner's port, so the owner shows its window. Best effort.
pub fn wake(dir: &Path) {
    let Some(port) = fs::read_to_string(dir.join(PORT_FILE))
        .ok()
        .and_then(|text| text.trim().parse::<u16>().ok())
    else {
        return;
    };
    let _ = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(1));
}

/// Owner: calls `on_wake` for each accepted connection, on its own thread, until the process
/// exits. Nothing is read: a connection is the whole message, closed at once.
pub fn serve(listener: TcpListener, mut on_wake: impl FnMut() + Send + 'static) {
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            match stream {
                Ok(_) => on_wake(),
                // e.g. out of descriptors: back off instead of spinning.
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_lock_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (first, _) = acquire(dir.path()).unwrap().expect("first lock");
        assert!(acquire(dir.path()).unwrap().is_none());
        // Not `drop`: a process spawned meanwhile by a sibling test shares the lock until it
        // execs, so only an explicit unlock releases it at once.
        first.unlock().unwrap();
        assert!(acquire(dir.path()).unwrap().is_some());
    }

    #[test]
    fn second_instance_wakes_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let (_lock, listener) = acquire(dir.path()).unwrap().expect("first lock");
        let listener = listener.expect("wake listener");
        let (tx, rx) = std::sync::mpsc::channel();
        serve(listener, move || {
            let _ = tx.send(());
        });
        assert!(acquire(dir.path()).unwrap().is_none());
        wake(dir.path());
        rx.recv_timeout(Duration::from_secs(5))
            .expect("the first instance was woken");
    }

    #[test]
    fn wake_setup_failure_is_not_fatal() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(PORT_FILE)).unwrap();
        let (_lock, listener) = acquire(dir.path()).unwrap().expect("lock kept");
        assert!(listener.is_none());
        assert!(acquire(dir.path()).unwrap().is_none());
    }
}
