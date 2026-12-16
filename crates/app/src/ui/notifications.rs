//! Mount failures and other notices: a toast in the window if it is open, and always a system
//! notification. Both are keyed by the notice's tag (a profile id), so a new notice replaces the
//! previous one of the same profile instead of piling up during a full disk. The system one is
//! also coalesced over `SYSTEM_WINDOW`: macOS cancels a pending request when the next one with
//! the same identifier arrives, so a burst of failed writes delivered none.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use engine::error::ErrorKind;
use gpui_kit::component::WindowExt;
use gpui_kit::component::notification::Notification;
use gpui_kit::*;
use uuid::Uuid;

use crate::i18n::error_message;
use crate::ui::state::{AppEvent, AppState, Notice};
use crate::ui::window::open_main_window;

/// A tag's system notification is posted this long after its first notice, with the newest.
const SYSTEM_WINDOW: Duration = Duration::from_secs(1);

/// Notice → SystemNotification { tag, title, body, actions: vec![] }.
pub fn system(notice: &Notice) -> SystemNotification {
    SystemNotification {
        tag: notice.tag.clone().into(),
        title: notice.title.clone().into(),
        body: notice.body.clone().into(),
        actions: vec![],
    }
}

/// The in-app toast; its id comes from the tag, so it replaces the previous one of that tag.
pub fn toast(notice: &Notice) -> Notification {
    Notification::error(notice.body.clone())
        .id1::<Notice>(SharedString::from(notice.tag.clone()))
        .title(notice.title.clone())
        .autohide(false)
}

/// A toast in this window for a failure that names no profile (settings, import).
pub fn push_error(title: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    let note = Notification::error(error_message(ErrorKind::Io))
        .title(title)
        .autohide(false);
    window.push_notification(note, cx);
}

