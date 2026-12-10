//! `AppState`: the GPUI entity above the supervisor, shared by every view.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use engine::error::ErrorKind;
use engine::profile::{MountTarget, Profile, Secret};
use engine::worker::protocol::{Event, PromptAnswer, PromptKind};
use futures::StreamExt;
use futures::channel::oneshot;
use gpui_kit::{AppContext, Context, EventEmitter, Task};
use rust_i18n::t;
use uuid::Uuid;

use crate::config::{self, Config, Settings};
use crate::i18n::{self, error_message};
use crate::supervisor::{Effect, Key, QUIT_GRACE, Run, Status, Supervisor, WorkerMsg};
use crate::ui::window::apply_theme;
use crate::update::{Available, Release, Updater};
use crate::vault::{self, Identity, Slot};

/// Delays before the retries of a launch auto-mount that failed `Unreachable`.
const AUTO_MOUNT_RETRIES: [Duration; 4] = [
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(20),
    Duration::from_secs(40),
];

/// Built from `Effect::Prompt`. `can_remember`: a saved profile with this id exists and its
/// `Identity` equals the run's; otherwise the "Remember" box is hidden.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingPrompt {
    pub key: Key,
    pub prompt: u32,
    pub kind: PromptKind,
    pub profile: String,
    pub can_remember: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TestState {
    Running,
    Done(Result<(), ErrorKind>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub tag: String,
    pub title: String,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AppEvent {
    ShowWindow,
    Notify(Notice),
    Quit,
    /// Windows: the tray icon hides while the installer starts (`install` exits the process
    /// from a background thread) and shows again if it fails.
    ShowTray(bool),
}

/// What "Check for Updates…" shows after `update_checked`.
#[derive(Debug, PartialEq)]
pub enum CheckOutcome {
    /// The install prompt for this version.
    Offer(String),
    UpToDate,
    Failed,
    /// Nothing: an install runs.
    Installing,
}

/// Why `save_profile` refused: the config, in memory and on disk, is unchanged.
#[derive(Debug)]
pub enum SaveError {
    /// The identity changed and the old secrets could not be erased from the vault.
    Vault(keyring_core::Error),
    /// `config.toml` could not be written. After an identity change, the old secrets are
    /// already erased from the vault.
    Write(std::io::Error),
}

pub struct AppState {
    pub config: Config,
    /// `Loaded::Recovered` at startup: shown by the window on its first render, and by Task 17.
    pub startup_notice: Option<Notice>,
    /// Whether this copy updates itself (`update::updatable`, `updater` feature): set by `run`;
    /// shows "Check for Updates…" in the app menu and in About.
    pub updates: bool,
    config_path: PathBuf,
    supervisor: Supervisor,
    prompts: VecDeque<PendingPrompt>,
    tests: HashMap<Uuid, TestState>,
    /// Deleted once their mount is Unmounted or Failed.
    pending_delete: HashSet<Uuid>,
    selected: Option<Uuid>,
    /// A profile to show, asked from outside the Detail (sidebar, notification): the Detail
    /// takes it and asks first if its draft has unsaved edits.
    /// `true`: asks about unsaved edits; `false` (the filter's first-row pick): dropped then.
    show_request: Option<(Uuid, bool)>,
    confirm_force: Option<Uuid>,
    /// False until the startup orphan cleanup is done: `mount` waits for it (`set_ready`).
    ready: bool,
    /// Set by `quit` and by `install_update` once downloaded: no new run starts, a second
    /// `quit` does nothing.
    quitting: bool,
    /// Mount points (`canonical`) whose orphan cleanup runs: their mounts wait in `after_cleanup`.
    cleaning: HashSet<PathBuf>,
    after_cleanup: Vec<Uuid>,
    /// Launch auto-mounts that retry after `Unreachable`: retries done, pending timer.
    retry: HashMap<Uuid, (usize, Task<()>)>,
    /// Found by the periodic check; taken by `install_update`.
    update: Option<Available>,
    updater: Arc<dyn Updater>,
    /// Set by `install_update` until it fails: no second install, no new offer.
    installing: bool,
    /// Fired once the supervisor has no run left.
    idle: Option<oneshot::Sender<()>>,
}

impl EventEmitter<AppEvent> for AppState {}

impl AppState {
    /// Creates the Supervisor and spawns the task draining its channel into `handle`.
    pub fn new(config: Config, config_path: PathBuf, exe: PathBuf, cx: &mut Context<Self>) -> Self {
        let (supervisor, mut rx) = Supervisor::new(exe);
        cx.spawn(async move |this, cx| {
            while let Some((key, msg)) = rx.next().await {
                if this.update(cx, |s, cx| s.handle(key, msg, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            config,
            startup_notice: None,
            updates: false,
            config_path,
            supervisor,
            prompts: VecDeque::new(),
            tests: HashMap::new(),
            pending_delete: HashSet::new(),
            selected: None,
            show_request: None,
            confirm_force: None,
            ready: false,
            quitting: false,
            cleaning: HashSet::new(),
            after_cleanup: Vec::new(),
            retry: HashMap::new(),
            update: None,
            updater: Arc::new(Release),
            installing: false,
            idle: None,
        }
    }

    pub fn handle(&mut self, key: Key, msg: WorkerMsg, cx: &mut Context<Self>) {
        // The worker has its own log file and the UI shows nothing of it: no re-render.
        if let WorkerMsg::Event(Event::Log { .. }) = msg {
            return;
        }
        let before = self.status(key.id);
        for effect in self.supervisor.apply(key, msg) {
            self.run(effect, cx);
        }
        let after = self.status(key.id);
        if after != before {
            self.follow_retry(key.id, &after, cx);
        }
        if self.is_down(key.id) {
            if self.confirm_force == Some(key.id) {
                self.confirm_force = None;
            }
            if self.pending_delete.remove(&key.id) {
                self.remove_profile(key.id, cx);
            }
        }
        if self.supervisor.is_idle()
            && let Some(idle) = self.idle.take()
        {
            let _ = idle.send(());
        }
        cx.notify();
    }

    pub fn status(&self, id: Uuid) -> Status {
        self.supervisor.status(id)
    }

    /// Head of the queue.
    pub fn prompt(&self) -> Option<&PendingPrompt> {
        self.prompts.front()
    }

    pub fn test_state(&self, id: Uuid) -> Option<&TestState> {
        self.tests.get(&id)
    }

    /// Selection shared by the sidebar, the detail view and a click on a notification.
    pub fn selected(&self) -> Option<Uuid> {
        self.selected
    }

    pub fn select(&mut self, id: Option<Uuid>, cx: &mut Context<Self>) {
        self.selected = id;
        cx.notify();
    }

    /// Asks the Detail to show `id`; it selects it, or asks first about unsaved edits.
    pub fn request_show(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.show_request = Some((id, true));
        cx.notify();
    }

    /// Like `request_show`, but dropped without asking if the draft has unsaved edits.
    pub fn offer_show(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.show_request = Some((id, false));
        cx.notify();
    }

    pub fn take_show_request(&mut self) -> Option<(Uuid, bool)> {
        self.show_request.take()
    }

    /// Profile whose unmount awaits the force confirmation: a state, like the prompt queue.
    pub fn confirm_force(&self) -> Option<Uuid> {
        self.confirm_force
    }

    /// Closes the confirmation; `force` → `unmount(id, true)`.
    pub fn resolve_force(&mut self, force: bool, cx: &mut Context<Self>) {
        if let Some(id) = self.confirm_force.take()
            && force
        {
            self.supervisor.unmount(id, true);
        }
        cx.notify();
    }

    /// Startup orphan cleanup done (macOS; at once elsewhere): mounts may start.
    pub fn set_ready(&mut self) {
        self.ready = true;
    }

    /// Called once the startup orphan cleanup is done: opens the mount gate, then mounts the
    /// `auto_mount` profiles, each retried after `Unreachable` (`AUTO_MOUNT_RETRIES`).
    pub fn auto_mount(&mut self, cx: &mut Context<Self>) {
        self.set_ready();
        let ids: Vec<_> = self
            .config
            .profiles
            .iter()
            .filter(|p| p.auto_mount)
            .map(|p| p.id)
            .collect();
        for id in ids {
            self.mount(id, cx);
            self.retry.insert(id, (0, Task::ready(())));
        }
    }

    /// User mount: cancels the auto-mount retry.
    pub fn mount(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.retry.remove(&id);
        self.start_mount(id, cx);
    }

    /// Ignored before `set_ready` (a mount must not race the orphan cleanup of its mount point)
    /// and while quitting; deferred while an orphan cleanup runs on its mount point.
    /// Always the saved profile: secret = `vault::load(id, Slot::for_auth(..))`.
    fn start_mount(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if !self.ready || self.quitting {
            return;
        }
        let Some(profile) = self.saved(id).cloned() else {
            return;
        };
        if self.supervisor.is_running(Key {
            id,
            run: Run::Mount,
        }) {
            return;
        }
        if let MountTarget::Path(path) = &profile.mount_point
            && !self.cleaning.is_empty()
            && self.cleaning.contains(&canonical(path))
        {
            if !self.after_cleanup.contains(&id) {
                self.after_cleanup.push(id);
            }
            return;
        }
        let secret = Slot::for_auth(&profile.auth).and_then(|slot| vault::load(id, slot));
        self.start(Run::Mount, &profile, secret, cx);
    }

    /// `Unreachable` schedules the next retry of an armed profile; `Mounted` or another
    /// failure disarms it.
    fn follow_retry(&mut self, id: Uuid, status: &Status, cx: &mut Context<Self>) {
        match status {
            Status::Failed {
                error: ErrorKind::Unreachable,
            } => {
                let Some((done, task)) = self.retry.get_mut(&id) else {
                    return;
                };
                let Some(&delay) = AUTO_MOUNT_RETRIES.get(*done) else {
                    self.retry.remove(&id);
                    return;
                };
                *done += 1;
                *task = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(delay).await;
                    let _ = this.update(cx, |s, cx| s.start_mount(id, cx));
                });
            }
            Status::Mounted { .. } | Status::Failed { .. } => {
                self.retry.remove(&id);
            }
            _ => {}
        }
    }

    /// End of an orphan cleanup: the mounts that waited for it start.
    fn cleaned(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.cleaning.remove(path);
        for id in std::mem::take(&mut self.after_cleanup) {
            self.start_mount(id, cx);
        }
    }

    /// Mounts if Unmounted or Failed, unmounts otherwise.
    pub fn toggle(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self.is_down(id) {
            self.mount(id, cx);
        } else {
            self.unmount(id, cx);
        }
    }

    /// Cancels the auto-mount retry and a mount deferred behind a cleanup, then unmounts a live
    /// mount.
    pub fn unmount(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.retry.remove(&id);
        self.after_cleanup.retain(|i| *i != id);
        if !self.is_down(id) {
            self.supervisor.unmount(id, false);
        }
        cx.notify();
    }

    pub fn unmount_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<Uuid> = self.config.profiles.iter().map(|p| p.id).collect();
        for id in ids {
            self.unmount(id, cx);
        }
    }

    /// `profile` may be a draft: the vault is read only if a saved profile with the same id
    /// has the same `Identity`.
    pub fn test(&mut self, profile: Profile, cx: &mut Context<Self>) {
        if self.quitting {
            return;
        }
        let id = profile.id;
        if self.supervisor.is_running(Key { id, run: Run::Test }) {
            return;
        }
        let secret = if self.owns(id, &Identity::of(&profile)) {
            Slot::for_auth(&profile.auth).and_then(|slot| vault::load(id, slot))
        } else {
            None
        };
        self.tests.insert(id, TestState::Running);
        self.start(Run::Test, &profile, secret, cx);
    }

    /// Ignored unless (`key`, `prompt`) is the head of the queue: never an answer to another prompt.
    pub fn answer(
        &mut self,
        key: Key,
        prompt: u32,
        answer: PromptAnswer,
        remember: bool,
        cx: &mut Context<Self>,
    ) {
        if self
            .prompts
            .front()
            .is_none_or(|p| p.key != key || p.prompt != prompt)
        {
            return;
        }
        self.prompts.pop_front();
        self.supervisor.reply(key, prompt, answer, remember);
        cx.notify();
    }

    /// A changed `Identity` forgets the profile's secrets before the save: a running mount keeps
    /// its credentials in its worker, the next mount asks again. Memory changes only once the
    /// file is written: a failed save leaves the profile unsaved, ready for a retry.
    pub fn save_profile(
        &mut self,
        profile: Profile,
        cx: &mut Context<Self>,
    ) -> Result<(), SaveError> {
        self.retry.remove(&profile.id);
        let mut config = self.config.clone();
        match config.profiles.iter().position(|p| p.id == profile.id) {
            Some(i) => {
                if Identity::of(&config.profiles[i]) != Identity::of(&profile) {
                    vault::forget(profile.id).map_err(SaveError::Vault)?;
                }
                config.profiles[i] = profile;
            }
            None => config.profiles.push(profile),
        }
        config::save(&self.config_path, &config).map_err(SaveError::Write)?;
        self.config = config;
        cx.notify();
        Ok(())
    }

    /// A mounted profile is unmounted first, then deleted once Unmounted or Failed.
    pub fn delete_profile(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.retry.remove(&id);
        if self.is_down(id) {
            self.remove_profile(id, cx);
        } else {
            self.pending_delete.insert(id);
            self.supervisor.unmount(id, false);
        }
        cx.notify();
    }

    /// Like `save_profile`: memory changes only once the file is written.
    pub fn add_profiles(
        &mut self,
        profiles: Vec<Profile>,
        cx: &mut Context<Self>,
    ) -> std::io::Result<()> {
        let mut config = self.config.clone();
        config.profiles.extend(profiles);
        config::save(&self.config_path, &config)?;
        self.config = config;
        cx.notify();
        Ok(())
    }

    /// Config saved, then the language and the theme applied live, even if the save failed.
    /// The `cx.notify()` of the save makes the tray rebuild its menu and the macOS menus.
    pub fn set_settings(
        &mut self,
        settings: Settings,
        cx: &mut Context<Self>,
    ) -> std::io::Result<()> {
        self.config.settings = settings;
        let saved = self.save(cx);
        i18n::apply(self.config.settings.language);
        apply_theme(self.config.settings.theme, None, cx);
        cx.refresh_windows();
        saved
    }

    /// `stop_workers`, then `AppEvent::Quit`. Runs once.
    pub fn quit(&mut self, cx: &mut Context<Self>) {
        if self.quitting {
            return;
        }
        let wait = self.stop_workers(cx);
        cx.spawn(async move |this, cx| {
            wait.await;
            let _ = this.update(cx, |_, cx| cx.emit(AppEvent::Quit));
        })
        .detach();
    }

    /// No new run starts; `Supervisor::shutdown` (live mounts show Unmounting), then
    /// `Shutdown::wait(QUIT_GRACE)` off the main thread.
    fn stop_workers(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.quitting = true;
        self.retry.clear();
        let shutdown = self.supervisor.shutdown();
        cx.notify();
        cx.background_spawn(async move { shutdown.wait(QUIT_GRACE) })
    }

    /// The update found by the last check.
    pub fn available_update(&self) -> Option<&Available> {
        self.update.as_ref()
    }

    /// Applies a check's result: a newer release is offered in the tray; none withdraws an
    /// earlier offer (its release may have been pulled); a failure changes nothing. Ignored while
    /// an install runs. Returns what "Check for Updates…" shows.
    pub fn update_checked(
        &mut self,
        checked: Result<Option<Available>, String>,
        cx: &mut Context<Self>,
    ) -> CheckOutcome {
        if self.installing {
            return CheckOutcome::Installing;
        }
        match checked {
            Ok(Some(a)) => {
                let version = a.version.clone();
                self.update = Some(a);
                cx.notify();
                CheckOutcome::Offer(version)
            }
            Ok(None) => {
                if self.update.take().is_some() {
                    cx.notify();
                }
                CheckOutcome::UpToDate
            }
            Err(e) => {
                tracing::info!("update check failed: {e}");
                CheckOutcome::Failed
            }
        }
    }

    /// Downloads (signature verified) with every volume still mounted, then stops the workers
    /// like `quit` and waits for their exit, then installs. macOS then relaunches and quits;
    /// Windows exits in `install`. A failure shows a toast: before the stop, nothing changed;
    /// after it, the app stays open with nothing mounted. Does nothing unless the offer is still
    /// `version`, the one confirmed: a check may have replaced or withdrawn it meanwhile.
    pub fn install_update(&mut self, version: &str, cx: &mut Context<Self>) {
        if self.installing || self.quitting {
            return;
        }
        let Some(available) = self.update.take_if(|a| a.version == version) else {
            tracing::info!("update {version} is no longer on offer");
            return;
        };
        self.installing = true;
        cx.notify();
        let updater = self.updater.clone();
        cx.spawn(async move |this, cx| {
            let download = cx.background_spawn({
                let updater = updater.clone();
                async move {
                    let bytes = updater.download(&available);
                    (available, bytes)
                }
            });
            let (available, bytes) = match download.await {
                (available, Ok(bytes)) => (available, bytes),
                (available, Err(e)) => {
                    let _ = this.update(cx, |s, cx| {
                        tracing::warn!("cannot download the update: {e}");
                        s.installing = false;
                        s.update.get_or_insert(available);
                        s.update_failed(t!("notify.update_download_failed"), cx);
                    });
                    return;
                }
            };
            // Quit chosen during the download wins: no install, no relaunch.
            let Ok(Some((wait, idle))) = this.update(cx, |s, cx| {
                if s.quitting {
                    return None;
                }
                let wait = s.stop_workers(cx);
                let (tx, rx) = oneshot::channel();
                if s.supervisor.is_idle() {
                    let _ = tx.send(());
                } else {
                    s.idle = Some(tx);
                }
                Some((wait, rx))
            }) else {
                return;
            };
            wait.await;
            let _ = idle.await;
            #[cfg(windows)]
            let _ = this.update(cx, |_, cx| cx.emit(AppEvent::ShowTray(false)));
            let installed = cx
                .background_spawn(async move { updater.install(available, bytes) })
                .await;
            let _ = this.update(cx, |s, cx| match installed {
                Ok(()) => {
                    #[cfg(target_os = "macos")]
                    relaunch();
                    cx.emit(AppEvent::Quit);
                }
                Err(e) => {
                    tracing::warn!("cannot install the update: {e}");
                    #[cfg(windows)]
                    cx.emit(AppEvent::ShowTray(true));
                    s.installing = false;
                    s.quitting = false;
                    s.update_failed(t!("notify.update_install_failed"), cx);
                }
            });
        })
        .detach();
    }

    /// The cause is in the log; the notice gives the generic I/O message.
    fn update_failed(&self, title: std::borrow::Cow<'_, str>, cx: &mut Context<Self>) {
        cx.emit(AppEvent::Notify(Notice {
            tag: "update".into(),
            title: title.into_owned(),
            body: error_message(ErrorKind::Io),
        }));
        cx.notify();
    }

    /// Tests (Tasks 8 and 14): `fake_start`, `last_start`, `replies`.
    #[cfg(test)]
    pub(crate) fn supervisor(&mut self) -> &mut Supervisor {
        &mut self.supervisor
    }

    fn run(&mut self, effect: Effect, cx: &mut Context<Self>) {
        match effect {
            Effect::Prompt {
                key,
                prompt,
                kind,
                identity,
                profile,
            } => {
                let can_remember = self.owns(key.id, &identity);
                self.prompts.push_back(PendingPrompt {
                    key,
                    prompt,
                    kind,
                    profile,
                    can_remember,
                });
                if self.prompts.len() == 1 {
                    cx.emit(AppEvent::ShowWindow);
                }
            }
            Effect::PromptsClosed { key } => self.prompts.retain(|p| p.key != key),
            // Late answers to the unmount that quitting sent: nothing left to confirm. A delete
            // pending on a busy unmount stays pending and completes once quit's forced unmount lands.
            Effect::ConfirmForce { .. } | Effect::UnmountRefused { .. } if self.quitting => {}
            Effect::ConfirmForce { id } => {
                self.pending_delete.remove(&id);
                self.confirm_force = Some(id);
                cx.emit(AppEvent::ShowWindow);
            }
            Effect::StoreSecret {
                id,
                identity,
                slot,
                secret,
            } => self.store_secret(id, &identity, slot, &secret, cx),
            Effect::ForgetSecret { id, identity } => {
                if self.owns(id, &identity) {
                    self.forget(id, cx);
                } else {
                    tracing::info!("stale forget for profile {id} ignored: identity changed");
                }
            }
            Effect::Tested { id, result } => {
                self.tests.insert(id, TestState::Done(result));
            }
            Effect::TestCancelled { id } => {
                self.tests.remove(&id);
            }
            Effect::Lost { id, error } => {
                let title = t!("notify.lost", name = self.name(id)).into_owned();
                self.notify(id, title, error_message(error), cx);
            }
            Effect::WriteFailed { id, path, error } => {
                let title = t!("notify.write_failed", name = self.name(id)).into_owned();
                let body = t!(
                    "notify.write_failed_body",
                    path = path,
                    cause = error_message(error)
                )
                .into_owned();
                self.notify(id, title, body, cx);
            }
            Effect::UnmountRefused { id, error } => {
                self.pending_delete.remove(&id);
                let title = t!("notify.unmount_refused", name = self.name(id)).into_owned();
                self.notify(id, title, error_message(error), cx);
            }
            Effect::Orphaned { path } => {
                let path = canonical(&path);
                if self.cleaning.insert(path.clone()) {
                    let cleanup = cx.background_spawn({
                        let path = path.clone();
                        async move { cleanup_orphan(&path) }
                    });
                    cx.spawn(async move |this, cx| {
                        cleanup.await;
                        let _ = this.update(cx, |s, cx| s.cleaned(&path, cx));
                    })
                    .detach();
                }
            }
        }
    }

    fn start(
        &mut self,
        run: Run,
        profile: &Profile,
        secret: Option<Secret>,
        cx: &mut Context<Self>,
    ) {
        if let Err(e) = self.supervisor.start(run, profile, secret) {
            tracing::warn!("cannot start the worker of profile {}: {e}", profile.id);
            if run == Run::Test {
                self.tests
                    .insert(profile.id, TestState::Done(Err(ErrorKind::Io)));
            }
            let title = t!("notify.start_failed", name = profile.name).into_owned();
            self.notify(profile.id, title, error_message(ErrorKind::Io), cx);
        }
        cx.notify();
    }

    fn store_secret(
        &mut self,
        id: Uuid,
        identity: &Identity,
        slot: Slot,
        secret: &Secret,
        cx: &mut Context<Self>,
    ) {
        if !self.owns(id, identity) {
            tracing::info!("remembered secret of profile {id} dropped: identity changed");
            return;
        }
        if let Err(e) = vault::store(id, slot, secret) {
            tracing::warn!("cannot store the {slot:?} of profile {id}: {e}");
            let title = t!("notify.vault_failed", name = self.name(id)).into_owned();
            self.notify(id, title, error_message(ErrorKind::Io), cx);
        }
    }

    fn forget(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Err(e) = vault::forget(id) {
            tracing::warn!("cannot forget the secrets of profile {id}: {e}");
            let title = t!("notify.vault_failed", name = self.name(id)).into_owned();
            self.notify(id, title, error_message(ErrorKind::Io), cx);
        }
    }

    /// Forgets the profile's secrets, then removes it and saves the config.
    fn remove_profile(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.forget(id, cx);
        self.config.profiles.retain(|p| p.id != id);
        self.tests.remove(&id);
        if self.selected == Some(id) {
            self.selected = None;
        }
        if let Err(e) = config::save(&self.config_path, &self.config) {
            tracing::warn!("cannot save the config: {e}");
            let title = t!("notify.save_failed").into_owned();
            self.notify(id, title, error_message(ErrorKind::Io), cx);
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) -> std::io::Result<()> {
        cx.notify();
        config::save(&self.config_path, &self.config)
    }

    fn saved(&self, id: Uuid) -> Option<&Profile> {
        self.config.profiles.iter().find(|p| p.id == id)
    }

    /// A saved profile with this id has this identity: only then is the vault touched.
    fn owns(&self, id: Uuid, identity: &Identity) -> bool {
        self.saved(id).is_some_and(|p| Identity::of(p) == *identity)
    }

    fn name(&self, id: Uuid) -> String {
        self.saved(id).map(|p| p.name.clone()).unwrap_or_default()
    }

    /// Unmounted or Failed: no live volume, nothing to unmount.
    pub fn is_down(&self, id: Uuid) -> bool {
        matches!(self.status(id), Status::Unmounted | Status::Failed { .. })
    }

    fn notify(&self, id: Uuid, title: String, body: String, cx: &mut Context<Self>) {
        cx.emit(AppEvent::Notify(Notice {
            tag: id.to_string(),
            title,
            body,
        }));
    }
}

/// The parent canonicalized only: a stat of the mount point itself hangs on a dead server.
fn canonical(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => parent
            .canonicalize()
            .map_or_else(|_| path.to_path_buf(), |p| p.join(name)),
        _ => path.to_path_buf(),
    }
}

/// Blocking, on the background executor, with a `current_thread` runtime. Only macOS leaves
/// orphan mounts.
pub(crate) fn cleanup_orphan(path: &Path) {
    #[cfg(not(target_os = "macos"))]
    let _ = path;
    #[cfg(target_os = "macos")]
    {
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())
            .and_then(|rt| {
                rt.block_on(engine::mount::cleanup_orphan(path))
                    .map_err(|e| e.to_string())
            });
        if let Err(e) = result {
            tracing::warn!("cannot clean up the orphan mount {}: {e}", path.display());
        }
    }
}

/// Reopens the replaced bundle once this process is gone. Outside a bundle (no check runs
/// there), nothing to reopen.
#[cfg(target_os = "macos")]
fn relaunch() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(bundle) = crate::update::bundle(&exe) else {
        return;
    };
    if let Err(e) = crate::update::relaunch_command(bundle, std::process::id()).spawn() {
        tracing::warn!("cannot relaunch {}: {e}", bundle.display());
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    use engine::error::ErrorKind;
    use engine::profile::{Auth, MountTarget, Profile, Secret};
    use engine::worker::protocol::{Event, MountState, PromptAnswer, PromptKind};
    use gpui_kit::{AppContext, Entity, TestAppContext};
    use tempfile::TempDir;
    use uuid::Uuid;

    use super::*;
    use crate::config::Config;
    use crate::supervisor::{Key, Run, WorkerMsg};
    use crate::vault::{self, Slot};

    fn profile(name: &str) -> Profile {
        Profile {
            id: Uuid::new_v4(),
            name: name.into(),
            host: "a.example.com".into(),
            port: 22,
            user: "alice".into(),
            remote_path: "/".into(),
            mount_point: MountTarget::Path(format!("/tmp/amarre-{name}").into()),
            auth: Auth::Password,
            auto_mount: false,
            hide_macos_metadata: false,
        }
    }

    struct Fixture {
        state: Entity<AppState>,
        events: Rc<RefCell<Vec<AppEvent>>>,
        dir: TempDir,
    }

    impl Fixture {
        fn new(cx: &mut TestAppContext, profiles: Vec<Profile>) -> Self {
            vault::use_mock();
            let dir = tempfile::tempdir().unwrap();
            let config = Config {
                profiles,
                ..Config::default()
            };
            let path = dir.path().join("config.toml");
            let state = cx.new(|cx| AppState::new(config, path, "/nonexistent/amarre".into(), cx));
            let events = Rc::new(RefCell::new(Vec::new()));
            let sink = events.clone();
            cx.update(|cx| {
                cx.subscribe(&state, move |_, e: &AppEvent, _| {
                    sink.borrow_mut().push(e.clone())
                })
                .detach()
            });
            Self { state, events, dir }
        }

        fn send(&self, cx: &mut TestAppContext, key: Key, msg: WorkerMsg) {
            self.state.update(cx, |s, cx| s.handle(key, msg, cx));
        }

        fn shows(&self) -> usize {
            self.events
                .borrow()
                .iter()
                .filter(|e| matches!(e, AppEvent::ShowWindow))
                .count()
        }

        fn has(&self, cx: &mut TestAppContext, id: Uuid) -> bool {
            self.state
                .read_with(cx, |s, _| s.config.profiles.iter().any(|p| p.id == id))
        }

        fn saved(&self) -> Config {
            match crate::config::load(&self.dir.path().join("config.toml")).unwrap() {
                crate::config::Loaded::Existing(c) => c,
                other => panic!("config not saved: {other:?}"),
            }
        }
    }

    fn key(p: &Profile, run: Run) -> Key {
        Key { id: p.id, run }
    }

    fn prompt(id: u32, kind: PromptKind) -> WorkerMsg {
        WorkerMsg::Event(Event::Prompt { id, kind })
    }

    fn state(state: MountState) -> WorkerMsg {
        WorkerMsg::Event(Event::State { state })
    }

    fn mounted() -> WorkerMsg {
        state(MountState::Mounted {
            path: "/tmp/amarre".into(),
            read_only: false,
        })
    }

    fn failed(error: ErrorKind) -> WorkerMsg {
        state(MountState::Failed {
            error,
            detail: String::new(),
        })
    }

    fn secret(value: &str) -> PromptAnswer {
        PromptAnswer::Secret {
            value: Secret::new(value.into()),
        }
    }

    fn head(f: &Fixture, cx: &mut TestAppContext) -> Option<(Key, u32)> {
        f.state
            .read_with(cx, |s, _| s.prompt().map(|p| (p.key, p.prompt)))
    }

    fn last_reply(f: &Fixture, cx: &mut TestAppContext) -> Option<(Key, u32)> {
        f.state.update(cx, |s, _| {
            s.supervisor().replies.last().map(|(k, id, _, _)| (*k, *id))
        })
    }

    fn last_start(f: &Fixture, cx: &mut TestAppContext) -> Option<(Key, bool)> {
        f.state.update(cx, |s, _| s.supervisor().last_start)
    }

    fn fake_start(f: &Fixture, cx: &mut TestAppContext, run: Run, p: &Profile, sent: bool) {
        f.state
            .update(cx, |s, _| s.supervisor().fake_start(run, p, sent));
    }

    /// A mount worker that fails with `error` then exits; `last_start` reset for the next start.
    fn fail_mount(f: &Fixture, cx: &mut TestAppContext, p: &Profile, error: ErrorKind) {
        fake_start(f, cx, Run::Mount, p, false);
        f.send(cx, key(p, Run::Mount), failed(error));
        f.send(cx, key(p, Run::Mount), WorkerMsg::Exited);
        f.state.update(cx, |s, _| s.supervisor().last_start = None);
        cx.run_until_parked();
    }

    fn auto_profile() -> Profile {
        Profile {
            auto_mount: true,
            ..profile("a")
        }
    }

    #[gpui_kit::test]
    fn remount_waits_for_orphan_cleanup(cx: &mut TestAppContext) {
        let a = profile("a");
        let f = Fixture::new(cx, vec![a.clone()]);
        let MountTarget::Path(path) = a.mount_point.clone() else {
            unreachable!()
        };
        f.state.update(cx, |s, cx| {
            s.set_ready();
            s.run(Effect::Orphaned { path }, cx);
            s.mount(a.id, cx);
        });
        assert_eq!(last_start(&f, cx), None);
        cx.run_until_parked();
        assert_eq!(last_start(&f, cx), Some((key(&a, Run::Mount), false)));
    }

    #[gpui_kit::test]
    fn unmount_cancels_mount_deferred_by_cleanup(cx: &mut TestAppContext) {
        let a = profile("a");
        let f = Fixture::new(cx, vec![a.clone()]);
        let MountTarget::Path(path) = a.mount_point.clone() else {
            unreachable!()
        };
        f.state.update(cx, |s, cx| {
            s.set_ready();
            s.run(Effect::Orphaned { path }, cx);
            s.mount(a.id, cx);
            s.unmount(a.id, cx);
        });
        cx.run_until_parked();
        assert_eq!(last_start(&f, cx), None);
    }

    #[gpui_kit::test]
    fn auto_mount_retries_unreachable_only(cx: &mut TestAppContext) {
        let a = auto_profile();
        let f = Fixture::new(cx, vec![a.clone()]);
        let started = Some((key(&a, Run::Mount), false));
        f.state.update(cx, |s, cx| s.auto_mount(cx));
        assert_eq!(last_start(&f, cx), started);
        for delay in AUTO_MOUNT_RETRIES {
            fail_mount(&f, cx, &a, ErrorKind::Unreachable);
            cx.executor()
                .advance_clock(delay - Duration::from_millis(1));
            cx.run_until_parked();
            assert_eq!(last_start(&f, cx), None);
            cx.executor().advance_clock(Duration::from_millis(1));
            cx.run_until_parked();
            assert_eq!(last_start(&f, cx), started);
        }
        // At most `AUTO_MOUNT_RETRIES.len()` retries.
        fail_mount(&f, cx, &a, ErrorKind::Unreachable);
        cx.executor().advance_clock(Duration::from_secs(3600));
        cx.run_until_parked();
        assert_eq!(last_start(&f, cx), None);

        // Another error ends the retries.
        let a = auto_profile();
        let f = Fixture::new(cx, vec![a.clone()]);
        f.state.update(cx, |s, cx| s.auto_mount(cx));
        fail_mount(&f, cx, &a, ErrorKind::AuthRejected);
        cx.executor().advance_clock(Duration::from_secs(3600));
        cx.run_until_parked();
        assert_eq!(last_start(&f, cx), None);
    }

    #[gpui_kit::test]
    fn user_action_cancels_retry(cx: &mut TestAppContext) {
        let a = auto_profile();
        let f = Fixture::new(cx, vec![a.clone()]);
        f.state.update(cx, |s, cx| s.auto_mount(cx));
        fail_mount(&f, cx, &a, ErrorKind::Unreachable);
        f.state.update(cx, |s, cx| s.unmount(a.id, cx));
        cx.executor().advance_clock(Duration::from_secs(3600));
        cx.run_until_parked();
        assert_eq!(last_start(&f, cx), None);
    }

    #[gpui_kit::test]
    fn quit_ignores_late_confirm_force(cx: &mut TestAppContext) {
        let a = profile("a");
        let f = Fixture::new(cx, vec![a.clone()]);
        let k = key(&a, Run::Mount);
        fake_start(&f, cx, Run::Mount, &a, false);
        f.send(cx, k, mounted());
        f.state.update(cx, |s, cx| s.quit(cx));
        f.send(
            cx,
            k,
            WorkerMsg::Event(Event::UnmountFailed {
                error: ErrorKind::MountPointBusy,
                detail: String::new(),
            }),
        );
        assert_eq!(f.state.read_with(cx, |s, _| s.confirm_force()), None);
        assert_eq!(f.shows(), 0);
    }

    #[gpui_kit::test]
    fn prompts_are_served_in_order(cx: &mut TestAppContext) {
        let (a, b) = (profile("a"), profile("b"));
        let f = Fixture::new(cx, vec![a.clone(), b.clone()]);
        let (ka, kb) = (key(&a, Run::Mount), key(&b, Run::Test));
        fake_start(&f, cx, Run::Mount, &a, false);
        fake_start(&f, cx, Run::Test, &b, false);
        f.send(cx, ka, prompt(1, PromptKind::Password));
        f.send(cx, kb, prompt(7, PromptKind::Password));
        assert_eq!(head(&f, cx), Some((ka, 1)));
        assert_eq!(f.shows(), 1);

        f.state
            .update(cx, |s, cx| s.answer(kb, 7, secret("b"), false, cx));
        assert_eq!(last_reply(&f, cx), None);
        assert_eq!(head(&f, cx), Some((ka, 1)));

        f.state
            .update(cx, |s, cx| s.answer(ka, 1, secret("a"), false, cx));
        assert_eq!(last_reply(&f, cx), Some((ka, 1)));
        assert_eq!(head(&f, cx), Some((kb, 7)));

        f.send(cx, ka, prompt(2, PromptKind::Password));
        f.send(cx, ka, WorkerMsg::Exited);
        f.state
            .update(cx, |s, cx| s.answer(ka, 2, secret("late"), false, cx));
        assert_eq!(last_reply(&f, cx), Some((ka, 1)));
        assert_eq!(head(&f, cx), Some((kb, 7)));
    }

    #[gpui_kit::test]
    fn exit_drops_pending_prompts(cx: &mut TestAppContext) {
        let a = profile("a");
        let f = Fixture::new(cx, vec![a.clone()]);
        fake_start(&f, cx, Run::Test, &a, false);
        f.send(cx, key(&a, Run::Test), prompt(1, PromptKind::Password));
        f.send(cx, key(&a, Run::Test), WorkerMsg::Exited);
        assert_eq!(head(&f, cx), None);
    }

    #[gpui_kit::test]
    fn success_stores_remembered_secret(cx: &mut TestAppContext) {
        let a = profile("a");
        let f = Fixture::new(cx, vec![a.clone()]);
        let k = key(&a, Run::Test);
        fake_start(&f, cx, Run::Test, &a, false);
        f.send(cx, k, prompt(1, PromptKind::Password));
        assert!(
            f.state
                .read_with(cx, |s, _| s.prompt().unwrap().can_remember)
        );
        f.state
            .update(cx, |s, cx| s.answer(k, 1, secret("pw"), true, cx));
        f.send(cx, k, state(MountState::Tested));
        assert_eq!(
            vault::load(a.id, Slot::Password),
            Some(Secret::new("pw".into()))
        );
        assert!(f.state.read_with(cx, |s, _| matches!(
            s.test_state(a.id),
            Some(TestState::Done(Ok(())))
        )));
    }

    #[gpui_kit::test]
    fn delete_profile_forgets_secrets(cx: &mut TestAppContext) {
        let (a, b) = (profile("a"), profile("b"));
        let f = Fixture::new(cx, vec![a.clone(), b.clone()]);
        vault::store(a.id, Slot::Password, &Secret::new("pw".into())).unwrap();
        f.state.update(cx, |s, cx| s.delete_profile(a.id, cx));
        assert!(!f.has(cx, a.id));
        assert_eq!(vault::load(a.id, Slot::Password), None);
        assert_eq!(f.saved().profiles, vec![b]);
    }

    #[gpui_kit::test]
    fn draft_of_other_host_never_reads_vault(cx: &mut TestAppContext) {
        let a = profile("a");
        let f = Fixture::new(cx, vec![a.clone()]);
        vault::store(a.id, Slot::Password, &Secret::new("pw".into())).unwrap();
        let mut draft = a.clone();
        draft.host = "b.example.com".into();
        let k = key(&a, Run::Test);

        f.state.update(cx, |s, cx| s.test(draft.clone(), cx));
        assert_eq!(last_start(&f, cx), Some((k, false)));
        f.state.update(cx, |s, cx| s.test(a.clone(), cx));
        assert_eq!(last_start(&f, cx), Some((k, true)));

        fake_start(&f, cx, Run::Test, &draft, false);
        f.send(cx, k, prompt(1, PromptKind::Password));
        assert!(
            !f.state
                .read_with(cx, |s, _| s.prompt().unwrap().can_remember)
        );
    }

    #[gpui_kit::test]
    fn identity_change_forgets_old_secret(cx: &mut TestAppContext) {
        let a = profile("a");
        let f = Fixture::new(cx, vec![a.clone()]);
        vault::store(a.id, Slot::Password, &Secret::new("pw".into())).unwrap();
        let mut moved = a.clone();
        moved.host = "b.example.com".into();
        f.state
            .update(cx, |s, cx| s.save_profile(moved.clone(), cx))
            .unwrap();
        assert_eq!(vault::load(a.id, Slot::Password), None);
        assert_eq!(f.saved().profiles, vec![moved]);
        f.state.update(cx, |s, cx| {
            s.set_ready();
            s.mount(a.id, cx)
        });
        assert_eq!(last_start(&f, cx), Some((key(&a, Run::Mount), false)));
    }

    #[gpui_kit::test]
    fn mount_waits_for_ready(cx: &mut TestAppContext) {
        let a = profile("a");
        let f = Fixture::new(cx, vec![a.clone()]);
        f.state.update(cx, |s, cx| s.mount(a.id, cx));
        assert_eq!(last_start(&f, cx), None);
        f.state.update(cx, |s, cx| {
            s.set_ready();
            s.mount(a.id, cx)
        });
        assert_eq!(last_start(&f, cx), Some((key(&a, Run::Mount), false)));
    }

    #[gpui_kit::test]
    fn quit_runs_once_and_stops_mounts(cx: &mut TestAppContext) {
        let a = profile("a");
        let f = Fixture::new(cx, vec![a.clone()]);
        f.state.update(cx, |s, cx| {
            s.set_ready();
            s.quit(cx);
            s.quit(cx);
            s.mount(a.id, cx);
        });
        cx.run_until_parked();
        let quits = f
            .events
            .borrow()
            .iter()
            .filter(|e| matches!(e, AppEvent::Quit))
            .count();
        assert_eq!(quits, 1);
        assert_eq!(last_start(&f, cx), None);
    }

    #[gpui_kit::test]
    fn late_effects_of_old_identity_are_dropped(cx: &mut TestAppContext) {
        for (run, success) in [
            (Run::Test, MountState::Tested),
            (
                Run::Mount,
                MountState::Mounted {
                    path: "/tmp/amarre".into(),
                    read_only: false,
                },
            ),
        ] {
            let a = profile("a");
            let f = Fixture::new(cx, vec![a.clone()]);
            let k = key(&a, run);
            fake_start(&f, cx, run, &a, false);
            f.send(cx, k, prompt(1, PromptKind::Password));
            f.state
                .update(cx, |s, cx| s.answer(k, 1, secret("pw"), true, cx));
            let mut moved = a.clone();
            moved.host = "b.example.com".into();
            f.state
                .update(cx, |s, cx| s.save_profile(moved, cx))
                .unwrap();
            f.send(cx, k, state(success));
            assert_eq!(vault::load(a.id, Slot::Password), None, "{run:?}");
        }

        // Forget: a stale AuthRejected of A never erases B's secret.
        let a = profile("a");
        let f = Fixture::new(cx, vec![a.clone()]);
        fake_start(&f, cx, Run::Mount, &a, true);
        let mut moved = a.clone();
        moved.host = "b.example.com".into();
        f.state
            .update(cx, |s, cx| s.save_profile(moved, cx))
            .unwrap();
        vault::store(a.id, Slot::Password, &Secret::new("b".into())).unwrap();
        f.send(cx, key(&a, Run::Mount), failed(ErrorKind::AuthRejected));
        assert_eq!(
            vault::load(a.id, Slot::Password),
            Some(Secret::new("b".into()))
        );
    }

    #[gpui_kit::test]
    fn delete_mounted_profile_waits_for_unmount(cx: &mut TestAppContext) {
        let a = profile("a");
        let f = Fixture::new(cx, vec![a.clone()]);
        let k = key(&a, Run::Mount);
        fake_start(&f, cx, Run::Mount, &a, false);
        f.send(cx, k, mounted());
        f.state.update(cx, |s, cx| s.delete_profile(a.id, cx));
        assert!(f.has(cx, a.id));

        f.send(
            cx,
            k,
            WorkerMsg::Event(Event::UnmountFailed {
                error: ErrorKind::MountPointBusy,
                detail: String::new(),
            }),
        );
        assert_eq!(f.state.read_with(cx, |s, _| s.confirm_force()), Some(a.id));
        assert_eq!(f.shows(), 1);
        f.state.update(cx, |s, cx| s.resolve_force(false, cx));
        assert_eq!(f.state.read_with(cx, |s, _| s.confirm_force()), None);

        // The refused unmount cancelled the deletion: a later manual unmount deletes nothing.
        f.send(cx, k, state(MountState::Unmounted));
        f.send(cx, k, WorkerMsg::Exited);
        assert!(f.has(cx, a.id));

        fake_start(&f, cx, Run::Mount, &a, false);
        f.send(cx, k, mounted());
        f.state.update(cx, |s, cx| s.delete_profile(a.id, cx));
        assert!(f.has(cx, a.id));
        f.send(cx, k, failed(ErrorKind::SessionLost));
        assert!(!f.has(cx, a.id));
        assert!(f.saved().profiles.is_empty());
    }

    /// A force confirmation never outlives its mount: a later Force cannot hit a new mount.
    #[gpui_kit::test]
    fn force_confirmation_ends_with_its_mount(cx: &mut TestAppContext) {
        let a = profile("a");
        let f = Fixture::new(cx, vec![a.clone()]);
        let k = key(&a, Run::Mount);
        fake_start(&f, cx, Run::Mount, &a, false);
        f.send(cx, k, mounted());
        f.send(
            cx,
            k,
            WorkerMsg::Event(Event::UnmountFailed {
                error: ErrorKind::MountPointBusy,
                detail: String::new(),
            }),
        );
        assert_eq!(f.state.read_with(cx, |s, _| s.confirm_force()), Some(a.id));
        f.send(cx, k, failed(ErrorKind::SessionLost));
        assert_eq!(f.state.read_with(cx, |s, _| s.confirm_force()), None);
    }

    /// The UI ignores worker logs: they must not re-render every view.
    #[gpui_kit::test]
    fn worker_logs_do_not_notify(cx: &mut TestAppContext) {
        let a = profile("a");
        let f = Fixture::new(cx, vec![a.clone()]);
        fake_start(&f, cx, Run::Mount, &a, false);
        let notified = Rc::new(std::cell::Cell::new(0));
        let count = notified.clone();
        cx.update(|cx| {
            cx.observe(&f.state, move |_, _| count.set(count.get() + 1))
                .detach()
        });
        let log = WorkerMsg::Event(Event::Log {
            level: engine::worker::protocol::LogLevel::Warn,
            msg: "slow".into(),
        });
        f.send(cx, key(&a, Run::Mount), log);
        assert_eq!(notified.get(), 0);
        f.send(cx, key(&a, Run::Mount), mounted());
        assert_eq!(notified.get(), 1);
    }

    /// Quit shows the mounts as unmounting while the workers finish.
    #[gpui_kit::test]
    fn quit_shows_unmounting(cx: &mut TestAppContext) {
        let a = profile("a");
        let f = Fixture::new(cx, vec![a.clone()]);
        fake_start(&f, cx, Run::Mount, &a, false);
        f.send(cx, key(&a, Run::Mount), mounted());
        f.state.update(cx, |s, cx| s.quit(cx));
        assert_eq!(
            f.state.read_with(cx, |s, _| s.status(a.id)),
            Status::Unmounting
        );
    }

    #[gpui_kit::test]
    fn lost_mount_notifies(cx: &mut TestAppContext) {
        let a = profile("a");
        let f = Fixture::new(cx, vec![a.clone()]);
        let k = key(&a, Run::Mount);
        fake_start(&f, cx, Run::Mount, &a, false);
        f.send(cx, k, mounted());
        f.send(cx, k, failed(ErrorKind::SessionLost));
        let events = f.events.borrow();
        let notice = events
            .iter()
            .find_map(|e| match e {
                AppEvent::Notify(n) => Some(n),
                _ => None,
            })
            .expect("a notification");
        assert_eq!(notice.tag, a.id.to_string());
    }

    /// A write that fails changes nothing in memory: the form can still save again.
    #[gpui_kit::test]
    fn failed_write_keeps_memory(cx: &mut TestAppContext) {
        vault::use_mock();
        let a = profile("a");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, "").unwrap();
        let config = Config {
            profiles: vec![a.clone()],
            ..Config::default()
        };
        // The parent is a regular file: `create_dir_all` fails.
        let path = file.join("config.toml");
        let state = cx.new(|cx| AppState::new(config, path, "/nonexistent/amarre".into(), cx));
        let mut edited = a.clone();
        edited.name = "b".into();
        let result = state.update(cx, |s, cx| s.save_profile(edited.clone(), cx));
        assert!(matches!(result, Err(SaveError::Write(_))));
        assert_eq!(state.read_with(cx, |s, _| s.config.profiles.clone()), [a]);
        let new = profile("new");
        assert!(state.update(cx, |s, cx| s.save_profile(new, cx)).is_err());
        assert_eq!(state.read_with(cx, |s, _| s.config.profiles.len()), 1);
    }

    /// A failed import save leaves memory unchanged: the next unrelated save cannot persist it.
    #[gpui_kit::test]
    fn failed_import_keeps_memory(cx: &mut TestAppContext) {
        vault::use_mock();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, "").unwrap();
        let state = cx.new(|cx| {
            AppState::new(
                Config::default(),
                file.join("config.toml"),
                "/nonexistent/amarre".into(),
                cx,
            )
        });
        let result = state.update(cx, |s, cx| s.add_profiles(vec![profile("a")], cx));
        assert!(result.is_err());
        assert!(state.read_with(cx, |s, _| s.config.profiles.is_empty()));
    }

    struct FakeUpdater {
        download: Result<Vec<u8>, String>,
        installed: Arc<std::sync::atomic::AtomicBool>,
    }

    impl Updater for FakeUpdater {
        fn download(&self, _: &Available) -> Result<Vec<u8>, String> {
            self.download.clone()
        }

        fn install(&self, _: Available, _: Vec<u8>) -> Result<(), String> {
            self.installed
                .store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
    }

    /// A mounted profile, an update on offer and a fake updater whose download gives `download`.
    fn offer(
        cx: &mut TestAppContext,
        download: Result<Vec<u8>, String>,
    ) -> (Fixture, Profile, Arc<std::sync::atomic::AtomicBool>) {
        let a = profile("a");
        let f = Fixture::new(cx, vec![a.clone()]);
        fake_start(&f, cx, Run::Mount, &a, false);
        f.send(cx, key(&a, Run::Mount), mounted());
        let installed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let updater = Arc::new(FakeUpdater {
            download,
            installed: installed.clone(),
        });
        f.state.update(cx, |s, cx| {
            s.updater = updater;
            s.update_checked(Ok(Some(Available::fake("2026.12.1"))), cx);
        });
        (f, a, installed)
    }

    #[gpui_kit::test]
    fn download_failure_keeps_mounts(cx: &mut TestAppContext) {
        let (f, a, installed) = offer(cx, Err("offline".into()));
        f.state
            .update(cx, |s, cx| s.install_update("2026.12.1", cx));
        cx.run_until_parked();
        assert!(matches!(
            f.state.read_with(cx, |s, _| s.status(a.id)),
            Status::Mounted { .. }
        ));
        assert!(!installed.load(std::sync::atomic::Ordering::SeqCst));
        assert!(f.events.borrow().iter().any(|e| matches!(
            e,
            AppEvent::Notify(n) if n.tag == "update" && n.body == error_message(ErrorKind::Io)
        )));
        // Still on offer, and quitting still works.
        assert!(f.state.read_with(cx, |s, _| s.available_update().is_some()));
        f.state.update(cx, |s, cx| s.quit(cx));
        assert_eq!(
            f.state.read_with(cx, |s, _| s.status(a.id)),
            Status::Unmounting
        );
    }

    #[gpui_kit::test]
    fn install_waits_for_workers(cx: &mut TestAppContext) {
        let (f, a, installed) = offer(cx, Ok(vec![1, 2, 3]));
        f.state
            .update(cx, |s, cx| s.install_update("2026.12.1", cx));
        cx.run_until_parked();
        assert_eq!(
            f.state.read_with(cx, |s, _| s.status(a.id)),
            Status::Unmounting
        );
        assert!(!installed.load(std::sync::atomic::Ordering::SeqCst));
        f.send(cx, key(&a, Run::Mount), state(MountState::Unmounted));
        cx.run_until_parked();
        assert!(!installed.load(std::sync::atomic::Ordering::SeqCst));
        f.send(cx, key(&a, Run::Mount), WorkerMsg::Exited);
        cx.run_until_parked();
        assert!(installed.load(std::sync::atomic::Ordering::SeqCst));
        assert!(
            f.events
                .borrow()
                .iter()
                .any(|e| matches!(e, AppEvent::Quit))
        );
    }

    /// Quit chosen while the download runs: the download finishes, nothing is installed.
    #[gpui_kit::test]
    fn quit_during_download_wins(cx: &mut TestAppContext) {
        let (f, a, installed) = offer(cx, Ok(vec![1, 2, 3]));
        f.state.update(cx, |s, cx| {
            s.install_update("2026.12.1", cx);
            s.quit(cx);
        });
        cx.run_until_parked();
        f.send(cx, key(&a, Run::Mount), state(MountState::Unmounted));
        f.send(cx, key(&a, Run::Mount), WorkerMsg::Exited);
        cx.run_until_parked();
        assert!(!installed.load(std::sync::atomic::Ordering::SeqCst));
    }

    /// An offer, then a check that finds nothing newer: the offer goes.
    #[gpui_kit::test]
    fn check_without_update_withdraws_the_offer(cx: &mut TestAppContext) {
        let (f, _, _) = offer(cx, Ok(vec![1, 2, 3]));
        let outcome = f.state.update(cx, |s, cx| s.update_checked(Ok(None), cx));
        assert_eq!(outcome, CheckOutcome::UpToDate);
        assert!(f.state.read_with(cx, |s, _| s.available_update().is_none()));
    }

    /// An offer, then a failed check (network cut): the failure shows and the offer stays.
    #[gpui_kit::test]
    fn failed_check_keeps_the_offer(cx: &mut TestAppContext) {
        let (f, _, _) = offer(cx, Ok(vec![1, 2, 3]));
        let outcome = f
            .state
            .update(cx, |s, cx| s.update_checked(Err("offline".into()), cx));
        assert_eq!(outcome, CheckOutcome::Failed);
        assert_eq!(
            f.state
                .read_with(cx, |s, _| s.available_update().map(|a| a.version.clone())),
            Some("2026.12.1".into())
        );
    }

    #[gpui_kit::test]
    fn check_during_install_offers_nothing(cx: &mut TestAppContext) {
        let (f, _, _) = offer(cx, Ok(vec![1, 2, 3]));
        f.state
            .update(cx, |s, cx| s.install_update("2026.12.1", cx));
        let outcome = f.state.update(cx, |s, cx| {
            s.update_checked(Ok(Some(Available::fake("2026.12.3"))), cx)
        });
        assert_eq!(outcome, CheckOutcome::Installing);
        assert!(f.state.read_with(cx, |s, _| s.available_update().is_none()));
    }

    /// The dialog shows 2026.12.1, then a check offers 2026.12.2: confirming 2026.12.1 starts
    /// nothing and 2026.12.2 stays on offer.
    #[gpui_kit::test]
    fn install_of_a_replaced_offer_does_nothing(cx: &mut TestAppContext) {
        let (f, a, installed) = offer(cx, Ok(vec![1, 2, 3]));
        f.state.update(cx, |s, cx| {
            s.update_checked(Ok(Some(Available::fake("2026.12.2"))), cx);
            s.install_update("2026.12.1", cx);
        });
        cx.run_until_parked();
        f.state.read_with(cx, |s, _| {
            assert!(!s.installing);
            assert!(matches!(s.status(a.id), Status::Mounted { .. }));
            assert_eq!(
                s.available_update().map(|a| a.version.as_str()),
                Some("2026.12.2")
            );
        });
        assert!(!installed.load(std::sync::atomic::Ordering::SeqCst));
    }
}
