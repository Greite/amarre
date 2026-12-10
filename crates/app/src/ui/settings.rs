//! Settings dialog: a column of pages (General, Appearance, Connections, Support, About) and
//! the selected page's panel.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::component::searchable_list::SearchableListItem;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme, Icon, IndexPath, ThemeMode, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use rust_i18n::t;

use crate::config::{Language, Settings, ThemeChoice};
use crate::ui::state::AppState;
use crate::ui::theme::{Preview, preview};
use crate::ui::window::{About, CheckForUpdates, OpenSettings, open_in_main_window};
use crate::ui::{about, app, import_dialog, layout, login, notifications, tr};

/// Select order.
const LANGUAGES: [Language; 3] = [Language::Auto, Language::Fr, Language::En];
/// Thumbnail order.
const THEMES: [ThemeChoice; 3] = [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    General,
    Appearance,
    Connections,
    Support,
    About,
}

/// Column order.
const PAGES: [Page; 5] = [
    Page::General,
    Page::Appearance,
    Page::Connections,
    Page::Support,
    Page::About,
];

impl Page {
    fn id(self) -> &'static str {
        match self {
            Page::General => "general",
            Page::Appearance => "appearance",
            Page::Connections => "connections",
            Page::Support => "support",
            Page::About => "about",
        }
    }

    fn title(self) -> SharedString {
        tr(&format!("settings.{}", self.id()))
    }

    fn icon(self) -> IconName {
        match self {
            Page::General => IconName::Settings,
            Page::Appearance => IconName::SunMoon,
            Page::Connections => IconName::Server,
            Page::Support => IconName::LifeBuoy,
            Page::About => IconName::Info,
        }
    }
}

pub fn open(state: &Entity<AppState>, page: Page, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| SettingsView::new(state.clone(), page, window, cx));
    let nav = view.read(cx).nav.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .entrance(DialogEntrance::None)
            .w(px(640.))
            .child(view.clone())
    });
    nav.focus(window, cx);
}

/// `OpenSettings` opens General, `About` (app menu) opens About, both in the main window.
pub fn bind_actions(state: &Entity<AppState>, cx: &mut App) {
    let open_page = |page: Page| {
        let state = state.clone();
        move |cx: &mut App| {
            open_in_main_window(&state, cx, move |state, window, cx| {
                open(state, page, window, cx)
            })
        }
    };
    let general = open_page(Page::General);
    cx.on_action(move |_: &OpenSettings, cx| general(cx));
    let about = open_page(Page::About);
    cx.on_action(move |_: &About, cx| about(cx));
}

/// Its title follows the locale at each render.
#[derive(Clone)]
struct LanguageItem(Language);

impl SearchableListItem for LanguageItem {
    type Value = Language;

    fn title(&self) -> SharedString {
        t!(match self.0 {
            Language::Auto => "settings.language_auto",
            Language::Fr => "settings.language_fr",
            Language::En => "settings.language_en",
        })
        .into_owned()
        .into()
    }

    fn value(&self) -> &Language {
        &self.0
    }
}

struct SettingsView {
    state: Entity<AppState>,
    page: Page,
    /// The page column: `↑` / `↓` change the page while it has the focus.
    nav: FocusHandle,
    /// The About list keeps its offset across re-renders.
    scroll: UniformListScrollHandle,
    language: Entity<SelectState<Vec<LanguageItem>>>,
    _language: Subscription,
}

impl SettingsView {
    fn new(
        state: Entity<AppState>,
        page: Page,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let current = state.read(cx).config.settings.language;
        let selected = LANGUAGES.iter().position(|&l| l == current);
        let language = cx.new(|cx| {
            SelectState::new(
                LANGUAGES.map(LanguageItem).to_vec(),
                selected.map(IndexPath::new),
                window,
                cx,
            )
        });
        let subscription = cx.subscribe_in(
            &language,
            window,
            |this, _, e: &SelectEvent<Vec<LanguageItem>>, window, cx| {
                let SelectEvent::Confirm(Some(language)) = e else {
                    return;
                };
                let language = *language;
                if language == this.state.read(cx).config.settings.language {
                    return;
                }
                // Before the save: a failure toast pushed by `update` is in the new language.
                // Only the main window, which holds this dialog, shows toasts.
                window.clear_notifications(cx);
                this.update(window, cx, |s| s.language = language);
            },
        );
        Self {
            state,
            page,
            nav: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            language,
            _language: subscription,
        }
    }

