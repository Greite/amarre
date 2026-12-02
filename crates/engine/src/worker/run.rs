//! Headless per-profile worker. The supervisor owns stdin and reads JSON lines from stdout.

use std::collections::HashMap;
use std::io::Write;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU32, Ordering},
};

use tokio::io::{AsyncBufRead, AsyncBufReadExt, BufReader, Lines};
use tokio::sync::{mpsc, oneshot};
use tracing_subscriber::{
    Layer,
    filter::filter_fn,
    layer::{Context, SubscriberExt},
    util::SubscriberInitExt,
};
use uuid::Uuid;

use super::protocol::{
    Command, Event, LogLevel, MountState, PromptAnswer, PromptKind, decode_command, encode,
};
use crate::config::LOG_FILES;
use crate::error::{Error, ErrorKind, Result};
use crate::profile::{Profile, Secret};
use crate::ssh::{
    ConnectOptions, Prompter, Reconnector, SecretKind, Session, SessionConfig, connect, reconnect,
};

#[derive(Clone, Copy, Debug)]
pub enum Mode {
    Mount(Uuid),
    Test(Uuid),
}

fn emit(event: Event) {
    // One lock for the entire line, including logs emitted from other runtime threads.
    // A supervisor that has closed its stdout pipe must not prevent unmount on stdin EOF.
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", encode(&event));
    let _ = out.flush();
}

fn state(state: MountState) {
    emit(Event::State { state });
}

fn failed(error: ErrorKind, detail: String) -> i32 {
    state(MountState::Failed { error, detail });
    1
}

fn failed_error(e: Error) -> i32 {
    tracing::warn!(error = %e, "worker failed");
    failed(e.kind(), e.to_string())
}

fn unmounted() -> i32 {
    state(MountState::Unmounted);
    0
}

struct LogEvents;

impl<S: tracing::Subscriber> Layer<S> for LogEvents {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        use tracing_subscriber::fmt::{
            FormatFields,
            format::{DefaultFields, Writer},
        };
        let level = if *event.metadata().level() == tracing::Level::ERROR {
            LogLevel::Error
        } else {
            LogLevel::Warn
        };
        let mut msg = String::new();
        let _ = DefaultFields::new().format_fields(Writer::new(&mut msg), event);
        emit(Event::Log { level, msg });
    }
}

fn target_is(target: &str, crate_name: &str) -> bool {
    target == crate_name
        || target
            .strip_prefix(crate_name)
            .is_some_and(|suffix| suffix.starts_with("::"))
}

fn init_logging(id: Uuid) -> Result<()> {
    let dir = dirs::data_dir()
        .ok_or_else(|| Error::Io("no data directory".into()))?
        .join("amarre/logs");
    let file = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix(id.to_string())
        .filename_suffix("log")
        .max_log_files(LOG_FILES)
        .build(dir)
        .map_err(|e| Error::Io(format!("worker log: {e}")))?;
    let file = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(file)
        .with_filter(filter_fn(|meta| {
            *meta.level() <= tracing::Level::INFO
                && ["engine", "amarre", "nfs3_server"]
                    .iter()
                    .any(|name| target_is(meta.target(), name))
        }));
    let events = LogEvents.with_filter(filter_fn(|meta| {
        *meta.level() <= tracing::Level::WARN
            && (target_is(meta.target(), "engine") || target_is(meta.target(), "amarre"))
    }));
    tracing_subscriber::registry()
        .with(file)
        .with(events)
        .try_init()
        .map_err(|e| Error::Io(format!("worker tracing: {e}")))?;
    Ok(())
}

// None means stdin is closed; drop all pending answers and refuse new prompts.
type Pending = Mutex<Option<HashMap<u32, oneshot::Sender<PromptAnswer>>>>;

struct WorkerPrompter {
    next: AtomicU32,
    pending: Arc<Pending>,
}

impl WorkerPrompter {
    async fn ask(&self, kind: PromptKind) -> Option<PromptAnswer> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().as_mut()?.insert(id, tx);
        emit(Event::Prompt { id, kind });
        rx.await.ok()
    }
}

