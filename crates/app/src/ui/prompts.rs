//! Modal dialogs for worker prompts (host key, password, passphrase) and the force unmount
//! confirmation, kept in step with the queue in `AppState`.

use std::cell::Cell;
use std::rc::Rc;

use engine::profile::Secret;
use engine::worker::protocol::{PromptAnswer, PromptKind};
use gpui_kit::assets::IconName;
use gpui_kit::base::SelectableText;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::{AlertDialog, DialogEntrance, DialogFooter};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme, WindowExt, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use rust_i18n::t;
use uuid::Uuid;

use crate::supervisor::Key;
use crate::ui::layout::alert_icon;
use crate::ui::state::{AppState, PendingPrompt};

/// What the open dialog answers.
#[derive(Clone, Copy, PartialEq)]
enum Shown {
    Prompt(Key, u32),
    Force(Uuid),
}

/// Opens the dialog of the head of the prompt queue (then of the force confirmation) and
/// closes it once the state moves on. Dialog callbacks answer and return `false`: closing is
/// left to this observer, so a dialog never outlives its prompt nor closes another one.
///
/// When the view holding the subscription is released (the main window closes: red button,
/// ⌘W, both through `Window::remove_window`), every queued prompt is rejected and the force
/// confirmation declined: no worker waits on a dialog nobody can see, and the next prompt
/// starts a new queue, which shows the window again.
pub fn watch<V: 'static>(
    state: &Entity<AppState>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Subscription {
    let shown = Rc::new(Cell::new(None));
    // The window may open on a queued prompt: synced once the Root that holds dialogs exists.
    let (first, first_shown) = (state.clone(), shown.clone());
    window.defer(cx, move |window, cx| sync(&first, &first_shown, window, cx));
    let observe = window.observe(state, cx, move |state, window, cx| {
        sync(&state, &shown, window, cx)
    });
    let state = state.clone();
    let release = cx.on_release(move |_, cx| dismiss_all(&state, cx));
    Subscription::join(observe, release)
}

/// Rejects each queued prompt with its own Key and id, then declines the force confirmation.
fn dismiss_all(state: &Entity<AppState>, cx: &mut App) {
    state.update(cx, |s, cx| {
        while let Some((key, id)) = s.prompt().map(|p| (p.key, p.prompt)) {
            s.answer(key, id, PromptAnswer::Reject, false, cx);
        }
        s.resolve_force(false, cx);
    });
}

fn sync(state: &Entity<AppState>, shown: &Cell<Option<Shown>>, window: &mut Window, cx: &mut App) {
    let s = state.read(cx);
    let want = match (s.prompt(), s.confirm_force()) {
        (Some(p), _) => Some(Shown::Prompt(p.key, p.prompt)),
        (None, Some(id)) => Some(Shown::Force(id)),
        (None, None) => None,
    };
    if shown.get() == want {
        return;
    }
    let prompt = s.prompt().cloned();
    let force = match want {
        Some(Shown::Force(id)) => {
            let p = s.config.profiles.iter().find(|p| p.id == id);
            Some(p.map(|p| p.name.clone()).unwrap_or_default())
        }
        _ => None,
    };
    // ponytail: closes the topmost dialog, ours: its modal layer blocks opening another above
    // it. A per-dialog close if a dialog can ever open over a prompt.
    if shown.replace(want).is_some() {
        window.close_dialog(cx);
    }
    match (prompt, force) {
        (Some(p), _) => open_prompt(state, p, window, cx),
        (None, Some(name)) => open_force(state, name, window, cx),
        (None, None) => {}
    }
}

/// Dialog callback answering `p`; the answer is ignored by `AppState::answer` once `p` left the
/// head of the queue.
fn reply(
    state: &Entity<AppState>,
    p: &PendingPrompt,
    answer: impl Fn(&mut Window, &mut App) -> (PromptAnswer, bool) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) -> bool + 'static {
    let (state, key, id) = (state.clone(), p.key, p.prompt);
    move |_, window, cx| {
        let (answer, remember) = answer(window, cx);
        state.update(cx, |s, cx| s.answer(key, id, answer, remember, cx));
        false
    }
}

