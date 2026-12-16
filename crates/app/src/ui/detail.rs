//! The detail pane: header with the status pill, the profile form with its Test button.

use std::path::Path;
use std::time::Duration;

use engine::profile::{MountTarget, Profile};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Disableable, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use rust_i18n::t;
use uuid::Uuid;

use crate::i18n::error_message;
use crate::import;
use crate::supervisor::Status;
use crate::ui::profile_form::ProfileForm;
use crate::ui::prompts;
use crate::ui::state::{AppState, TestState};
use crate::ui::status::{Shape, TINT, TINT_BORDER, shape_element, status_view, tone};
use crate::ui::window::{CONTEXT, OpenInFiles, Save};
use crate::ui::{brand, import_dialog};

/// The mount time is checked this often and redrawn when its text changes.
const MOUNT_TIME_TICK: Duration = Duration::from_secs(1);

/// "42 s", "5 min", "2 h 05", "3 d" ("3 j" in French).
pub fn format_duration(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..60 => t!("detail.seconds", n = s),
        60..3600 => t!("detail.minutes", n = s / 60),
        3600..86_400 => t!(
            "detail.hours",
            h = s / 3600,
            m = format!("{:02}", s % 3600 / 60)
        ),
        _ => t!("detail.days", n = s / 86_400),
    }
    .into_owned()
}

/// The selected profile (`AppState::selected`), or a new draft.
pub struct Detail {
    state: Entity<AppState>,
    pane: Option<Pane>,
    /// Selection the form was built for: a new draft stays until the selection changes.
    shown: Option<Uuid>,
    /// Hosts of ~/.ssh/config offered by the empty screen; 0 while profiles exist.
    importable: usize,
    _selection: Subscription,
    _refresh: Task<()>,
}

/// The form, its Test button, and a redraw of the test result on each draft change.
struct Pane {
    form: Entity<ProfileForm>,
    test: Entity<TestButton>,
    _changed: Subscription,
}