    /// Every change goes through `set_settings`; a failed save is notified.
    fn update(&self, window: &mut Window, cx: &mut App, change: impl FnOnce(&mut Settings)) {
        let mut settings = self.state.read(cx).config.settings.clone();
        change(&mut settings);
        if let Err(e) = self.state.update(cx, |s, cx| s.set_settings(settings, cx)) {
            tracing::warn!("cannot save the config: {e}");
            notifications::push_error(t!("notify.save_failed"), window, cx);
        }
    }

    /// The switch reads the config: a refused change leaves it where it was.
    fn set_launch_at_login(&self, enabled: bool, window: &mut Window, cx: &mut App) {
        match login::set(enabled) {
            Ok(()) => self.update(window, cx, |s| s.launch_at_login = enabled),
            Err(e) => {
                tracing::warn!("cannot set launch at login to {enabled}: {e}");
                notifications::push_error(t!("settings.login_failed"), window, cx);
            }
        }
    }

    fn open_logs(window: &mut Window, cx: &mut App) {
        let Some(dir) = app::logs_dir() else {
            return;
        };
        match std::fs::create_dir_all(&dir) {
            Ok(()) => cx.open_with_system(&dir),
            Err(e) => {
                tracing::warn!("cannot create {}: {e}", dir.display());
                notifications::push_error(t!("settings.logs_failed"), window, cx);
            }
        }
    }