fn reject(_: &mut Window, _: &mut App) -> (PromptAnswer, bool) {
    (PromptAnswer::Reject, false)
}

fn accept(_: &mut Window, _: &mut App) -> (PromptAnswer, bool) {
    (PromptAnswer::Accept, false)
}

/// Monospace, selectable.
fn mono(text: SharedString, id: &'static str, cx: &App) -> Div {
    div()
        .font_family(cx.theme().mono_font_family.clone())
        .text_sm()
        .child(SelectableText::new(id, text))
}

/// Body of every prompt dialog, found by the tests.
fn body() -> Div {
    v_flex().gap_2().debug_selector(|| "prompt-dialog".into())
}

/// "Cancel" then `action`, both at their natural width (a `DialogClose` stretches). Cancel runs
/// `cancel` and, like `on_cancel`, closes the dialog when it returns true.
fn footer(
    cancel_button: Button,
    cancel: impl Fn(&ClickEvent, &mut Window, &mut App) -> bool + 'static,
    action: Button,
) -> DialogFooter {
    DialogFooter::new()
        .child(
            cancel_button
                .label(t!("form.cancel"))
                .debug_selector(|| "footer-cancel".into())
                .on_click(move |e, window, cx| {
                    if cancel(e, window, cx) {
                        window.close_dialog(cx);
                    }
                }),
        )
        .child(action.debug_selector(|| "footer-action".into()))
}

/// Cancel is the default: Enter (Confirm), Escape and "Cancel" all run `cancel`; `on_danger`
/// runs only on a click, or Tab then Space, on its own button. Cancel is the primary button.
fn cautious(
    alert: AlertDialog,
    danger: SharedString,
    cancel: impl Fn(&ClickEvent, &mut Window, &mut App) -> bool + 'static,
    on_danger: impl Fn(&ClickEvent, &mut Window, &mut App) -> bool + 'static,
) -> AlertDialog {
    let cancel = Rc::new(cancel);
    let (on_ok, on_cancel) = (cancel.clone(), cancel.clone());
    alert
        .entrance(DialogEntrance::None)
        .on_ok(move |e, window, cx| on_ok(e, window, cx))
        .on_cancel(move |e, window, cx| on_cancel(e, window, cx))
        .footer(footer(
            Button::new("cancel").primary(),
            move |e, window, cx| cancel(e, window, cx),
            Button::new("danger")
                .danger()
                .label(danger)
                .on_click(move |e, window, cx| {
                    on_danger(e, window, cx);
                }),
        ))
}