impl Detail {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let selection = cx.observe_in(&state, window, |this, state, window, cx| {
            if let Some((id, ask)) = state.update(cx, |s, _| s.take_show_request())
                && (ask || !this.dirty(cx))
            {
                this.request_show(Some(id), window, cx);
            }
            let selected = state.read(cx).selected();
            if selected != this.shown {
                this.shown = selected;
                this.pane = selected.map(|id| this.new_pane(Some(id), window, cx));
            }
            this.importable = importable(state.read(cx));
            cx.notify();
        });
        let refresh = cx.spawn(async move |this, cx| {
            // The text last seen, not a tick count: a redraw follows each visible change,
            // whatever the phase of the ticks against the mount time.
            let mut shown_time = None;
            loop {
                cx.background_executor().timer(MOUNT_TIME_TICK).await;
                let Ok(time) = this.update(cx, |this, cx| {
                    let time = this.mount_time(cx);
                    if time != shown_time {
                        cx.notify();
                    }
                    time
                }) else {
                    break;
                };
                shown_time = time;
            }
        });
        let shown = state.read(cx).selected();
        let mut this = Self {
            importable: importable(state.read(cx)),
            state,
            pane: None,
            shown,
            _selection: selection,
            _refresh: refresh,
        };
        this.pane = shown.map(|id| this.new_pane(Some(id), window, cx));
        this
    }

    /// The shown profile's mount time as displayed, if it is mounted.
    fn mount_time(&self, cx: &App) -> Option<String> {
        match self.state.read(cx).status(self.shown?) {
            Status::Mounted { since, .. } => Some(format_duration(since.elapsed())),
            _ => None,
        }
    }

    /// Shows `target` (None: a new draft). With unsaved edits, the discard dialog asks first:
    /// Cancel keeps the selection and the draft. The sidebar, ⌘N and notifications go through it.
    pub fn request_show(
        &mut self,
        target: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if target.is_some() && target == self.shown {
            return;
        }
        if !self.dirty(cx) {
            return self.show(target, window, cx);
        }
        // Never over another dialog (a worker prompt): `prompts::sync` closes the topmost one.
        if window.has_active_dialog(cx) {
            return;
        }
        let form = self.pane.as_ref().unwrap().form.clone();
        let name = form.read(cx).name(cx);
        let this = cx.entity().downgrade();
        let discard = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |d, cx| d.show(target, window, cx));
        };
        prompts::open_discard(name, discard, window, cx);
    }

    fn dirty(&self, cx: &App) -> bool {
        self.pane
            .as_ref()
            .is_some_and(|p| p.form.read(cx).dirty(cx))
    }

    /// A profile deleted meanwhile (while the dialog was open) is not selected.
    fn show(&mut self, target: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            Some(id) => self.state.update(cx, |s, cx| {
                if s.config.profiles.iter().any(|p| p.id == id) {
                    s.select(Some(id), cx)
                }
            }),
            None => self.new_draft(window, cx),
        }
    }

    /// Shows a new draft. The selection is cleared: picking any profile, the one that was
    /// selected included, leaves the draft (through `request_show`).
    fn new_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shown = None;
        self.state.update(cx, |s, cx| s.select(None, cx));
        self.pane = Some(self.new_pane(None, window, cx));
        cx.notify();
    }

    /// `MainWindow` forwards ⌘S when the focus is outside the form.
    pub fn save(&mut self, action: &Save, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = &self.pane {
            pane.form.update(cx, |f, cx| f.save(action, window, cx));
        }
    }

    /// ⌘O: the mounted folder in the Finder or the Explorer.
    pub fn open(&mut self, cx: &mut Context<Self>) {
        if let Some(Status::Mounted { path, .. }) =
            self.shown.map(|id| self.state.read(cx).status(id))
        {
            cx.open_with_system(Path::new(&path));
        }
    }

    /// `id`: a saved profile; None: a new draft. Its footer gets the Test button.
    fn new_pane(&self, id: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) -> Pane {
        let state = self.state.clone();
        let form = cx.new(|cx| ProfileForm::new(state.clone(), id, window, cx));
        let test = cx.new(|cx| TestButton {
            _observe: cx.observe(&state, |_, _, cx| cx.notify()),
            state,
            form: form.downgrade(),
            tested: None,
        });
        form.update(cx, |f, cx| f.set_footer(test.clone().into(), cx));
        Pane {
            _changed: cx.observe(&form, |_, _, cx| cx.notify()),
            form,
            test,
        }
    }

    /// The status pill: shape, text and, while mounted, the mount time; tinted by its tone.
    fn pill(&self, status: &Status, cx: &App) -> Div {
        let (shape, text) = status_view(status);
        let theme = cx.theme();
        let text = match status {
            Status::Mounted { since, .. } => {
                format!("{text} · {}", format_duration(since.elapsed()))
            }
            Status::Failed { .. } => t!("status.failed_short").into_owned(),
            _ => text,
        };
        let (bg, border) = match tone(shape, cx) {
            Some(tone) => (
                theme.background.blend(tone.opacity(TINT)),
                tone.opacity(TINT_BORDER),
            ),
            None => (theme.group_box, theme.border),
        };
        h_flex()
            .debug_selector(|| "detail-pill".into())
            .min_w_0()
            .max_w_full()
            .gap_1p5()
            .px_2()
            .py_0p5()
            .rounded_full()
            .bg(bg)
            .border_1()
            .border_color(border)
            .child(shape_element(shape, cx))
            .child(div().min_w_0().child(text))
    }

    /// Name, status pill and actions, wrapping on a narrow window; the route below; the
    /// failure cause under it.
    fn header(&self, p: &Profile, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.state.read(cx).status(p.id);
        let mount_point = match (&p.mount_point, &status) {
            // "Z:" mounted or not: the worker reports "Z:\".
            (MountTarget::Drive(c), _) => format!("{c}:"),
            (MountTarget::Path(_), Status::Mounted { path, .. }) => path.clone(),
            (MountTarget::Path(path), _) => path.display().to_string(),
        };
        let (label, error) = match &status {
            Status::Unmounted => ("detail.mount", None),
            Status::Failed { error } => ("detail.retry", Some(error_message(*error))),
            _ => ("detail.unmount", None),
        };
        let mounted = matches!(status, Status::Mounted { .. });
        let unmounting = status == Status::Unmounting;
        let id = p.id;
        let theme = cx.theme();
        let open = t!(if cfg!(windows) {
            "detail.open_explorer"
        } else {
            "detail.open_finder"
        })
        .into_owned();
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .debug_selector(|| "detail-name".into())
                            .min_w_0()
                            .max_w_full()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(p.name.clone()),
                    )
                    .child(self.pill(&status, cx))
                    // One group, pushed right: on a narrow window both actions wrap together.
                    .child(
                        h_flex()
                            .ml_auto()
                            .gap_2()
                            .when(mounted, |this| {
                                this.child(
                                    Button::new("open")
                                        .debug_selector(|| "detail-open".into())
                                        .ghost()
                                        .icon(IconName::FolderOpen)
                                        .accessibility_label(open.clone())
                                        .tooltip_with_action(open, &OpenInFiles, Some(CONTEXT))
                                        .on_click(cx.listener(|this, _, _, cx| this.open(cx))),
                                )
                            })
                            .child(
                                Button::new("toggle")
                                    .debug_selector(|| "detail-toggle".into())
                                    .primary()
                                    .label(t!(label))
                                    .disabled(unmounting)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.state.update(cx, |s, cx| s.toggle(id, cx))
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(format!(
                        "{}@{}:{} → {}",
                        p.user, p.host, p.remote_path, mount_point
                    )),
            )
            .when_some(error, |this, error| {
                this.child(
                    div()
                        .debug_selector(|| "detail-cause".into())
                        .text_sm()
                        .text_color(theme.danger)
                        .child(error),
                )
            })
    }

    /// Under the form: the spinner while the test runs, then its result, shown only while the
    /// draft still equals the tested profile.
    fn test_result(&self, pane: &Pane, cx: &App) -> Option<AnyElement> {
        let theme = cx.theme();
        let state = match self.state.read(cx).test_state(pane.form.read(cx).id())? {
            TestState::Running => None,
            TestState::Done(result) => Some(result),
        };
        let line = match state {
            None => h_flex()
                .gap_2()
                .items_center()
                .child(shape_element(Shape::Spinner, cx))
                .child(t!("detail.testing").into_owned()),
            Some(_) if pane.test.read(cx).tested != pane.form.read(cx).validated(cx) => {
                return None;
            }
            Some(Ok(())) => h_flex()
                .text_color(theme.success)
                .child(t!("detail.test_ok").into_owned()),
            Some(Err(e)) => h_flex().text_color(theme.danger).child(error_message(*e)),
        };
        Some(line.px_4().pb_4().text_sm().into_any_element())
    }
}

