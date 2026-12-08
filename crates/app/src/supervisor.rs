//! Worker processes and their state machine.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command as Process, Stdio};
use std::time::{Duration, Instant};

use engine::error::ErrorKind;
use engine::profile::{MountTarget, Profile, Secret};
use engine::worker::protocol::{
    Command, Event, MountState, PromptAnswer, PromptKind, decode_event, encode,
};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use uuid::Uuid;

use crate::vault::{Identity, Slot};

/// Clean unmount forced by the worker after `UNMOUNT_GRACE`, plus a margin for the forced unmount.
pub const QUIT_GRACE: Duration =
    engine::config::UNMOUNT_GRACE.saturating_add(Duration::from_secs(5));

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Run {
    Mount,
    Test,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub id: Uuid,
    pub run: Run,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Unmounted,
    Connecting,
    Reconnecting {
        attempt: u32,
    },
    Mounted {
        path: String,
        read_only: bool,
        since: Instant,
    },
    Unmounting,
    Failed {
        error: ErrorKind,
    },
}

pub enum WorkerMsg {
    Event(Event),
    Exited,
}

#[derive(Debug, PartialEq)]
pub enum Effect {
    /// `identity` and `profile` (name): those of the run, for `PendingPrompt`.
    Prompt {
        key: Key,
        prompt: u32,
        kind: PromptKind,
        identity: Identity,
        profile: String,
    },
    PromptsClosed {
        key: Key,
    },
    ConfirmForce {
        id: Uuid,
    },
    /// `UnmountFailed` other than `MountPointBusy`.
    UnmountRefused {
        id: Uuid,
        error: ErrorKind,
    },
    /// `identity`: the run's, which the AppState compares with the saved profile.
    StoreSecret {
        id: Uuid,
        identity: Identity,
        slot: Slot,
        secret: Secret,
    },
    ForgetSecret {
        id: Uuid,
        identity: Identity,
    },
    Tested {
        id: Uuid,
        result: Result<(), ErrorKind>,
    },
    /// A test whose secret prompt was cancelled: no result to show.
    TestCancelled {
        id: Uuid,
    },
    /// A mount that had been `Mounted` failed.
    Lost {
        id: Uuid,
        error: ErrorKind,
    },
    /// A mount worker died without `Unmounted` or `Failed`.
    Orphaned {
        path: PathBuf,
    },
    WriteFailed {
        id: Uuid,
        path: String,
        error: ErrorKind,
    },
}

/// A run, independent of its process: inserted by `start` (or `fake_start`) before the spawn,
/// removed at `Exited`.
struct RunRecord {
    identity: Identity,
    profile: String,
    vault_secret_sent: bool,
    mount_path: Option<PathBuf>,
    /// Slot for "Remember".
    prompts: HashMap<u32, PromptKind>,
    /// Secret waiting for a success.
    remember: Option<(Slot, Secret)>,
    /// Last `Mounted`: `since` survives reconnections and `UnmountFailed`.
    last_mounted: Option<Status>,
    /// Test: `Tested` or `Failed` received.
    result_seen: bool,
    /// A password or passphrase prompt was answered `Reject`: the engine reports it as
    /// `AuthRejected`, which is then a cancel, not a refusal.
    secret_cancelled: bool,
    /// None: process-less test run, or after `shutdown`.
    child: Option<Child>,
}

impl RunRecord {
    fn new(profile: &Profile, vault_secret_sent: bool) -> Self {
        Self {
            identity: Identity::of(profile),
            profile: profile.name.clone(),
            vault_secret_sent,
            mount_path: match &profile.mount_point {
                MountTarget::Path(p) => Some(p.clone()),
                MountTarget::Drive(_) => None,
            },
            prompts: HashMap::new(),
            remember: None,
            last_mounted: None,
            result_seen: false,
            secret_cancelled: false,
            child: None,
        }
    }

