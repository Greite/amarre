//! Spike: GPUI + gpui-component window and a tray-icon menu on the same main thread.

// No console window on Windows: closing it would kill the app.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::sync::Arc;

use futures::StreamExt;
use gpui_kit::component::{
    ActiveTheme, Theme, TitleBar,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
    label::Label,
    v_flex,
};
use gpui_kit::*;
use tray_icon::{
    Icon, TrayIconBuilder,
    menu::{Menu, MenuEvent, MenuItem},
};

struct Spike {
    clicks: Entity<usize>,
    input: Entity<InputState>,
    _subscriptions: [Subscription; 2],
}

impl Spike {
    fn new(clicks: Entity<usize>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Theme::sync_system_appearance(Some(window), cx);
        Self {
            input: cx.new(|cx| InputState::new(window, cx).placeholder("hôte:/chemin")),
            _subscriptions: [
                cx.observe(&clicks, |_, _, cx| cx.notify()),
                cx.observe_window_appearance(window, |_, window, cx| {
                    Theme::sync_system_appearance(Some(window), cx)
                }),
            ],
            clicks,
        }
    }
}

impl Render for Spike {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let clicks = self.clicks.clone();
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(TitleBar::new().child("Amarre spike"))
            .child(
                v_flex()
                    .p_4()
                    .gap_3()
                    .child(Label::new(format!("Compteur : {}", self.clicks.read(cx))))
                    .child(Input::new(&self.input))
                    .child(
                        Button::new("bump")
                            .primary()
                            .label("+1")
                            .on_click(move |_, _, cx| clicks.update(cx, bump)),
                    ),
            )
    }
}

fn bump(n: &mut usize, cx: &mut Context<usize>) {
    *n += 1;
    cx.notify();
}

fn open(clicks: Entity<usize>, cx: &mut App) {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(420.), px(240.)), cx)),
        ..TitleBar::window_options()
    };
    gpui_kit::open_window(options, cx, |window, cx| {
        cx.new(|cx| Spike::new(clicks, window, cx))
    })
    .expect("open window");
}

fn main() {
    gpui_kit::application()
        // Icons for gpui-component (Windows caption buttons of the TitleBar among them).
        .with_assets(gpui_kit::assets::Assets)
        // Closing the last window must not quit (the default on Windows).
        .with_quit_mode(QuitMode::Explicit)
        .run(|cx| {
            gpui_kit::init(cx);
            let clicks = cx.new(|_| 0usize);
            open(clicks.clone(), cx);

            // The tray lives on the main thread, created in the `run` callback (on macOS,
            // after the loop started); GPUI's loop (NSApp / GetMessageW) pumps its events.
            let bump_item = MenuItem::new("Incrémenter", true, None);
            let quit_item = MenuItem::new("Quitter", true, None);
            let menu = Menu::new();
            menu.append_items(&[&bump_item, &quit_item])
                .expect("tray menu");
            let tray = TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_tooltip("Amarre spike")
                // Opaque blue square: visible on light and dark menu bars / taskbars.
                .with_icon(
                    Icon::from_rgba([59, 130, 246, 255].repeat(32 * 32), 32, 32).expect("icon"),
                )
                .build()
                .expect("tray icon");

            // Menu events: muda handler -> channel -> GPUI foreground task (woken by the
            // platform dispatcher, so no polling).
            let (tx, mut rx) = futures::channel::mpsc::unbounded();
            MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
                let _ = tx.unbounded_send(e);
            })));
            cx.spawn(async move |cx| {
                while let Some(event) = rx.next().await {
                    if event.id == quit_item.id() {
                        break;
                    }
                    if event.id == bump_item.id() {
                        cx.update(|cx| {
                            clicks.update(cx, bump);
                            if cx.windows().is_empty() {
                                open(clicks.clone(), cx);
                                cx.activate(true);
                            }
                        });
                    }
                }
                drop(tray); // remove the icon before exiting
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
}