/// Hosts of ~/.ssh/config to offer while there is no profile, else 0.
// ponytail: re-read on every notify while empty; cache if a huge or network-mounted config
// ever stutters.
fn importable(state: &AppState) -> usize {
    if state.config.profiles.is_empty() {
        import::read_hosts().len()
    } else {
        0
    }
}

impl Detail {
    /// No profile and no draft: logo, title, one line, New Connection and Import.
    fn empty_screen(&self, cx: &mut Context<Self>) -> AnyElement {
        let subtitle = if cfg!(windows) {
            t!("empty.subtitle_pc")
        } else {
            t!("empty.subtitle_mac")
        };
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .p_4()
            .child(brand::app_icon(px(96.)).debug_selector(|| "empty-icon".into()))
            .child(
                div()
                    .text_center()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t!("sidebar.empty")),
            )
            .child(
                div()
                    .text_center()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(subtitle),
            )
            .child(
                Button::new("empty-new")
                    .primary()
                    .label(t!("sidebar.new"))
                    .icon(IconName::Plus)
                    .debug_selector(|| "empty-new".into())
                    .on_click(
                        cx.listener(|this, _, window, cx| this.request_show(None, window, cx)),
                    ),
            )
            .when(self.importable > 0, |this| {
                let label = match self.importable {
                    1 => t!("sidebar.import_one"),
                    n => t!("sidebar.import_many", count = n),
                };
                this.child(
                    Button::new("empty-import")
                        .ghost()
                        .label(label)
                        .tooltip(t!("import.title"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            import_dialog::open(&this.state, window, cx)
                        })),
                )
            })
            .into_any_element()
    }
}

