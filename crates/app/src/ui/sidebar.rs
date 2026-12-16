//! The sidebar: filter field, profile list with state shapes, New and Settings buttons.

use engine::profile::Profile;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::list::{List, ListDelegate, ListEvent, ListItem, ListState};
use gpui_kit::component::{ActiveTheme, Icon, IndexPath, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use rust_i18n::t;
use uuid::Uuid;

use crate::supervisor::Status;
use crate::ui::state::AppState;
use crate::ui::status::{shape_element, status_view};
use crate::ui::window::{CONTEXT, LIST_CONTEXT, NewProfile, ToggleMount};

/// Profiles whose name, host or user contains `query`, ignoring case, in config order.
pub fn filter<'a>(profiles: &'a [Profile], query: &str) -> Vec<&'a Profile> {
    let query = query.to_lowercase();
    profiles
        .iter()
        .filter(|p| {
            [&p.name, &p.host, &p.user]
                .iter()
                .any(|field| field.to_lowercase().contains(&query))
        })
        .collect()
}

pub enum SidebarEvent {
    New,
    Settings,
}

/// The list's search field is the sidebar's filter: inside the `List` key context, ↑ ↓ and
/// Enter typed in the field reach the list.
pub struct Sidebar {
    state: Entity<AppState>,
    list: Entity<ListState<ProfileList>>,
    _observe: [Subscription; 2],
}

impl EventEmitter<SidebarEvent> for Sidebar {}

impl Sidebar {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let first = state.read(cx).config.profiles.first().map(|p| p.id);
        if state.read(cx).selected().is_none() && first.is_some() {
            state.update(cx, |s, cx| s.select(first, cx));
        }
        let delegate = ProfileList {
            state: state.clone(),
            query: String::new(),
            ids: Vec::new(),
            keep: false,
            auto: false,
        };
        let list = cx.new(|cx| ListState::new(delegate, window, cx).searchable(true));
        let observe = cx.observe_in(&state, window, |this, _, window, cx| this.sync(window, cx));
        // Escape clears the List's highlight, not the selection: put the highlight back.
        let cancel = cx.subscribe_in(&list, window, |this, _, e: &ListEvent, window, cx| {
            if matches!(e, ListEvent::Cancel) {
                this.sync(window, cx);
            }
        });
        let mut this = Self {
            state,
            list,
            _observe: [observe, cancel],
        };
        this.sync(window, cx);
        this
    }

    /// Focuses the filter field (⌘F).
    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.list.update(cx, |list, cx| list.focus(window, cx));
    }

    /// Profiles, states and selection changed in `AppState`: rows and highlight follow.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.list.update(cx, |list, cx| {
            list.delegate_mut().refresh(cx);
            let ix = list.delegate().selected_ix(cx);
            if list.selected_index() != ix {
                list.set_selected_index(ix, window, cx);
            }
            cx.notify();
        });
        cx.notify();
    }
}

impl Render for Sidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = List::new(&self.list)
            .search_placeholder(t!("sidebar.filter"))
            .flex_1();
        v_flex()
            .key_context(LIST_CONTEXT)
            .on_action(cx.listener(|this, _: &ToggleMount, _, cx| {
                // A filter that hides every row keeps the selection: Enter acts on rows shown.
                if this.list.read(cx).delegate().selected_ix(cx).is_none() {
                    return;
                }
                if let Some(id) = this.state.read(cx).selected() {
                    this.state.update(cx, |s, cx| s.toggle(id, cx));
                }
            }))
            .size_full()
            .text_color(cx.theme().sidebar_foreground)
            .child(body)
            .child(
                h_flex()
                    .p_2()
                    .gap_1()
                    .justify_between()
                    .child(
                        Button::new("sidebar-new")
                            .ghost()
                            // The narrowest sidebar cannot fit "Nouvelle connexion" and the
                            // gear: the label gives way (ellipsis), the gear stays.
                            .flex_shrink(1.)
                            .min_w_0()
                            .label(t!("sidebar.new"))
                            .icon(IconName::Plus)
                            .tooltip_with_action(t!("sidebar.new"), &NewProfile, Some(CONTEXT))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::New))),
                    )
                    .child(
                        Button::new("sidebar-settings")
                            .ghost()
                            .icon(IconName::Settings)
                            .debug_selector(|| "sidebar-settings".into())
                            .accessibility_label(t!("sidebar.settings"))
                            .tooltip(t!("sidebar.settings"))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::Settings))),
                    ),
            )
    }
}

