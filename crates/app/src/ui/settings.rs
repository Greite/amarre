//! Settings dialog: launch at login, language, theme, logs folder, import, About.

use gpui_kit::component::button::Button;
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::component::form::{field, v_form};
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::searchable_list::SearchableListItem;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{IndexPath, WindowExt, h_flex, v_flex};
use gpui_kit::*;
use rust_i18n::t;

use crate::config::{Language, Settings, ThemeChoice};
use crate::ui::state::AppState;
use crate::ui::{about, app, import_dialog, login, notifications, tr};

/// Select order.
const LANGUAGES: [Language; 3] = [Language::Auto, Language::Fr, Language::En];
/// Radio order.
const THEMES: [ThemeChoice; 3] = [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark];

pub fn open(state: &Entity<AppState>, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| SettingsView::new(state.clone(), window, cx));
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .entrance(DialogEntrance::None)
            .title(SharedString::from(t!("settings.title")))
            .child(view.clone())
    });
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
    language: Entity<SelectState<Vec<LanguageItem>>>,
    _language: Subscription,
}

impl SettingsView {
    fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = &self.state.read(cx).config.settings;
        let theme = THEMES.iter().position(|&t| t == settings.theme);
        let state = self.state.clone();
        let updates = self.state.read(cx).updates;
        v_flex().gap_4().child(
            v_form()
                .child(
                    field().child(
                        Switch::new("launch-at-login")
                            .checked(settings.launch_at_login)
                            .label(tr("settings.launch_at_login"))
                            .on_click(cx.listener(|this, on: &bool, window, cx| {
                                this.set_launch_at_login(*on, window, cx)
                            })),
                    ),
                )
                .child(
                    field().label(tr("settings.language")).child(
                        Select::new(&self.language)
                            .placeholder(t!("settings.language"))
                            .search_placeholder(t!("form.search")),
                    ),
                )
                .child(
                    field().label(tr("settings.theme")).child(
                        RadioGroup::horizontal("theme")
                            .selected_index(theme)
                            .child(Radio::new("theme-system").label(tr("settings.theme_system")))
                            .child(Radio::new("theme-light").label(tr("settings.theme_light")))
                            .child(Radio::new("theme-dark").label(tr("settings.theme_dark")))
                            .on_click(cx.listener(|this, ix: &usize, window, cx| {
                                let theme = THEMES[*ix];
                                this.update(window, cx, |s| s.theme = theme);
                            })),
                    ),
                )
                .child(
                    field().child(
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                Button::new("open-logs")
                                    .label(t!("settings.open_logs"))
                                    .on_click(|_, window, cx| SettingsView::open_logs(window, cx)),
                            )
                            .child(Button::new("import").label(t!("import.title")).on_click(
                                move |_, window, cx| {
                                    window.close_dialog(cx);
                                    import_dialog::open(&state, window, cx);
                                },
                            ))
                            .child(Button::new("about").label(t!("menu.about")).on_click(
                                move |_, window, cx| {
                                    window.close_dialog(cx);
                                    about::open(updates, window, cx);
                                },
                            )),
                    ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::WindowExt;
    use gpui_kit::component::select::SelectEvent;
    use gpui_kit::test::{TestQueryExt, TestWindowExt};
    use gpui_kit::{AppContext, TestAppContext};

    use super::{SettingsView, open};
    use crate::config::{self, Config, Language, Loaded, Settings};
    use crate::i18n::locale_lock;
    use crate::ui::state::AppState;
    use crate::ui::window::{bind_keys, open_main_window};
    use crate::vault;

    #[gpui_kit::test]
    fn language_switch_is_live(cx: &mut TestAppContext) {
        let _fr = locale_lock(Language::Fr);
        vault::use_mock();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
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
        let state =
            cx.new(|cx| AppState::new(config, path.clone(), "/nonexistent/amarre".into(), cx));
        cx.update(|cx| open_main_window(&state, cx));
        let window = cx.update(|cx| cx.windows()[0]);
        cx.run_until_parked();
        let s = state.clone();
        cx.update_window(window, |_, window, cx| open(&s, window, cx))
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
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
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
        shows(&labels, &["Settings", "Launch at login"]);
        let labels = switch_to(Language::Fr, cx);
        assert_eq!(rust_i18n::locale().to_string(), "fr");
        shows(&labels, &["Réglages", "Lancer à l'ouverture de session"]);
        let Loaded::Existing(saved) = config::load(&path).unwrap() else {
            panic!("config not saved");
        };
        assert_eq!(saved.settings.language, Language::Fr);
    }

    /// No toast keeps the previous language.
    #[gpui_kit::test]
    fn language_switch_clears_toasts(cx: &mut TestAppContext) {
        let _fr = locale_lock(Language::Fr);
        vault::use_mock();
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            settings: Settings {
                language: Language::Fr,
                ..Settings::default()
            },
            ..Config::default()
        };
        cx.update(gpui_kit::init);
        let path = dir.path().join("config.toml");
        let state = cx.new(|cx| AppState::new(config, path, "/nonexistent/amarre".into(), cx));
        cx.update(|cx| open_main_window(&state, cx));
        let window = cx.update(|cx| cx.windows()[0]);
        cx.run_until_parked();
        let view = cx
            .update_window(window, |_, window, cx| {
                window.push_notification("toast", cx);
                cx.new(|cx| SettingsView::new(state.clone(), window, cx))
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