fn open_prompt(state: &Entity<AppState>, p: PendingPrompt, window: &mut Window, cx: &mut App) {
    let state = state.clone();
    match p.kind.clone() {
        PromptKind::HostKey {
            host,
            fingerprint,
            previous: None,
        } => {
            // Focus starts on "Trust", the button Enter (Confirm) activates.
            let trust = cx.focus_handle();
            let focus = trust.clone();
            window.open_alert_dialog(cx, move |a, _, cx| {
                let on_trust = reply(&state, &p, accept);
                a.entrance(DialogEntrance::None)
                    .icon(alert_icon(IconName::ShieldAlert, cx.theme().primary, cx))
                    .title(SharedString::from(t!(
                        "prompt.host_unknown_title",
                        host = host
                    )))
                    .description(SharedString::from(t!("prompt.host_unknown_body")))
                    .child(body().child(mono(fingerprint.clone().into(), "fingerprint", cx)))
                    .on_ok(reply(&state, &p, accept))
                    .on_cancel(reply(&state, &p, reject))
                    .footer(footer(
                        Button::new("cancel"),
                        reply(&state, &p, reject),
                        Button::new("trust")
                            .primary()
                            .label(t!("prompt.trust"))
                            .track_focus(&trust)
                            .on_click(move |e, window, cx| {
                                on_trust(e, window, cx);
                            }),
                    ))
            });
            focus.focus(window, cx);
        }
        PromptKind::HostKey {
            host,
            fingerprint,
            previous: Some(previous),
        } => {
            window.open_alert_dialog(cx, move |a, _, cx| {
                let theme = cx.theme();
                let block = |text: &String, id, border| {
                    mono(text.clone().into(), id, cx)
                        .p_2()
                        .rounded(theme.radius)
                        .border_1()
                        .border_color(border)
                };
                let a = a
                    .icon(alert_icon(IconName::TriangleAlert, theme.danger, cx))
                    .title(SharedString::from(t!(
                        "prompt.host_changed_title",
                        host = host
                    )))
                    .description(SharedString::from(t!("prompt.host_changed_body")))
                    .child(
                        body()
                            .child(SharedString::from(t!("prompt.previous_key")))
                            .child(block(&previous, "previous", theme.border))
                            .child(SharedString::from(t!("prompt.new_key")))
                            .child(
                                block(&fingerprint, "fingerprint", theme.danger)
                                    .bg(theme.danger.opacity(0.06)),
                            ),
                    );
                cautious(
                    a,
                    t!("prompt.replace").into(),
                    reply(&state, &p, reject),
                    reply(&state, &p, accept),
                )
            });
        }
        PromptKind::Password | PromptKind::Passphrase { .. } => open_secret(state, p, window, cx),
    }
}

fn open_secret(state: Entity<AppState>, p: PendingPrompt, window: &mut Window, cx: &mut App) {
    let (title, key_path) = match &p.kind {
        PromptKind::Passphrase { key_path } => (
            t!("prompt.passphrase_title", name = p.profile),
            Some(SharedString::from(key_path.display().to_string())),
        ),
        _ => (t!("prompt.password_title", name = p.profile), None),
    };
    let title = SharedString::from(title);
    let can_remember = p.can_remember;
    let view = cx.new(|cx| SecretPrompt {
        input: cx.new(|cx| InputState::new(window, cx).masked(true)),
        remember: false,
        can_remember,
        key_path,
    });
    window.open_alert_dialog(cx, move |a, _, cx| {
        let (submit, clear) = (view.clone(), view.clone());
        a.entrance(DialogEntrance::None)
            .icon(alert_icon(IconName::KeyRound, cx.theme().primary, cx))
            .title(title.clone())
            .child(body().child(view.clone()))
            .ok_text(t!("prompt.connect"))
            .cancel_text(t!("form.cancel"))
            .show_cancel(true)
            .on_ok(reply(&state, &p, move |window, cx| {
                let (value, remember) = submit.update(cx, |v, cx| v.take(window, cx));
                (PromptAnswer::Secret { value }, remember)
            }))
            .on_cancel(reply(&state, &p, move |window, cx| {
                clear.update(cx, |v, cx| v.take(window, cx));
                (PromptAnswer::Reject, false)
            }))
    });
}

/// Password or passphrase field, with "Remember" only when the run may write to the vault.
struct SecretPrompt {
    input: Entity<InputState>,
    remember: bool,
    can_remember: bool,
    key_path: Option<SharedString>,
}

impl SecretPrompt {
    /// The secret and the "Remember" box; the field is emptied at once.
    fn take(&mut self, window: &mut Window, cx: &mut Context<Self>) -> (Secret, bool) {
        let value = self.input.read(cx).value().to_string();
        self.input.update(cx, |s, cx| s.set_value("", window, cx));
        (Secret::new(value), self.remember)
    }
}