/// Subscribes to `AppEvent::Notify`. Called in `run` after the AppState's own subscription and
/// `tray::install`, before any emission; also posts `startup_notice` as a system notification
/// (the window still takes it for its toast).
pub fn install(state: &Entity<AppState>, cx: &mut App) {
    if let Some(notice) = &state.read(cx).startup_notice {
        cx.show_system_notification(system(notice));
    }
    // Tag → newest notice of its open window. The timer is not restarted by later notices: a
    // failure that keeps going still gets posted.
    let pending: Rc<RefCell<HashMap<String, Notice>>> = Rc::default();
    cx.subscribe(state, move |_, event, cx| {
        if let AppEvent::Notify(notice) = event {
            if let Some(window) = cx.windows().first() {
                let _ = window.update(cx, |_, window, cx| {
                    window.push_notification(toast(notice), cx)
                });
            }
            let opened = pending
                .borrow_mut()
                .insert(notice.tag.clone(), notice.clone())
                .is_none();
            if opened {
                let (pending, tag) = (pending.clone(), notice.tag.clone());
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(SYSTEM_WINDOW).await;
                    let notice = pending.borrow_mut().remove(&tag);
                    if let Some(notice) = notice {
                        cx.update(|cx| cx.show_system_notification(system(&notice)));
                    }
                })
                .detach();
            }
        }
    })
    .detach();
    // Replaces gpui-component's handler, which only serves its own `delivery(System)` toasts:
    // the app never posts those.
    let state = state.clone();
    cx.on_system_notification_response(move |response, cx| {
        // The tag is the profile id; "config" (startup notice) or a profile deleted since then
        // only opens the window.
        if let Ok(id) = Uuid::parse_str(&response.tag)
            && state.read(cx).config.profiles.iter().any(|p| p.id == id)
        {
            // An open window may hold a draft with unsaved edits: its Detail asks first.
            let open = !cx.windows().is_empty();
            state.update(cx, |s, cx| {
                if open {
                    s.request_show(id, cx)
                } else {
                    s.select(Some(id), cx)
                }
            });
        }
        open_main_window(&state, cx);
    });
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui_kit::component::WindowExt;
    use gpui_kit::{AppContext, Entity, SystemNotificationResponse, TestAppContext};
    use uuid::Uuid;

    use super::{SYSTEM_WINDOW, install, system};
    use crate::config::Config;
    use crate::ui::state::{AppEvent, AppState, Notice};
    use crate::ui::window::open_main_window;

    fn notice(tag: &str, title: &str) -> Notice {
        Notice {
            tag: tag.into(),
            title: title.into(),
            body: "body".into(),
        }
    }

    fn profile(name: &str) -> engine::profile::Profile {
        engine::profile::Profile {
            id: Uuid::new_v4(),
            name: name.into(),
            host: "h.example".into(),
            port: 22,
            user: "u".into(),
            remote_path: "/".into(),
            mount_point: engine::profile::MountTarget::Path(format!("/tmp/amarre-{name}").into()),
            auth: engine::profile::Auth::Password,
            auto_mount: false,
            hide_macos_metadata: false,
        }
    }

    fn setup(cx: &mut TestAppContext) -> (Entity<AppState>, tempfile::TempDir) {
        setup_with(cx, Config::default(), None)
    }

    fn setup_with(
        cx: &mut TestAppContext,
        config: Config,
        startup: Option<Notice>,
    ) -> (Entity<AppState>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let state = cx.new(|cx| AppState::new(config, path, "/nonexistent/amarre".into(), cx));
        state.update(cx, |s, _| s.startup_notice = startup);
        cx.update(|cx| {
            gpui_kit::init(cx);
            // The test platform, like macOS and Windows, posts nothing without an identity.
            cx.set_app_identity("test.amarre", "Amarre");
            install(&state, cx);
        });
        (state, dir)
    }

    #[gpui_kit::test]
    fn startup_notice_posted_and_kept(cx: &mut TestAppContext) {
        let n = notice("config", "unreadable");
        let (state, _dir) = setup_with(cx, Config::default(), Some(n.clone()));
        assert_eq!(cx.delivered_system_notifications(), [system(&n)]);
        // Still there for the window's toast.
        assert_eq!(
            state.read_with(cx, |s, _| s.startup_notice.clone()),
            Some(n)
        );
    }

    #[test]
    fn system_notification_fields() {
        let n = system(&notice("tag", "title"));
        assert_eq!(n.tag.as_ref(), "tag");
        assert_eq!(n.title.as_ref(), "title");
        assert_eq!(n.body.as_ref(), "body");
        assert!(n.actions.is_empty());
    }

    #[gpui_kit::test]
    async fn notify_shows_in_window(cx: &mut TestAppContext) {
        let (state, _dir) = setup(cx);
        cx.update(|cx| open_main_window(&state, cx));
        cx.run_until_parked();
        let a = Uuid::new_v4().to_string();
        let b = Uuid::new_v4().to_string();
        for (tag, title) in [(&a, "first"), (&a, "second"), (&b, "other")] {
            state.update(cx, |_, cx| cx.emit(AppEvent::Notify(notice(tag, title))));
            cx.run_until_parked();
        }
        let window = cx.update(|cx| cx.windows()[0]);
        let toasts = window
            .update(cx, |_, window, cx| window.notifications(cx).len())
            .unwrap();
        // One per tag: the second notice of `a` replaced the first, in the window and the system.
        assert_eq!(toasts, 2);
        cx.executor().advance_clock(SYSTEM_WINDOW);
        cx.run_until_parked();
        let delivered = cx.delivered_system_notifications();
        assert_eq!(delivered.len(), 2);
        assert!(
            delivered
                .iter()
                .any(|n| n.tag.as_ref() == a && n.title.as_ref() == "second")
        );
    }

    #[gpui_kit::test]
    fn notify_without_window_still_posts_system(cx: &mut TestAppContext) {
        let (state, _dir) = setup(cx);
        state.update(cx, |_, cx| cx.emit(AppEvent::Notify(notice("a", "t"))));
        // The timer starts when its task first runs.
        cx.run_until_parked();
        cx.executor().advance_clock(SYSTEM_WINDOW);
        cx.run_until_parked();
        assert!(cx.update(|cx| cx.windows().is_empty()));
        assert_eq!(cx.delivered_system_notifications().len(), 1);
    }

    /// The test platform keeps one notification per tag, so a count cannot tell one post from
    /// three: nothing before the deadline and the last title after it can.
    #[gpui_kit::test]
    fn burst_posts_the_last_notice_once_the_window_ends(cx: &mut TestAppContext) {
        let (state, _dir) = setup(cx);
        for title in ["1", "2", "3"] {
            state.update(cx, |_, cx| cx.emit(AppEvent::Notify(notice("a", title))));
        }
        cx.run_until_parked();
        cx.executor()
            .advance_clock(SYSTEM_WINDOW - Duration::from_millis(1));
        cx.run_until_parked();
        assert!(cx.delivered_system_notifications().is_empty());
        cx.executor().advance_clock(Duration::from_millis(1));
        cx.run_until_parked();
        assert_eq!(
            cx.delivered_system_notifications(),
            [system(&notice("a", "3"))]
        );
    }

    #[gpui_kit::test]
    fn steady_notices_do_not_postpone_the_post(cx: &mut TestAppContext) {
        let (state, _dir) = setup(cx);
        let half = SYSTEM_WINDOW / 2;
        for title in ["1", "2"] {
            state.update(cx, |_, cx| cx.emit(AppEvent::Notify(notice("a", title))));
            cx.run_until_parked();
            cx.executor().advance_clock(half);
            cx.run_until_parked();
        }
        assert_eq!(
            cx.delivered_system_notifications(),
            [system(&notice("a", "2"))]
        );
    }

    #[gpui_kit::test]
    fn click_selects_profile_and_opens_window(cx: &mut TestAppContext) {
        let (a, b) = (profile("a"), profile("b"));
        let config = Config {
            profiles: vec![a, b.clone()],
            ..Config::default()
        };
        let (state, _dir) = setup_with(cx, config, None);
        cx.simulate_system_notification_response(SystemNotificationResponse {
            tag: b.id.to_string().into(),
            action_id: None,
        });
        cx.run_until_parked();
        assert_eq!(state.read_with(cx, |s, _| s.selected()), Some(b.id));
        assert_eq!(cx.update(|cx| cx.windows().len()), 1);
    }

    /// `remove_profile` notifies with the id it just removed when its save fails.
    #[gpui_kit::test]
    fn click_for_deleted_profile_only_opens_window(cx: &mut TestAppContext) {
        let (state, _dir) = setup(cx);
        let dead = Uuid::new_v4();
        cx.simulate_system_notification_response(SystemNotificationResponse {
            tag: dead.to_string().into(),
            action_id: None,
        });
        cx.run_until_parked();
        assert_eq!(state.read_with(cx, |s, _| s.selected()), None);
        assert_eq!(cx.update(|cx| cx.windows().len()), 1);
    }
}
