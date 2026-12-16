//! The main window: title bar, sidebar and detail panes, window actions.

use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::{ActiveTheme, Theme, ThemeMode, TitleBar, WindowExt, h_flex, v_flex};
use gpui_kit::*;

use crate::config::ThemeChoice;
use crate::ui::app::APP_NAME;
use crate::ui::brand;
use crate::ui::detail::Detail;
use crate::ui::notifications;
use crate::ui::prompts;
use crate::ui::settings;
use crate::ui::sidebar::{Sidebar, SidebarEvent};
use crate::ui::state::AppState;

actions!(
    amarre,
    [
        Filter,
        NewProfile,
        Save,
        OpenInFiles,
        ToggleMount,
        CloseWindow,
        Quit,
        About,
        OpenSettings,
        CheckForUpdates
    ]
);

/// Key context of the main window's root element.
pub const CONTEXT: &str = "Amarre";
/// Key context of the sidebar, around gpui-component's `List` (context "List"): Enter on the
/// list toggles the selected mount.
pub const LIST_CONTEXT: &str = "ProfileList";

/// Over the macOS blur or Mica: with `sidebar::secondary_text`, every sidebar text stays at
/// 4.5:1 or more over a black (light theme) or white (dark theme) backdrop, except the filter
/// placeholder (docs/spikes.md, « Fond flouté et contraste »).
pub const SIDEBAR_OPACITY: f32 = 0.92;

/// "cmd-<key>" on macOS, "ctrl-<key>" elsewhere: for every KeyBinding and every test that
/// presses a shortcut.
pub fn shortcut(key: &str) -> String {
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    format!("{modifier}-{key}")
}

/// Window shortcuts, plus ⌘Q at the app level on macOS.
pub fn bind_keys(cx: &mut App) {
    // `KeyBinding::new` wants `&'static str`: the few bytes of each shortcut are leaked once.
    let key = |k: &str| -> &'static str { shortcut(k).leak() };
    cx.bind_keys([
        KeyBinding::new(key("f"), Filter, Some(CONTEXT)),
        KeyBinding::new(key("n"), NewProfile, Some(CONTEXT)),
        KeyBinding::new(key("s"), Save, Some(CONTEXT)),
        KeyBinding::new(key("o"), OpenInFiles, Some(CONTEXT)),
        // Same depth as the List's own Enter → Confirm, bound later: wins. A click still
        // confirms (selects) without toggling.
        KeyBinding::new("enter", ToggleMount, Some("ProfileList > List")),
        KeyBinding::new(key("w"), CloseWindow, Some(CONTEXT)),
    ]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
}

/// macOS blur; Mica on Windows 11 22H2 (build 22621) or later. Before that build Mica is a
/// silent no-op: the window stays opaque, or the sidebar would blend unblurred with what is
/// behind it.
fn window_background() -> WindowBackgroundAppearance {
    #[cfg(windows)]
    if windows_version::OsVersion::current().build < 22621 {
        return WindowBackgroundAppearance::Opaque;
    }
    if cfg!(target_os = "macos") {
        WindowBackgroundAppearance::Blurred
    } else {
        WindowBackgroundAppearance::MicaBackdrop
    }
}

/// Opens the main window, or activates it if it exists.
pub fn open_main_window(state: &Entity<AppState>, cx: &mut App) {
    main_window(state, cx).detach();
}

/// Opens the main window, or activates it if it exists; resolves to it once open (opening
/// is asynchronous). Dropping the task before then cancels the opening.
// ponytail: two calls in the same tick both see no window and open two; a pending-open
// marker in a global if a real caller ever does that.
fn main_window(state: &Entity<AppState>, cx: &mut App) -> Task<Option<AnyWindowHandle>> {
    #[cfg(target_os = "macos")]
    cx.set_activation_policy(ActivationPolicy::Regular);
    if let Some(window) = cx.windows().first().copied() {
        let _ = window.update(cx, |_, window, _| window.activate_window());
        cx.activate(true);
        Task::ready(Some(window))
    } else {
        let background = window_background();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(900.), px(600.)), cx)),
            window_min_size: Some(size(px(720.), px(480.))),
            window_background: background,
            ..TitleBar::window_options()
        };
        let state = state.clone();
        let open = gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| MainWindow::new(state, window, cx))
        });
        cx.spawn(async move |cx| {
            let window = match open.await {
                Ok((window, _)) => window,
                Err(e) => {
                    tracing::error!("cannot open the main window: {e}");
                    return None;
                }
            };
            // gpui-component's Root paints the opaque theme background over the whole window,
            // hiding the backdrop: cleared here, the panes paint their own backgrounds.
            // Activated too: on Windows a process without foreground rights (started with
            // `--background`) would open it behind the active app.
            cx.update(|cx| {
                let _ = window.update(cx, |_, window, cx| {
                    if background != WindowBackgroundAppearance::Opaque {
                        gpui_kit::base::Root::update(window, cx, |root, _, cx| {
                            root.style().background = Some(transparent_black().into());
                            cx.notify();
                        });
                    }
                    window.activate_window();
                });
                cx.activate(true);
            });
            Some(window)
        })
    }
}