    /// Previous (`-1`) or next (`1`) page, stopping at the ends.
    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let i = PAGES.iter().position(|&p| p == self.page).unwrap_or(0);
        if let Some(&page) = i.checked_add_signed(delta).and_then(|i| PAGES.get(i)) {
            self.page = page;
            cx.notify();
        }
    }

    fn nav(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let focused = self.nav.is_focused(window);
        v_flex()
            .w(px(180.))
            .flex_none()
            .h_full()
            .gap_1()
            .p_2()
            .rounded(theme.radius)
            .bg(theme.sidebar)
            .border_2()
            .border_color(if focused { theme.ring } else { theme.sidebar })
            .track_focus(&self.nav)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                let delta = match e.keystroke.key.as_str() {
                    "up" => -1,
                    "down" => 1,
                    _ => return,
                };
                cx.stop_propagation();
                this.step(delta, cx);
            }))
            .child(
                div()
                    .px_2()
                    .pb_2()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("settings.title")),
            )
            .children(PAGES.map(|page| {
                let button = Button::new(SharedString::from(format!("settings-nav-{}", page.id())))
                    .debug_selector(move || format!("settings-nav-{}", page.id()))
                    // Icon and title as a full-width child: a button centres its content, and
                    // `justify_start` on the button does not reach it.
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .child(Icon::new(page.icon()))
                            .child(page.title()),
                    )
                    .accessibility_label(page.title())
                    .w_full()
                    // The column is the tab stop; `↑` / `↓` move between pages.
                    .tab_stop(false)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.page = page;
                        this.nav.focus(window, cx);
                        cx.notify();
                    }));
                if page == self.page {
                    button.primary()
                } else {
                    button.ghost()
                }
            }))
    }

    fn general(&self, cx: &mut Context<Self>) -> AnyElement {
        let settings = &self.state.read(cx).config.settings;
        layout::group(
            [
                layout::toggle_row(
                    described(
                        tr("settings.launch_at_login"),
                        tr("settings.launch_at_login_hint"),
                        cx,
                    ),
                    Switch::new("launch-at-login")
                        .accessibility_label(tr("settings.launch_at_login"))
                        .checked(settings.launch_at_login)
                        .on_click(cx.listener(|this, on: &bool, window, cx| {
                            this.set_launch_at_login(*on, window, cx)
                        })),
                )
                .into_any_element(),
                layout::row(
                    tr("settings.language"),
                    Select::new(&self.language)
                        .placeholder(t!("settings.language"))
                        .search_placeholder(t!("form.search")),
                    &[],
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        )
        .into_any_element()
    }

    fn appearance(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let current = self.state.read(cx).config.settings.theme;
        let thumbnails = THEMES.map(|choice| {
            let (id, label) = match choice {
                ThemeChoice::System => ("theme-system", tr("settings.theme_system")),
                ThemeChoice::Light => ("theme-light", tr("settings.theme_light")),
                ThemeChoice::Dark => ("theme-dark", tr("settings.theme_dark")),
            };
            let selected = choice == current;
            let scene = match choice {
                ThemeChoice::System => h_flex()
                    .size_full()
                    .child(scene(preview(ThemeMode::Light)).w_1_2())
                    .child(scene(preview(ThemeMode::Dark)).w_1_2()),
                ThemeChoice::Light => scene(preview(ThemeMode::Light)).size_full(),
                ThemeChoice::Dark => scene(preview(ThemeMode::Dark)).size_full(),
            };
            Button::new(id)
                .ghost()
                .h_auto()
                .p_1()
                .accessibility_label(label.clone())
                .toggled(selected)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.update(window, cx, |s| s.theme = choice);
                }))
                .child(
                    v_flex()
                        .gap_1()
                        .items_center()
                        .child(
                            div()
                                .debug_selector(move || format!("{id}-thumbnail"))
                                .w(px(110.))
                                .h(px(70.))
                                .p(px(2.))
                                .rounded(theme.radius)
                                .border_2()
                                .border_color(if selected { theme.ring } else { theme.border })
                                .child(
                                    div()
                                        .size_full()
                                        .rounded(theme.radius)
                                        .overflow_hidden()
                                        .child(scene),
                                ),
                        )
                        .child(
                            div()
                                .text_sm()
                                .when(selected, |d| d.font_weight(FontWeight::SEMIBOLD))
                                .child(label),
                        ),
                )
        });
        v_flex()
            .gap_1()
            .child(layout::section(tr("settings.theme"), cx))
            .child(h_flex().gap_2().children(thumbnails))
            .child(hint(tr("settings.theme_system_hint"), cx).px_1())
            .into_any_element()
    }

    fn connections(&self, cx: &mut Context<Self>) -> AnyElement {
        let state = self.state.clone();
        layout::group(
            [layout::toggle_row(
                described(tr("import.title"), tr("settings.import_hint"), cx),
                Button::new("import").label(t!("settings.import")).on_click(
                    move |_, window, cx| {
                        window.close_dialog(cx);
                        import_dialog::open(&state, window, cx);
                    },
                ),
            )
            .into_any_element()],
            cx,
        )
        .into_any_element()
    }

    fn support(&self, cx: &mut Context<Self>) -> AnyElement {
        let updates = self.state.read(cx).updates;
        let version = SharedString::from(t!("about.version", version = env!("CARGO_PKG_VERSION")));
        v_flex()
            .gap_1()
            .child(layout::section(tr("settings.updates"), cx))
            .child(layout::group(
                [layout::toggle_row(
                    v_flex().gap_0p5().child(version).when(updates, |d| {
                        d.child(
                            hint(tr("settings.updates_hint"), cx)
                                .debug_selector(|| "updates-hint".into()),
                        )
                    }),
                    div().children(updates.then(|| {
                        Button::new("check-updates")
                            .debug_selector(|| "check-updates".into())
                            .label(t!("settings.check"))
                            .on_click(|_, window, cx| {
                                window.close_dialog(cx);
                                window.dispatch_action(Box::new(CheckForUpdates), cx);
                            })
                    })),
                )
                .into_any_element()],
                cx,
            ))
            .child(layout::section(tr("settings.diagnostics"), cx).pt_4())
            .child(layout::group(
                [layout::toggle_row(
                    tr("settings.logs"),
                    Button::new("open-logs")
                        .label(t!("settings.open_logs"))
                        .on_click(|_, window, cx| SettingsView::open_logs(window, cx)),
                )
                .into_any_element()],
                cx,
            ))
            .into_any_element()
    }
}

