//! Headless per-profile worker. The supervisor owns stdin and reads JSON lines from stdout.

use std::collections::HashMap;
use std::io::Write;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, Ordering},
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Mount(Uuid),
    Test(Uuid),
}

struct Output {
    lost: AtomicBool,
    commands: mpsc::UnboundedSender<Input>,
}

impl Output {
    fn emit(&self, event: Event) {
        if self.lost.load(Ordering::Relaxed) {
            return;
        }
        // One lock for the entire line, including logs from other runtime threads.
        let mut out = std::io::stdout().lock();
        if (writeln!(out, "{}", encode(&event)).and_then(|()| out.flush())).is_err()
            && !self.lost.swap(true, Ordering::Relaxed)
        {
            // Publish cancellation even if stdin is still open. Do not trace here: tracing
            // itself emits events through this method.
            let _ = self.commands.send(Input::OutputLost);
        }
    }

    fn state(&self, state: MountState) {
        self.emit(Event::State { state });
    }

    fn failed(&self, error: ErrorKind, detail: String) -> i32 {
        self.state(MountState::Failed { error, detail });
        1
    }

    fn failed_error(&self, e: Error) -> i32 {
        tracing::warn!(error = %e, "worker failed");
        self.failed(e.kind(), e.to_string())
    }

    fn unmounted(&self) -> i32 {
        self.state(MountState::Unmounted);
        0
    }
}

struct LogEvents(Arc<Output>);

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
        self.0.emit(Event::Log { level, msg });
    }
}

fn target_is(target: &str, crate_name: &str) -> bool {
    target == crate_name
        || target
            .strip_prefix(crate_name)
            .is_some_and(|suffix| suffix.starts_with("::"))
}