    fn store(&mut self, id: Uuid) -> Option<Effect> {
        let (slot, secret) = self.remember.take()?;
        Some(Effect::StoreSecret {
            id,
            identity: self.identity.clone(),
            slot,
            secret,
        })
    }

    /// ponytail: synchronous write, lines under 64 KiB that the worker reads continuously.
    /// A write error (dead worker) is ignored: `Exited` follows.
    fn send(&mut self, command: &Command) {
        if let Some(stdin) = self.child.as_mut().and_then(|c| c.stdin.as_mut()) {
            let mut line = encode(command);
            line.push('\n');
            let _ = stdin.write_all(line.as_bytes());
        }
    }
}

pub struct Supervisor {
    exe: PathBuf,
    env: Vec<(OsString, OsString)>,
    runs: HashMap<Key, RunRecord>,
    statuses: HashMap<Uuid, Status>,
    tx: UnboundedSender<(Key, WorkerMsg)>,
    /// (Key, vault secret sent), noted before the spawn.
    #[cfg(test)]
    pub(crate) last_start: Option<(Key, bool)>,
    /// Every reply, in order: (Key, prompt id, answer, remember).
    #[cfg(test)]
    pub(crate) replies: Vec<(Key, u32, PromptAnswer, bool)>,
}

impl Supervisor {
    pub fn new(exe: PathBuf) -> (Self, UnboundedReceiver<(Key, WorkerMsg)>) {
        let (tx, rx) = unbounded();
        let supervisor = Self {
            exe,
            env: Vec::new(),
            runs: HashMap::new(),
            statuses: HashMap::new(),
            tx,
            #[cfg(test)]
            last_start: None,
            #[cfg(test)]
            replies: Vec::new(),
        };
        (supervisor, rx)
    }

    /// Variable set on every worker launched afterwards (integration tests: temporary HOME).
    pub fn env(&mut self, key: impl Into<OsString>, value: impl Into<OsString>) {
        self.env.push((key.into(), value.into()));
    }