impl Render for SecretPrompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_3()
            .when_some(self.key_path.clone(), |this, path| {
                this.child(mono(path, "key-path", cx).text_color(cx.theme().muted_foreground))
            })
            .child(Input::new(&self.input).mask_toggle())
            .when(self.can_remember, |this| {
                let key = if cfg!(windows) {
                    "prompt.remember_credential_manager"
                } else {
                    "prompt.remember_keychain"
                };
                this.child(
                    div().debug_selector(move || key.into()).child(
                        Checkbox::new("remember")
                            .label(SharedString::from(t!(key)))
                            .checked(self.remember)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.remember = *checked;
                                cx.notify();
                            })),
                    ),
                )
            })
    }
}

/// Never `error_message(MountPointBusy)`: this dialog has its own wording.
fn open_force(state: &Entity<AppState>, name: String, window: &mut Window, cx: &mut App) {
    let state = state.clone();
    window.open_alert_dialog(cx, move |a, _, cx| {
        let resolve = |force: bool| {
            let state = state.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                state.update(cx, |s, cx| s.resolve_force(force, cx));
                false
            }
        };
        let a = a
            .icon(alert_icon(IconName::TriangleAlert, cx.theme().danger, cx))
            .title(SharedString::from(t!("prompt.force_title", name = name)))
            .description(SharedString::from(t!("prompt.force_body", name = name)));
        cautious(a, t!("prompt.force").into(), resolve(false), resolve(true))
    });
}

/// Unsaved edits to `name` would be lost: Cancel (the default) keeps them, "Discard changes"
/// runs `discard`.
pub fn open_discard(
    name: String,
    discard: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let discard = Rc::new(discard);
    window.open_alert_dialog(cx, move |a, _, cx| {
        let discard = discard.clone();
        let a = a
            .icon(alert_icon(IconName::TriangleAlert, cx.theme().danger, cx))
            .title(SharedString::from(t!("prompt.discard_title")))
            .description(SharedString::from(t!("prompt.discard_body", name = name)));
        cautious(
            a,
            t!("prompt.discard").into(),
            |_, _, _| true,
            move |_, window, cx| {
                // The danger button does not close the dialog itself.
                window.close_dialog(cx);
                discard(window, cx);
                true
            },
        )
    });
}

/// Asked from the tray: "Install" (also Enter) runs `install_update` for `version`, Cancel keeps
/// the offer.
pub fn open_update(state: &Entity<AppState>, version: String, window: &mut Window, cx: &mut App) {
    let state = state.clone();
    window.open_alert_dialog(cx, move |a, _, cx| {
        let install = {
            let state = state.clone();
            let version = version.clone();
            Rc::new(move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                state.update(cx, |s, cx| s.install_update(&version, cx));
                true
            })
        };
        let on_click = install.clone();
        a.entrance(DialogEntrance::None)
            .icon(alert_icon(IconName::Download, cx.theme().primary, cx))
            .title(SharedString::from(t!(
                "prompt.update_title",
                version = version
            )))
            .description(SharedString::from(t!("prompt.update_body")))
            .on_ok(move |e, window, cx| install(e, window, cx))
            .footer(footer(
                Button::new("cancel"),
                |_, _, _| true,
                Button::new("install")
                    .primary()
                    .label(t!("prompt.install"))
                    .on_click(move |e, window, cx| {
                        if on_click(e, window, cx) {
                            window.close_dialog(cx);
                        }
                    }),
            ))
    });
}

/// "Check for Updates…" found nothing newer: the default footer's OK closes it.
pub fn open_up_to_date(window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, |a, _, cx| {
        a.entrance(DialogEntrance::None)
            .icon(alert_icon(IconName::Info, cx.theme().primary, cx))
            .title(SharedString::from(t!("prompt.up_to_date_title")))
            .description(SharedString::from(t!(
                "prompt.up_to_date_body",
                version = env!("CARGO_PKG_VERSION")
            )))
    });
}