fn init_logging(id: Uuid, output: Arc<Output>) -> Result<()> {
    let dir = dirs::data_dir()
        .ok_or_else(|| Error::Io("no data directory".into()))?
        .join("amarre/logs");
    // tracing_appender prunes old files before creating the directory.
    std::fs::create_dir_all(&dir).map_err(|e| Error::Io(format!("worker log: {e}")))?;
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
    let events = LogEvents(output).with_filter(filter_fn(|meta| {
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
    output: Arc<Output>,
}

impl WorkerPrompter {
    async fn ask(&self, kind: PromptKind) -> Option<PromptAnswer> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().as_mut()?.insert(id, tx);
        self.output.emit(Event::Prompt { id, kind });
        // Even if delivery failed, await cancellation by the control loop, not a synthetic
        // authentication rejection.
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
    Eof,
    OutputLost,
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
    // Make termination observable before dropping any answer senders.
    let _ = commands.send(if invalid { Input::Invalid } else { Input::Eof });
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

fn cancelled_opening(output: &Output, mode: Mode, command: Input) -> i32 {
    match command {
        Input::Invalid => 2,
        Input::Unmount { force } => {
            if matches!(mode, Mode::Test(_)) {
                return 2;
            }
            tracing::info!(force, "unmount requested before mounting");
            output.unmounted()
        }
        Input::Eof | Input::OutputLost => output.unmounted(),
    }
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
    let (tx, mut commands) = mpsc::unbounded_channel();
    let output = Arc::new(Output {
        lost: AtomicBool::new(false),
        commands: tx.clone(),
    });
    if let Err(e) = init_logging(id, output.clone()) {
        return output.failed_error(e);
    }
    tracing::info!("worker started");
    if matches!(mode, Mode::Mount(_)) {
        #[cfg(not(any(target_os = "macos", windows)))]
        return output.failed(ErrorKind::Unsupported, "platform".into());
        #[cfg(any(target_os = "macos", windows))]
        if let Err(e) = mounted::preflight(&mut profile) {
            return output.failed_error(e);
        }
    }
    output.state(MountState::Connecting);
    let pending = Arc::new(Mutex::new(Some(HashMap::new())));
    let prompter = WorkerPrompter {
        next: AtomicU32::new(1),
        pending: pending.clone(),
        output: output.clone(),
    };
    let reader = tokio::spawn(read_input(stdin, pending, tx));
    let connection = tokio::select! {
        biased;
        command = commands.recv() => {
            reader.abort();
            return cancelled_opening(&output, mode, command.unwrap_or(Input::Eof));
        }
        result = open(&profile, secret, &prompter) => result,
    };
    // A reader can publish EOF and drop a pending prompt between select's two polls.
    // Cancellation takes precedence over the resulting authentication rejection.
    if let Ok(command) = commands.try_recv() {
        reader.abort();
        return cancelled_opening(&output, mode, command);
    }
    let result = match connection {
        Err(e) => output.failed_error(e),
        Ok((session, root)) => match mode {
            Mode::Test(_) => {
                output.state(MountState::Tested);
                0
            }
            Mode::Mount(_) => {
                #[cfg(any(target_os = "macos", windows))]
                {
                    mounted::run(profile, session, root, &mut commands, &output).await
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
    use crate::config::{UNMOUNT_GRACE, UNMOUNT_RETRY, WRITE_ERROR_BACKLOG};
    use crate::{fs::RemoteFs, mount, profile::MountTarget, ssh::SessionState};
    use tokio::{sync::broadcast, task::JoinHandle, time::Instant};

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
        /// Tells this mount from another volume mounted on `target` after it.
        source: String,
        server: tokio::task::JoinHandle<std::io::Result<()>>,
        events: mount::macos::FsEvents,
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
            let export = mount::macos::export_name(&profile.name, &id[..8]);
            let generation = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as u64;
            let read_only = !fs.can_fsync();
            // Watched from before the mount: no unmount goes unseen.
            let events = mount::macos::FsEvents::new()?;
            // Authentication can take arbitrarily long (host key / credential prompts).
            // Recheck with the same mount-table and .DS_Store rules immediately before mount.
            mount::preflight(&target, &mount::read_mount_table()?)?;
            let (port, server) = serve(NfsAdapter::new(fs), &export, generation).await?;
            if let Err(e) = mount::mount(port, &export, &target, read_only).await {
                server.abort();
                return Err(e);
            }
            Ok(Self {
                target,
                source: mount::macos::mount_source(&export),
                server,
                events,
            })
        }

        fn begin_unmount(&mut self, force: bool) -> Unmount {
            // Gone already: never unmount another volume now on the same path.
            // ponytail: umount takes a path, so a volume mounted there between this check and
            // the command is still hit; unmount(2) with MNT_BYFSID would close that.
            let gone = self.detached();
            let target = self.target.clone();
            let (cancel, rx) = oneshot::channel();
            let task = tokio::spawn(async move {
                if gone {
                    return Ok(true);
                }
                mount::macos::unmount_cancelable(&target, force, rx).await
            });
            Unmount {
                force,
                task,
                cancel: Some(cancel),
            }
        }

        fn request_force(&mut self, attempt: &mut Option<Unmount>) {
            match attempt {
                Some(job) if !job.force => {
                    if let Some(cancel) = job.cancel.take() {
                        let _ = cancel.send(());
                    }
                }
                Some(_) => {}
                None => *attempt = Some(self.begin_unmount(true)),
            }
        }

        /// This mount left the table, even if another volume now sits on the same path; `false`
        /// when the table cannot be read.
        fn detached(&self) -> bool {
            mount::read_mount_table()
                .is_ok_and(|table| !mount::macos::lists(&table, &self.target, &self.source))
        }

        /// Resolves once the mount is gone without Amarre: ejected in the Finder, unmounted from
        /// a shell. Never resolves if the events cannot be read.
        async fn ejected(&mut self) {
            loop {
                if let Err(e) = self.events.changed().await {
                    tracing::warn!(error = %e, "cannot watch the mount table");
                    std::future::pending::<()>().await;
                }
                if self.detached() {
                    return;
                }
            }
        }

        fn did_unmount(&self) {
            // Stop serving only after the kernel detached the mount.
            self.server.abort();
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

        fn begin_unmount(&mut self, force: bool) -> Unmount {
            let volume = self.0.take().expect("volume mounted");
            let task = tokio::task::spawn_blocking(move || {
                volume.stop();
                Ok(true)
            });
            Unmount { force, task }
        }

        fn did_unmount(&self) {}

        /// WinFsp volumes go away only through Amarre.
        async fn ejected(&mut self) {
            std::future::pending().await
        }
    }

    #[derive(Clone, Copy)]
    enum End {
        Supervisor,
        Invalid,
        Dead(ErrorKind),
    }

    struct Unmount {
        force: bool,
        task: JoinHandle<Result<bool>>,
        #[cfg(target_os = "macos")]
        cancel: Option<oneshot::Sender<()>>,
    }

    async fn wait_attempt(attempt: &mut Option<Unmount>) -> Result<bool> {
        match attempt {
            Some(job) => (&mut job.task)
                .await
                .map_err(|e| Error::Io(e.to_string()))?,
            None => std::future::pending().await,
        }
    }

    async fn wait_until(deadline: Option<Instant>) {
        match deadline {
            Some(deadline) => tokio::time::sleep_until(deadline).await,
            None => std::future::pending().await,
        }
    }

    type WriteErrors = broadcast::Receiver<(Vec<u8>, ErrorKind)>;

    fn log_write_error(output: &Output, path: Vec<u8>, kind: ErrorKind) {
        let path = String::from_utf8_lossy(&path).into_owned();
        tracing::error!(%path, ?kind, "remote write failed");
        output.emit(Event::WriteFailed { path, error: kind });
    }

    fn drain_write_errors(output: &Output, writes: &mut WriteErrors) {
        // Forced teardown can fail while callbacks keep publishing. Bound the drain to
        // the pending snapshot, with at most the retained buffer plus one lag indication.
        let pending = writes.len().min(WRITE_ERROR_BACKLOG + 1);
        for _ in 0..pending {
            match writes.try_recv() {
                Ok((path, kind)) => log_write_error(output, path, kind),
                Err(broadcast::error::TryRecvError::Lagged(count)) => {
                    tracing::error!(count, "remote write errors lost")
                }
                Err(
                    broadcast::error::TryRecvError::Empty | broadcast::error::TryRecvError::Closed,
                ) => break,
            }
        }
    }

    fn finish(
        output: &Output,
        writes: &mut WriteErrors,
        end: Option<End>,
        result: Result<()>,
    ) -> i32 {
        // The kernel/dispatcher can publish write errors as it flushes during unmount.
        // Consume the tail before publishing the terminal state.
        drain_write_errors(output, writes);
        match end {
            Some(End::Invalid) => {
                if let Err(e) = result {
                    tracing::warn!(error = %e, "unmount after invalid protocol failed");
                }
                2
            }
            Some(End::Dead(kind)) => {
                if let Err(e) = result {
                    tracing::warn!(error = %e, "unmount after session loss failed");
                }
                output.failed(kind, kind.i18n_key().into())
            }
            _ => match result {
                Ok(()) => output.unmounted(),
                Err(e) => output.failed_error(e),
            },
        }
    }

    pub(super) async fn run(
        profile: Profile,
        session: Arc<Session>,
        root: Vec<u8>,
        commands: &mut mpsc::UnboundedReceiver<Input>,
        output: &Output,
    ) -> i32 {
        let fs = RemoteFs::new(
            session.clone(),
            root,
            cfg!(windows),
            // The Finder's files: a stray `true` in a Windows config stays inert.
            profile.hide_macos_metadata && cfg!(target_os = "macos"),
        );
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
            Err(e) => return output.failed_error(e),
        };
        if read_only {
            tracing::warn!("serveur sans fsync@openssh.com, montage en lecture seule");
        }
        output.state(mounted.clone());
        let mut attempt: Option<Unmount> = None;
        let mut terminal: Option<(End, Instant)> = None;
        let mut retry_at = None;
        #[cfg(target_os = "macos")]
        let mut grace_expired = false;
        #[cfg(windows)]
        let grace_expired = false;
        loop {
            let reason = terminal.map(|(end, _)| end);
            let deadline = terminal
                .filter(|_| !grace_expired)
                .map(|(_, deadline)| deadline);
            tokio::select! {
                biased;
                command = commands.recv(), if terminal.is_none() => match command.unwrap_or(Input::Eof) {
                    Input::Unmount { force } => {
                        #[cfg(target_os = "macos")]
                        if force {
                            volume.request_force(&mut attempt);
                        }
                        if attempt.is_none() {
                            attempt = Some(volume.begin_unmount(force));
                        }
                    }
                    Input::Eof | Input::OutputLost => terminal = Some((End::Supervisor, Instant::now() + UNMOUNT_GRACE)),
                    Input::Invalid => terminal = Some((End::Invalid, Instant::now() + UNMOUNT_GRACE)),
                },
                _ = changes.changed(), if terminal.is_none() => {
                    let current = *changes.borrow_and_update();
                    match current {
                        SessionState::Up => output.state(mounted.clone()),
                        SessionState::Reconnecting { attempt } => output.state(MountState::Reconnecting { attempt }),
                        SessionState::Dead(kind) => {
                            tracing::warn!(?kind, "session is dead, unmounting");
                            terminal = Some((End::Dead(kind), Instant::now() + UNMOUNT_GRACE));
                        }
                    }
                },
                result = wait_attempt(&mut attempt) => {
                    let job = attempt.take().expect("unmount in progress");
                    #[cfg(target_os = "macos")]
                    if !job.force && job.cancel.is_none() && !matches!(result, Ok(true)) {
                        // A force request cancelled the clean command. It has now been reaped;
                        // only start diskutil if the mount did not detach in the meantime.
                        if volume.detached() {
                            volume.did_unmount();
                            return finish(output, &mut writes, reason, Ok(()));
                        }
                        attempt = Some(volume.begin_unmount(true));
                        continue;
                    }
                    match result {
                        Ok(true) => {
                            volume.did_unmount();
                            return finish(output, &mut writes, reason, Ok(()));
                        }
                        Ok(false) => unreachable!("cancellation is handled before completion"),
                        Err(e) if cfg!(windows) || (reason.is_some() && job.force) => {
                            return finish(output, &mut writes, reason, Err(e));
                        }
                        Err(e) => {
                            tracing::warn!(error = %e, "unmount failed");
                            if terminal.is_some() {
                                retry_at = Some(Instant::now() + UNMOUNT_RETRY);
                            } else {
                                output.emit(Event::UnmountFailed { error: e.kind(), detail: e.to_string() });
                            }
                        }
                    }
                },
                () = volume.ejected(), if terminal.is_none() && attempt.is_none() => {
                    tracing::info!("volume unmounted outside Amarre");
                    volume.did_unmount();
                    return finish(output, &mut writes, None, Ok(()));
                },
                _ = wait_until(deadline) => {
                    #[cfg(target_os = "macos")]
                    {
                        retry_at = None;
                        grace_expired = true;
                        volume.request_force(&mut attempt);
                    }
                    #[cfg(windows)]
                    {
                        // WinFsp has no interruptible dispatcher stop. The executable exits
                        // via process::exit, without joining the blocked runtime worker.
                        tracing::warn!("WinFsp dispatcher stop timed out; exiting process");
                        return finish(output, &mut writes, reason, Ok(()));
                    }
                },
                _ = wait_until(retry_at) => {
                    retry_at = None;
                    attempt = Some(volume.begin_unmount(false));
                },
                error = writes.recv() => match error {
                    Ok((path, kind)) => log_write_error(output, path, kind),
                    Err(broadcast::error::RecvError::Lagged(count)) => tracing::error!(count, "remote write errors lost"),
                    Err(broadcast::error::RecvError::Closed) => unreachable!("RemoteFs is held by the worker"),
                }
            }
            if terminal.is_some() && attempt.is_none() && retry_at.is_none() {
                attempt = Some(volume.begin_unmount(false));
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn terminal_drain_does_not_chase_new_write_errors() {
            struct NewWrite(broadcast::Sender<(Vec<u8>, ErrorKind)>, AtomicBool);
            impl<S: tracing::Subscriber> Layer<S> for NewWrite {
                fn on_event(&self, _: &tracing::Event<'_>, _: Context<'_, S>) {
                    if !self.1.swap(true, Ordering::Relaxed) {
                        self.0.send((b"late".to_vec(), ErrorKind::Io)).unwrap();
                    }
                }
            }

            let (tx, mut writes) = broadcast::channel(4);
            tx.send((b"pending".to_vec(), ErrorKind::Io)).unwrap();
            let subscriber =
                tracing_subscriber::registry().with(NewWrite(tx, AtomicBool::new(false)));
            // Lost output: the drain writes nothing to the test's stdout.
            let output = Output {
                lost: AtomicBool::new(true),
                commands: mpsc::unbounded_channel().0,
            };
            // Deterministically publish another error while the first pending error is logged.
            tracing::subscriber::with_default(subscriber, || {
                drain_write_errors(&output, &mut writes)
            });
            assert_eq!(
                writes.try_recv().unwrap(),
                (b"late".to_vec(), ErrorKind::Io)
            );
        }
    }
}