/// A title and its explanation under it.
fn described(title: SharedString, text: SharedString, cx: &App) -> Div {
    v_flex().gap_0p5().child(title).child(hint(text, cx))
}

fn hint(text: SharedString, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

/// A miniature window: sidebar strip, content with a primary bar.
fn scene(p: Preview) -> Div {
    h_flex()
        .h_full()
        .bg(p.background)
        .child(
            div()
                .w(px(28.))
                .h_full()
                .flex_none()
                .bg(p.sidebar)
                .border_r_1()
                .border_color(p.border),
        )
        .child(
            v_flex()
                .flex_1()
                .p_1p5()
                .gap_1()
                .child(div().w(px(32.)).h(px(6.)).rounded_sm().bg(p.primary))
                .child(div().w_full().h(px(4.)).rounded_sm().bg(p.border))
                .child(div().w_3_4().h(px(4.)).rounded_sm().bg(p.border)),
        )
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.page;
        let content = match page {
            Page::General => self.general(cx),
            Page::Appearance => self.appearance(cx),
            Page::Connections => self.connections(cx),
            Page::Support => self.support(cx),
            Page::About => about::panel(&self.scroll, cx).into_any_element(),
        };
        h_flex()
            .h(px(400.))
            .gap_4()
            .child(self.nav(window, cx))
            .child(
                v_flex()
                    .debug_selector(move || format!("settings-page-{}", page.id()))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_3()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(page.title()),
                    )
                    .child(content),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::WindowExt;
    use gpui_kit::component::select::SelectEvent;
    use gpui_kit::test::TestQueryExt;
    use gpui_kit::{
        AnyWindowHandle, AppContext, Entity, TestAppContext, VisualTestContext, px, size,
    };

    use super::{Page, SettingsView, bind_actions, open};
    use crate::config::{self, Config, Language, Loaded, Settings};
    use crate::i18n::locale_lock;
    use crate::ui::state::AppState;
    use crate::ui::window::{About, bind_keys, open_main_window};
    use crate::vault;

    /// The main window, French settings saved under a temporary directory.
    fn setup(
        cx: &mut TestAppContext,
        dir: &tempfile::TempDir,
    ) -> (Entity<AppState>, AnyWindowHandle) {
        vault::use_mock();
        let config = Config {
            settings: Settings {
                language: Language::Fr,
                ..Settings::default()
            },
            ..Config::default()
        };
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
        });
        let path = dir.path().join("config.toml");
        let state = cx.new(|cx| AppState::new(config, path, "/nonexistent/amarre".into(), cx));
        cx.update(|cx| open_main_window(&state, cx));
        let window = cx.update(|cx| cx.windows()[0]);
        cx.run_until_parked();
        (state, window)
    }

    fn draw(window: AnyWindowHandle, cx: &mut TestAppContext) -> VisualTestContext {
        let mut vcx = VisualTestContext::from_window(window, cx);
        vcx.simulate_resize(size(px(900.), px(600.)));
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx
    }

    #[gpui_kit::test]
    fn about_action_opens_about_page(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (state, window) = setup(cx, &dir);
        cx.update(|cx| {
            bind_actions(&state, cx);
            cx.dispatch_action(&About);
        });
        let mut vcx = draw(window, cx);
        assert!(vcx.debug_bounds("settings-page-about").is_some());
        assert!(vcx.debug_bounds("about-icon").is_some());
        assert!(vcx.debug_bounds("settings-nav-about").is_some());
        // The licence list fills the panel's remaining height, inside the panel.
        let page = vcx.debug_bounds("settings-page-about").unwrap();
        let list = vcx.debug_bounds("about-third-party").unwrap();
        assert!(
            list.bottom() <= page.bottom() && list.size.height > px(100.),
            "{list:?} in {page:?}"
        );
    }

    #[gpui_kit::test]
    fn check_updates_follows_updater(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (state, window) = setup(cx, &dir);
        for updates in [false, true] {
            state.update(cx, |s, _| s.updates = updates);
            cx.update_window(window, |_, window, cx| {
                window.close_dialog(cx);
                open(&state, Page::Support, window, cx)
            })
            .unwrap();
            let mut vcx = draw(window, cx);
            assert!(vcx.debug_bounds("settings-page-support").is_some());
            assert_eq!(vcx.debug_bounds("check-updates").is_some(), updates);
            assert_eq!(vcx.debug_bounds("updates-hint").is_some(), updates);
        }
    }

    #[gpui_kit::test]
    fn settings_nav_follows_arrows(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (state, window) = setup(cx, &dir);
        cx.update_window(window, |_, window, cx| {
            open(&state, Page::General, window, cx)
        })
        .unwrap();
        let mut vcx = draw(window, cx);
        assert!(vcx.debug_bounds("settings-page-general").is_some());
        vcx.simulate_keystrokes("down");
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(vcx.debug_bounds("settings-page-appearance").is_some());
        vcx.simulate_keystrokes("up up");
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(vcx.debug_bounds("settings-page-general").is_some());
    }

    #[gpui_kit::test]
    fn language_switch_is_live(cx: &mut TestAppContext) {
        let _fr = locale_lock(Language::Fr);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let (state, window) = setup(cx, &dir);
        cx.update_window(window, |_, window, cx| {
            open(&state, Page::Appearance, window, cx)
        })
        .unwrap();
        cx.run_until_parked();

        let switch_to = |language, cx: &mut TestAppContext| {
            state
                .update(cx, |s, cx| {
                    let settings = Settings {
                        language,
                        ..s.config.settings.clone()
                    };
                    s.set_settings(settings, cx)
                })
                .unwrap();
            cx.run_until_parked();
            let mut vcx = draw(window, cx);
            assert!(vcx.debug_bounds("settings-page-appearance").is_some());
            let thumbnail = vcx.debug_bounds("theme-system-thumbnail").unwrap();
            assert_eq!(thumbnail.size, size(px(110.), px(70.)));
            cx.update_window(window, |_, window, _| {
                window
                    .elements()
                    .into_iter()
                    .filter_map(|e| e.label().map(str::to_owned))
                    .collect::<Vec<_>>()
            })
            .unwrap()
        };

        let shows = |labels: &[String], expected: &[&str]| {
            for text in expected {
                assert!(labels.iter().any(|l| l == text), "{text}: {labels:?}");
            }
        };
        let labels = switch_to(Language::En, cx);
        assert_eq!(rust_i18n::locale().to_string(), "en");
        shows(&labels, &["Appearance", "General", "System"]);
        let labels = switch_to(Language::Fr, cx);
        assert_eq!(rust_i18n::locale().to_string(), "fr");
        shows(&labels, &["Apparence", "Général", "Système"]);
        let Loaded::Existing(saved) = config::load(&path).unwrap() else {
            panic!("config not saved");
        };
        assert_eq!(saved.settings.language, Language::Fr);
    }

    /// No toast keeps the previous language.
    #[gpui_kit::test]
    fn language_switch_clears_toasts(cx: &mut TestAppContext) {
        let _fr = locale_lock(Language::Fr);
        let dir = tempfile::tempdir().unwrap();
        let (state, window) = setup(cx, &dir);
        let view = cx
            .update_window(window, |_, window, cx| {
                window.push_notification("toast", cx);
                cx.new(|cx| SettingsView::new(state.clone(), Page::General, window, cx))
            })
            .unwrap();
        let toasts = |cx: &mut TestAppContext| {
            cx.update_window(window, |_, window, cx| window.notifications(cx).len())
                .unwrap()
        };
        assert_eq!(toasts(cx), 1);
        cx.update(|cx| {
            let select = view.read(cx).language.clone();
            select.update(cx, |_, cx| {
                cx.emit(SelectEvent::Confirm(Some(Language::En)))
            });
        });
        // The toast leaves through its exit animation.
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(toasts(cx), 0);
    }
}