/// State line color: `muted_foreground` moved 15 % toward `foreground` (darker in the light
/// theme, lighter in the dark one), for 4.5:1 over the worst blurred backdrop.
pub(crate) fn secondary_text(cx: &App) -> Hsla {
    let theme = cx.theme();
    theme.muted_foreground.blend(theme.foreground.opacity(0.15))
}

/// Name and state line colors of the selected row, on solid `primary`. The state line at 92 %
/// gives 4.63:1; 90 % falls just short of 4.5:1.
pub(crate) fn selected_text(cx: &App) -> (Hsla, Hsla) {
    let fg = cx.theme().primary_foreground;
    (fg, fg.opacity(0.92))
}

/// Row subtitle: the host and the short state, the state omitted when unmounted. The cause of
/// a failure and read-only stay in the detail header.
fn subtitle(p: &Profile, status: &Status) -> (String, Option<String>) {
    match status {
        Status::Unmounted => (p.host.clone(), None),
        Status::Failed { .. } => (p.host.clone(), Some(t!("status.failed_short").into_owned())),
        Status::Mounted {
            read_only: true, ..
        } => (p.host.clone(), Some(t!("status.mounted").into_owned())),
        _ => (p.host.clone(), Some(status_view(status).1)),
    }
}

pub struct ProfileList {
    state: Entity<AppState>,
    query: String,
    /// Visible profiles, in config order.
    ids: Vec<Uuid>,
    /// Set by every search: the List's own highlight that follows (first row of its stale row
    /// cache, or nothing) must not touch the selection; the search task settles it.
    keep: bool,
    /// Set by the search: its first-row pick must not ask about unsaved edits.
    auto: bool,
}

impl ProfileList {
    fn refresh(&mut self, cx: &App) {
        let profiles = &self.state.read(cx).config.profiles;
        self.ids = filter(profiles, &self.query)
            .into_iter()
            .map(|p| p.id)
            .collect();
    }

    fn selected_ix(&self, cx: &App) -> Option<IndexPath> {
        let id = self.state.read(cx).selected()?;
        let row = self.ids.iter().position(|&i| i == id)?;
        Some(IndexPath::new(row))
    }
}

impl ListDelegate for ProfileList {
    type Item = ListItem;

    fn perform_search(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        self.query = query.to_string();
        self.refresh(cx);
        self.keep = true;
        // After the List's own highlight: the selection if visible, else the first row takes
        // it, else (no rows) it stays, hidden.
        cx.spawn_in(window, async move |list, window| {
            let _ = list.update_in(window, |list, window, cx| {
                let delegate = list.delegate();
                let ix = delegate
                    .selected_ix(cx)
                    .or_else(|| (!delegate.ids.is_empty()).then(|| IndexPath::new(0)));
                list.delegate_mut().auto = true;
                list.set_selected_index(ix, window, cx);
            });
        })
    }