    /// `vault_secret`: secret read from the vault, sent in `Start`. Error if this Key already has a run.
    /// A Mount starts `Connecting`, so a worker that dies before its first event ends `Failed`.
    pub fn start(
        &mut self,
        run: Run,
        profile: &Profile,
        vault_secret: Option<Secret>,
    ) -> std::io::Result<()> {
        let key = Key {
            id: profile.id,
            run,
        };
        if self.runs.contains_key(&key) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "run already in progress",
            ));
        }
        #[cfg(test)]
        {
            self.last_start = Some((key, vault_secret.is_some()));
        }
        self.runs
            .insert(key, RunRecord::new(profile, vault_secret.is_some()));
        let spawned = Process::new(&self.exe)
            .arg(match run {
                Run::Mount => "--mount",
                Run::Test => "--test",
            })
            .arg(profile.id.to_string())
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(e) => {
                self.runs.remove(&key);
                return Err(e);
            }
        };
        let stdout = child.stdout.take().expect("stdout is piped");
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            // Keep draining even once the receiver is gone: the worker blocks on a full pipe.
            for line in BufReader::new(stdout).split(b'\n') {
                let Ok(line) = line else { break };
                match std::str::from_utf8(&line).ok().map(decode_event) {
                    Some(Ok(event)) => {
                        let _ = tx.unbounded_send((key, WorkerMsg::Event(event)));
                    }
                    _ => tracing::warn!("unreadable line from worker {key:?} ignored"),
                }
            }
            let _ = tx.unbounded_send((key, WorkerMsg::Exited));
        });
        let rec = self.runs.get_mut(&key).expect("inserted above");
        rec.child = Some(child);
        rec.send(&Command::Start {
            profile: profile.clone(),
            secret: vault_secret,
        });
        if run == Run::Mount {
            self.statuses.insert(profile.id, Status::Connecting);
        }
        Ok(())
    }

    /// Process-less tests (Tasks 7, 8, 14): inserts the `RunRecord` like `start`, with `child: None`.
    #[cfg(test)]
    pub(crate) fn fake_start(&mut self, run: Run, profile: &Profile, vault_secret_sent: bool) {
        self.runs.insert(
            Key {
                id: profile.id,
                run,
            },
            RunRecord::new(profile, vault_secret_sent),
        );
        if run == Run::Mount {
            self.statuses.insert(profile.id, Status::Connecting);
        }
    }

    /// Process-less run: "Remember" is kept (slot of the `PromptKind`), the write skipped.
    /// No run for this Key: ignored.
    pub fn reply(&mut self, key: Key, prompt: u32, answer: PromptAnswer, remember: bool) {
        let Some(rec) = self.runs.get_mut(&key) else {
            return;
        };
        #[cfg(test)]
        self.replies.push((key, prompt, answer.clone(), remember));
        let slot = rec
            .prompts
            .remove(&prompt)
            .as_ref()
            .and_then(Slot::for_prompt);
        if slot.is_some() && answer == PromptAnswer::Reject {
            rec.secret_cancelled = true;
        }
        if remember && let (Some(slot), PromptAnswer::Secret { value }) = (slot, &answer) {
            rec.remember = Some((slot, value.clone()));
        }
        rec.send(&Command::PromptReply { id: prompt, answer });
    }

    pub fn unmount(&mut self, id: Uuid, force: bool) {
        let Some(rec) = self.runs.get_mut(&Key {
            id,
            run: Run::Mount,
        }) else {
            return;
        };
        self.statuses.insert(id, Status::Unmounting);
        rec.send(&Command::Unmount { force });
    }

    /// `Unmounted` by default.
    pub fn status(&self, id: Uuid) -> Status {
        self.statuses.get(&id).cloned().unwrap_or(Status::Unmounted)
    }

    /// Tests: a status with a chosen `since`, which a worker event cannot give.
    #[cfg(all(test, any(target_os = "macos", windows)))]
    pub(crate) fn set_status(&mut self, id: Uuid, status: Status) {
        self.statuses.insert(id, status);
    }

    /// A run exists for this Key.
    pub fn is_running(&self, key: Key) -> bool {
        self.runs.contains_key(&key)
    }

    /// No run left: every worker has exited.
    pub fn is_idle(&self) -> bool {
        self.runs.is_empty()
    }

    pub fn apply(&mut self, key: Key, msg: WorkerMsg) -> Vec<Effect> {
        let event = match msg {
            WorkerMsg::Event(event) => event,
            WorkerMsg::Exited => return self.exited(key),
        };
        // The reader thread sends `Exited` last: anything for a Key without a run is stale.
        let Some(rec) = self.runs.get_mut(&key) else {
            return Vec::new();
        };
        let id = key.id;
        let mount = key.run == Run::Mount;
        let mut set = |status: Status| {
            // Test statuses are not stored.
            if mount {
                self.statuses.insert(id, status);
            }
        };
        let mut effects = Vec::new();
        match event {
            Event::State { state } => match state {
                MountState::Connecting => set(Status::Connecting),
                MountState::Reconnecting { attempt } => set(Status::Reconnecting { attempt }),
                MountState::Unmounted => set(Status::Unmounted),
                MountState::Mounted { path, read_only } => {
                    let since = match rec.last_mounted {
                        Some(Status::Mounted { since, .. }) => since,
                        _ => Instant::now(),
                    };
                    let status = Status::Mounted {
                        path,
                        read_only,
                        since,
                    };
                    rec.last_mounted = Some(status.clone());
                    set(status);
                    effects.extend(rec.store(id));
                }
                MountState::Tested => {
                    rec.result_seen = true;
                    effects.push(Effect::Tested { id, result: Ok(()) });
                    effects.extend(rec.store(id));
                }
                MountState::Failed { error, .. } => {
                    rec.remember = None;
                    let cancelled = error == ErrorKind::AuthRejected && rec.secret_cancelled;
                    if mount {
                        if cancelled {
                            set(Status::Unmounted);
                        } else if fail(&mut self.statuses, id, error) {
                            effects.push(Effect::Lost { id, error });
                        }
                    } else {
                        rec.result_seen = true;
                        effects.push(if cancelled {
                            Effect::TestCancelled { id }
                        } else {
                            Effect::Tested {
                                id,
                                result: Err(error),
                            }
                        });
                    }
                    // Never true after a prompt: the worker only asks for a secret it was not sent.
                    if error == ErrorKind::AuthRejected && rec.vault_secret_sent {
                        effects.push(Effect::ForgetSecret {
                            id,
                            identity: rec.identity.clone(),
                        });
                    }
                }
            },
            Event::Prompt { id: prompt, kind } => {
                rec.prompts.insert(prompt, kind.clone());
                effects.push(Effect::Prompt {
                    key,
                    prompt,
                    kind,
                    identity: rec.identity.clone(),
                    profile: rec.profile.clone(),
                });
            }
            Event::UnmountFailed { error, .. } => {
                if let Some(status) = rec.last_mounted.clone() {
                    set(status);
                }
                effects.push(match error {
                    ErrorKind::MountPointBusy => Effect::ConfirmForce { id },
                    error => Effect::UnmountRefused { id, error },
                });
            }
            Event::WriteFailed { path, error } => {
                effects.push(Effect::WriteFailed { id, path, error })
            }
            Event::Log { .. } => {}
        }
        effects
    }

    fn exited(&mut self, key: Key) -> Vec<Effect> {
        let Some(mut rec) = self.runs.remove(&key) else {
            return Vec::new();
        };
        if let Some(mut child) = rec.child.take() {
            let _ = child.wait();
        }
        let id = key.id;
        let mut effects = vec![Effect::PromptsClosed { key }];
        match key.run {
            Run::Test if !rec.result_seen => effects.push(Effect::Tested {
                id,
                result: Err(ErrorKind::Io),
            }),
            Run::Test => {}
            Run::Mount => {
                if !matches!(self.status(id), Status::Unmounted | Status::Failed { .. })
                    && fail(&mut self.statuses, id, ErrorKind::Io)
                {
                    effects.push(Effect::Lost {
                        id,
                        error: ErrorKind::Io,
                    });
                    // Only macOS leaves the volume mounted when its worker dies.
                    if cfg!(target_os = "macos")
                        && let Some(path) = rec.mount_path
                    {
                        effects.push(Effect::Orphaned { path });
                    }
                }
            }
        }
        effects
    }

    /// Takes the processes and closes their stdin (the worker unmounts cleanly, and forces after
    /// `UNMOUNT_GRACE`). Live mounts show Unmounting; statuses and runs stay readable while
    /// waiting.
    pub fn shutdown(&mut self) -> Shutdown {
        for status in self.statuses.values_mut() {
            if matches!(status, Status::Mounted { .. } | Status::Reconnecting { .. }) {
                *status = Status::Unmounting;
            }
        }
        Shutdown(
            self.runs
                .values_mut()
                .filter_map(|rec| rec.child.take())
                .map(|mut child| {
                    drop(child.stdin.take());
                    child
                })
                .collect(),
        )
    }
}