/// Opens (or activates) the main window, then runs `f` in it unless a dialog is already open:
/// prompts close "the topmost dialog" (`prompts::sync`), so nothing may stack over one.
/// Deferred: a menu action runs while the focused window is borrowed, and `update` would fail.
pub fn open_in_main_window(
    state: &Entity<AppState>,
    cx: &mut App,
    f: impl FnOnce(&Entity<AppState>, &mut Window, &mut App) + 'static,
) {
    let state = state.clone();
    cx.defer(move |cx| {
        let window = main_window(&state, cx);
        cx.spawn(async move |cx| {
            let window = window.await?;
            cx.update(|cx| {
                window.update(cx, |_, window, cx| {
                    if !window.has_active_dialog(cx) {
                        f(&state, window, cx)
                    }
                })
            })
            .ok()
        })
        .detach();
    });
}

/// The theme is global to the app: `window` only serves to read the system appearance.
pub fn apply_theme(choice: ThemeChoice, window: Option<&mut Window>, cx: &mut App) {
    match choice {
        ThemeChoice::System => Theme::sync_system_appearance(window, cx),
        ThemeChoice::Light => Theme::change(ThemeMode::Light, window, cx),
        ThemeChoice::Dark => Theme::change(ThemeMode::Dark, window, cx),
    }
}

struct MainWindow {
    state: Entity<AppState>,
    sidebar: Entity<Sidebar>,
    /// Window shortcuts dispatch from the focused element: without focus, only the Root's.
    focus: FocusHandle,
    _appearance: Subscription,
    _focus_lost: Subscription,
    _activation: Subscription,
    detail: Entity<Detail>,
    _new: Subscription,
    _prompts: Subscription,
}

impl MainWindow {
    fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        apply_theme(state.read(cx).config.settings.theme, Some(window), cx);
        let appearance = cx.observe_window_appearance(window, |this, window, cx| {
            if this.state.read(cx).config.settings.theme == ThemeChoice::System {
                Theme::sync_system_appearance(Some(window), cx);
            }
        });
        // gpui-base reads the system "reduce motion" only when asked.
        let activation = cx.observe_window_activation(window, |_, window, cx| {
            if window.is_window_active() {
                gpui_kit::base::apply_system_reduce_motion(cx);
            }
        });
        // Shown once, by the first window; the Root that holds notifications exists only after
        // this constructor returns.
        if let Some(notice) = state.update(cx, |s, _| s.startup_notice.take()) {
            window.defer(cx, move |window, cx| {
                window.push_notification(notifications::toast(&notice), cx)
            });
        }
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // A focused child that leaves the tree leaves focus nowhere: window shortcuts would die.
        let focus_lost = cx.on_focus_lost(window, |this, window, cx| window.focus(&this.focus, cx));
        let sidebar = cx.new(|cx| Sidebar::new(state.clone(), window, cx));
        sidebar.update(cx, |s, cx| s.focus(window, cx));
        // After the sidebar: its constructor selects the first profile.
        let detail = cx.new(|cx| Detail::new(state.clone(), window, cx));
        let new = cx.subscribe_in(
            &sidebar,
            window,
            |this, _, e: &SidebarEvent, window, cx| match e {
                SidebarEvent::New => this
                    .detail
                    .update(cx, |d, cx| d.request_show(None, window, cx)),
                SidebarEvent::Settings => {
                    settings::open(&this.state, settings::Page::General, window, cx)
                }
            },
        );
        let prompts = prompts::watch(&state, window, cx);
        Self {
            state,
            sidebar,
            focus,
            _appearance: appearance,
            _focus_lost: focus_lost,
            _activation: activation,
            detail,
            _new: new,
            _prompts: prompts,
        }
    }
}

