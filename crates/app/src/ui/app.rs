//! Startup sequence, app menus and quit.

use std::cell::OnceCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use engine::config::LOG_FILES;
#[cfg(target_os = "macos")]
use engine::profile::MountTarget;
use futures::StreamExt;
use gpui_kit::*;
use rust_i18n::t;
use tracing_subscriber::Layer;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use crate::config::{self, Loaded};
use crate::ui::state::{AppEvent, AppState, Notice};
use crate::ui::window::{
    self, About, CheckForUpdates, OpenSettings, Quit, open_in_main_window, open_main_window,
};
use crate::ui::{about, login, notifications, settings, tray};
use crate::{i18n, instance, vault};

pub const APP_ID: &str = "io.github.greite.amarre";
pub const APP_NAME: &str = "Amarre";

/// macOS menus, translated; "Check for Updates…" if `updates`. Called again by the tray when
/// the language changes.
pub fn set_app_menus(updates: bool, cx: &mut App) {
    let mut items = vec![MenuItem::action(t!("menu.about"), About)];
    if updates {
        items.push(MenuItem::action(t!("menu.check_updates"), CheckForUpdates));
    }
    items.extend([
        MenuItem::action(t!("menu.settings"), OpenSettings),
        MenuItem::separator(),
        MenuItem::action(t!("menu.quit"), Quit),
    ]);
    cx.set_menus([Menu::new(APP_NAME).items(items)]);
}

/// `dirs::data_dir()/amarre`: the instance lock and the logs.
fn data_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("amarre"))
}

/// The app's and the workers' log files.
pub fn logs_dir() -> Option<PathBuf> {
    data_dir().map(|d| d.join("logs"))
}

pub fn run(background: bool) -> ! {
    // 1. App log first, so a wake listener failure in `instance::acquire` is recorded. A
    // refused second instance only appends to it: the lock still precedes anything that could
    // touch the first instance's mounts.
    if let Some(dir) = logs_dir()
        && let Err(e) = init_logging(&dir)
    {
        eprintln!("amarre: app log disabled: {e}");
    }

    // 2. Single instance.
    let Some(data_dir) = data_dir() else {
        fail("no data directory");
    };
    let (_lock, listener) = match instance::acquire(&data_dir) {
        Ok(Some(owned)) => owned,
        // The first instance shows its window (macOS also has `on_reopen` for the Finder).
        Ok(None) => {
            instance::wake(&data_dir);
            std::process::exit(0)
        }
        Err(e) => fail(&format!("cannot lock {}: {e}", data_dir.display())),
    };

    // 3. Config, language, vault.
    let Some(config_path) = config::default_path() else {
        fail("no config directory");
    };
    let (config, backup) = match config::load(&config_path) {
        Ok(Loaded::Fresh(c) | Loaded::Existing(c)) => (c, None),
        Ok(Loaded::Recovered { config, backup }) => (config, Some(backup)),
        Err(e) => fail(&format!("cannot read {}: {e}", config_path.display())),
    };
    i18n::apply(config.settings.language);
    login::reconcile(config.settings.launch_at_login);
    vault::init();
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => fail(&format!("cannot locate the executable: {e}")),
    };
    #[cfg(feature = "updater")]
    let check_updates = crate::update::updatable(&exe);

    // 4. GPUI. A full channel means a wake-up is already pending: a flood of connections
    // queues nothing more.
    let (mut wake, mut wakes) = futures::channel::mpsc::channel::<()>(0);
    if let Some(listener) = listener {
        instance::serve(listener, move || {
            let _ = wake.try_send(());
        });
    }
    let shared: Rc<OnceCell<Entity<AppState>>> = Rc::default();
    let app = gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .with_quit_mode(QuitMode::Explicit);
    let reopen = shared.clone();
    app.on_reopen(move |cx| {
        if let Some(state) = reopen.get() {
            open_main_window(state, cx);
        }
    });
    app.run(move |cx| {
        gpui_kit::init(cx);
        crate::ui::theme::install(cx);
        cx.set_app_identity(APP_ID, APP_NAME);
        let state = cx.new(|cx| AppState::new(config, config_path, exe, cx));
        #[cfg(feature = "updater")]
        state.update(cx, |s, _| s.updates = check_updates);
        if let Some(backup) = backup {
            state.update(cx, |s, _| {
                s.startup_notice = Some(Notice {
                    tag: "config".into(),
                    title: t!("notify.config_recovered").into_owned(),
                    body: t!(
                        "notify.config_recovered_body",
                        path = backup.display().to_string()
                    )
                    .into_owned(),
                })
            });
        }
        cx.subscribe(&state, |state, event, cx| match event {
            AppEvent::ShowWindow => open_main_window(&state, cx),
            AppEvent::Quit => cx.quit(),
            AppEvent::Notify(_) | AppEvent::ShowTray(_) => {}
        })
        .detach();
        let woken = state.clone();
        cx.spawn(async move |cx| {
            while wakes.next().await.is_some() {
                cx.update(|cx| open_main_window(&woken, cx));
            }
        })
        .detach();
        // Tray, then notifications, before any emission (after `startup_notice` is set).
        tray::install(&state, cx);
        notifications::install(&state, cx);

        let quit = state.clone();
        cx.on_action(move |_: &Quit, cx| quit.update(cx, |s, cx| s.quit(cx)));
        let open = state.clone();
        cx.on_action(move |_: &OpenSettings, cx| open_in_main_window(&open, cx, settings::open));
        let open = state.clone();
        cx.on_action(move |_: &About, cx| {
            open_in_main_window(&open, cx, |state, window, cx| {
                about::open(state.read(cx).updates, window, cx)
            })
        });
        #[cfg(feature = "updater")]
        {
            let check = state.clone();
            cx.on_action(move |_: &CheckForUpdates, cx| check_now(&check, cx));
        }
        window::bind_keys(cx);
        set_app_menus(state.read(cx).updates, cx);
        #[cfg(target_os = "macos")]
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.set_activation_policy(ActivationPolicy::Accessory);
            }
        })
        .detach();
        let _ = shared.set(state.clone());
        #[cfg(feature = "updater")]
        if check_updates {
            watch_updates(&state, cx);
        }

        // 5. Orphans left by a crash are cleaned up before any auto mount.
        #[cfg(target_os = "macos")]
        {
            let paths: Vec<_> = state
                .read(cx)
                .config
                .profiles
                .iter()
                .filter_map(|p| match &p.mount_point {
                    MountTarget::Path(path) => Some(path.clone()),
                    _ => None,
                })
                .collect();
            let cleanup = cx.background_spawn(async move {
                for path in &paths {
                    crate::ui::state::cleanup_orphan(path);
                }
            });
            let state = state.clone();
            cx.spawn(async move |cx| {
                cleanup.await;
                cx.update(|cx| state.update(cx, |s, cx| s.auto_mount(cx)));
            })
            .detach();
        }
        #[cfg(not(target_os = "macos"))]
        state.update(cx, |s, cx| s.auto_mount(cx));

        // 6. Window.
        if background {
            #[cfg(target_os = "macos")]
            cx.set_activation_policy(ActivationPolicy::Accessory);
        } else {
            open_main_window(&state, cx);
        }
    });
    std::process::exit(0)
}