#[cfg(test)]
mod tests {
    use engine::error::ErrorKind;
    use engine::profile::{Auth, MountTarget, Profile, Secret};
    use engine::worker::protocol::{Event, MountState, PromptAnswer, PromptKind};
    use gpui_kit::component::WindowExt;
    use gpui_kit::component::input::AnyInputState;
    use gpui_kit::{
        AnyWindowHandle, AppContext, Entity, KeyDownEvent, KeyUpEvent, Keystroke, TestAppContext,
        VisualTestContext,
    };
    use tempfile::TempDir;
    use uuid::Uuid;

    use crate::config::Config;
    use crate::supervisor::{Key, Run, Status, WorkerMsg};
    use crate::ui::settings;
    use crate::ui::state::AppState;
    use crate::ui::window::{bind_keys, open_in_main_window, open_main_window};
    use crate::vault;

    struct Fixture {
        state: Entity<AppState>,
        window: AnyWindowHandle,
        profile: Profile,
        key: Key,
        _dir: TempDir,
    }

    impl Fixture {
        /// The main window over one saved password profile whose mount run is faked.
        fn new(cx: &mut TestAppContext) -> Self {
            vault::use_mock();
            let dir = tempfile::tempdir().unwrap();
            let profile = Profile {
                id: Uuid::new_v4(),
                name: "a".into(),
                host: "a.example".into(),
                port: 22,
                user: "u".into(),
                remote_path: "/".into(),
                mount_point: MountTarget::Path(dir.path().join("m")),
                auth: Auth::Password,
                auto_mount: false,
                hide_macos_metadata: false,
            };
            let config = Config {
                profiles: vec![profile.clone()],
                ..Config::default()
            };
            let path = dir.path().join("config.toml");
            cx.update(|cx| {
                gpui_kit::init(cx);
                bind_keys(cx);
                cx.set_reduce_motion(true);
            });
            let state = cx.new(|cx| AppState::new(config, path, "/nonexistent/amarre".into(), cx));
            state.update(cx, |s, _| {
                s.supervisor().fake_start(Run::Mount, &profile, false)
            });
            // `open_main_window` reuses an open window: the previous fixture's goes first.
            cx.update(|cx| {
                for window in cx.windows() {
                    let _ = window.update(cx, |_, window, _| window.remove_window());
                }
                open_main_window(&state, cx)
            });
            cx.run_until_parked();
            let window = cx.update(|cx| cx.windows()[0]);
            let key = Key {
                id: profile.id,
                run: Run::Mount,
            };
            Self {
                state,
                window,
                profile,
                key,
                _dir: dir,
            }
        }

        /// A second faked run: the profile's Test run.
        fn second(&self, cx: &mut TestAppContext) -> Key {
            let profile = self.profile.clone();
            self.state.update(cx, |s, _| {
                s.supervisor().fake_start(Run::Test, &profile, false)
            });
            Key {
                id: profile.id,
                run: Run::Test,
            }
        }

        fn send_to(&self, cx: &mut TestAppContext, key: Key, msg: WorkerMsg) {
            self.state.update(cx, |s, cx| s.handle(key, msg, cx));
            cx.run_until_parked();
        }

        fn send(&self, cx: &mut TestAppContext, msg: WorkerMsg) {
            self.send_to(cx, self.key, msg);
        }

        fn prompt_to(&self, cx: &mut TestAppContext, key: Key, id: u32, kind: PromptKind) {
            self.send_to(cx, key, WorkerMsg::Event(Event::Prompt { id, kind }));
        }

        fn prompt(&self, cx: &mut TestAppContext, kind: PromptKind) {
            self.prompt_to(cx, self.key, 1, kind);
        }

        /// Mounted, then an unmount refused because files are open.
        fn force(&self, cx: &mut TestAppContext) {
            let mounted = MountState::Mounted {
                path: "/tmp/amarre".into(),
                read_only: false,
            };
            self.send(cx, WorkerMsg::Event(Event::State { state: mounted }));
            self.send(
                cx,
                WorkerMsg::Event(Event::UnmountFailed {
                    error: ErrorKind::MountPointBusy,
                    detail: String::new(),
                }),
            );
        }

