//! Menu bar / notification area icon: one entry per profile, badge on trouble.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use engine::profile::Profile;
use futures::StreamExt;
use gpui_kit::{App, Entity};
use rust_i18n::t;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};
use uuid::Uuid;

use crate::supervisor::Status;
use crate::ui::app::APP_NAME;
use crate::ui::prompts;
use crate::ui::state::{AppEvent, AppState};
use crate::ui::status::status_view;
use crate::ui::window::{open_in_main_window, open_main_window};

const SIZE: u32 = 32;
/// Bollard silhouette, 32 × 32 RGBA (only alpha is used); the badge dot sits in the bottom-right
/// corner, at pixel (DOT, DOT), where the mask is empty.
const MASK: &[u8; 4096] = include_bytes!("../../icons/tray.rgba");
const DOT: usize = 25;
const DOT_RADIUS: f32 = 5.5;
/// The silhouette is cleared this far from the dot's center, so the dot reads as separate.
const DOT_GAP: f32 = 8.0;

const UNMOUNT_ALL: &str = "amarre.unmount_all";
const OPEN: &str = "amarre.open";
const QUIT: &str = "amarre.quit";
const UPDATE: &str = "amarre.update";

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: Uuid,
    pub label: String,
}

/// One entry per profile, in config order: "<glyph> <name>", `&` doubled (muda reads it as a
/// mnemonic). On Windows, the first nine are prefixed with the "&N" Win32 mnemonic.
pub fn entries(profiles: &[Profile], status: impl Fn(Uuid) -> Status) -> Vec<Entry> {
    profiles
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let glyph = status_view(&status(p.id)).0.glyph();
            let name = p.name.replace('&', "&&");
            let label = if cfg!(windows) && i < 9 {
                format!("&{} {glyph} {name}", i + 1)
            } else {
                format!("{glyph} {name}")
            };
            Entry { id: p.id, label }
        })
        .collect()
}

/// True as soon as a profile is Reconnecting or Failed.
pub fn badge(profiles: &[Profile], status: impl Fn(Uuid) -> Status) -> bool {
    profiles.iter().any(|p| {
        matches!(
            status(p.id),
            Status::Reconnecting { .. } | Status::Failed { .. }
        )
    })
}

/// 32 × 32 RGBA: the bollard silhouette, plus a filled dot in the bottom-right corner if `badge`.
/// macOS: template icon (alpha only). Windows: a fixed color readable on light and dark taskbars.
pub fn icon_rgba(badge: bool) -> Vec<u8> {
    let rgb = if cfg!(target_os = "macos") {
        [0, 0, 0]
    } else {
        [59, 130, 246]
    };
    // Coverage of a pixel by the shape, anti-aliased over one pixel.
    let cover = |v: f32| v.clamp(0.0, 1.0);
    let dot = DOT as f32 + 0.5;
    let mut out = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut a = MASK[((y * SIZE + x) * 4 + 3) as usize] as f32 / 255.0;
            if badge {
                let d_dot = (px - dot).hypot(py - dot);
                a = (a * cover(0.5 + d_dot - DOT_GAP)).max(cover(0.5 + DOT_RADIUS - d_dot));
            }
            out.extend(rgb);
            out.push((a * 255.0).round() as u8);
        }
    }
    out
}

struct Tray {
    icon: TrayIcon,
    /// (locale, entries, update version) of the current menu.
    menu: Option<(String, Vec<Entry>, Option<String>)>,
    badge: Option<bool>,
}

