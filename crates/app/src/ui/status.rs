//! State shape and text (spec §6): never the color alone.

use engine::config::SessionConfig;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable};
use gpui_kit::{AnyElement, App, Hsla, IntoElement, Styled, div, px};
use rust_i18n::t;

use crate::i18n::error_cause;
use crate::supervisor::Status;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Filled,
    Spinner,
    Triangle,
    Ring,
}

impl Shape {
    /// Tray glyph: ● ◐ ▲ ○.
    pub fn glyph(self) -> char {
        match self {
            Shape::Filled => '●',
            Shape::Spinner => '◐',
            Shape::Triangle => '▲',
            Shape::Ring => '○',
        }
    }
}

/// Shape and translated text of a status.
pub fn status_view(status: &Status) -> (Shape, String) {
    let (shape, text) = match status {
        Status::Mounted {
            read_only: false, ..
        } => (Shape::Filled, t!("status.mounted")),
        Status::Mounted {
            read_only: true, ..
        } => (Shape::Filled, t!("status.mounted_read_only")),
        Status::Connecting => (Shape::Spinner, t!("status.connecting")),
        Status::Reconnecting { attempt } => (
            Shape::Spinner,
            t!(
                "status.reconnecting",
                attempt = attempt,
                max = SessionConfig::default().max_attempts
            ),
        ),
        Status::Unmounting => (Shape::Spinner, t!("status.unmounting")),
        Status::Failed { error } => (
            Shape::Triangle,
            t!("status.failed", cause = error_cause(*error)),
        ),
        Status::Unmounted => (Shape::Ring, t!("status.unmounted")),
    };
    (shape, text.into_owned())
}

/// Background opacity of a tinted status card, over `background`.
pub const CARD_TINT: f32 = 0.06;
/// Border opacity of a tinted status card.
pub const CARD_TINT_BORDER: f32 = 0.4;

/// Tone of the status card: `success` mounted, `warning` in transition, `danger` failed, none
/// unmounted. The shape and the text carry the state; the tint only reinforces them.
pub fn card_tone(shape: Shape, cx: &App) -> Option<Hsla> {
    let theme = cx.theme();
    match shape {
        Shape::Filled => Some(theme.success),
        Shape::Spinner => Some(theme.warning),
        Shape::Triangle => Some(theme.danger),
        Shape::Ring => None,
    }
}

/// 12 px element: filled `success` dot, `warning` spinner (static under reduced motion),
/// `danger` triangle, `muted_foreground` ring. A `tint` replaces the state color, for a shape
/// over a colored background: the shape still tells the state.
pub fn shape_element(shape: Shape, tint: Option<Hsla>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let size = px(12.);
    match shape {
        Shape::Filled => div()
            .size(size)
            .rounded_full()
            .bg(tint.unwrap_or(theme.success))
            .into_any_element(),
        Shape::Spinner => Spinner::new()
            .icon(IconName::LoaderCircle)
            .color(tint.unwrap_or(theme.warning))
            .with_size(size)
            .into_any_element(),
        Shape::Triangle => Icon::new(IconName::TriangleAlert)
            .with_size(size)
            .text_color(tint.unwrap_or(theme.danger))
            .into_any_element(),
        Shape::Ring => div()
            .size(size)
            .rounded_full()
            .border_1()
            .border_color(tint.unwrap_or(theme.muted_foreground))
            .into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use engine::error::ErrorKind;

    use gpui_kit::TestAppContext;

    use super::*;
    use crate::config::{Language, ThemeChoice};
    use crate::i18n::locale_lock;
    use crate::ui::theme::{contrast, install};
    use crate::ui::window::apply_theme;

    #[gpui_kit::test]
    fn card_tone_follows_shape(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            install(cx);
            let t = cx.theme();
            assert_eq!(card_tone(Shape::Ring, cx), None);
            assert_eq!(card_tone(Shape::Filled, cx), Some(t.success));
            assert_eq!(card_tone(Shape::Spinner, cx), Some(t.warning));
            assert_eq!(card_tone(Shape::Triangle, cx), Some(t.danger));
        });
    }

    #[gpui_kit::test]
    fn card_tint_keeps_contrast(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            install(cx)
        });
        for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
            cx.update(|cx| {
                apply_theme(choice, None, cx);
                let t = cx.theme();
                for (label, tone) in [
                    ("success", t.success),
                    ("warning", t.warning),
                    ("danger", t.danger),
                ] {
                    let card = t.background.blend(tone.opacity(CARD_TINT));
                    for (text, fg) in [("foreground", t.foreground), ("muted", t.muted_foreground)]
                    {
                        let ratio = contrast(fg, card);
                        assert!(ratio >= 4.5, "{choice:?} {text} on {label}: {ratio:.2}");
                    }
                }
                let ratio = contrast(t.danger, t.background.blend(t.danger.opacity(CARD_TINT)));
                assert!(ratio >= 4.5, "{choice:?} danger on danger card: {ratio:.2}");
            });
        }
    }

    fn mounted(read_only: bool) -> Status {
        Status::Mounted {
            path: "/tmp/x".into(),
            read_only,
            since: Instant::now(),
        }
    }

    #[test]
    fn status_text_and_shape() {
        let failed = Status::Failed {
            error: ErrorKind::Unreachable,
        };
        let cases = |fr: bool| {
            let pick = |f: &str, e: &str| if fr { f.to_string() } else { e.to_string() };
            [
                (mounted(false), Shape::Filled, pick("Monté", "Mounted")),
                (
                    mounted(true),
                    Shape::Filled,
                    pick(
                        "Monté · lecture seule (serveur sans fsync)",
                        "Mounted · read-only (server without fsync)",
                    ),
                ),
                (
                    Status::Connecting,
                    Shape::Spinner,
                    pick("Connexion…", "Connecting…"),
                ),
                (
                    Status::Reconnecting { attempt: 2 },
                    Shape::Spinner,
                    pick("Reconnexion 2/5", "Reconnecting 2/5"),
                ),
                (
                    Status::Unmounting,
                    Shape::Spinner,
                    pick("Démontage…", "Unmounting…"),
                ),
                (
                    failed.clone(),
                    Shape::Triangle,
                    pick("Échec · serveur injoignable", "Failed · server unreachable"),
                ),
                (Status::Unmounted, Shape::Ring, pick("Démonté", "Unmounted")),
            ]
        };
        let _lock = locale_lock(Language::Fr);
        for (status, shape, text) in cases(true) {
            assert_eq!(status_view(&status), (shape, text), "{status:?}");
        }
        crate::i18n::apply(Language::En);
        for (status, shape, text) in cases(false) {
            assert_eq!(status_view(&status), (shape, text), "{status:?}");
        }

        let shape = |s: &Status| status_view(s).0;
        let stable = [
            shape(&mounted(false)),
            shape(&failed),
            shape(&Status::Unmounted),
        ];
        assert!(stable[0] != stable[1] && stable[1] != stable[2] && stable[0] != stable[2]);
        for transient in [
            Status::Connecting,
            Status::Reconnecting { attempt: 1 },
            Status::Unmounting,
        ] {
            assert_eq!(shape(&transient), Shape::Spinner);
        }
        assert_eq!(Shape::Spinner.glyph(), '◐');
    }
}
