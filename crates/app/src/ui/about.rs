//! About dialog: version, licence, repository, WinFsp notice (Windows) and the BSD-3-Clause
//! notices of the platform's dependencies.

use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::component::link::Link;
use gpui_kit::component::{ActiveTheme, WindowExt, v_flex};
use gpui_kit::*;
use rust_i18n::t;

use crate::ui::app::APP_NAME;

macro_rules! notice {
    ($name:literal) => {
        (
            $name,
            include_str!(concat!("../../assets/notices/", $name, ".txt")),
        )
    };
}

/// BSD-3-Clause dependencies of the binary, from `cargo metadata` (Task 18 checks the list).
const NOTICES: &[(&str, &str)] = &[
    notice!("curve25519-dalek"),
    notice!("ed25519-dalek"),
    notice!("encoding_rs"),
    notice!("exr"),
    notice!("instant"),
    notice!("lebe"),
    notice!("moxcms"),
    #[cfg(target_os = "macos")]
    notice!("nfs3_server"),
    notice!("pxfm"),
    #[cfg(windows)]
    notice!("sha1_smol"),
    notice!("subtle"),
    notice!("tiny-skia"),
    notice!("tiny-skia-path"),
];

#[cfg(windows)]
const WINFSP_URL: &str = "https://github.com/winfsp/winfsp";

pub fn open(window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, |dialog, _, cx| {
        dialog
            .entrance(DialogEntrance::None)
            .title(SharedString::from(t!("about.title", name = APP_NAME)))
            .child(content(cx))
    });
}

fn content(cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let repository = env!("CARGO_PKG_REPOSITORY");
    let notices = NOTICES.iter().map(|(name, text)| {
        v_flex()
            .gap_1()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(*name))
            .child(
                div()
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(*text),
            )
    });
    let winfsp = {
        #[cfg(windows)]
        {
            Some(
                v_flex()
                    .child(SharedString::from(t!("about.winfsp")))
                    .child(Link::new("winfsp").href(WINFSP_URL).child(WINFSP_URL)),
            )
        }
        #[cfg(not(windows))]
        {
            None::<Div>
        }
    };
    v_flex()
        .gap_3()
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .child(APP_NAME),
        )
        .child(SharedString::from(t!(
            "about.version",
            version = env!("CARGO_PKG_VERSION")
        )))
        .child(SharedString::from(t!(
            "about.license",
            license = env!("CARGO_PKG_LICENSE")
        )))
        .child(Link::new("repository").href(repository).child(repository))
        .children(winfsp)
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(SharedString::from(t!("about.notices"))),
        )
        .child(
            v_flex()
                .id("about-notices")
                .gap_3()
                .max_h(px(280.))
                .overflow_y_scroll()
                .children(notices),
        )
}