/// Creates the tray in `run`'s callback; it lives until `AppEvent::Quit`.
pub fn install(state: &Entity<AppState>, cx: &mut App) {
    let icon = match TrayIconBuilder::new().with_tooltip(APP_NAME).build() {
        Ok(icon) => icon,
        Err(e) => {
            tracing::error!("cannot create the tray icon: {e}");
            return;
        }
    };
    let tray = Rc::new(RefCell::new(Some(Tray {
        icon,
        menu: None,
        badge: None,
    })));
    refresh(&tray, state, cx);
    let observed = tray.clone();
    cx.observe(state, move |state, cx| refresh(&observed, &state, cx))
        .detach();
    cx.subscribe(state, move |_, event, _| match event {
        AppEvent::Quit => {
            tray.borrow_mut().take(); // removes the icon before exiting
        }
        AppEvent::ShowTray(visible) => {
            if let Some(t) = tray.borrow().as_ref()
                && let Err(e) = t.icon.set_visible(*visible)
            {
                tracing::warn!("cannot show or hide the tray icon: {e}");
            }
        }
        _ => {}
    })
    .detach();

    // muda handler -> channel -> GPUI foreground task, as in the spike.
    let (tx, mut rx) = futures::channel::mpsc::unbounded();
    MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
        let _ = tx.unbounded_send(e.id);
    })));
    // Icon clicks are unused; without a handler they pile up in tray-icon's channel.
    TrayIconEvent::set_event_handler(Some(|_| {}));
    let state = state.clone();
    cx.spawn(async move |cx| {
        while let Some(id) = rx.next().await {
            cx.update(|cx| on_click(&id, &state, cx));
        }
    })
    .detach();
}

fn refresh(tray: &RefCell<Option<Tray>>, state: &Entity<AppState>, cx: &mut App) {
    let (entries, badge, update) = {
        let s = state.read(cx);
        let status = |id| s.status(id);
        (
            entries(&s.config.profiles, status),
            badge(&s.config.profiles, status),
            s.available_update().map(|a| a.version.clone()),
        )
    };
    let mut tray = tray.borrow_mut();
    let Some(tray) = tray.as_mut() else {
        return;
    };
    let menu = (rust_i18n::locale().to_string(), entries, update);
    if tray.menu.as_ref() != Some(&menu) {
        tray.icon
            .set_menu(Some(Box::new(build_menu(&menu.1, menu.2.as_deref()))));
        tray.menu = Some(menu);
        #[cfg(target_os = "macos")]
        crate::ui::app::set_app_menus(state.read(cx).updates, cx);
    }
    if tray.badge != Some(badge) {
        let icon =
            Icon::from_rgba_with_scale(icon_rgba(badge), SIZE, SIZE, 2.0).expect("32 × 32 RGBA");
        #[cfg(target_os = "macos")]
        let set = tray.icon.set_icon_templated(Some(icon));
        #[cfg(windows)]
        let set = tray.icon.set_icon(Some(icon));
        if let Err(e) = set {
            tracing::warn!("cannot set the tray icon: {e}");
        }
        tray.badge = Some(badge);
    }
}

/// The items after the last separator: "Update to <version>…" if `update`, then "Quit".
fn last_items(update: Option<&str>) -> Vec<(&'static str, String)> {
    let update = update.map(|version| (UPDATE, t!("tray.update", version = version).into_owned()));
    update
        .into_iter()
        .chain([(QUIT, t!("tray.quit").into_owned())])
        .collect()
}

fn build_menu(entries: &[Entry], update: Option<&str>) -> Menu {
    let menu = Menu::new();
    for (i, e) in entries.iter().enumerate() {
        let accelerator = (cfg!(target_os = "macos") && i < 9)
            .then(|| format!("CmdOrCtrl+{}", i + 1).parse().expect("accelerator"));
        let item = MenuItem::with_id(e.id.to_string(), &e.label, true, accelerator);
        menu.append(&item).expect("tray menu");
    }
    if !entries.is_empty() {
        menu.append(&PredefinedMenuItem::separator())
            .expect("tray menu");
    }
    menu.append_items(&[
        &MenuItem::with_id(UNMOUNT_ALL, t!("tray.unmount_all"), true, None),
        &MenuItem::with_id(OPEN, t!("tray.open"), true, None),
        &PredefinedMenuItem::separator(),
    ])
    .expect("tray menu");
    for (id, label) in last_items(update) {
        menu.append(&MenuItem::with_id(id, label, true, None))
            .expect("tray menu");
    }
    menu
}

