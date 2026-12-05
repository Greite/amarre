//! The profile form: one input per field, errors under each field as you type, Save and Delete.

use std::path::Path;

use engine::profile::{MountTarget, Profile};
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants};
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::component::form::{Field as FormField, field, v_form};
use gpui_kit::component::input::{Input, InputEvent, InputState, NumberInput};
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme, Disableable, IndexPath, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use rust_i18n::t;
use uuid::Uuid;

use crate::form::{AuthChoice, Draft, Env, Field, MountChoice, path_text};
use crate::supervisor::Status;
use crate::ui::state::AppState;
use crate::ui::window::Save;

/// Drive letters offered on Windows, as "Z:".
type Letters = Vec<SharedString>;

/// Authentication radio order.
const AUTH_AGENT: usize = 0;
const AUTH_KEY: usize = 1;
const AUTH_PASSWORD: usize = 2;

pub struct ProfileForm {
    state: Entity<AppState>,
    /// The saved profile's id, or a fresh id for a new draft, saved under it.
    id: Uuid,
    name: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    remote_path: Entity<InputState>,
    mount_path: Entity<InputState>,
    key_path: Entity<InputState>,
    /// Windows: mount on a drive letter rather than a folder.
    use_drive: bool,
    drive: Option<char>,
    letters: Entity<SelectState<Letters>>,
    auth: usize,
    auto_mount: bool,
    hide_macos_metadata: bool,
    /// Read once: `read_mount_table` runs `/sbin/mount`.
    mount_table: Vec<String>,
    footer: Option<AnyView>,
    /// A picked path that `path_text` refused, until that field changes.
    pick_error: Option<(Field, &'static str)>,
    /// Next to Save until the next change: "Applied at next mount", or a save error (`true`).
    notice: Option<(SharedString, bool)>,
    _subscriptions: Vec<Subscription>,
}

impl ProfileForm {
    /// `id`: a saved profile, or None for a `new_default` draft.
    pub fn new(
        state: Entity<AppState>,
        id: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let profiles = &state.read(cx).config.profiles;
        let taken: Vec<MountTarget> = profiles.iter().map(|p| p.mount_point.clone()).collect();
        let mut pick_error = None;
        let (id, draft) = match id.and_then(|id| profiles.iter().find(|p| p.id == id)) {
            // Err is unreachable for a profile read from config.toml, whose strings are UTF-8.
            Some(p) => (
                p.id,
                Draft::from_profile(p).unwrap_or_else(|key| {
                    pick_error = Some((Field::MountPoint, key));
                    Draft::new_default(&taken)
                }),
            ),
            None => (Uuid::new_v4(), Draft::new_default(&taken)),
        };

        let mut subs = vec![cx.observe(&state, |_, _, cx| cx.notify())];
        let mut input = |value: &str, field: Option<Field>, cx: &mut Context<Self>| {
            let input = cx.new(|cx| InputState::new(window, cx).default_value(value.to_owned()));
            subs.push(cx.subscribe(&input, move |this, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    this.changed(field, cx);
                }
            }));
            input
        };
        let (use_drive, drive, mount_text) = match &draft.mount {
            MountChoice::Path(text) => (false, None, text.as_str()),
            MountChoice::Drive(c) => (true, *c, ""),
        };
        let (auth, key_text) = match &draft.auth {
            AuthChoice::Agent => (AUTH_AGENT, ""),
            AuthChoice::Key(text) => (AUTH_KEY, text.as_str()),
            AuthChoice::Password => (AUTH_PASSWORD, ""),
        };
        let name = input(&draft.name, None, cx);
        let host = input(&draft.host, None, cx);
        let user = input(&draft.user, None, cx);
        let remote_path = input(&draft.remote_path, None, cx);
        let mount_path = input(mount_text, Some(Field::MountPoint), cx);
        let key_path = input(key_text, Some(Field::KeyPath), cx);
        let port = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(draft.port.clone())
                .validate(|text, _| text.chars().all(|c| c.is_ascii_digit()))
                .step(1.)
                .min(1.)
                .max(65535.)
        });
        subs.push(cx.subscribe(&port, |this, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                this.changed(None, cx);
            }
        }));
        let free = free_letters(drive);
        let selected = drive
            .and_then(|c| free.iter().position(|l| l.starts_with(c)))
            .map(IndexPath::new);
        let letters = cx.new(|cx| SelectState::new(free, selected, window, cx));
        subs.push(
            cx.subscribe(&letters, |this, _, e: &SelectEvent<Letters>, cx| {
                let SelectEvent::Confirm(letter) = e;
                this.drive = letter.as_ref().and_then(|l| l.chars().next());
                this.changed(Some(Field::MountPoint), cx);
            }),
        );

        Self {
            state,
            id,
            name,
            host,
            port,
            user,
            remote_path,
            mount_path,
            key_path,
            use_drive,
            drive,
            letters,
            auth,
            auto_mount: draft.auto_mount,
            hide_macos_metadata: draft.hide_macos_metadata,
            mount_table: mount_table(),
            footer: None,
            pick_error,
            notice: None,
            _subscriptions: subs,
        }
    }

    /// The validated draft, or None if it has an error.
    pub fn validated(&self, cx: &App) -> Option<Profile> {
        self.check(cx).ok()
    }

    /// View in the form's footer, next to Save ("Test", Task 13).
    pub fn set_footer(&mut self, footer: AnyView, cx: &mut Context<Self>) {
        self.footer = Some(footer);
        cx.notify();
    }

    fn draft(&self, cx: &App) -> Draft {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        Draft {
            name: text(&self.name),
            host: text(&self.host),
            port: text(&self.port),
            user: text(&self.user),
            remote_path: text(&self.remote_path),
            mount: if self.use_drive {
                MountChoice::Drive(self.drive)
            } else {
                MountChoice::Path(text(&self.mount_path))
            },
            auth: match self.auth {
                AUTH_KEY => AuthChoice::Key(text(&self.key_path)),
                AUTH_PASSWORD => AuthChoice::Password,
                _ => AuthChoice::Agent,
            },
            auto_mount: self.auto_mount,
            hide_macos_metadata: self.hide_macos_metadata,
        }
    }

    fn check(&self, cx: &App) -> Result<Profile, Vec<(Field, &'static str)>> {
        let state = self.state.read(cx);
        self.draft(cx).validate(&Env {
            id: self.id,
            others: &state.config.profiles,
            mount_table: &self.mount_table,
            drive_in_use: &drive_in_use,
            mounted_here: self.mounted(cx),
        })
    }

    fn saved<'a>(&self, cx: &'a App) -> Option<&'a Profile> {
        let id = self.id;
        self.state
            .read(cx)
            .config
            .profiles
            .iter()
            .find(move |p| p.id == id)
    }

    fn mounted(&self, cx: &App) -> bool {
        !matches!(
            self.state.read(cx).status(self.id),
            Status::Unmounted | Status::Failed { .. }
        )
    }

    /// Valid and different from the saved profile.
    fn can_save(&self, cx: &App) -> bool {
        self.validated(cx)
            .is_some_and(|p| self.saved(cx) != Some(&p))
    }

    fn changed(&mut self, field: Option<Field>, cx: &mut Context<Self>) {
        if field.is_some() && self.pick_error.map(|(f, _)| f) == field {
            self.pick_error = None;
        }
        self.notice = None;
        cx.notify();
    }

    fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        if !self.can_save(cx) {
            return;
        }
        let Some(profile) = self.validated(cx) else {
            return;
        };
        let new = self.saved(cx).is_none();
        let mounted = self.mounted(cx);
        match self.state.update(cx, |s, cx| s.save_profile(profile, cx)) {
            Ok(()) => {
                self.notice = mounted.then(|| (t!("form.applied").into(), false));
                if new {
                    let id = self.id;
                    self.state.update(cx, |s, cx| s.select(Some(id), cx));
                }
            }
            Err(e) => {
                tracing::warn!("cannot save profile {}: {e}", self.id);
                self.notice = Some((t!("notify.save_failed").into(), true));
            }
        }
        cx.notify();
    }

    /// Folder (mount point) or file (key) picker; the path goes through `path_text`.
    fn pick(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: field == Field::KeyPath,
            directories: field == Field::MountPoint,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            if let Some(path) = paths.first() {
                let _ = this.update_in(cx, |this, window, cx| this.picked(field, path, window, cx));
            }
        })
        .detach();
    }

    fn picked(&mut self, field: Field, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        match path_text(path) {
            Ok(text) => {
                let input = if field == Field::KeyPath {
                    &self.key_path
                } else {
                    &self.mount_path
                };
                // `set_value` emits no Change.
                input.update(cx, |s, cx| s.set_value(text, window, cx));
                self.changed(Some(field), cx);
            }
            Err(key) => {
                self.pick_error = Some((field, key));
                cx.notify();
            }
        }
    }

    fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.saved(cx).map(|p| p.name.clone()) else {
            return;
        };
        let (state, id) = (self.state.clone(), self.id);
        window.open_alert_dialog(cx, move |alert, _, _| {
            let state = state.clone();
            alert
                .title(SharedString::from(t!("form.delete_title", name = name)))
                .description(SharedString::from(t!("form.delete_body")))
                .ok_text(t!("form.delete"))
                .ok_variant(ButtonVariant::Danger)
                .cancel_text(t!("form.cancel"))
                .show_cancel(true)
                .entrance(DialogEntrance::None)
                .on_ok(move |_, _, cx| {
                    state.update(cx, |s, cx| s.delete_profile(id, cx));
                    true
                })
        });
    }
}