        fn vcx(&self, cx: &TestAppContext) -> VisualTestContext {
            VisualTestContext::from_window(self.window, cx)
        }

        /// A prompt dialog is painted.
        fn dialog(&self, cx: &mut TestAppContext) -> bool {
            let mut vcx = self.vcx(cx);
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.debug_bounds("prompt-dialog").is_some()
        }

        /// The dialog's severity icon is painted.
        fn icon(&self, cx: &mut TestAppContext) -> bool {
            let mut vcx = self.vcx(cx);
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.debug_bounds("alert-icon").is_some()
        }

        /// Any dialog is open: the force confirmation has no prompt body.
        fn any_dialog(&self, cx: &mut TestAppContext) -> bool {
            self.vcx(cx)
                .update(|window, cx| window.has_active_dialog(cx))
        }

        fn keys(&self, cx: &mut TestAppContext, keys: &str) {
            cx.simulate_keystrokes(self.window, keys);
            cx.run_until_parked();
        }

        /// Down then up: a focused button or checkbox activates on the key release.
        fn press(&self, cx: &mut TestAppContext, key: &str) {
            let mut vcx = self.vcx(cx);
            let os = vcx.update(|_, cx| cx.platform_info().os);
            let keystroke = Keystroke::parse_with_os(key, os).unwrap();
            vcx.simulate_event(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            });
            vcx.simulate_event(KeyUpEvent { keystroke });
            cx.run_until_parked();
        }

        fn head(&self, cx: &mut TestAppContext) -> Option<Key> {
            self.state.read_with(cx, |s, _| s.prompt().map(|p| p.key))
        }

        fn queued(&self, cx: &mut TestAppContext) -> bool {
            self.head(cx).is_some()
        }

        fn confirm_force(&self, cx: &mut TestAppContext) -> Option<Uuid> {
            self.state.read_with(cx, |s, _| s.confirm_force())
        }

        /// Not Unmounting: no forced unmount was sent.
        fn still_mounted(&self, cx: &mut TestAppContext) -> bool {
            let id = self.key.id;
            self.state
                .read_with(cx, |s, _| matches!(s.status(id), Status::Mounted { .. }))
        }

        fn last_reply(&self, cx: &mut TestAppContext) -> Option<(PromptAnswer, bool)> {
            self.state.update(cx, |s, _| {
                s.supervisor()
                    .replies
                    .last()
                    .map(|(_, _, answer, remember)| (answer.clone(), *remember))
            })
        }