impl Render for Detail {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pane.is_none() && self.state.read(cx).config.profiles.is_empty() {
            return self.empty_screen(cx);
        }
        let saved = self.shown.and_then(|id| {
            self.state
                .read(cx)
                .config
                .profiles
                .iter()
                .find(|p| p.id == id)
                .cloned()
        });
        let result = self.pane.as_ref().and_then(|p| self.test_result(p, cx));
        v_flex()
            .size_full()
            .when_some(saved, |this, p| {
                this.child(v_flex().gap_3().p_4().pb_0().child(self.header(&p, cx)))
            })
            .when_some(self.pane.as_ref(), |this, pane| {
                this.child(div().flex_1().min_h_0().child(pane.form.clone()))
            })
            .children(result)
            .into_any_element()
    }
}

/// "Test", next to Save: tests the form's validated draft.
struct TestButton {
    state: Entity<AppState>,
    /// Weak: the form holds this view.
    form: WeakEntity<ProfileForm>,
    /// The profile last sent to `AppState::test`: its result shows only while the draft
    /// still validates to it.
    tested: Option<Profile>,
    _observe: Subscription,
}

impl TestButton {
    fn validated(&self, cx: &App) -> Option<Profile> {
        self.form.upgrade()?.read(cx).validated(cx)
    }

    fn test(&mut self, cx: &mut Context<Self>) {
        if let Some(profile) = self.validated(cx) {
            self.tested = Some(profile.clone());
            self.state.update(cx, |s, cx| s.test(profile, cx));
        }
    }
}

impl Render for TestButton {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = self.validated(cx).map(|p| p.id);
        // A second start of the same Key would fail.
        let running = id.is_some_and(|id| {
            matches!(self.state.read(cx).test_state(id), Some(TestState::Running))
        });
        Button::new("test")
            .label(t!("detail.test"))
            .disabled(id.is_none() || running)
            .on_click(cx.listener(|this, _, _, cx| this.test(cx)))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use engine::error::ErrorKind;
    use engine::profile::{Auth, MountTarget, Profile};
    use gpui_kit::component::WindowExt;
    use gpui_kit::{
        AnyWindowHandle, AppContext, Entity, KeyDownEvent, KeyUpEvent, Keystroke, TestAppContext,
        VisualTestContext, WindowOptions, px, size,
    };
    use uuid::Uuid;

    use super::{Detail, MOUNT_TIME_TICK, format_duration};
    use crate::config::{Config, Language};
    use crate::i18n::{apply, locale_lock};
    use crate::supervisor::Status;
    use crate::ui::profile_form::ProfileForm;
    use crate::ui::state::AppState;
    use crate::ui::window::bind_keys;

