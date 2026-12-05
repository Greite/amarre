//! The sidebar: filter field, profile list with state shapes, New and Settings buttons.

use engine::profile::Profile;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::list::{List, ListDelegate, ListItem, ListState};
use gpui_kit::component::{ActiveTheme, IconName, IndexPath, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use rust_i18n::t;
use uuid::Uuid;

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
    Import,
    Settings,
}

/// The list's search field is the sidebar's filter: inside the `List` key context, ↑ ↓ and
/// Enter typed in the field reach the list.
pub struct Sidebar {
    state: Entity<AppState>,
    list: Entity<ListState<ProfileList>>,
    _observe: Subscription,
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
        };
        let list = cx.new(|cx| ListState::new(delegate, window, cx).searchable(true));
        let observe = cx.observe_in(&state, window, |this, _, window, cx| this.sync(window, cx));
        let mut this = Self {
            state,
            list,
            _observe: observe,
        };
        this.sync(window, cx);
        this
    }

    /// Focuses the filter field (⌘F); nothing without profiles, the field is not shown then.
    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.state.read(cx).config.profiles.is_empty() {
            self.list.update(cx, |list, cx| list.focus(window, cx));
        }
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
        let empty = self.state.read(cx).config.profiles.is_empty();
        let new = |id: &'static str| {
            Button::new(id)
                .label(t!("sidebar.new"))
                .icon(IconName::Plus)
                .tooltip_with_action(t!("sidebar.new"), &NewProfile, Some(CONTEXT))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::New)))
        };
        let body = if empty {
            // The "Import N hosts from ~/.ssh/config" button comes with `import::candidates`
            // (Task 15).
            v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_3()
                .child(t!("sidebar.empty"))
                .child(new("sidebar-new-empty").primary())
                .into_any_element()
        } else {
            List::new(&self.list)
                .search_placeholder(t!("sidebar.filter"))
                .flex_1()
                .into_any_element()
        };
        v_flex()
            .key_context(LIST_CONTEXT)
            .on_action(cx.listener(|this, _: &ToggleMount, _, cx| {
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
                    .when(!empty, |this| this.child(new("sidebar-new").ghost()))
                    .child(
                        Button::new("sidebar-settings")
                            .ghost()
                            .icon(IconName::Settings)
                            .tooltip(t!("sidebar.settings"))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::Settings))),
                    ),
            )
    }
}

/// State line color: `muted_foreground` moved 15 % toward `foreground` (darker in the light
/// theme, lighter in the dark one), for 4.5:1 over the worst blurred backdrop.
fn secondary_text(cx: &App) -> Hsla {
    let theme = cx.theme();
    theme.muted_foreground.blend(theme.foreground.opacity(0.15))
}

pub struct ProfileList {
    state: Entity<AppState>,
    query: String,
    /// Visible profiles, in config order.
    ids: Vec<Uuid>,
    /// Set by a search that keeps the selected profile visible: the List then highlights its
    /// first row, which must not overwrite the selection.
    keep: bool,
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
        self.keep = self.selected_ix(cx).is_some();
        // After the List's own highlight of the first row: back to the kept selection.
        cx.spawn_in(window, async move |list, window| {
            let _ = list.update_in(window, |list, window, cx| {
                let ix = list.delegate().selected_ix(cx);
                if ix.is_some() {
                    list.set_selected_index(ix, window, cx);
                }
            });
        })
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
        let name = state
            .config
            .profiles
            .iter()
            .find(|p| p.id == id)?
            .name
            .clone();
        let (shape, text) = status_view(&state.status(id));
        Some(
            ListItem::new(ix).child(
                h_flex().gap_2().child(shape_element(shape, cx)).child(
                    v_flex()
                        .min_w_0()
                        .child(div().text_sm().truncate().child(name))
                        .child(
                            div()
                                .text_xs()
                                .truncate()
                                .text_color(secondary_text(cx))
                                .child(text),
                        ),
                ),
            ),
        )
    }

    /// Arrows and clicks select; the selection is never cleared from here (a filter that hides
    /// every row keeps it).
    fn set_selected_index(
        &mut self,
        ix: Option<IndexPath>,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) {
        if std::mem::take(&mut self.keep) {
            return;
        }
        let Some(id) = ix.and_then(|ix| self.ids.get(ix.row).copied()) else {
            return;
        };
        self.state.update(cx, |s, cx| {
            if s.selected() != Some(id) {
                s.select(Some(id), cx);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use engine::profile::{Auth, MountTarget, Profile};
    use gpui_kit::{AppContext, TestAppContext};
    use uuid::Uuid;

    use super::filter;
    use crate::config::Config;
    use crate::ui::state::{AppEvent, AppState};
    use crate::ui::window::{bind_keys, open_main_window};
    use crate::vault;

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
}