impl Render for MainWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        v_flex()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(cx.listener(|this, _: &Filter, window, cx| {
                this.sidebar.update(cx, |s, cx| s.focus(window, cx))
            }))
            .on_action(cx.listener(|this, _: &NewProfile, _, cx| {
                this.sidebar.update(cx, |_, cx| cx.emit(SidebarEvent::New))
            }))
            // From the sidebar too: the form handles Save itself while it has focus.
            .on_action(cx.listener(|this, action: &Save, window, cx| {
                this.detail.update(cx, |d, cx| d.save(action, window, cx))
            }))
            .on_action(cx.listener(|this, _: &OpenInFiles, _, cx| {
                this.detail.update(cx, |d, cx| d.open(cx))
            }))
            .size_full()
            .text_color(theme.foreground)
            .child(
                TitleBar::new().child(
                    h_flex()
                        .debug_selector(|| "title-brand".into())
                        .gap_1p5()
                        .items_center()
                        .child(brand::app_icon(px(16.)))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(APP_NAME),
                        ),
                ),
            )
            // Below the title bar, not 100 % of the window: the panes' bottom stays visible.
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("main")
                        .child(
                            resizable_panel()
                                .size(px(240.))
                                .size_range(px(180.)..px(400.))
                                .child(
                                    div()
                                        .size_full()
                                        .bg(theme.sidebar.opacity(SIDEBAR_OPACITY))
                                        .child(self.sidebar.clone()),
                                ),
                        )
                        .child(
                            resizable_panel().child(
                                div()
                                    .size_full()
                                    .bg(theme.background)
                                    .child(self.detail.clone()),
                            ),
                        ),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{AppContext, TestAppContext, VisualTestContext};

    use super::{bind_keys, open_main_window, shortcut};
    use crate::config::Config;
    use crate::ui::state::AppState;

    #[gpui_kit::test]
    fn close_shortcut_closes_window(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let state = cx.new(|cx| {
            AppState::new(
                Config::default(),
                dir.path().join("config.toml"),
                "/nonexistent/amarre".into(),
                cx,
            )
        });
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
            open_main_window(&state, cx);
        });
        cx.run_until_parked();
        let window = cx.update(|cx| cx.windows()[0]);
        cx.simulate_keystrokes(window, &shortcut("w"));
        assert!(cx.update(|cx| cx.windows().is_empty()));
    }

    /// Brand in the title bar and, without profiles, on the empty screen.
    #[gpui_kit::test]
    fn title_bar_shows_the_brand(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let state = cx.new(|cx| {
            AppState::new(
                Config::default(),
                dir.path().join("config.toml"),
                "/nonexistent/amarre".into(),
                cx,
            )
        });
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
            open_main_window(&state, cx);
        });
        cx.run_until_parked();
        let window = cx.update(|cx| cx.windows()[0]);
        let mut vcx = VisualTestContext::from_window(window, cx);
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(vcx.debug_bounds("title-brand").is_some());
        assert!(vcx.debug_bounds("empty-icon").is_some());
    }

    /// Without profile, the empty screen sits in the detail, right of the sidebar.
    #[gpui_kit::test]
    fn empty_screen_sits_in_the_detail(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let state = cx.new(|cx| {
            AppState::new(
                Config::default(),
                dir.path().join("config.toml"),
                "/nonexistent/amarre".into(),
                cx,
            )
        });
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
            open_main_window(&state, cx);
        });
        cx.run_until_parked();
        let window = cx.update(|cx| cx.windows()[0]);
        let mut vcx = VisualTestContext::from_window(window, cx);
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let icon = vcx.debug_bounds("empty-icon").expect("empty-icon");
        let gear = vcx.debug_bounds("sidebar-settings").expect("gear");
        assert!(icon.left() > gear.right(), "{icon:?} {gear:?}");
    }

    /// The form's host field has focus; removing the last profile drops the form, and the
    /// focused field with it, from the tree.
    #[gpui_kit::test]
    fn shortcuts_survive_removed_focus(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let profile = engine::profile::Profile {
            id: uuid::Uuid::new_v4(),
            name: "a".into(),
            host: "a.example".into(),
            port: 22,
            user: "u".into(),
            remote_path: "/".into(),
            mount_point: engine::profile::MountTarget::Path("/tmp/amarre-a".into()),
            auth: engine::profile::Auth::Password,
            auto_mount: false,
            hide_macos_metadata: false,
        };
        let config = Config {
            profiles: vec![profile],
            ..Config::default()
        };
        let state = cx.new(|cx| {
            AppState::new(
                config,
                dir.path().join("config.toml"),
                "/nonexistent/amarre".into(),
                cx,
            )
        });
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
            open_main_window(&state, cx);
        });
        cx.run_until_parked();
        let window = cx.update(|cx| cx.windows()[0]);
        let mut vcx = VisualTestContext::from_window(window, cx);
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let host = vcx.debug_bounds("form-host").expect("form-host");
        vcx.simulate_click(host.center(), gpui_kit::Modifiers::none());
        vcx.run_until_parked();
        state.update(cx, |s, cx| {
            s.config.profiles.clear();
            s.select(None, cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes(window, &shortcut("w"));
        assert!(cx.update(|cx| cx.windows().is_empty()));
    }
}