    /// No profile: the detail shows the empty screen, the list stays blank. A filter that
    /// matches nothing shows the library placeholder (the trait default, not callable from here).
    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        if self.state.read(cx).config.profiles.is_empty() {
            return div().into_any_element();
        }
        h_flex()
            .size_full()
            .justify_center()
            .text_color(cx.theme().muted_foreground.opacity(0.6))
            .child(Icon::new(IconName::Inbox).size_12())
            .into_any_element()
    }

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.ids.len()
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let id = *self.ids.get(ix.row)?;
        let state = self.state.read(cx);
        let profile = state.config.profiles.iter().find(|p| p.id == id)?;
        let status = state.status(id);
        let name = profile.name.clone();
        let (host, state_text) = subtitle(profile, &status);
        let shape = status_view(&status).0;
        let selected = self.selected_ix(cx) == Some(ix);
        let theme = cx.theme();
        let (name_color, state_color) = if selected {
            selected_text(cx)
        } else {
            (theme.sidebar_foreground, secondary_text(cx))
        };
        let (tile_bg, tile_border, icon_color, badge_border) = if selected {
            let fg = theme.primary_foreground;
            (fg.opacity(0.18), fg.opacity(0.35), fg, theme.primary)
        } else {
            (
                theme.background,
                theme.border,
                secondary_text(cx),
                theme.border,
            )
        };
        let badge = div()
            .debug_selector(move || format!("sidebar-badge-{}", ix.row))
            .absolute()
            .right(px(-4.))
            .bottom(px(-4.))
            .size(px(16.))
            .rounded_full()
            .bg(theme.background)
            .border_1()
            .border_color(badge_border)
            .flex()
            .items_center()
            .justify_center()
            .child(shape_element(shape, cx));
        let tile = div()
            .debug_selector(move || format!("sidebar-tile-{}", ix.row))
            .relative()
            .flex_none()
            .size(px(30.))
            .rounded(px(8.))
            .bg(tile_bg)
            .border_1()
            .border_color(tile_border)
            .flex()
            .items_center()
            .justify_center()
            .child(
                Icon::new(IconName::Server)
                    .size(px(16.))
                    .text_color(icon_color),
            )
            .child(badge);
        // gpui-component clamps `list_active` to 20 % alpha: the row content fills the item,
        // padding included, and paints solid `primary` over it.
        Some(
            ListItem::new(ix).p_0().child(
                h_flex()
                    .py_1p5()
                    .px_3()
                    .gap_3()
                    .when(selected, |this| this.bg(theme.primary))
                    .child(tile)
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .truncate()
                                    .text_color(name_color)
                                    .child(name),
                            )
                            .child(
                                // One line (the list measures a single row height): the host
                                // ellipsizes, the short state never does.
                                h_flex()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(state_color)
                                    .child(
                                        div()
                                            .debug_selector(move || {
                                                format!("sidebar-host-{}", ix.row)
                                            })
                                            .min_w(px(24.))
                                            .truncate()
                                            .child(host),
                                    )
                                    .when_some(state_text, |this, s| {
                                        this.child(
                                            div()
                                                .debug_selector(move || {
                                                    format!("sidebar-state-{}", ix.row)
                                                })
                                                .flex_shrink_0()
                                                .child(format!("\u{a0}· {s}")),
                                        )
                                    }),
                            ),
                    ),
            ),
        )
    }

    /// Arrows and clicks ask the Detail to show a row (it may ask about unsaved edits); the
    /// selection is never cleared from here (a filter that hides every row keeps it).
    fn set_selected_index(
        &mut self,
        ix: Option<IndexPath>,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) {
        let auto = std::mem::take(&mut self.auto);
        if std::mem::take(&mut self.keep) {
            return;
        }
        let Some(id) = ix.and_then(|ix| self.ids.get(ix.row).copied()) else {
            return;
        };
        self.state.update(cx, |s, cx| {
            if s.selected() != Some(id) {
                if auto {
                    s.offer_show(id, cx)
                } else {
                    s.request_show(id, cx)
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use engine::profile::{Auth, MountTarget, Profile};
    use gpui_kit::component::IndexPath;
    use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext, WindowOptions};
    use uuid::Uuid;

    use gpui_kit::component::ActiveTheme;
    use gpui_kit::{black, white};

    use super::{Sidebar, filter, secondary_text, selected_text, subtitle};
    use crate::config::Language;
    use crate::config::{Config, ThemeChoice};
    use crate::i18n::locale_lock;
    use crate::supervisor::Status;
    use crate::ui::state::{AppEvent, AppState};
    use crate::ui::theme::{contrast, install};
    use crate::ui::window::{SIDEBAR_OPACITY, apply_theme};
    use crate::ui::window::{bind_keys, open_main_window, shortcut};
    use crate::vault;

    /// A window holding the sidebar alone, filter focused, over Work, NAS and Backup.
    struct Fixture {
        state: Entity<AppState>,
        sidebar: Entity<Sidebar>,
        window: AnyWindowHandle,
        events: Rc<RefCell<Vec<AppEvent>>>,
        ids: [Uuid; 3],
        _dir: tempfile::TempDir,
    }

    impl Fixture {
        fn new(cx: &mut TestAppContext) -> Self {
            vault::use_mock();
            let dir = tempfile::tempdir().unwrap();
            let profiles = vec![
                profile("Work", "files.example.com", "alice"),
                profile("NAS", "nas.local", "bob"),
                profile("Backup", "example.org", "ALICE"),
            ];
            let ids = [profiles[0].id, profiles[1].id, profiles[2].id];
            let config = Config {
                profiles,
                ..Config::default()
            };
            let path = dir.path().join("config.toml");
            let state = cx.new(|cx| AppState::new(config, path, "/nonexistent/amarre".into(), cx));
            state.update(cx, |s, _| s.set_ready());
            let events = Rc::new(RefCell::new(Vec::new()));
            let sink = events.clone();
            let open = cx.update(|cx| {
                cx.subscribe(&state, move |_, e: &AppEvent, _| {
                    sink.borrow_mut().push(e.clone())
                })
                .detach();
                gpui_kit::init(cx);
                bind_keys(cx);
                let state = state.clone();
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    cx.new(|cx| Sidebar::new(state, window, cx))
                })
            });
            cx.run_until_parked();
            let (window, sidebar) = futures::FutureExt::now_or_never(open).unwrap().unwrap();
            // No Detail here: show requests select at once, as with a clean draft.
            cx.update(|cx| {
                cx.observe(&state, |state, cx| {
                    if let Some((id, _)) = state.update(cx, |s, _| s.take_show_request()) {
                        state.update(cx, |s, cx| s.select(Some(id), cx));
                    }
                })
                .detach()
            });
            cx.update_window(window, |_, window, cx| {
                sidebar.update(cx, |s, cx| s.focus(window, cx))
            })
            .unwrap();
            cx.run_until_parked();
            Self {
                state,
                sidebar,
                window,
                events,
                ids,
                _dir: dir,
            }
        }

        fn keys(&self, cx: &mut TestAppContext, keys: &str) {
            cx.simulate_keystrokes(self.window, keys);
            cx.run_until_parked();
        }

        fn notified(&self) -> Vec<String> {
            self.events
                .borrow()
                .iter()
                .filter_map(|e| match e {
                    AppEvent::Notify(n) => Some(n.tag.clone()),
                    _ => None,
                })
                .collect()
        }

        fn selected(&self, cx: &mut TestAppContext) -> Option<Uuid> {
            self.state.read_with(cx, |s, _| s.selected())
        }

        /// The List's highlighted row, and the selected profile's visible row.
        fn rows(&self, cx: &mut TestAppContext) -> (Option<IndexPath>, Option<IndexPath>) {
            self.sidebar.read_with(cx, |s, cx| {
                let list = s.list.read(cx);
                (list.selected_index(), list.delegate().selected_ix(cx))
            })
        }
    }

    /// With no profile, the gear still sits on the footer's right edge.
    #[gpui_kit::test]
    fn empty_sidebar_gear_is_right_aligned(cx: &mut TestAppContext) {
        vault::use_mock();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let state =
            cx.new(|cx| AppState::new(Config::default(), path, "/nonexistent/amarre".into(), cx));
        let open = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Sidebar::new(state, window, cx))
            })
        });
        cx.run_until_parked();
        let (window, _) = futures::FutureExt::now_or_never(open).unwrap().unwrap();
        let mut vcx = gpui_kit::VisualTestContext::from_window(window, cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let gear = vcx.debug_bounds("sidebar-settings").expect("gear");
        let width = vcx.update(|window, _| window.viewport_size().width);
        assert!(
            gear.right() > width - gpui_kit::px(20.),
            "{gear:?} in {width:?}"
        );
    }

    /// At the narrowest sidebar, in French, the gear stays inside the footer.
    #[gpui_kit::test]
    fn narrow_sidebar_keeps_the_gear(cx: &mut TestAppContext) {
        vault::use_mock();
        let _lock = locale_lock(Language::Fr);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let state =
            cx.new(|cx| AppState::new(Config::default(), path, "/nonexistent/amarre".into(), cx));
        let open = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Sidebar::new(state, window, cx))
            })
        });
        cx.run_until_parked();
        let (window, _) = futures::FutureExt::now_or_never(open).unwrap().unwrap();
        let mut vcx = gpui_kit::VisualTestContext::from_window(window, cx);
        vcx.simulate_resize(gpui_kit::size(gpui_kit::px(180.), gpui_kit::px(400.)));
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let gear = vcx.debug_bounds("sidebar-settings").expect("gear");
        assert!(
            gear.right() <= gpui_kit::px(180.),
            "{gear:?} outside 180 px"
        );
    }

    fn profile(name: &str, host: &str, user: &str) -> Profile {
        Profile {
            id: Uuid::new_v4(),
            name: name.into(),
            host: host.into(),
            port: 22,
            user: user.into(),
            remote_path: "/".into(),
            mount_point: MountTarget::Path(format!("/tmp/amarre-{name}").into()),
            auth: Auth::Password,
            auto_mount: false,
            hide_macos_metadata: false,
        }
    }

    #[test]
    fn subtitle_omits_unmounted() {
        let _lock = locale_lock(Language::Fr);
        let p = profile("NAS", "nas.local", "bob");
        assert_eq!(subtitle(&p, &Status::Unmounted), ("nas.local".into(), None));
        let mounted = Status::Mounted {
            path: "/tmp/x".into(),
            read_only: false,
            since: std::time::Instant::now(),
        };
        assert_eq!(subtitle(&p, &mounted).1.as_deref(), Some("Monté"));
        let read_only = Status::Mounted {
            path: "/tmp/x".into(),
            read_only: true,
            since: std::time::Instant::now(),
        };
        assert_eq!(subtitle(&p, &read_only).1.as_deref(), Some("Monté"));
        let failed = Status::Failed {
            error: engine::error::ErrorKind::Unreachable,
        };
        assert_eq!(subtitle(&p, &failed).1.as_deref(), Some("Échec"));
        assert_eq!(
            subtitle(&p, &Status::Reconnecting { attempt: 2 })
                .1
                .as_deref(),
            Some("Reconnexion 2/5")
        );
    }

    /// At the default 240 px sidebar, a 60-character host gives way to the short state, on
    /// the same line: whole, right of the tile and inside the bar.
    #[gpui_kit::test]
    fn state_never_truncated(cx: &mut TestAppContext) {
        let _lock = locale_lock(Language::Fr);
        let f = Fixture::new(cx);
        let id = f.ids[0];
        let mut vcx = gpui_kit::VisualTestContext::from_window(f.window, cx);
        vcx.simulate_resize(gpui_kit::size(gpui_kit::px(240.), gpui_kit::px(480.)));
        for status in [
            Status::Mounted {
                path: "/tmp/x".into(),
                read_only: true,
                since: std::time::Instant::now(),
            },
            Status::Failed {
                error: engine::error::ErrorKind::Unreachable,
            },
        ] {
            f.state.update(&mut vcx, |s, cx| {
                s.config.profiles[0].host = "h".repeat(60);
                s.supervisor().set_status(id, status);
                cx.notify();
            });
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            let state = vcx.debug_bounds("sidebar-state-0").expect("state");
            let host = vcx.debug_bounds("sidebar-host-0").expect("host");
            let tile = vcx.debug_bounds("sidebar-tile-0").expect("tile");
            let width = vcx.update(|window, _| window.viewport_size().width);
            assert!(state.right() <= width, "{state:?} in {width:?}");
            assert!(state.left() >= tile.right(), "{state:?} {tile:?}");
            assert_eq!(state.top(), host.top());
        }
    }

    /// Every row has a badge, in the bottom-right corner of its tile.
    #[gpui_kit::test]
    fn badge_per_row(cx: &mut TestAppContext) {
        let f = Fixture::new(cx);
        let mut vcx = gpui_kit::VisualTestContext::from_window(f.window, cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        for (b, t) in [
            ("sidebar-badge-0", "sidebar-tile-0"),
            ("sidebar-badge-1", "sidebar-tile-1"),
            ("sidebar-badge-2", "sidebar-tile-2"),
        ] {
            let badge = vcx.debug_bounds(b).expect(b);
            let tile = vcx.debug_bounds(t).expect(t);
            let six = gpui_kit::px(6.);
            assert!(badge.right() > tile.right() - six, "{badge:?} {tile:?}");
            assert!(badge.bottom() > tile.bottom() - six, "{badge:?} {tile:?}");
        }
    }

    #[test]
    fn filter_matches_name_host_user() {
        let profiles = [
            profile("Work", "files.example.com", "alice"),
            profile("NAS", "nas.local", "bob"),
            profile("Backup", "example.org", "ALICE"),
        ];
        let names = |query: &str| -> Vec<&str> {
            filter(&profiles, query)
                .iter()
                .map(|p| p.name.as_str())
                .collect()
        };
        assert_eq!(names(""), ["Work", "NAS", "Backup"]);
        assert_eq!(names("nas"), ["NAS"]);
        assert_eq!(names("EXAMPLE"), ["Work", "Backup"]);
        assert_eq!(names("Alice"), ["Work", "Backup"]);
        assert!(names("zzz").is_empty());
    }

    /// The selected row paints solid `primary` over `list_active`, which gpui-component clamps
    /// to 20 % alpha; the other rows sit on the blurred bar, worst backdrop behind it.
    #[gpui_kit::test]
    fn selected_row_contrast(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            install(cx)
        });
        for (choice, backdrop) in [(ThemeChoice::Light, black()), (ThemeChoice::Dark, white())] {
            cx.update(|cx| {
                apply_theme(choice, None, cx);
                let t = cx.theme();
                let (name, state) = selected_text(cx);
                let bar = backdrop.blend(t.sidebar.opacity(SIDEBAR_OPACITY));
                for (label, fg, bg) in [
                    ("selected name", name, t.primary),
                    ("selected subtitle", t.primary.blend(state), t.primary),
                    ("name", t.sidebar_foreground, bar),
                    ("state", bar.blend(secondary_text(cx)), bar),
                ] {
                    let ratio = contrast(fg, bg);
                    assert!(ratio >= 4.5, "{choice:?} {label}: {ratio:.2}");
                }
            });
        }
    }

    #[gpui_kit::test]
    fn enter_toggles_selected(cx: &mut TestAppContext) {
        vault::use_mock();
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (
            profile("a", "a.example", "u"),
            profile("b", "b.example", "u"),
        );
        let config = Config {
            profiles: vec![a, b.clone()],
            ..Config::default()
        };
        let path = dir.path().join("config.toml");
        let state = cx.new(|cx| AppState::new(config, path, "/nonexistent/amarre".into(), cx));
        state.update(cx, |s, _| s.set_ready());
        let events = Rc::new(RefCell::new(Vec::new()));
        let sink = events.clone();
        cx.update(|cx| {
            cx.subscribe(&state, move |_, e: &AppEvent, _| {
                sink.borrow_mut().push(e.clone())
            })
            .detach();
            gpui_kit::init(cx);
            bind_keys(cx);
            open_main_window(&state, cx);
        });
        cx.run_until_parked();
        let window = cx.update(|cx| cx.windows()[0]);
        cx.simulate_keystrokes(window, "down enter");
        cx.run_until_parked();
        let tags: Vec<String> = events
            .borrow()
            .iter()
            .filter_map(|e| match e {
                AppEvent::Notify(n) => Some(n.tag.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(tags, [b.id.to_string()]);
    }

    #[gpui_kit::test]
    fn enter_ignores_hidden_selection(cx: &mut TestAppContext) {
        let f = Fixture::new(cx);
        f.keys(cx, "z z z enter");
        assert!(f.notified().is_empty());
        assert_eq!(f.selected(cx), Some(f.ids[0]));

        // From no rows straight to rows without the selection: the first row takes it.
        f.keys(cx, &format!("{} n", shortcut("a")));
        assert_eq!(f.selected(cx), Some(f.ids[1]));
        assert_eq!(
            f.rows(cx),
            (Some(IndexPath::new(0)), Some(IndexPath::new(0)))
        );
        f.keys(cx, "enter");
        assert_eq!(f.notified(), [f.ids[1].to_string()]);
    }

    #[gpui_kit::test]
    fn escape_keeps_highlight(cx: &mut TestAppContext) {
        let f = Fixture::new(cx);
        f.keys(cx, "down escape");
        assert_eq!(f.selected(cx), Some(f.ids[1]));
        assert_eq!(
            f.rows(cx),
            (Some(IndexPath::new(1)), Some(IndexPath::new(1)))
        );
    }

    #[gpui_kit::test]
    fn selection_survives_filtering(cx: &mut TestAppContext) {
        let f = Fixture::new(cx);
        f.keys(cx, "down down e x a m");
        assert_eq!(f.selected(cx), Some(f.ids[2]));
        assert_eq!(
            f.rows(cx),
            (Some(IndexPath::new(1)), Some(IndexPath::new(1)))
        );

        f.keys(cx, "backspace backspace backspace backspace n");
        assert_eq!(f.selected(cx), Some(f.ids[1]));
        assert_eq!(
            f.rows(cx),
            (Some(IndexPath::new(0)), Some(IndexPath::new(0)))
        );
    }
}