impl Prompter for WorkerPrompter {
    async fn confirm_host_key(
        &self,
        host: &str,
        fingerprint: &str,
        previous: Option<&str>,
    ) -> bool {
        matches!(
            self.ask(PromptKind::HostKey {
                host: host.into(),
                fingerprint: fingerprint.into(),
                previous: previous.map(str::to_owned)
            })
            .await,
            Some(PromptAnswer::Accept)
        )
    }

    async fn ask_secret(&self, kind: SecretKind) -> Option<Secret> {
        match self
            .ask(match kind {
                SecretKind::Password => PromptKind::Password,
                SecretKind::Passphrase { key_path } => PromptKind::Passphrase { key_path },
            })
            .await
        {
            Some(PromptAnswer::Secret { value }) => Some(value),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum Input {
    Unmount { force: bool },
    Invalid,
}

async fn read_input<R: AsyncBufRead + Unpin>(
    mut lines: Lines<R>,
    pending: Arc<Pending>,
    commands: mpsc::UnboundedSender<Input>,
) {
    let mut invalid = false;
    loop {
        match lines.next_line().await {
            Ok(None) => break,
            Ok(Some(line)) => match decode_command(&line) {
                Ok(Command::Unmount { force }) => {
                    if commands.send(Input::Unmount { force }).is_err() {
                        break;
                    }
                }
                Ok(Command::PromptReply { id, answer }) => {
                    let tx = pending.lock().unwrap().as_mut().and_then(|p| p.remove(&id));
                    if let Some(tx) = tx {
                        let _ = tx.send(answer);
                    } else {
                        invalid = true;
                        break;
                    }
                }
                _ => {
                    invalid = true;
                    break;
                }
            },
            Err(_) => {
                invalid = true;
                break;
            }
        }
    }
    if invalid {
        let _ = commands.send(Input::Invalid);
    }
    pending.lock().unwrap().take();
}

async fn open(
    profile: &Profile,
    secret: Option<Secret>,
    prompter: &WorkerPrompter,
) -> Result<(Arc<Session>, Vec<u8>)> {
    let opts = ConnectOptions::default_paths();
    let (handle, creds) = connect(profile, secret, &opts, prompter).await?;
    let profile = profile.clone();
    let remote_path = profile.remote_path.clone();
    let reconnector: Reconnector = Box::new(move || {
        let (p, c, o) = (profile.clone(), creds.clone(), opts.clone());
        Box::pin(async move { reconnect(&p, &c, &o).await })
    });
    let session = Session::open(handle, SessionConfig::default(), reconnector).await?;
    let root = session.resolve_root(&remote_path).await?;
    Ok((session, root))
}

/// Read Start, run the selected worker and return its process exit code.
pub async fn run(mode: Mode) -> i32 {
    let mut stdin = BufReader::new(tokio::io::stdin()).lines();
    let Ok(Some(line)) = stdin.next_line().await else {
        return 2;
    };
    let Ok(Command::Start { profile, secret }) = decode_command(&line) else {
        return 2;
    };
    drop(line);
    #[cfg(any(target_os = "macos", windows))]
    let mut profile = profile;
    let id = match mode {
        Mode::Mount(id) | Mode::Test(id) => id,
    };
    if profile.id != id {
        return 2;
    }
    if let Err(e) = init_logging(id) {
        return failed_error(e);
    }
    tracing::info!("worker started");
    if matches!(mode, Mode::Mount(_)) {
        #[cfg(not(any(target_os = "macos", windows)))]
        return failed(ErrorKind::Unsupported, "platform".into());
        #[cfg(any(target_os = "macos", windows))]
        if let Err(e) = mounted::preflight(&mut profile) {
            return failed_error(e);
        }
    }
    state(MountState::Connecting);
    let pending = Arc::new(Mutex::new(Some(HashMap::new())));
    let prompter = WorkerPrompter {
        next: AtomicU32::new(1),
        pending: pending.clone(),
    };
    let (tx, mut commands) = mpsc::unbounded_channel();
    let reader = tokio::spawn(read_input(stdin, pending, tx));
    let connection = {
        let opening = open(&profile, secret, &prompter);
        tokio::pin!(opening);
        tokio::select! {
            biased;
            command = commands.recv() => match command {
                None if matches!(mode, Mode::Test(_)) => opening.await,
                Some(Input::Invalid) => { reader.abort(); return 2; }
                Some(Input::Unmount { force }) => {
                    reader.abort();
                    if matches!(mode, Mode::Test(_)) { return 2; }
                    tracing::info!(force, "unmount requested before mounting");
                    return unmounted();
                }
                None => { reader.abort(); return unmounted(); }
            },
            result = &mut opening => result,
        }
    };
    let result = match connection {
        Err(e) => failed_error(e),
        Ok((session, root)) => match mode {
            Mode::Test(_) => {
                state(MountState::Tested);
                0
            }
            Mode::Mount(_) => {
                #[cfg(any(target_os = "macos", windows))]
                {
                    mounted::run(profile, session, root, &mut commands).await
                }
                #[cfg(not(any(target_os = "macos", windows)))]
                {
                    let _ = (session, root);
                    unreachable!("platform checked before connecting")
                }
            }
        },
    };
    reader.abort();
    result
}

#[cfg(any(target_os = "macos", windows))]
mod mounted {
    use super::*;
    use crate::{fs::RemoteFs, mount, profile::MountTarget, ssh::SessionState};
    use tokio::sync::broadcast;

    #[cfg(target_os = "macos")]
    pub(super) fn preflight(profile: &mut Profile) -> Result<()> {
        use std::os::unix::fs::MetadataExt;
        let MountTarget::Path(target) = &mut profile.mount_point else {
            return Err(Error::Unsupported);
        };
        mount::preflight(target, &mount::read_mount_table()?)?;
        *target = target
            .canonicalize()
            .map_err(|e| Error::Io(e.to_string()))?;
        let uid = target
            .metadata()
            .map_err(|e| Error::Io(e.to_string()))?
            .uid();
        // SAFETY: getuid cannot fail or access memory.
        let user = unsafe { libc::getuid() };
        if user != 0 && uid != user {
            return Err(Error::Io(format!(
                "mount point is not owned by the current user: {}",
                target.display()
            )));
        }
        Ok(())
    }

    #[cfg(windows)]
    pub(super) fn preflight(profile: &mut Profile) -> Result<()> {
        mount::winfsp::preflight(&profile.mount_point)
    }

    #[cfg(target_os = "macos")]
    struct Volume {
        target: std::path::PathBuf,
        server: tokio::task::JoinHandle<std::io::Result<()>>,
    }

    #[cfg(target_os = "macos")]
    impl Volume {
        async fn start(profile: Profile, fs: Arc<RemoteFs>) -> Result<Self> {
            use crate::nfs::{NfsAdapter, serve};
            use std::time::{SystemTime, UNIX_EPOCH};
            let MountTarget::Path(target) = profile.mount_point else {
                return Err(Error::Unsupported);
            };
            let id = profile.id.to_string();
            let export = &id[..8];
            let generation = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as u64;
            let read_only = !fs.can_fsync();
            let (port, server) = serve(NfsAdapter::new(fs), export, generation).await?;
            if let Err(e) = mount::mount(port, export, &target, read_only).await {
                server.abort();
                return Err(e);
            }
            Ok(Self { target, server })
        }

        async fn unmount(&mut self, force: bool) -> Result<()> {
            mount::unmount(&self.target, force).await?;
            // The kernel must close its connection before the server is stopped.
            self.server.abort();
            Ok(())
        }

        async fn shutdown(&mut self) -> Result<()> {
            use crate::config::{UNMOUNT_GRACE, UNMOUNT_RETRY};
            let clean = async {
                loop {
                    match self.unmount(false).await {
                        Ok(()) => return Ok(()),
                        Err(e) => tracing::warn!(error = %e, "clean unmount failed"),
                    }
                    tokio::time::sleep(UNMOUNT_RETRY).await;
                }
            };
            match tokio::time::timeout(UNMOUNT_GRACE, clean).await {
                Ok(result) => result,
                Err(_) => self.unmount(true).await,
            }
        }
    }

    #[cfg(windows)]
    struct Volume(Option<mount::winfsp::WinFspMount>);

    #[cfg(windows)]
    impl Volume {
        async fn start(profile: Profile, fs: Arc<RemoteFs>) -> Result<Self> {
            let rt = tokio::runtime::Handle::current();
            let volume = tokio::task::spawn_blocking(move || {
                mount::winfsp::WinFspMount::start(fs, rt, &profile.mount_point, &profile.name)
            })
            .await
            .map_err(|e| Error::Io(e.to_string()))??;
            Ok(Self(Some(volume)))
        }

        async fn unmount(&mut self, _force: bool) -> Result<()> {
            let volume = self.0.take().expect("volume mounted");
            tokio::task::spawn_blocking(move || volume.stop())
                .await
                .map_err(|e| Error::Io(e.to_string()))
        }

        async fn shutdown(&mut self) -> Result<()> {
            self.unmount(false).await
        }
    }

    pub(super) async fn run(
        profile: Profile,
        session: Arc<Session>,
        root: Vec<u8>,
        commands: &mut mpsc::UnboundedReceiver<Input>,
    ) -> i32 {
        let fs = RemoteFs::new(session.clone(), root, cfg!(windows));
        let read_only = !fs.can_fsync();
        let path = match &profile.mount_point {
            MountTarget::Path(path) => path.to_string_lossy().into_owned(),
            MountTarget::Drive(letter) => format!("{letter}:\\"),
        };
        let mounted = MountState::Mounted { path, read_only };
        let mut changes = session.state();
        if !session.is_up() {
            changes.mark_changed();
        }
        let mut writes = fs.on_write_error();
        let mut volume = match Volume::start(profile, fs.clone()).await {
            Ok(v) => v,
            Err(e) => return failed_error(e),
        };
        if read_only {
            tracing::warn!("serveur sans fsync@openssh.com, montage en lecture seule");
        }
        state(mounted.clone());
        loop {
            tokio::select! {
                command = commands.recv() => match command {
                    Some(Input::Unmount { force }) => match volume.unmount(force).await {
                        Ok(()) => return unmounted(),
                        Err(e) => tracing::warn!(error = %e, "unmount failed"),
                    },
                    None | Some(Input::Invalid) => {
                        let result = volume.shutdown().await;
                        if matches!(command, Some(Input::Invalid)) {
                            if let Err(e) = result { tracing::warn!(error = %e, "unmount after invalid protocol failed"); }
                            return 2;
                        }
                        return match result { Ok(()) => unmounted(), Err(e) => failed_error(e) };
                    }
                },
                _ = changes.changed() => {
                    let current = *changes.borrow_and_update();
                    match current {
                        SessionState::Up => state(mounted.clone()),
                        SessionState::Reconnecting { attempt } => state(MountState::Reconnecting { attempt }),
                        SessionState::Dead(kind) => {
                            tracing::warn!(?kind, "session is dead, unmounting");
                            if let Err(e) = volume.shutdown().await { tracing::warn!(error = %e, "unmount after session loss failed"); }
                            return failed(kind, kind.i18n_key().into());
                        }
                    }
                },
                error = writes.recv() => match error {
                    Ok((path, kind)) => tracing::error!(path = %String::from_utf8_lossy(&path), ?kind, "remote write failed"),
                    Err(broadcast::error::RecvError::Lagged(count)) => tracing::error!(count, "remote write errors lost"),
                    Err(broadcast::error::RecvError::Closed) => unreachable!("RemoteFs is held by the worker"),
                }
            }
        }
    }
}
