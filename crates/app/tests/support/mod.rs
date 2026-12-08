//! Shared mount harness for the end-to-end tests and the benchmark.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command as Process, Stdio};
use std::sync::mpsc;
use std::time::Duration;
#[cfg(windows)]
use std::time::Instant;

use engine::profile::{Profile, Secret};
use engine::worker::protocol::{
    Command, Event, LogLevel, MountState, PromptAnswer, PromptKind, decode_event, encode,
};
use tempfile::TempDir;

#[cfg(target_os = "macos")]
use engine::mount::read_mount_table;
#[cfg(windows)]
use engine::mount::winfsp::check_drive_free;

pub const EVENT_TIMEOUT: Duration = Duration::from_secs(60);

pub struct Worker {
    pub child: Child,
    pub events: mpsc::Receiver<Event>,
    pub path: PathBuf,
    home: Option<TempDir>,
    pub errors: Vec<String>,
    pub write_failures: Vec<String>,
}

impl Worker {
    /// Starts the worker, accepts the unknown host key prompt and waits for `Mounted`.
    /// `home` is the worker's `HOME` on macOS (dropped with the worker); Windows passes `None`.
    pub fn start(
        profile: Profile,
        secret: Option<Secret>,
        path: PathBuf,
        home: Option<TempDir>,
    ) -> Self {
        let mut process = Process::new(env!("CARGO_BIN_EXE_amarre"));
        process.args(["--mount", &profile.id.to_string()]);
        if let Some(home) = &home {
            process
                .env("HOME", home.path())
                .env("XDG_DATA_HOME", home.path().join("data"));
        }
        // Windows resolves known folders through the user's real profile, including AppData.
        // Overriding USERPROFILE with an empty tempdir breaks SHGetKnownFolderPath.
        let mut child = process
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (tx, events) = mpsc::channel();
        std::thread::spawn(move || {
            for line in stdout.lines() {
                let event = decode_event(&line.unwrap()).unwrap();
                if tx.send(event).is_err() {
                    break;
                }
            }
        });
        let mut worker = Self {
            child,
            events,
            path,
            home,
            errors: Vec::new(),
            write_failures: Vec::new(),
        };
        worker.send(Command::Start { profile, secret });
        assert_eq!(worker.state(), MountState::Connecting);
        loop {
            match worker.next() {
                Event::Prompt {
                    id,
                    kind: PromptKind::HostKey { previous: None, .. },
                } => {
                    worker.send(Command::PromptReply {
                        id,
                        answer: PromptAnswer::Accept,
                    });
                }
                Event::State { state } => {
                    assert_eq!(
                        state,
                        MountState::Mounted {
                            path: worker.path.to_str().unwrap().into(),
                            read_only: false
                        }
                    );
                    break;
                }
                Event::Log { .. } => {}
                event => panic!("unexpected worker event: {event:?}"),
            }
        }
        worker
    }

    pub fn send(&mut self, command: Command) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{}", encode(&command)).unwrap();
    }

    pub fn next(&mut self) -> Event {
        let event = self
            .events
            .recv_timeout(EVENT_TIMEOUT)
            .expect("worker event timed out or stdout closed");
        eprintln!("worker: {event:?}");
        match &event {
            Event::Log {
                level: LogLevel::Error,
                msg,
            } => self.errors.push(msg.clone()),
            Event::WriteFailed { path, .. } => self.write_failures.push(path.clone()),
            _ => {}
        }
        event
    }

    pub fn state(&mut self) -> MountState {
        loop {
            match self.next() {
                Event::State { state } => return state,
                Event::Log { .. } | Event::WriteFailed { .. } => {}
                event => panic!("unexpected worker event: {event:?}"),
            }
        }
    }

    pub fn finish(&mut self) {
        assert_eq!(self.state(), MountState::Unmounted);
        loop {
            match self.events.recv_timeout(EVENT_TIMEOUT) {
                Ok(Event::Log {
                    level: LogLevel::Error,
                    msg,
                }) => self.errors.push(msg),
                Ok(event @ Event::Log { .. }) => eprintln!("worker: {event:?}"),
                Ok(Event::WriteFailed { path, .. }) => self.write_failures.push(path),
                Ok(event) => panic!("unexpected event after unmount: {event:?}"),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(e) => panic!("worker did not exit: {e}"),
            }
        }
        assert_eq!(self.child.wait().unwrap().code(), Some(0));
        self.assert_unmounted();
    }

    pub fn unmount(&mut self) {
        self.send(Command::Unmount { force: false });
        self.finish();
    }

    #[cfg(target_os = "macos")]
    pub fn is_mounted(&self) -> bool {
        read_mount_table()
            .unwrap()
            .iter()
            .any(|e| e.target == self.path)
    }

    pub fn assert_unmounted(&self) {
        #[cfg(target_os = "macos")]
        assert!(!self.is_mounted(), "mount remains in table");
        #[cfg(windows)]
        {
            let letter = self.path.to_str().unwrap().chars().next().unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if check_drive_free(letter).is_ok() {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "drive {letter} still mounted after 5 seconds"
                );
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        #[cfg(target_os = "macos")]
        {
            // Never let TempDir recursively traverse a dead NFS mount during panic cleanup.
            let mounted =
                || read_mount_table().map(|table| table.iter().any(|e| e.target == self.path));
            if !matches!(mounted(), Ok(false)) {
                let _ = Process::new("/sbin/umount")
                    .args(["-f"])
                    .arg(&self.path)
                    .status();
                if !matches!(mounted(), Ok(false)) {
                    eprintln!(
                        "could not clean up {}, leaving it in place",
                        self.path.display()
                    );
                    if let Some(home) = self.home.take() {
                        let _ = home.keep();
                    }
                }
            }
        }
        #[cfg(target_os = "macos")]
        drop(self.home.take());
    }
}
