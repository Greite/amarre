//! "Import from ~/.ssh/config": one checkbox per host not imported yet, all checked.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::{DialogEntrance, DialogFooter};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme, Disableable, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use rust_i18n::t;

use crate::form::current_user;
use crate::import::{self, ImportedHost};
use crate::ui::layout;
use crate::ui::notifications;
use crate::ui::state::AppState;

/// Opens the dialog over the hosts of ~/.ssh/config that no profile has yet.
pub fn open(state: &Entity<AppState>, window: &mut Window, cx: &mut App) {
    let hosts = import::candidates(import::read_hosts(), &state.read(cx).config.profiles);
    show(state.clone(), hosts, window, cx);
}

fn show(state: Entity<AppState>, hosts: Vec<ImportedHost>, window: &mut Window, cx: &mut App) {
    let view = cx.new(|_| ImportList {
        state,
        checked: vec![true; hosts.len()],
        hosts,
    });
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .entrance(DialogEntrance::None)
            .title(SharedString::from(t!("import.title")))
            .child(view.clone())
    });
}

struct ImportList {
    state: Entity<AppState>,
    hosts: Vec<ImportedHost>,
    checked: Vec<bool>,
}

impl ImportList {
    /// Adds the checked hosts as profiles, selects the first one and closes the dialog.
    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked: Vec<ImportedHost> = self
            .hosts
            .iter()
            .zip(&self.checked)
            .filter(|(_, c)| **c)
            .map(|(h, _)| h.clone())
            .collect();
        let (saved, skipped) = self.state.update(cx, |s, cx| {
            let profiles = import::to_profiles(&picked, &s.config.profiles);
            let skipped = picked.len() - profiles.len();
            let first = profiles.first().map(|p| p.id);
            let saved = s.add_profiles(profiles, cx);
            if let Some(id) = first {
                s.request_show(id, cx);
            }
            (saved, skipped)
        });
        window.close_dialog(cx);
        // Only on Windows: hosts left without a free drive letter.
        if skipped > 0 {
            let note = Notification::warning(t!("import.skipped_body")).title(if skipped == 1 {
                t!("import.skipped_title_one")
            } else {
                t!("import.skipped_title", count = skipped)
            });
            window.push_notification(note, cx);
        }
        if let Err(e) = saved {
            tracing::warn!("cannot save the config: {e}");
            notifications::push_error(t!("notify.save_failed"), window, cx);
        }
    }
}

impl Render for ImportList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.checked.iter().filter(|&&c| c).count();
        let me = current_user();
        let theme = cx.theme();
        let rows = self.hosts.iter().enumerate().map(|(ix, h)| {
            let user = h.user.as_deref().unwrap_or(&me);
            h_flex()
                .gap_2()
                .px_3()
                .py_2()
                .child(
                    div()
                        .debug_selector(move || format!("import-host-{ix}"))
                        .child(
                            Checkbox::new(("import-host", ix))
                                .label(h.alias.clone())
                                .checked(self.checked[ix])
                                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                    this.checked[ix] = *checked;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .font_family(theme.mono_font_family.clone())
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(format!("{user}@{}:{}", h.host, h.port)),
                )
                .into_any_element()
        });
        let empty = self.hosts.is_empty();
        v_flex()
            .gap_3()
            .when(empty, |this| {
                this.child(SharedString::from(t!("import.none")))
            })
            .when(!empty, |this| {
                this.child(
                    v_flex()
                        .id("import-hosts")
                        .min_h_0()
                        .max_h(px(320.))
                        .overflow_y_scroll()
                        .child(layout::group(rows, cx)),
                )
            })
            .child(
                DialogFooter::new()
                    // A plain button: `DialogClose` stretches over the footer's width.
                    .child(
                        Button::new("cancel")
                            .label(t!("form.cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .when(!empty, |this| {
                        this.child(
                            div().debug_selector(|| "import-confirm".into()).child(
                                Button::new("import")
                                    .primary()
                                    .label(t!("import.confirm", count = count))
                                    .disabled(count == 0)
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.import(window, cx)),
                                    ),
                            ),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use engine::profile::Auth;
    use gpui_kit::{
        AnyWindowHandle, AppContext, Entity, Modifiers, TestAppContext, VisualTestContext,
    };
    use tempfile::TempDir;

    use super::show;
    use crate::config::Config;
    use crate::import::ImportedHost;
    use crate::ui::state::AppState;
    use crate::ui::window::{bind_keys, open_main_window};
    use crate::vault;

    struct Fixture {
        state: Entity<AppState>,
        window: AnyWindowHandle,
        _dir: TempDir,
    }

    /// The main window without profiles, the dialog open over `a`, `b` and `c`.
    fn fixture(cx: &mut TestAppContext) -> Fixture {
        vault::use_mock();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
        });
        let state =
            cx.new(|cx| AppState::new(Config::default(), path, "/nonexistent/amarre".into(), cx));
        cx.update(|cx| {
            for window in cx.windows() {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
            open_main_window(&state, cx)
        });
        let window = cx.update(|cx| cx.windows()[0]);
        cx.run_until_parked();
        let hosts = ["a", "b", "c"].map(|alias| ImportedHost {
            alias: alias.into(),
            host: format!("{alias}.example"),
            port: 22,
            user: Some("u".into()),
            identity_file: None,
        });
        let s = state.clone();
        cx.update_window(window, |_, window, cx| show(s, hosts.to_vec(), window, cx))
            .unwrap();
        cx.run_until_parked();
        Fixture {
            state,
            window,
            _dir: dir,
        }
    }

    fn click(f: &Fixture, cx: &mut TestAppContext, selector: &'static str) {
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let bounds = vcx.debug_bounds(selector).expect(selector);
        vcx.simulate_click(bounds.center(), Modifiers::none());
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn imports_checked_hosts(cx: &mut TestAppContext) {
        let f = fixture(cx);
        click(&f, cx, "import-host-1");
        click(&f, cx, "import-confirm");
        let (names, selected) = f.state.read_with(cx, |s, _| {
            let p = &s.config.profiles;
            assert!(p.iter().all(|p| p.auth == Auth::Agent && p.user == "u"));
            assert_ne!(p[0].mount_point, p[1].mount_point);
            (
                p.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
                s.selected() == p.first().map(|p| p.id),
            )
        });
        assert_eq!(names, ["a", "c"]);
        assert!(selected);
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(vcx.debug_bounds("import-confirm").is_none());
    }
}