/// Sets `Failed`; true if the mount was live (Mounted, Reconnecting or Unmounting).
fn fail(statuses: &mut HashMap<Uuid, Status>, id: Uuid, error: ErrorKind) -> bool {
    matches!(
        statuses.insert(id, Status::Failed { error }),
        Some(Status::Mounted { .. } | Status::Reconnecting { .. } | Status::Unmounting)
    )
}

pub struct Shutdown(Vec<Child>);

impl Shutdown {
    /// Blocking: try_wait every 50 ms until `grace`, then kill + wait the survivors.
    pub fn wait(mut self, grace: Duration) {
        let deadline = Instant::now() + grace;
        loop {
            self.0
                .retain_mut(|child| !matches!(child.try_wait(), Ok(Some(_))));
            if self.0.is_empty() || Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        for mut child in self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::error::ErrorKind;
    use engine::profile::{Auth, MountTarget, Profile, Secret};
    use engine::worker::protocol::{Event, MountState, PromptAnswer, PromptKind};
    use uuid::Uuid;

    use crate::vault::{Identity, Slot};

    fn profile() -> Profile {
        Profile {
            id: Uuid::new_v4(),
            name: "work".into(),
            host: "example.com".into(),
            port: 22,
            user: "alice".into(),
            remote_path: "/".into(),
            mount_point: MountTarget::Path("/tmp/work".into()),
            auth: Auth::Password,
            auto_mount: false,
            hide_macos_metadata: false,
        }
    }

    fn supervisor() -> Supervisor {
        Supervisor::new("/nonexistent/amarre".into()).0
    }

    fn state(state: MountState) -> WorkerMsg {
        WorkerMsg::Event(Event::State { state })
    }

    fn mounted() -> WorkerMsg {
        state(MountState::Mounted {
            path: "/tmp/work".into(),
            read_only: false,
        })
    }

    fn failed(error: ErrorKind) -> WorkerMsg {
        state(MountState::Failed {
            error,
            detail: String::new(),
        })
    }

    fn since(s: Status) -> Instant {
        let Status::Mounted { since, .. } = s else {
            panic!("not mounted: {s:?}")
        };
        since
    }

    #[test]
    fn mount_lifecycle() {
        let p = profile();
        let key = Key {
            id: p.id,
            run: Run::Mount,
        };
        let mut s = supervisor();
        s.fake_start(Run::Mount, &p, false);
        assert!(s.apply(key, state(MountState::Connecting)).is_empty());
        assert_eq!(s.status(p.id), Status::Connecting);
        assert!(s.apply(key, mounted()).is_empty());
        let first = since(s.status(p.id));
        assert!(
            s.apply(key, state(MountState::Reconnecting { attempt: 1 }))
                .is_empty()
        );
        assert_eq!(s.status(p.id), Status::Reconnecting { attempt: 1 });
        assert!(s.apply(key, mounted()).is_empty());
        assert_eq!(
            s.status(p.id),
            Status::Mounted {
                path: "/tmp/work".into(),
                read_only: false,
                since: first
            }
        );
        assert!(s.apply(key, state(MountState::Unmounted)).is_empty());
        assert_eq!(s.status(p.id), Status::Unmounted);
    }

    #[test]
    fn failure_after_mount_is_lost() {
        let p = profile();
        let key = Key {
            id: p.id,
            run: Run::Mount,
        };
        let mut s = supervisor();
        s.fake_start(Run::Mount, &p, false);
        s.apply(key, mounted());
        assert_eq!(
            s.apply(key, failed(ErrorKind::SessionLost)),
            [Effect::Lost {
                id: p.id,
                error: ErrorKind::SessionLost
            }]
        );
        s.apply(key, WorkerMsg::Exited);
        assert_eq!(
            s.status(p.id),
            Status::Failed {
                error: ErrorKind::SessionLost
            }
        );
        s.fake_start(Run::Mount, &p, false);
        s.apply(key, state(MountState::Connecting));
        assert!(s.apply(key, failed(ErrorKind::Unreachable)).is_empty());
    }

    #[test]
    fn reply_without_worker_keeps_remember() {
        let p = profile();
        let key = Key {
            id: p.id,
            run: Run::Test,
        };
        let mut s = supervisor();
        s.fake_start(Run::Test, &p, false);
        assert_eq!(
            s.apply(
                key,
                WorkerMsg::Event(Event::Prompt {
                    id: 3,
                    kind: PromptKind::Password
                })
            ),
            [Effect::Prompt {
                key,
                prompt: 3,
                kind: PromptKind::Password,
                identity: Identity::of(&p),
                profile: p.name.clone()
            }]
        );
        let answer = PromptAnswer::Secret {
            value: Secret::new("pw".into()),
        };
        s.reply(key, 3, answer.clone(), true);
        assert_eq!(s.replies, [(key, 3, answer, true)]);
        assert_eq!(
            s.apply(key, state(MountState::Tested)),
            [
                Effect::Tested {
                    id: p.id,
                    result: Ok(())
                },
                Effect::StoreSecret {
                    id: p.id,
                    identity: Identity::of(&p),
                    slot: Slot::Password,
                    secret: Secret::new("pw".into())
                }
            ]
        );
    }

    #[test]
    fn start_failure_leaves_no_run() {
        let p = profile();
        let key = Key {
            id: p.id,
            run: Run::Test,
        };
        let mut s = supervisor();
        assert!(
            s.start(Run::Test, &p, Some(Secret::new("pw".into())))
                .is_err()
        );
        assert_eq!(s.last_start, Some((key, true)));
        assert!(!s.is_running(key));
    }

    #[test]
    fn busy_unmount_asks_to_force() {
        let p = profile();
        let key = Key {
            id: p.id,
            run: Run::Mount,
        };
        let mut s = supervisor();
        s.fake_start(Run::Mount, &p, false);
        s.apply(key, mounted());
        let mounted = s.status(p.id);
        s.unmount(p.id, false);
        assert_eq!(s.status(p.id), Status::Unmounting);
        assert_eq!(
            s.apply(
                key,
                WorkerMsg::Event(Event::UnmountFailed {
                    error: ErrorKind::MountPointBusy,
                    detail: "busy".into()
                })
            ),
            [Effect::ConfirmForce { id: p.id }]
        );
        assert_eq!(s.status(p.id), mounted);
    }

    #[test]
    fn exit_closes_prompts() {
        let p = profile();
        let mount = Key {
            id: p.id,
            run: Run::Mount,
        };
        let mut s = supervisor();
        s.fake_start(Run::Mount, &p, false);
        s.apply(
            mount,
            WorkerMsg::Event(Event::Prompt {
                id: 7,
                kind: PromptKind::Password,
            }),
        );
        assert_eq!(
            s.apply(mount, WorkerMsg::Exited),
            [Effect::PromptsClosed { key: mount }]
        );
        assert_eq!(
            s.status(p.id),
            Status::Failed {
                error: ErrorKind::Io
            }
        );
        assert!(!s.is_running(mount));

        let test = Key {
            id: p.id,
            run: Run::Test,
        };
        s.fake_start(Run::Test, &p, false);
        assert_eq!(
            s.apply(test, WorkerMsg::Exited),
            [
                Effect::PromptsClosed { key: test },
                Effect::Tested {
                    id: p.id,
                    result: Err(ErrorKind::Io)
                }
            ]
        );
    }

    #[test]
    fn cancelled_secret_prompt_is_not_a_failure() {
        let p = profile();
        let mut s = supervisor();
        for run in [Run::Mount, Run::Test] {
            let key = Key { id: p.id, run };
            s.fake_start(run, &p, false);
            s.apply(
                key,
                WorkerMsg::Event(Event::Prompt {
                    id: 1,
                    kind: PromptKind::Password,
                }),
            );
            s.reply(key, 1, PromptAnswer::Reject, false);
            let effects = s.apply(key, failed(ErrorKind::AuthRejected));
            assert_eq!(s.status(p.id), Status::Unmounted);
            assert_eq!(
                s.apply(key, WorkerMsg::Exited),
                [Effect::PromptsClosed { key }]
            );
            match run {
                Run::Mount => assert!(effects.is_empty()),
                Run::Test => assert_eq!(effects, [Effect::TestCancelled { id: p.id }]),
            }
        }
    }
}