/// `update::check` after `UPDATE_FIRST_CHECK`, then every `UPDATE_EVERY`; the result goes to
/// `AppState::update_checked`.
#[cfg(feature = "updater")]
fn watch_updates(state: &Entity<AppState>, cx: &mut App) {
    use crate::update::{self, UPDATE_EVERY, UPDATE_FIRST_CHECK};

    let state = state.downgrade();
    cx.spawn(async move |cx| {
        let mut delay = UPDATE_FIRST_CHECK;
        loop {
            cx.background_executor().timer(delay).await;
            delay = UPDATE_EVERY;
            let checked = cx.background_spawn(async { update::check() }).await;
            if state
                .update(cx, |s, cx| s.update_checked(checked, cx))
                .is_err()
            {
                return;
            }
        }
    })
    .detach();
}

/// "Check for Updates…": a check like the periodic one, then its own result in the main
/// window: the install prompt, "up to date", or an error toast.
#[cfg(feature = "updater")]
fn check_now(state: &Entity<AppState>, cx: &mut App) {
    use crate::ui::prompts;
    use crate::ui::state::CheckOutcome;

    let state = state.clone();
    cx.spawn(async move |cx| {
        let checked = cx.background_spawn(async { crate::update::check() }).await;
        cx.update(|cx| {
            let outcome = state.update(cx, |s, cx| s.update_checked(checked, cx));
            if outcome == CheckOutcome::Installing {
                return;
            }
            open_in_main_window(&state, cx, move |state, window, cx| match outcome {
                CheckOutcome::Offer(version) => prompts::open_update(state, version, window, cx),
                CheckOutcome::UpToDate => prompts::open_up_to_date(window, cx),
                CheckOutcome::Failed => notifications::push_error(
                    t!("notify.update_check_failed").into_owned(),
                    window,
                    cx,
                ),
                CheckOutcome::Installing => {}
            });
        });
    })
    .detach();
}

/// `<dir>/app.<date>.log`, daily rotation, `LOG_FILES` files, like the worker.
fn init_logging(dir: &Path) -> Result<(), String> {
    // tracing_appender prunes old files before creating the directory.
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let file = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("app")
        .filename_suffix("log")
        .max_log_files(LOG_FILES)
        .build(dir)
        .map_err(|e| e.to_string())?;
    let layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(file)
        .with_filter(filter_fn(|meta| {
            *meta.level() <= tracing::Level::INFO
                && ["amarre", "engine"].iter().any(|name| {
                    meta.target()
                        .strip_prefix(name)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
                })
        }));
    tracing_subscriber::registry()
        .with(layer)
        .try_init()
        .map_err(|e| e.to_string())
}

fn fail(message: &str) -> ! {
    tracing::error!("{message}");
    eprintln!("amarre: {message}");
    std::process::exit(1)
}