        fn replies(&self, cx: &mut TestAppContext) -> Vec<(Key, PromptAnswer)> {
            self.state.update(cx, |s, _| {
                s.supervisor()
                    .replies
                    .iter()
                    .map(|(key, _, answer, _)| (*key, answer.clone()))
                    .collect()
            })
        }
    }

    fn host_key(previous: Option<&str>) -> PromptKind {
        PromptKind::HostKey {
            host: "a.example".into(),
            fingerprint: "SHA256:new".into(),
            previous: previous.map(Into::into),
        }
    }

    fn secret(value: &str) -> PromptAnswer {
        PromptAnswer::Secret {
            value: Secret::new(value.into()),
        }
    }

    /// Settings from the menu never stacks over a prompt: the prompt's close stays its own.
    #[gpui_kit::test]
    fn menu_dialog_stays_off_prompt(cx: &mut TestAppContext) {
        let f = Fixture::new(cx);
        f.prompt(cx, host_key(None));
        let state = f.state.clone();
        cx.update(|cx| {
            open_in_main_window(&state, cx, |state, window, cx| {
                settings::open(state, settings::Page::General, window, cx)
            })
        });
        cx.run_until_parked();
        assert!(f.dialog(cx));
        f.send(cx, WorkerMsg::Exited);
        assert!(!f.any_dialog(cx));
    }

    #[gpui_kit::test]
    fn prompt_opens_and_closes_dialog(cx: &mut TestAppContext) {
        let f = Fixture::new(cx);
        assert!(!f.dialog(cx));
        f.prompt(cx, host_key(None));
        assert!(f.dialog(cx));
        f.send(cx, WorkerMsg::Exited);
        assert!(!f.dialog(cx));
    }

    /// Focus starts on "Trust", the button Enter activates: Enter and Space both trust.
    #[gpui_kit::test]
    fn unknown_host_enter_trusts_and_focus_is_on_trust(cx: &mut TestAppContext) {
        let f = Fixture::new(cx);
        f.prompt(cx, host_key(None));
        f.keys(cx, "enter");
        assert_eq!(f.last_reply(cx), Some((PromptAnswer::Accept, false)));
        let f = Fixture::new(cx);
        f.prompt(cx, host_key(None));
        f.press(cx, "space");
        assert!(!f.queued(cx));
        assert_eq!(f.last_reply(cx), Some((PromptAnswer::Accept, false)));
    }

    /// Neither footer button stretches over the dialog's width.
    #[gpui_kit::test]
    fn cautious_buttons_keep_natural_width(cx: &mut TestAppContext) {
        let f = Fixture::new(cx);
        f.force(cx);
        let mut vcx = f.vcx(cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let dialog = vcx.debug_bounds("dialog-0").expect("dialog");
        for selector in ["footer-cancel", "footer-action"] {
            let button = vcx.debug_bounds(selector).expect(selector);
            assert!(button.size.width < dialog.size.width / 2., "{selector}");
        }
    }

    /// Enter and Escape reject, even with "Replace key" focused; only its own activation
    /// (Tab then Space) accepts.
    #[gpui_kit::test]
    fn changed_host_key_enter_rejects(cx: &mut TestAppContext) {
        for keys in ["enter", "escape", "tab enter"] {
            let f = Fixture::new(cx);
            f.prompt(cx, host_key(Some("SHA256:old")));
            f.keys(cx, keys);
            assert!(!f.queued(cx), "{keys}");
            assert!(!f.dialog(cx), "{keys}");
            assert_eq!(
                f.last_reply(cx),
                Some((PromptAnswer::Reject, false)),
                "{keys}"
            );
        }
        let f = Fixture::new(cx);
        f.prompt(cx, host_key(Some("SHA256:old")));
        f.keys(cx, "tab");
        f.press(cx, "space");
        assert_eq!(f.last_reply(cx), Some((PromptAnswer::Accept, false)));
    }

    /// Every prompt dialog shows its severity icon.
    #[gpui_kit::test]
    fn prompt_has_icon(cx: &mut TestAppContext) {
        let kinds = [
            host_key(None),
            host_key(Some("SHA256:old")),
            PromptKind::Password,
        ];
        for kind in kinds {
            let f = Fixture::new(cx);
            f.prompt(cx, kind);
            assert!(f.icon(cx));
        }
        let f = Fixture::new(cx);
        f.force(cx);
        assert!(f.icon(cx));
    }

    /// "Remember" starts unchecked and names the OS vault.
    #[gpui_kit::test]
    fn secret_prompt_remember_is_off_and_named(cx: &mut TestAppContext) {
        let f = Fixture::new(cx);
        f.prompt(cx, PromptKind::Password);
        let key = if cfg!(windows) {
            "prompt.remember_credential_manager"
        } else {
            "prompt.remember_keychain"
        };
        assert!(f.dialog(cx));
        assert!(f.vcx(cx).debug_bounds(key).is_some());
        f.keys(cx, "p w enter");
        assert_eq!(f.last_reply(cx), Some((secret("pw"), false)));
    }

    /// No vault to write to: no "Remember" box.
    #[gpui_kit::test]
    fn secret_prompt_hides_remember_without_vault(cx: &mut TestAppContext) {
        let f = Fixture::new(cx);
        let mut draft = f.profile.clone();
        draft.host = "b.example".into();
        f.state.update(cx, |s, _| {
            s.supervisor().fake_start(Run::Test, &draft, false)
        });
        let test = Key {
            id: draft.id,
            run: Run::Test,
        };
        f.prompt_to(cx, test, 2, PromptKind::Password);
        assert!(
            !f.state
                .read_with(cx, |s, _| s.prompt().unwrap().can_remember)
        );
        assert!(f.dialog(cx));
        for key in [
            "prompt.remember_keychain",
            "prompt.remember_credential_manager",
        ] {
            assert!(f.vcx(cx).debug_bounds(key).is_none());
        }
    }

    /// Enter from the field answers and empties it.
    #[gpui_kit::test]
    fn secret_prompt_sends_remember(cx: &mut TestAppContext) {
        let f = Fixture::new(cx);
        f.prompt(cx, PromptKind::Password);
        f.keys(cx, "tab");
        f.press(cx, "space");
        f.keys(cx, "shift-tab p w");
        let input = match f.vcx(cx).update(|window, cx| window.focused_input(cx)) {
            Some(AnyInputState::Input(input)) => input,
            _ => panic!("the password field has focus"),
        };
        assert_eq!(input.read_with(cx, |i, _| i.value()), "pw");
        f.keys(cx, "enter");
        assert!(!f.queued(cx));
        assert_eq!(f.last_reply(cx), Some((secret("pw"), true)));
        assert_eq!(input.read_with(cx, |i, _| i.value()), "");
    }

    #[gpui_kit::test]
    fn queued_prompts_are_shown_one_after_the_other(cx: &mut TestAppContext) {
        let f = Fixture::new(cx);
        let second = f.second(cx);
        f.prompt(cx, host_key(None));
        f.prompt_to(cx, second, 2, PromptKind::Password);
        f.keys(cx, "enter");
        assert!(f.dialog(cx));
        assert_eq!(f.head(cx), Some(second));
        f.keys(cx, "p w enter");
        assert!(!f.dialog(cx));
        assert_eq!(
            f.replies(cx),
            [(f.key, PromptAnswer::Accept), (second, secret("pw"))]
        );
    }

    /// Cancel is the default: Enter, Escape, and Enter on "Force" decline; Tab then Space on
    /// "Force" forces.
    #[gpui_kit::test]
    fn force_dialog_defaults_to_cancel(cx: &mut TestAppContext) {
        for keys in ["enter", "escape", "tab enter"] {
            let f = Fixture::new(cx);
            f.force(cx);
            assert!(f.any_dialog(cx), "{keys}");
            f.keys(cx, keys);
            assert_eq!(f.confirm_force(cx), None, "{keys}");
            assert!(!f.any_dialog(cx), "{keys}");
            assert!(f.still_mounted(cx), "{keys}");
        }
        let f = Fixture::new(cx);
        f.force(cx);
        f.keys(cx, "tab");
        f.press(cx, "space");
        assert_eq!(f.confirm_force(cx), None);
        assert!(!f.still_mounted(cx));
    }

    /// Closing the window (the red button ends in `remove_window`) rejects every
    /// queued prompt with its own Key and declines the force confirmation.
    #[gpui_kit::test]
    fn closing_the_window_rejects_pending_prompts(cx: &mut TestAppContext) {
        let f = Fixture::new(cx);
        f.force(cx);
        let second = f.second(cx);
        f.prompt(cx, PromptKind::Password);
        f.prompt_to(cx, second, 2, host_key(None));
        f.window
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        assert!(cx.update(|cx| cx.windows().is_empty()));
        assert!(!f.queued(cx));
        assert_eq!(
            f.replies(cx),
            [
                (f.key, PromptAnswer::Reject),
                (second, PromptAnswer::Reject)
            ]
        );
        assert_eq!(f.confirm_force(cx), None);
        assert!(f.still_mounted(cx));
    }
}
