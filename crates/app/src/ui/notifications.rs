//! Mount failures and other notices: a toast in the window if it is open, and always a system
//! notification. Both are keyed by the notice's tag (a profile id), so a new notice replaces the
//! previous one of the same profile instead of piling up during a full disk.

use gpui_kit::component::WindowExt;
use gpui_kit::component::notification::Notification;
use gpui_kit::*;
use uuid::Uuid;

use crate::ui::state::{AppEvent, AppState, Notice};
use crate::ui::window::open_main_window;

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
    let note = if notice.error {
        Notification::error(notice.body.clone())
    } else {
        Notification::info(notice.body.clone())
    };
    note.id1::<Notice>(SharedString::from(notice.tag.clone()))
        .title(notice.title.clone())
        .autohide(false)
}

/// Subscribes to `AppEvent::Notify`. Called in `run` right after the AppState is created, before
/// any emission; also posts `startup_notice` as a system notification (the window still takes
/// it for its toast).
pub fn install(state: &Entity<AppState>, cx: &mut App) {
    if let Some(notice) = &state.read(cx).startup_notice {
        cx.show_system_notification(system(notice));
    }
    cx.subscribe(state, |_, event, cx| {
        if let AppEvent::Notify(notice) = event {
            if let Some(window) = cx.windows().first() {
                let _ = window.update(cx, |_, window, cx| {
                    window.push_notification(toast(notice), cx)
                });
            }
            cx.show_system_notification(system(notice));
        }
    })
    .detach();
    // Replaces gpui-component's handler, which only serves its own `delivery(System)` toasts:
    // the app never posts those.
    let state = state.clone();
    cx.on_system_notification_response(move |response, cx| {
        // The tag is the profile id; "config" (startup notice) only opens the window.
        if let Ok(id) = Uuid::parse_str(&response.tag) {
            state.update(cx, |s, cx| s.select(Some(id), cx));
        }
        open_main_window(&state, cx);
    });
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::WindowExt;
    use gpui_kit::{AppContext, Entity, SystemNotificationResponse, TestAppContext};
    use uuid::Uuid;

    use super::{install, system};
    use crate::config::Config;
    use crate::ui::state::{AppEvent, AppState, Notice};
    use crate::ui::window::open_main_window;

    fn notice(tag: &str, title: &str) -> Notice {
        Notice {
            tag: tag.into(),
            title: title.into(),
            body: "body".into(),
            error: true,
        }
    }

    fn setup(cx: &mut TestAppContext) -> (Entity<AppState>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let state =
            cx.new(|cx| AppState::new(Config::default(), path, "/nonexistent/amarre".into(), cx));
        cx.update(|cx| {
            gpui_kit::init(cx);
            // The test platform, like macOS and Windows, posts nothing without an identity.
            cx.set_app_identity("test.amarre", "Amarre");
            install(&state, cx);
        });
        (state, dir)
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
        cx.run_until_parked();
        assert!(cx.update(|cx| cx.windows().is_empty()));
        assert_eq!(cx.delivered_system_notifications().len(), 1);
    }

    #[gpui_kit::test]
    fn click_selects_profile_and_opens_window(cx: &mut TestAppContext) {
        let (state, _dir) = setup(cx);
        let id = Uuid::new_v4();
        cx.simulate_system_notification_response(SystemNotificationResponse {
            tag: id.to_string().into(),
            action_id: None,
        });
        cx.run_until_parked();
        assert_eq!(state.read_with(cx, |s, _| s.selected()), Some(id));
        assert_eq!(cx.update(|cx| cx.windows().len()), 1);
    }
}