/// Free letters, plus the profile's own; empty off Windows.
fn free_letters(own: Option<char>) -> Letters {
    ('D'..='Z')
        .rev()
        .filter(|&c| Some(c) == own || !drive_in_use(c))
        .filter(|_| cfg!(windows))
        .map(|c| format!("{c}:").into())
        .collect()
}

fn drive_in_use(letter: char) -> bool {
    #[cfg(windows)]
    {
        engine::mount::winfsp::check_drive_free(letter).is_err()
    }
    #[cfg(not(windows))]
    {
        let _ = letter;
        false
    }
}

/// macOS: the targets of `/sbin/mount`, non-UTF-8 ones skipped; empty elsewhere.
fn mount_table() -> Vec<String> {
    #[cfg(target_os = "macos")]
    match engine::mount::read_mount_table() {
        Ok(table) => table
            .iter()
            .filter_map(|e| path_text(&e.target).ok())
            .collect(),
        Err(e) => {
            tracing::warn!("cannot read the mount table: {e}");
            Vec::new()
        }
    }
    #[cfg(not(target_os = "macos"))]
    Vec::new()
}

/// A translated label.
fn tr(key: &str) -> SharedString {
    t!(key).into_owned().into()
}

/// A labelled form field, with its error under the control.
fn row(
    label: &str,
    control: impl IntoElement,
    error: Option<&'static str>,
    danger: Hsla,
) -> FormField {
    field()
        .label(t!(label).into_owned())
        .child(control)
        .when_some(error, |this, key| {
            this.child(
                div()
                    .text_xs()
                    .text_color(danger)
                    .child(t!(key).into_owned()),
            )
        })
}