    /// Two saved profiles, the first selected, and a window holding only the Detail.
    fn open(
        cx: &mut TestAppContext,
        dir: &std::path::Path,
    ) -> (Profile, Entity<AppState>, AnyWindowHandle, Entity<Detail>) {
        let profile = Profile {
            id: Uuid::new_v4(),
            name: "a".into(),
            host: "a.example".into(),
            port: 22,
            user: "u".into(),
            remote_path: "/".into(),
            mount_point: MountTarget::Path(dir.join("m")),
            auth: Auth::Agent,
            auto_mount: false,
            hide_macos_metadata: false,
        };
        let config = Config {
            profiles: vec![
                profile.clone(),
                Profile {
                    id: Uuid::new_v4(),
                    name: "b".into(),
                    mount_point: MountTarget::Path(dir.join("n")),
                    ..profile.clone()
                },
            ],
            ..Config::default()
        };
        let path = dir.join("config.toml");
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
            cx.set_reduce_motion(true);
        });
        let state = cx.new(|cx| AppState::new(config, path, "/nonexistent/amarre".into(), cx));
        state.update(cx, |s, cx| s.select(Some(profile.id), cx));
        let open = cx.update(|cx| {
            let state = state.clone();
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Detail::new(state, window, cx))
            })
        });
        cx.run_until_parked();
        let (window, detail) = futures::FutureExt::now_or_never(open).unwrap().unwrap();
        (profile, state, window, detail)
    }

    /// No profile: the empty screen; New Connection replaces it with the draft form.
    #[gpui_kit::test]
    fn empty_screen_actions(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
        });
        let path = dir.path().join("config.toml");
        let state =
            cx.new(|cx| AppState::new(Config::default(), path, "/nonexistent/amarre".into(), cx));
        let open = cx.update(|cx| {
            let state = state.clone();
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Detail::new(state, window, cx))
            })
        });
        cx.run_until_parked();
        let (window, _) = futures::FutureExt::now_or_never(open).unwrap().unwrap();
        let mut vcx = VisualTestContext::from_window(window, cx);
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let new = vcx.debug_bounds("empty-new").expect("empty-new");
        vcx.simulate_click(new.center(), gpui_kit::Modifiers::none());
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(vcx.debug_bounds("empty-new").is_none());
        assert!(vcx.debug_bounds("empty-icon").is_none());
        assert!(vcx.debug_bounds("form-host").is_some());
    }

    #[test]
    fn duration_format() {
        let secs = [0, 59, 60, 3599, 3600, 7500, 90_000];
        let fmt = || secs.map(|s| format_duration(Duration::from_secs(s)));
        let _lock = locale_lock(Language::Fr);
        assert_eq!(
            fmt(),
            ["0 s", "59 s", "1 min", "59 min", "1 h 00", "2 h 05", "1 j"]
        );
        crate::i18n::apply(Language::En);
        assert_eq!(
            fmt(),
            ["0 s", "59 s", "1 min", "59 min", "1 h 00", "2 h 05", "1 d"]
        );
    }

    /// The tick redraws when the shown text changes (here "30 s" → "1 min"), not on a fixed
    /// count of ticks from the view's creation, and not while the text stays the same.
    #[gpui_kit::test]
    fn mount_time_redraws_when_its_text_changes(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (profile, state, _window, detail) = open(cx, dir.path());
        let mounted = |secs| Status::Mounted {
            path: "/tmp/x".into(),
            read_only: false,
            since: Instant::now() - Duration::from_secs(secs),
        };
        let redraws = Rc::new(Cell::new(0));
        let _count = cx.update(|cx| {
            let redraws = redraws.clone();
            cx.observe(&detail, move |_, _| redraws.set(redraws.get() + 1))
        });
        let tick = |cx: &mut TestAppContext| {
            cx.executor().advance_clock(MOUNT_TIME_TICK);
            cx.run_until_parked();
        };
        // Mounted 5 ticks after the view opened, then 30 s → 60 s between two ticks.
        for _ in 0..5 {
            tick(cx);
        }
        state.update(cx, |s, _| {
            s.supervisor().set_status(profile.id, mounted(30))
        });
        tick(cx);
        state.update(cx, |s, _| {
            s.supervisor().set_status(profile.id, mounted(60))
        });
        redraws.set(0);
        tick(cx);
        assert_eq!(redraws.get(), 1);
        tick(cx);
        assert_eq!(redraws.get(), 1);
    }

    /// With a single profile, selecting it again must leave a ⌘N draft.
    #[gpui_kit::test]
    fn selecting_a_profile_leaves_the_draft(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (profile, state, window, detail) = open(cx, dir.path());
        let shown = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            detail.read_with(cx, |d, cx| d.pane.as_ref().map(|p| p.form.read(cx).id()))
        };
        assert_eq!(shown(cx), Some(profile.id));

        window
            .update(cx, |_, window, cx| {
                detail.update(cx, |d, cx| d.new_draft(window, cx))
            })
            .unwrap();
        let draft = shown(cx);
        assert!(draft.is_some_and(|id| id != profile.id));
        // A status change notifies the state: the draft stays.
        state.update(cx, |_, cx| cx.notify());
        assert_eq!(shown(cx), draft);

        state.update(cx, |s, cx| s.select(Some(profile.id), cx));
        assert_eq!(shown(cx), Some(profile.id));
    }

    /// A test result is for the values tested: editing the draft hides it.
    #[gpui_kit::test]
    fn editing_hides_the_test_result(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        // The worker cannot start ("/nonexistent"): the test ends at once with an error.
        let (_, _, window, detail) = open(cx, dir.path());
        let shown = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            detail.read_with(cx, |d, cx| {
                d.pane.as_ref().and_then(|p| d.test_result(p, cx)).is_some()
            })
        };
        let (test, form) = detail.read_with(cx, |d, _| {
            let p = d.pane.as_ref().unwrap();
            (p.test.clone(), p.form.clone())
        });
        test.update(cx, |t, cx| t.test(cx));
        assert!(shown(cx));

        // Focused directly: the focused-input registry only updates on draw, so a
        // `focus_next` loop ends on whichever tab stop the count lands on.
        cx.update_window(window, |_, window, cx| {
            form.update(cx, |f, cx| f.focus_name(window, cx))
        })
        .unwrap();
        cx.simulate_keystrokes(window, "x");
        assert!(!shown(cx));
    }

    /// The Detail with a profile picked from outside it (sidebar, notification).
    struct Switch {
        state: Entity<AppState>,
        window: AnyWindowHandle,
        detail: Entity<Detail>,
        first: Uuid,
        other: Uuid,
        _dir: tempfile::TempDir,
    }

    impl Switch {
        fn new(cx: &mut TestAppContext) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let (profile, state, window, detail) = open(cx, dir.path());
            let other = state.read_with(cx, |s, _| s.config.profiles[1].id);
            Self {
                state,
                window,
                detail,
                first: profile.id,
                other,
                _dir: dir,
            }
        }

        fn form(&self, cx: &mut TestAppContext) -> Entity<ProfileForm> {
            self.detail
                .read_with(cx, |d, _| d.pane.as_ref().unwrap().form.clone())
        }

        fn shown(&self, cx: &mut TestAppContext) -> Uuid {
            let form = self.form(cx);
            form.read_with(cx, |f, _| f.id())
        }

        fn name(&self, cx: &mut TestAppContext) -> String {
            let form = self.form(cx);
            form.read_with(cx, |f, cx| f.draft_name(cx))
        }

        fn type_in_name(&self, cx: &mut TestAppContext) {
            let form = self.form(cx);
            cx.update_window(self.window, |_, window, cx| {
                form.update(cx, |f, cx| f.focus_name(window, cx))
            })
            .unwrap();
            self.keys(cx, "x");
        }

        fn pick_other(&self, cx: &mut TestAppContext) {
            let other = self.other;
            self.state.update(cx, |s, cx| s.request_show(other, cx));
            cx.run_until_parked();
        }

        fn selected(&self, cx: &mut TestAppContext) -> Option<Uuid> {
            self.state.read_with(cx, |s, _| s.selected())
        }

        fn dialog(&self, cx: &mut TestAppContext) -> bool {
            cx.update_window(self.window, |_, window, cx| window.has_active_dialog(cx))
                .unwrap()
        }

        fn keys(&self, cx: &mut TestAppContext, keys: &str) {
            cx.simulate_keystrokes(self.window, keys);
            cx.run_until_parked();
        }

        /// Down then up: a focused button activates on the key release.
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
    }

    /// Enter on the discard dialog is Cancel: selection and edited draft stay.
    #[gpui_kit::test]
    fn dirty_switch_cancel_keeps_draft(cx: &mut TestAppContext) {
        let f = Switch::new(cx);
        f.type_in_name(cx);
        let edited = f.name(cx);
        f.pick_other(cx);
        assert!(f.dialog(cx));
        f.keys(cx, "enter");
        assert!(!f.dialog(cx));
        assert_eq!(f.selected(cx), Some(f.first));
        assert_eq!(f.shown(cx), f.first);
        assert_eq!(f.name(cx), edited);
    }

    /// "Discard changes" (Tab then Space) shows the target; the edits are gone.
    #[gpui_kit::test]
    fn dirty_switch_discard_selects(cx: &mut TestAppContext) {
        let f = Switch::new(cx);
        f.type_in_name(cx);
        f.pick_other(cx);
        assert!(f.dialog(cx));
        f.keys(cx, "tab");
        f.press(cx, "space");
        assert!(!f.dialog(cx));
        assert_eq!(f.selected(cx), Some(f.other));
        assert_eq!(f.shown(cx), f.other);
        assert_eq!(f.name(cx), "b");
        let form = f.form(cx);
        assert!(!form.read_with(cx, |f, cx| f.dirty(cx)));
    }

    /// An empty port: the field's digits-only filter refuses "abc", even from `set_value`.
    #[gpui_kit::test]
    fn invalid_edit_counts_as_dirty(cx: &mut TestAppContext) {
        let f = Switch::new(cx);
        let form = f.form(cx);
        cx.update_window(f.window, |_, window, cx| {
            form.update(cx, |f, cx| f.set_port("", window, cx))
        })
        .unwrap();
        cx.run_until_parked();
        assert!(form.read_with(cx, |f, cx| f.validated(cx)).is_none());
        f.pick_other(cx);
        assert!(f.dialog(cx));
        assert_eq!(f.selected(cx), Some(f.first));
    }

    /// The filter's first-row pick is dropped, not asked, while the draft is edited.
    #[gpui_kit::test]
    fn dirty_filter_pick_is_dropped(cx: &mut TestAppContext) {
        let f = Switch::new(cx);
        f.type_in_name(cx);
        let other = f.other;
        f.state.update(cx, |s, cx| s.offer_show(other, cx));
        cx.run_until_parked();
        assert!(!f.dialog(cx));
        assert_eq!(f.selected(cx), Some(f.first));
    }

    #[gpui_kit::test]
    fn clean_switch_asks_nothing(cx: &mut TestAppContext) {
        let f = Switch::new(cx);
        f.pick_other(cx);
        assert!(!f.dialog(cx));
        assert_eq!(f.shown(cx), f.other);
    }

    /// At 720 × 480 a long name and status wrap instead of overflowing: the pill drops under
    /// the name, whole.
    #[gpui_kit::test]
    fn header_fits_minimum_window(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (profile, state, window, _) = open(cx, dir.path());
        state.update(cx, |s, cx| {
            s.config.profiles[0].name = "n".repeat(60);
            s.supervisor().set_status(
                profile.id,
                Status::Mounted {
                    path: "/tmp/x".into(),
                    read_only: true,
                    since: Instant::now() - Duration::from_secs(59 * 60),
                },
            );
            cx.notify();
        });
        let mut vcx = VisualTestContext::from_window(window, cx);
        // 720 px window minus the 240 px default sidebar.
        vcx.simulate_resize(size(px(480.), px(480.)));
        let _lock = locale_lock(Language::Fr);
        for language in [Language::Fr, Language::En] {
            apply(language);
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            let width = vcx.update(|window, _| window.viewport_size().width);
            let mut bounds = |s| vcx.debug_bounds(s).expect(s);
            let (pill, name) = (bounds("detail-pill"), bounds("detail-name"));
            for b in [pill, name, bounds("detail-toggle"), bounds("detail-open")] {
                assert!(b.right() <= width, "{language:?} {b:?} {width:?}");
            }
            assert!(pill.top() >= name.bottom(), "{language:?}");
            let (open, toggle) = (bounds("detail-open"), bounds("detail-toggle"));
            assert_eq!(open.center().y, toggle.center().y, "{language:?}");
            assert!(toggle.right() >= width - px(40.), "{language:?} {toggle:?}");
        }
    }

    /// A failure shows its cause under the route and no Open button; mounted, the reverse.
    #[gpui_kit::test]
    fn failed_header_shows_cause_without_open(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (profile, state, window, _) = open(cx, dir.path());
        let mut vcx = VisualTestContext::from_window(window, cx);
        let mut show = |status| {
            state.update(&mut vcx, |s, cx| {
                s.supervisor().set_status(profile.id, status);
                cx.notify();
            });
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            (
                vcx.debug_bounds("detail-open").is_some(),
                vcx.debug_bounds("detail-cause").is_some(),
            )
        };
        assert_eq!(
            show(Status::Failed {
                error: ErrorKind::HostKeyChanged
            }),
            (false, true)
        );
        assert_eq!(
            show(Status::Mounted {
                path: "/tmp/x".into(),
                read_only: false,
                since: Instant::now(),
            }),
            (true, false)
        );
    }
}
