//! The main window: title bar, sidebar and detail panes, window actions.

use gpui_kit::component::notification::Notification;
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::{ActiveTheme, Theme, ThemeMode, TitleBar, WindowExt, v_flex};
use gpui_kit::*;

use crate::config::ThemeChoice;
use crate::ui::state::{AppState, Notice};

actions!(
    amarre,
    [
        Filter,
        NewProfile,
        Save,
        OpenInFiles,
        ToggleMount,
        CloseWindow,
        Quit
    ]
);

/// Key context of the main window's root element.
pub const CONTEXT: &str = "Amarre";
/// Key context of the profile list (Task 11): Enter toggles the selected mount there.
pub const LIST_CONTEXT: &str = "ProfileList";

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
        KeyBinding::new("enter", ToggleMount, Some(LIST_CONTEXT)),
        KeyBinding::new(key("w"), CloseWindow, Some(CONTEXT)),
    ]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
}

/// Opens the main window, or activates it if it exists.
pub fn open_main_window(state: &Entity<AppState>, cx: &mut App) {
    #[cfg(target_os = "macos")]
    cx.set_activation_policy(ActivationPolicy::Regular);
    if let Some(window) = cx.windows().first() {
        let _ = window.update(cx, |_, window, _| window.activate_window());
    } else {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(900.), px(600.)), cx)),
            window_min_size: Some(size(px(720.), px(480.))),
            window_background: if cfg!(target_os = "macos") {
                WindowBackgroundAppearance::Blurred
            } else {
                WindowBackgroundAppearance::MicaBackdrop
            },
            ..TitleBar::window_options()
        };
        let state = state.clone();
        match gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| MainWindow::new(state, window, cx))
        }) {
            // gpui-component's Root paints the opaque theme background over the whole window,
            // hiding the backdrop: cleared here, the panes paint their own backgrounds.
            Ok((window, _)) => {
                let _ = window.update(cx, |_, window, cx| {
                    gpui_kit::base::Root::update(window, cx, |root, _, cx| {
                        root.style().background = Some(transparent_black().into());
                        cx.notify();
                    })
                });
            }
            Err(e) => {
                tracing::error!("cannot open the main window: {e}");
                return;
            }
        }
    }
    cx.activate(true);
}

struct MainWindow {
    state: Entity<AppState>,
    /// Window shortcuts dispatch from the focused element: without focus, only the Root's.
    focus: FocusHandle,
    _appearance: Subscription,
}

impl MainWindow {
    fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        match state.read(cx).config.settings.theme {
            ThemeChoice::System => Theme::sync_system_appearance(Some(window), cx),
            ThemeChoice::Light => Theme::change(ThemeMode::Light, Some(window), cx),
            ThemeChoice::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
        }
        let appearance = cx.observe_window_appearance(window, |this, window, cx| {
            if this.state.read(cx).config.settings.theme == ThemeChoice::System {
                Theme::sync_system_appearance(Some(window), cx);
            }
        });
        // Shown once, by the first window; the Root that holds notifications exists only after
        // this constructor returns.
        if let Some(notice) = state.update(cx, |s, _| s.startup_notice.take()) {
            window.defer(cx, move |window, cx| {
                window.push_notification(notification(notice), cx)
            });
        }
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            state,
            focus,
            _appearance: appearance,
        }
    }
}

fn notification(notice: Notice) -> Notification {
    let note = if notice.error {
        Notification::error(notice.body)
    } else {
        Notification::info(notice.body)
    };
    note.title(notice.title).autohide(false)
}

impl Render for MainWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        v_flex()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .size_full()
            .text_color(theme.foreground)
            .child(TitleBar::new())
            .child(
                h_resizable("main")
                    .child(
                        resizable_panel()
                            .size(px(240.))
                            .size_range(px(180.)..px(400.))
                            .child(div().size_full().bg(theme.sidebar.opacity(0.85))),
                    )
                    .child(resizable_panel().child(div().size_full().bg(theme.background))),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{AppContext, TestAppContext};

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
        let window = cx.update(|cx| cx.windows()[0]);
        cx.simulate_keystrokes(window, &shortcut("w"));
        assert!(cx.update(|cx| cx.windows().is_empty()));
    }
}