impl Render for ProfileForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = window;
        let errors = self.check(cx).err().unwrap_or_default();
        let error = |f: Field| {
            errors
                .iter()
                .chain(&self.pick_error)
                .find(|(e, _)| *e == f)
                .map(|(_, key)| *key)
        };
        let (danger, muted) = (cx.theme().danger, cx.theme().muted_foreground);
        let can_save = self.can_save(cx);
        let saved = self.saved(cx).is_some();
        let picker =
            |id: &'static str, input: &Entity<InputState>, field: Field, cx: &mut Context<Self>| {
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(input)))
                    .child(Button::new(id).label(t!("form.choose")).on_click(
                        cx.listener(move |this, _, window, cx| this.pick(field, window, cx)),
                    ))
            };
        let folder = picker("pick-mount", &self.mount_path, Field::MountPoint, cx);
        let mount = if cfg!(windows) {
            v_flex()
                .gap_2()
                .child(
                    RadioGroup::horizontal("mount-kind")
                        .selected_index(Some(if self.use_drive { 0 } else { 1 }))
                        .child(Radio::new("mount-drive").label(tr("form.mount_drive")))
                        .child(Radio::new("mount-folder").label(tr("form.mount_folder")))
                        .on_click(cx.listener(|this, ix: &usize, _, cx| {
                            this.use_drive = *ix == 0;
                            this.changed(Some(Field::MountPoint), cx);
                        })),
                )
                .map(|this| {
                    if self.use_drive {
                        this.child(
                            Select::new(&self.letters)
                                .placeholder(t!("form.drive_placeholder"))
                                .search_placeholder(t!("form.search")),
                        )
                    } else {
                        this.child(folder)
                    }
                })
                .into_any_element()
        } else {
            folder.into_any_element()
        };
        let key = picker("pick-key", &self.key_path, Field::KeyPath, cx);

        let form = v_form()
            .child(row(
                "form.name",
                Input::new(&self.name),
                error(Field::Name),
                danger,
            ))
            .child(row(
                "form.host",
                Input::new(&self.host),
                error(Field::Host),
                danger,
            ))
            .child(row(
                "form.port",
                NumberInput::new(&self.port),
                error(Field::Port),
                danger,
            ))
            .child(row(
                "form.user",
                Input::new(&self.user),
                error(Field::User),
                danger,
            ))
            .child(row(
                "form.remote_path",
                Input::new(&self.remote_path),
                error(Field::RemotePath),
                danger,
            ))
            .child(row(
                "form.mount_point",
                mount,
                error(Field::MountPoint),
                danger,
            ))
            .child(row(
                "form.auth",
                RadioGroup::horizontal("auth")
                    .selected_index(Some(self.auth))
                    .child(Radio::new("auth-agent").label(tr("form.auth_agent")))
                    .child(Radio::new("auth-key").label(tr("form.auth_key")))
                    .child(Radio::new("auth-password").label(tr("form.auth_password")))
                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                        this.auth = *ix;
                        this.changed(None, cx);
                    })),
                None,
                danger,
            ))
            .when(self.auth == AUTH_KEY, |this| {
                this.child(row("form.key_path", key, error(Field::KeyPath), danger))
            })
            .child(
                field().child(
                    Switch::new("auto-mount")
                        .checked(self.auto_mount)
                        .label(tr("form.auto_mount"))
                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                            this.auto_mount = *on;
                            this.changed(None, cx);
                        })),
                ),
            )
            .child(
                field()
                    .child(
                        Switch::new("hide-macos")
                            .checked(self.hide_macos_metadata)
                            .label(tr("form.hide_macos"))
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                this.hide_macos_metadata = *on;
                                this.changed(None, cx);
                            })),
                    )
                    .description(t!("form.hide_macos_description").into_owned()),
            );

        let footer =
            h_flex()
                .gap_2()
                .items_center()
                .when(saved, |this| {
                    this.child(Button::new("delete").label(t!("form.delete")).on_click(
                        cx.listener(|this, _, window, cx| this.confirm_delete(window, cx)),
                    ))
                })
                .child(div().flex_1())
                .when_some(self.notice.clone(), |this, (text, is_error)| {
                    this.child(
                        div()
                            .text_sm()
                            .text_color(if is_error { danger } else { muted })
                            .child(text),
                    )
                })
                .when_some(self.footer.clone(), |this, footer| this.child(footer))
                .child(
                    Button::new("save")
                        .primary()
                        .label(t!("form.save"))
                        .disabled(!can_save)
                        .on_click(cx.listener(|this, _, window, cx| this.save(&Save, window, cx))),
                );

        // Save stays in view: only the fields scroll.
        v_flex()
            .size_full()
            .on_action(cx.listener(Self::save))
            .child(
                div()
                    .id("profile-form")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_4()
                    .child(form),
            )
            .child(div().p_4().child(footer))
    }
}