fn on_click(id: &MenuId, state: &Entity<AppState>, cx: &mut App) {
    match id.0.as_str() {
        UNMOUNT_ALL => state.update(cx, |s, cx| s.unmount_all(cx)),
        OPEN => open_main_window(state, cx),
        QUIT => state.update(cx, |s, cx| s.quit(cx)),
        UPDATE => {
            let version = state.read(cx).available_update().map(|a| a.version.clone());
            if let Some(version) = version {
                open_in_main_window(state, cx, move |state, window, cx| {
                    prompts::open_update(state, version, window, cx)
                });
            }
        }
        other => {
            if let Ok(id) = Uuid::parse_str(other) {
                state.update(cx, |s, cx| s.toggle(id, cx));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use engine::error::ErrorKind;
    use engine::profile::{Auth, MountTarget};

    use super::*;

    fn profile(name: &str) -> Profile {
        Profile {
            id: Uuid::new_v4(),
            name: name.into(),
            host: "a.example.com".into(),
            port: 22,
            user: "alice".into(),
            remote_path: "/".into(),
            mount_point: MountTarget::Path(format!("/tmp/amarre-{name}").into()),
            auth: Auth::Password,
            auto_mount: false,
            hide_macos_metadata: false,
        }
    }

    fn mounted() -> Status {
        Status::Mounted {
            path: "/tmp/x".into(),
            read_only: false,
            since: Instant::now(),
        }
    }

    fn failed() -> Status {
        Status::Failed {
            error: ErrorKind::Io,
        }
    }

    #[test]
    fn entry_labels() {
        let profiles: Vec<_> = ["R&D", "b", "c", "d"].map(profile).into();
        let statuses = [
            mounted(),
            Status::Reconnecting { attempt: 1 },
            failed(),
            Status::Unmounted,
        ];
        let status = |id| {
            let i = profiles.iter().position(|p| p.id == id).unwrap();
            statuses[i].clone()
        };
        let labels: Vec<_> = entries(&profiles, status)
            .into_iter()
            .map(|e| e.label)
            .collect();
        let expected = if cfg!(windows) {
            ["&1 ● R&&D", "&2 ◐ b", "&3 ▲ c", "&4 ○ d"]
        } else {
            ["● R&&D", "◐ b", "▲ c", "○ d"]
        };
        assert_eq!(labels, expected);
        assert_eq!(
            entries(&profiles, status)
                .into_iter()
                .map(|e| e.id)
                .collect::<Vec<_>>(),
            profiles.iter().map(|p| p.id).collect::<Vec<_>>()
        );

        let ten: Vec<_> = (0..10).map(|i| profile(&i.to_string())).collect();
        let labels: Vec<_> = entries(&ten, |_| Status::Unmounted)
            .into_iter()
            .map(|e| e.label)
            .collect();
        if cfg!(windows) {
            assert_eq!(labels[0], "&1 ○ 0");
            assert_eq!(labels[8], "&9 ○ 8");
        }
        assert_eq!(labels[9], "○ 9");
    }

    #[test]
    fn badge_rule() {
        let profiles = vec![profile("a"), profile("b")];
        let one = |s: Status| {
            let target = profiles[1].id;
            badge(&profiles, move |id| {
                if id == target {
                    s.clone()
                } else {
                    Status::Unmounted
                }
            })
        };
        assert!(one(Status::Reconnecting { attempt: 3 }));
        assert!(one(failed()));
        assert!(!one(mounted()));
        assert!(!one(Status::Connecting));
        assert!(!one(Status::Unmounted));
    }

    #[test]
    fn icon_badge_pixels() {
        let alpha = |rgba: &[u8], x: usize, y: usize| rgba[(y * SIZE as usize + x) * 4 + 3];
        let (plain, badged) = (icon_rgba(false), icon_rgba(true));
        assert_eq!(plain.len(), 32 * 32 * 4);
        assert_eq!(badged.len(), 32 * 32 * 4);
        assert_eq!(alpha(&plain, DOT, DOT), 0);
        assert_eq!(alpha(&badged, DOT, DOT), 255);
        // The silhouette is drawn, and the badge leaves most of it untouched.
        let drawn = |rgba: &[u8]| (0..32 * 32).filter(|i| rgba[i * 4 + 3] > 127).count();
        assert!(drawn(&plain) > 60);
        // A clear gap separates the dot from the silhouette.
        assert_eq!(alpha(&badged, DOT - DOT_GAP as usize + 1, DOT), 0);
    }

    #[test]
    fn tray_shows_update_only_when_available() {
        let ids = |update| {
            last_items(update)
                .into_iter()
                .map(|(id, _)| id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(None), [QUIT]);
        assert_eq!(ids(Some("2026.12.1")), [UPDATE, QUIT]);
        assert!(last_items(Some("2026.12.1"))[0].1.contains("2026.12.1"));
    }
}
