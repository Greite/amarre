//! Modal dialogs for worker prompts (host key, password, passphrase) and the force unmount
//! confirmation, kept in step with the queue in `AppState`.

use std::cell::Cell;
use std::rc::Rc;

use engine::profile::Secret;
use engine::worker::protocol::{PromptAnswer, PromptKind};
use gpui_kit::base::SelectableText;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::{AlertDialog, DialogClose, DialogEntrance, DialogFooter};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme, Icon, IconName, WindowExt, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use rust_i18n::t;
use uuid::Uuid;

use crate::supervisor::Key;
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
pub fn watch(state: &Entity<AppState>, window: &mut Window, cx: &mut App) -> Subscription {
    let shown = Rc::new(Cell::new(None));
    // The window may open on a queued prompt: synced once the Root that holds dialogs exists.
    let (first, first_shown) = (state.clone(), shown.clone());
    window.defer(cx, move |window, cx| sync(&first, &first_shown, window, cx));
    window.observe(state, cx, move |state, window, cx| {
        sync(&state, &shown, window, cx)
    })
}

fn sync(state: &Entity<AppState>, shown: &Cell<Option<Shown>>, window: &mut Window, cx: &mut App) {
    let s = state.read(cx);
    let prompt = s.prompt().cloned();
    let force = s.confirm_force().map(|id| {
        let name = s.config.profiles.iter().find(|p| p.id == id);
        (id, name.map(|p| p.name.clone()).unwrap_or_default())
    });
    let want = match (&prompt, &force) {
        (Some(p), _) => Some(Shown::Prompt(p.key, p.prompt)),
        (None, Some((id, _))) => Some(Shown::Force(*id)),
        (None, None) => None,
    };
    if shown.get() == want {
        return;
    }
    // ponytail: closes the topmost dialog, ours: its modal layer blocks opening another above
    // it. A per-dialog close if a dialog can ever open over a prompt.
    if shown.replace(want).is_some() {
        window.close_dialog(cx);
    }
    match (prompt, force) {
        (Some(p), _) => open_prompt(state, p, window, cx),
        (None, Some((_, name))) => open_force(state, name, window, cx),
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

/// Cancel is the default: Enter (Confirm), Escape and "Cancel" all run `cancel`; `on_danger`
/// runs only on a click, or Tab then Space, on its own button.
fn cautious(
    alert: AlertDialog,
    danger: SharedString,
    cancel: impl Fn(&ClickEvent, &mut Window, &mut App) -> bool + 'static,
    on_danger: impl Fn(&ClickEvent, &mut Window, &mut App) -> bool + 'static,
) -> AlertDialog {
    let cancel = Rc::new(cancel);
    let on_ok = cancel.clone();
    alert
        .entrance(DialogEntrance::None)
        .on_ok(move |e, window, cx| on_ok(e, window, cx))
        .on_cancel(move |e, window, cx| cancel(e, window, cx))
        .footer(
            DialogFooter::new()
                // Dispatches Cancel, hence `on_cancel`.
                .child(DialogClose::new().trigger(|b| b.label(t!("form.cancel"))))
                .child(Button::new("danger").danger().label(danger).on_click(
                    move |e, window, cx| {
                        on_danger(e, window, cx);
                    },
                )),
        )
}

fn open_prompt(state: &Entity<AppState>, p: PendingPrompt, window: &mut Window, cx: &mut App) {
    let state = state.clone();
    match p.kind.clone() {
        PromptKind::HostKey {
            host,
            fingerprint,
            previous: None,
        } => window.open_alert_dialog(cx, move |a, _, cx| {
            a.entrance(DialogEntrance::None)
                .title(SharedString::from(t!(
                    "prompt.host_unknown_title",
                    host = host
                )))
                .description(SharedString::from(t!("prompt.host_unknown_body")))
                .child(body().child(mono(fingerprint.clone().into(), "fingerprint", cx)))
                .ok_text(t!("prompt.trust"))
                .cancel_text(t!("form.cancel"))
                .show_cancel(true)
                .on_ok(reply(&state, &p, accept))
                .on_cancel(reply(&state, &p, reject))
        }),
        PromptKind::HostKey {
            host,
            fingerprint,
            previous: Some(previous),
        } => window.open_alert_dialog(cx, move |a, _, cx| {
            let a = a
                .icon(Icon::new(IconName::TriangleAlert).text_color(cx.theme().warning))
                .title(SharedString::from(t!(
                    "prompt.host_changed_title",
                    host = host
                )))
                .description(SharedString::from(t!("prompt.host_changed_body")))
                .child(
                    body()
                        .child(SharedString::from(t!("prompt.previous_key")))
                        .child(mono(previous.clone().into(), "previous", cx))
                        .child(SharedString::from(t!("prompt.new_key")))
                        .child(mono(fingerprint.clone().into(), "fingerprint", cx)),
                );
            cautious(
                a,
                t!("prompt.replace").into(),
                reply(&state, &p, reject),
                reply(&state, &p, accept),
            )
        }),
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
    window.open_alert_dialog(cx, move |a, _, _| {
        let (submit, clear) = (view.clone(), view.clone());
        a.entrance(DialogEntrance::None)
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
                this.child(
                    Checkbox::new("remember")
                        .label(SharedString::from(t!("prompt.remember")))
                        .checked(self.remember)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.remember = *checked;
                            cx.notify();
                        })),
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
            .icon(Icon::new(IconName::TriangleAlert).text_color(cx.theme().warning))
            .title(SharedString::from(t!("prompt.force_title", name = name)))
            .description(SharedString::from(t!("prompt.force_body", name = name)));
        cautious(a, t!("prompt.force").into(), resolve(false), resolve(true))
    });
}

#[cfg(test)]
mod tests {
    use engine::profile::{Auth, MountTarget, Profile, Secret};
    use engine::worker::protocol::{Event, PromptAnswer, PromptKind};
    use gpui_kit::{
        AnyWindowHandle, AppContext, Entity, KeyDownEvent, KeyUpEvent, Keystroke, TestAppContext,
        VisualTestContext,
    };
    use tempfile::TempDir;
    use uuid::Uuid;

    use crate::config::Config;
    use crate::supervisor::{Key, Run, WorkerMsg};
    use crate::ui::state::AppState;
    use crate::ui::window::{bind_keys, open_main_window};
    use crate::vault;

    struct Fixture {
        state: Entity<AppState>,
        window: AnyWindowHandle,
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
            let window = cx.update(|cx| cx.windows()[0]);
            cx.run_until_parked();
            let key = Key {
                id: profile.id,
                run: Run::Mount,
            };
            Self {
                state,
                window,
                key,
                _dir: dir,
            }
        }

        fn send(&self, cx: &mut TestAppContext, msg: WorkerMsg) {
            let key = self.key;
            self.state.update(cx, |s, cx| s.handle(key, msg, cx));
            cx.run_until_parked();
        }

        fn prompt(&self, cx: &mut TestAppContext, kind: PromptKind) {
            self.send(cx, WorkerMsg::Event(Event::Prompt { id: 1, kind }));
        }

        fn dialog(&self, cx: &mut TestAppContext) -> bool {
            let mut vcx = VisualTestContext::from_window(self.window, cx);
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.debug_bounds("prompt-dialog").is_some()
        }

        fn keys(&self, cx: &mut TestAppContext, keys: &str) {
            cx.simulate_keystrokes(self.window, keys);
            cx.run_until_parked();
        }

        /// Down then up: a focused button or checkbox activates on the key release.
        fn press(&self, cx: &mut TestAppContext, key: &str) {
            let mut vcx = VisualTestContext::from_window(self.window, cx);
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

        fn queued(&self, cx: &mut TestAppContext) -> bool {
            self.state.read_with(cx, |s, _| s.prompt().is_some())
        }

        fn last_reply(&self, cx: &mut TestAppContext) -> Option<(PromptAnswer, bool)> {
            self.state.update(cx, |s, _| {
                s.supervisor()
                    .last_reply
                    .as_ref()
                    .map(|(_, _, answer, remember)| (answer.clone(), *remember))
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

    #[gpui_kit::test]
    fn prompt_opens_and_closes_dialog(cx: &mut TestAppContext) {
        let f = Fixture::new(cx);
        assert!(!f.dialog(cx));
        f.prompt(cx, host_key(None));
        assert!(f.dialog(cx));
        f.send(cx, WorkerMsg::Exited);
        assert!(!f.dialog(cx));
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

    #[gpui_kit::test]
    fn secret_prompt_sends_remember(cx: &mut TestAppContext) {
        let f = Fixture::new(cx);
        f.prompt(cx, PromptKind::Password);
        f.keys(cx, "p w tab");
        f.press(cx, "space");
        f.keys(cx, "enter");
        assert!(!f.queued(cx));
        let secret = PromptAnswer::Secret {
            value: Secret::new("pw".into()),
        };
        assert_eq!(f.last_reply(cx), Some((secret, true)));
    }
}