#[cfg(test)]
mod tests {
    use engine::profile::{Auth, MountTarget, Profile};
    use gpui_kit::{
        AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render,
        Styled, TestAppContext, Window, WindowOptions, div,
    };
    use uuid::Uuid;

    use super::ProfileForm;
    use crate::config::{self, Config};
    use crate::ui::state::AppState;
    use crate::ui::window::{CONTEXT, bind_keys, shortcut};
    use crate::vault;

    /// The main window's key context around the form, as in `MainWindow`.
    struct Host(Entity<ProfileForm>);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().key_context(CONTEXT).size_full().child(self.0.clone())
        }
    }

    #[gpui_kit::test]
    fn save_enabled_only_when_dirty(cx: &mut TestAppContext) {
        vault::use_mock();
        let dir = tempfile::tempdir().unwrap();
        let mount = dir.path().join("m");
        let profile = Profile {
            id: Uuid::new_v4(),
            name: "a".into(),
            host: "a.example".into(),
            port: 22,
            user: "u".into(),
            remote_path: "/".into(),
            mount_point: MountTarget::Path(mount),
            auth: Auth::Agent,
            auto_mount: false,
            hide_macos_metadata: false,
        };
        let config = Config {
            profiles: vec![profile.clone()],
            ..Config::default()
        };
        let path = dir.path().join("config.toml");
        let state =
            cx.new(|cx| AppState::new(config, path.clone(), "/nonexistent/amarre".into(), cx));
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
        });
        let (window, form) = cx.update(|cx| {
            let mut form = None;
            let (window, _) = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let f = cx.new(|cx| ProfileForm::new(state.clone(), Some(profile.id), window, cx));
                form = Some(f.clone());
                cx.new(|_| Host(f))
            })
            .unwrap();
            (window, form.unwrap())
        });
        cx.run_until_parked();
        let can_save = |cx: &mut TestAppContext| form.read_with(cx, |f, cx| f.can_save(cx));
        assert!(!can_save(cx));

        window
            .update(cx, |_, window, cx| {
                form.update(cx, |f, cx| f.host.update(cx, |s, cx| s.focus(window, cx)))
            })
            .unwrap();
        cx.simulate_keystrokes(window, "end x");
        cx.run_until_parked();
        assert!(can_save(cx));

        cx.simulate_keystrokes(window, &shortcut("s"));
        cx.run_until_parked();
        let config::Loaded::Existing(saved) = config::load(&path).unwrap() else {
            panic!("config not saved");
        };
        assert_eq!(saved.profiles[0].host, "a.examplex");
        assert!(!can_save(cx));
    }
}
