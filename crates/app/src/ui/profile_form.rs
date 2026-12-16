//! The profile form: one input per field, errors under each field as you type, Save and Delete.

use std::path::Path;

use engine::profile::{MountTarget, Profile};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::ButtonGroup;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::dialog::{DialogEntrance, DialogFooter};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme, Disableable, IndexPath, Selectable, Sizable, WindowExt, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use rust_i18n::t;
use uuid::Uuid;

use crate::form::{AuthChoice, Draft, Env, Field, MountChoice, mount_example, path_text};
use crate::ui::layout;
use crate::ui::state::{AppState, SaveError};
use crate::ui::tr;
use crate::ui::window::Save;

/// Drive letters offered on Windows, as "Z:".
type Letters = Vec<SharedString>;

/// Authentication segment indices.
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
    /// `read_mount_table` runs `/sbin/mount`: read when the form opens and when this profile
    /// goes up or down, never per keystroke.
    mount_table: Vec<String>,
    /// `mounted()` at the last mount-table read.
    was_mounted: bool,
    footer: Option<AnyView>,
    /// A picked path that `path_text` refused, until that field changes.
    pick_error: Option<(Field, &'static str)>,
    /// Next to Save until the next change: "Applied at next mount", or a save error (`true`).
    notice: Option<(SharedString, bool)>,
    /// The fields as last loaded or saved: `dirty` compares the raw fields against it.
    baseline: Draft,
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

        // Its own mount coming or going changes the table: a stale entry would block Save.
        // Once unmounted, "Applied at next mount" no longer means anything; errors stay.
        let mut subs = vec![cx.observe(&state, |this, _, cx| {
            let mounted = this.mounted(cx);
            if mounted != this.was_mounted {
                this.was_mounted = mounted;
                this.mount_table = mount_table();
                if !mounted && matches!(this.notice, Some((_, false))) {
                    this.notice = None;
                }
            }
            cx.notify()
        })];
        let was_mounted = !state.read(cx).is_down(id);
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
            was_mounted,
            footer: None,
            pick_error,
            notice: None,
            baseline: draft,
            _subscriptions: subs,
        }
    }

    /// The validated draft, or None if it has an error.
    pub fn validated(&self, cx: &App) -> Option<Profile> {
        self.check(cx).ok()
    }

    /// Tests: focuses the Name field.
    #[cfg(test)]
    pub(crate) fn focus_name(&self, window: &mut Window, cx: &mut App) {
        self.name.update(cx, |s, cx| s.focus(window, cx));
    }

    /// Tests: the Name field as typed.
    #[cfg(test)]
    pub(crate) fn draft_name(&self, cx: &App) -> String {
        self.name.read(cx).value().to_string()
    }

    /// Tests: sets the Port field.
    #[cfg(test)]
    pub(crate) fn set_port(&self, text: &str, window: &mut Window, cx: &mut App) {
        self.port
            .update(cx, |s, cx| s.set_value(text.to_owned(), window, cx));
    }

    /// The profile's id: the saved one, or the id a new draft is saved and tested under.
    pub fn id(&self) -> Uuid {
        self.id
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
        !self.state.read(cx).is_down(self.id)
    }

    /// Valid and different from the saved profile.
    #[cfg(test)]
    fn can_save(&self, cx: &App) -> bool {
        self.savable(&self.check(cx), cx)
    }

    /// Valid and different from the saved profile: Save is enabled.
    fn savable(&self, checked: &Result<Profile, Vec<(Field, &'static str)>>, cx: &App) -> bool {
        checked.as_ref().is_ok_and(|p| self.saved(cx) != Some(p))
    }

    /// A raw field differs from the profile as loaded or last saved (from a new draft's
    /// defaults), valid or not: leaving it loses the edits.
    pub fn dirty(&self, cx: &App) -> bool {
        self.draft(cx) != self.baseline
    }

    /// The saved name; for a new draft the typed one, or "New Connection" if empty.
    pub fn name(&self, cx: &App) -> String {
        match self.saved(cx) {
            Some(p) => p.name.clone(),
            None => match self.name.read(cx).value().trim() {
                "" => t!("form.new_name").into_owned(),
                typed => typed.to_owned(),
            },
        }
    }

    fn set_auth(&mut self, auth: usize, cx: &mut Context<Self>) {
        self.auth = auth;
        self.changed(None, cx);
    }

    fn set_drive(&mut self, use_drive: bool, cx: &mut Context<Self>) {
        self.use_drive = use_drive;
        self.changed(Some(Field::MountPoint), cx);
    }

    fn changed(&mut self, field: Option<Field>, cx: &mut Context<Self>) {
        if field.is_some() && self.pick_error.map(|(f, _)| f) == field {
            self.pick_error = None;
        }
        self.notice = None;
        cx.notify();
    }

    /// Also dispatched by `MainWindow` when the focus is outside the form.
    pub fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        let checked = self.check(cx);
        if !self.savable(&checked, cx) {
            return;
        }
        let Ok(profile) = checked else {
            return;
        };
        let new = self.saved(cx).is_none();
        let mounted = self.mounted(cx);
        match self.state.update(cx, |s, cx| s.save_profile(profile, cx)) {
            Ok(()) => {
                self.baseline = self.draft(cx);
                self.notice = mounted.then(|| (t!("form.applied").into(), false));
                if new {
                    let id = self.id;
                    self.state.update(cx, |s, cx| s.select(Some(id), cx));
                }
            }
            Err(e) => {
                tracing::warn!("cannot save profile {}: {e:?}", self.id);
                let key = match e {
                    SaveError::Vault(_) => "form.save_vault_failed",
                    SaveError::Write(_) => "form.save_failed",
                };
                self.notice = Some((tr(key), true));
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
        // Custom footer: Enter (Confirm) and Escape only close the dialog; deleting takes a
        // click or Tab then Space on "Delete".
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let state = state.clone();
            alert
                .icon(layout::alert_icon(
                    IconName::TriangleAlert,
                    cx.theme().danger,
                    cx,
                ))
                .title(SharedString::from(t!("form.delete_title", name = name)))
                .description(SharedString::from(t!("form.delete_body")))
                .entrance(DialogEntrance::None)
                .footer(
                    DialogFooter::new()
                        // A plain button: `DialogClose` stretches over the footer's width.
                        .child(
                            Button::new("cancel")
                                .primary()
                                .label(t!("form.cancel"))
                                .debug_selector(|| "delete-cancel".into())
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("delete")
                                .danger()
                                .label(t!("form.delete"))
                                .on_click(move |_, window, cx| {
                                    state.update(cx, |s, cx| s.delete_profile(id, cx));
                                    window.close_dialog(cx);
                                }),
                        ),
                )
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

impl Render for ProfileForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let checked = self.check(cx);
        let can_save = self.savable(&checked, cx);
        let errors = checked.err().unwrap_or_default();
        let errs = |fields: &[Field]| -> Vec<SharedString> {
            fields
                .iter()
                .flat_map(|f| {
                    errors
                        .iter()
                        .chain(&self.pick_error)
                        .filter(move |(e, _)| e == f)
                        .take(1)
                })
                .map(|(_, key)| t!(*key, example = mount_example()).into_owned().into())
                .collect()
        };
        let theme = cx.theme();
        let (danger, muted, warning) = (theme.danger, theme.muted_foreground, theme.warning);
        let mono = theme.mono_font_family.clone();
        // The faulty field gets a danger border.
        let input = |state: &Entity<InputState>, field: Field| {
            Input::new(state).when(!errs(&[field]).is_empty(), |i| i.border_color(danger))
        };
        let saved = self.saved(cx).is_some();
        let picker =
            |id: &'static str, state: &Entity<InputState>, field: Field, cx: &mut Context<Self>| {
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .font_family(mono.clone())
                            .child(input(state, field)),
                    )
                    .child(Button::new(id).label(t!("form.choose")).on_click(
                        cx.listener(move |this, _, window, cx| this.pick(field, window, cx)),
                    ))
            };
        let folder = picker("pick-mount", &self.mount_path, Field::MountPoint, cx);
        let mount = if cfg!(windows) {
            v_flex()
                .gap_2()
                .child(
                    ButtonGroup::new("mount-kind")
                        .outline()
                        .child(
                            Button::new("mount-drive")
                                .label(tr("form.mount_drive"))
                                .selected(self.use_drive)
                                .on_click(cx.listener(|this, _, _, cx| this.set_drive(true, cx))),
                        )
                        .child(
                            Button::new("mount-folder")
                                .label(tr("form.mount_folder"))
                                .selected(!self.use_drive)
                                .on_click(cx.listener(|this, _, _, cx| this.set_drive(false, cx))),
                        ),
                )
                .map(|this| {
                    if self.use_drive {
                        this.child(
                            Select::new(&self.letters)
                                .placeholder(t!("form.drive_placeholder"))
                                .search_placeholder(t!("form.search"))
                                .when(!errs(&[Field::MountPoint]).is_empty(), |s| {
                                    s.border_color(danger)
                                }),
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

        let host = h_flex()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .debug_selector(|| "form-host".into())
                    .child(input(&self.host, Field::Host)),
            )
            .child(div().text_sm().text_color(muted).child(tr("form.port")))
            .child(
                div()
                    .w(px(64.))
                    .flex_none()
                    .debug_selector(|| "form-port".into())
                    .child(input(&self.port, Field::Port)),
            );
        let server = layout::group(
            [
                layout::row(
                    tr("form.name"),
                    input(&self.name, Field::Name),
                    &errs(&[Field::Name]),
                    cx,
                ),
                layout::row(
                    tr("form.host"),
                    host,
                    &errs(&[Field::Host, Field::Port]),
                    cx,
                ),
                layout::row(
                    tr("form.user"),
                    input(&self.user, Field::User),
                    &errs(&[Field::User]),
                    cx,
                ),
                layout::row(
                    tr("form.remote_path"),
                    div()
                        .font_family(mono.clone())
                        .child(input(&self.remote_path, Field::RemotePath)),
                    &errs(&[Field::RemotePath]),
                    cx,
                ),
            ]
            .map(IntoElement::into_any_element),
            cx,
        );

        let method = v_flex()
            .gap_1()
            .child(
                ButtonGroup::new("auth")
                    .outline()
                    .child(
                        Button::new("auth-agent")
                            .label(tr("form.auth_agent"))
                            .selected(self.auth == AUTH_AGENT)
                            .on_click(cx.listener(|this, _, _, cx| this.set_auth(AUTH_AGENT, cx))),
                    )
                    .child(
                        Button::new("auth-key")
                            .label(tr("form.auth_key"))
                            .selected(self.auth == AUTH_KEY)
                            .on_click(cx.listener(|this, _, _, cx| this.set_auth(AUTH_KEY, cx))),
                    )
                    .child(
                        Button::new("auth-password")
                            .label(tr("form.auth_password"))
                            .selected(self.auth == AUTH_PASSWORD)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.set_auth(AUTH_PASSWORD, cx)),
                            ),
                    ),
            )
            .when(self.auth == AUTH_PASSWORD, |this| {
                this.child(
                    div()
                        .debug_selector(|| "auth-hint".into())
                        .text_xs()
                        .text_color(muted)
                        .child(tr("form.password_hint")),
                )
            });
        let mut auth = vec![layout::row(tr("form.method"), method, &[], cx).into_any_element()];
        if self.auth == AUTH_KEY {
            auth.push(
                layout::row(tr("form.key_path"), key, &errs(&[Field::KeyPath]), cx)
                    .into_any_element(),
            );
        }
        let auth = layout::group(auth, cx);

        let mut mounting = vec![
            layout::row(
                tr("form.mount_point"),
                mount,
                &errs(&[Field::MountPoint]),
                cx,
            )
            .into_any_element(),
            layout::toggle_row(
                tr("form.auto_mount"),
                Switch::new("auto-mount")
                    .accessibility_label(tr("form.auto_mount"))
                    .checked(self.auto_mount)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        this.auto_mount = *on;
                        this.changed(None, cx);
                    })),
            )
            .into_any_element(),
        ];
        // The Finder's files only: elsewhere the option is inert (`run.rs`).
        if cfg!(target_os = "macos") {
            let help = tr("form.hide_macos_description");
            // A `Button` tooltip is a single line: this one wraps at the popover's width.
            let tip = help.clone();
            let label = h_flex().gap_1().child(tr("form.hide_macos")).child(
                div()
                    .id("hide-macos-help-tip")
                    .tooltip(move |window, cx| {
                        Tooltip::new(tip.clone()).max_w(px(320.)).build(window, cx)
                    })
                    .child(
                        Popover::new("hide-macos-help-popover")
                            .trigger(
                                Button::new("hide-macos-help")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::CircleQuestionMark)
                                    .accessibility_label(tr("form.hide_macos_help_label")),
                            )
                            .content(move |_, _, _| {
                                div()
                                    .debug_selector(|| "hide-macos-help-text".into())
                                    .max_w(px(320.))
                                    .text_sm()
                                    .child(help.clone())
                            }),
                    ),
            );
            mounting.push(
                v_flex()
                    .child(layout::toggle_row(
                        label,
                        div().debug_selector(|| "hide-macos".into()).child(
                            Switch::new("hide-macos")
                                .accessibility_label(tr("form.hide_macos"))
                                .checked(self.hide_macos_metadata)
                                .on_click(cx.listener(|this, on: &bool, _, cx| {
                                    this.hide_macos_metadata = *on;
                                    this.changed(None, cx);
                                })),
                        ),
                    ))
                    .when(self.hide_macos_metadata, |this| {
                        this.child(
                            div()
                                .debug_selector(|| "hide-macos-warning".into())
                                .px_3()
                                .pb_2()
                                .text_xs()
                                .text_color(warning)
                                .child(tr("form.hide_macos_warning")),
                        )
                    })
                    .into_any_element(),
            );
        }
        let mounting = layout::group(mounting, cx);

        let form = v_flex()
            .gap_1()
            .child(layout::section(tr("form.server"), cx))
            .child(server)
            .child(layout::section(tr("form.auth"), cx).pt_4())
            .child(auth)
            .child(layout::section(tr("form.mount"), cx).pt_4())
            .child(mounting);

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
    use std::path::{Path, PathBuf};

    use engine::profile::{Auth, MountTarget, Profile};
    use engine::worker::protocol::{Event, MountState};
    use gpui_kit::{
        AnyWindowHandle, AppContext, Context, Entity, InteractiveElement, IntoElement,
        KeyDownEvent, KeyUpEvent, Keystroke, ParentElement, Render, Styled, TestAppContext,
        VisualTestContext, Window, WindowOptions, div, px,
    };
    use tempfile::TempDir;
    use uuid::Uuid;

    use super::{AUTH_AGENT, AUTH_KEY, AUTH_PASSWORD, ProfileForm};
    use crate::config::{self, Config};
    use crate::supervisor::{Key, Run, WorkerMsg};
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

    fn profile(mount: PathBuf) -> Profile {
        Profile {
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
        }
    }

    fn app_state(cx: &mut TestAppContext, profile: &Profile, path: &Path) -> Entity<AppState> {
        vault::use_mock();
        let config = Config {
            profiles: vec![profile.clone()],
            ..Config::default()
        };
        let path = path.to_path_buf();
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
        });
        cx.new(|cx| AppState::new(config, path, "/nonexistent/amarre".into(), cx))
    }

    fn open(
        cx: &mut TestAppContext,
        state: &Entity<AppState>,
        id: Uuid,
    ) -> (AnyWindowHandle, Entity<ProfileForm>) {
        let open = cx.update(|cx| {
            let state = state.clone();
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                let f = cx.new(|cx| ProfileForm::new(state, Some(id), window, cx));
                cx.new(|_| Host(f))
            })
        });
        cx.run_until_parked();
        let (window, host) = futures::FutureExt::now_or_never(open).unwrap().unwrap();
        let form = host.read_with(cx, |host, _| host.0.clone());
        (window, form)
    }

    #[gpui_kit::test]
    fn save_enabled_only_when_dirty(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let profile = profile(dir.path().join("m"));
        let path = dir.path().join("config.toml");
        let state = app_state(cx, &profile, &path);
        let (window, form) = open(cx, &state, profile.id);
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

    /// Opened while mounted, the table holds the profile's own mount point; once it is
    /// unmounted, that stale entry must not block the form, and "Applied at next mount" goes.
    #[gpui_kit::test]
    fn own_unmount_refreshes_mount_table(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let mount = dir.path().join("m");
        std::fs::create_dir(&mount).unwrap();
        let profile = profile(mount.clone());
        let state = app_state(cx, &profile, &dir.path().join("config.toml"));
        let key = Key {
            id: profile.id,
            run: Run::Mount,
        };
        let send = |cx: &mut TestAppContext, state_: MountState| {
            state.update(cx, |s, cx| {
                s.handle(key, WorkerMsg::Event(Event::State { state: state_ }), cx)
            })
        };
        state.update(cx, |s, _| {
            s.supervisor().fake_start(Run::Mount, &profile, false)
        });
        send(
            cx,
            MountState::Mounted {
                path: mount.to_string_lossy().into_owned(),
                read_only: false,
            },
        );
        let (_, form) = open(cx, &state, profile.id);
        let own = mount.canonicalize().unwrap().to_string_lossy().into_owned();
        form.update(cx, |f, _| f.mount_table = vec![own]);
        let valid = |cx: &mut TestAppContext| form.read_with(cx, |f, cx| f.validated(cx).is_some());
        assert!(valid(cx));
        form.update(cx, |f, _| f.notice = Some(("applied".into(), false)));

        send(cx, MountState::Unmounted);
        cx.run_until_parked();
        assert!(valid(cx));
        assert_eq!(form.read_with(cx, |f, _| f.notice.clone()), None);
    }

    /// Enter in the delete confirmation cancels: only an explicit activation of "Delete" deletes.
    #[gpui_kit::test]
    fn delete_dialog_enter_keeps_profile(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let profile = profile(dir.path().join("m"));
        let state = app_state(cx, &profile, &dir.path().join("config.toml"));
        let (window, form) = open(cx, &state, profile.id);
        let count = |cx: &mut TestAppContext| state.read_with(cx, |s, _| s.config.profiles.len());
        let confirm = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    form.update(cx, |f, cx| f.confirm_delete(window, cx))
                })
                .unwrap();
            cx.run_until_parked();
            // The dialog focuses its first button on draw.
            for _ in 0..2 {
                window
                    .update(cx, |_, window, cx| window.draw(cx).clear(cx))
                    .unwrap();
            }
        };
        confirm(cx);
        {
            let mut vcx = VisualTestContext::from_window(window, cx);
            let dialog = vcx.debug_bounds("dialog-0").expect("dialog");
            let cancel = vcx.debug_bounds("delete-cancel").expect("cancel");
            assert!(cancel.size.width < dialog.size.width / 2.);
        }
        cx.simulate_keystrokes(window, "enter");
        cx.run_until_parked();
        assert_eq!(count(cx), 1);

        // Focus opens on Cancel; Tab reaches "Delete", Space (down then up) activates it.
        confirm(cx);
        cx.simulate_keystrokes(window, "tab");
        let mut vcx = VisualTestContext::from_window(window, cx);
        let space = Keystroke::parse("space").unwrap();
        vcx.simulate_event(KeyDownEvent {
            keystroke: space.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        vcx.simulate_event(KeyUpEvent { keystroke: space });
        cx.run_until_parked();
        assert_eq!(count(cx), 0);
    }

    /// A drawn window over a fresh form, with its visual context.
    fn drawn(cx: &mut TestAppContext) -> (VisualTestContext, Entity<ProfileForm>, TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let profile = profile(dir.path().join("m"));
        let state = app_state(cx, &profile, &dir.path().join("config.toml"));
        let (window, form) = open(cx, &state, profile.id);
        let mut vcx = VisualTestContext::from_window(window, cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        (vcx, form, dir)
    }

    fn redraw(vcx: &mut VisualTestContext) {
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
    }

    #[gpui_kit::test]
    fn host_and_port_share_a_row(cx: &mut TestAppContext) {
        let (mut vcx, _form, _dir) = drawn(cx);
        let host = vcx.debug_bounds("form-host").unwrap();
        let port = vcx.debug_bounds("form-port").unwrap();
        assert_eq!(host.top(), port.top());
        assert_eq!(port.size.width, px(64.));
    }

    #[gpui_kit::test]
    fn password_hint_only_for_password(cx: &mut TestAppContext) {
        let (mut vcx, form, _dir) = drawn(cx);
        for auth in [AUTH_AGENT, AUTH_KEY, AUTH_PASSWORD] {
            form.update(&mut vcx, |f, cx| {
                f.auth = auth;
                cx.notify()
            });
            redraw(&mut vcx);
            assert_eq!(
                vcx.debug_bounds("auth-hint").is_some(),
                auth == AUTH_PASSWORD
            );
        }
    }

    /// The method changes from the keyboard: Tab to "Key", Space.
    #[gpui_kit::test]
    fn auth_method_changes_from_keyboard(cx: &mut TestAppContext) {
        let (mut vcx, form, _dir) = drawn(cx);
        // Name, Host, Port, User, Remote folder, Agent, then Key.
        vcx.update(|window, cx| form.update(cx, |f, cx| f.focus_name(window, cx)));
        vcx.simulate_keystrokes("tab tab tab tab tab tab");
        let space = Keystroke::parse("space").unwrap();
        vcx.simulate_event(KeyDownEvent {
            keystroke: space.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        vcx.simulate_event(KeyUpEvent { keystroke: space });
        redraw(&mut vcx);
        assert_eq!(form.read_with(&vcx, |f, _| f.auth), AUTH_KEY);
    }

    #[cfg(target_os = "macos")]
    #[gpui_kit::test]
    fn hide_macos_warning_follows_the_switch(cx: &mut TestAppContext) {
        let (mut vcx, _form, _dir) = drawn(cx);
        for shown in [false, true, false] {
            assert_eq!(vcx.debug_bounds("hide-macos-warning").is_some(), shown);
            let switch = vcx.debug_bounds("hide-macos").unwrap();
            vcx.simulate_click(switch.center(), gpui_kit::Modifiers::none());
            redraw(&mut vcx);
        }
    }

    /// The help is reachable without a mouse: Shift-Tab from the switch lands on "?",
    /// whose Space opens the same text.
    #[cfg(target_os = "macos")]
    #[gpui_kit::test]
    fn hide_macos_help_opens_from_keyboard(cx: &mut TestAppContext) {
        let (mut vcx, _form, _dir) = drawn(cx);
        let switch = vcx.debug_bounds("hide-macos").unwrap();
        vcx.simulate_click(switch.center(), gpui_kit::Modifiers::none());
        redraw(&mut vcx);
        assert!(vcx.debug_bounds("hide-macos-help-text").is_none());
        vcx.simulate_keystrokes("shift-tab");
        let space = Keystroke::parse("space").unwrap();
        vcx.simulate_event(KeyDownEvent {
            keystroke: space.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        vcx.simulate_event(KeyUpEvent { keystroke: space });
        redraw(&mut vcx);
        assert!(vcx.debug_bounds("hide-macos-help-text").is_some());
    }
}
