//! The Marine (light) and Graphite (dark) themes, embedded from `assets/theme.json`.

use std::borrow::Cow;
use std::rc::Rc;
use std::sync::LazyLock;

use gpui_kit::component::{Theme, ThemeMode, ThemeSet, try_parse_color};
use gpui_kit::{App, Hsla};

const THEME: &str = include_str!("../../assets/theme.json");

/// The colors a theme thumbnail draws, read from `theme.json`.
#[derive(Clone, Copy)]
pub(crate) struct Preview {
    pub sidebar: Hsla,
    pub background: Hsla,
    pub primary: Hsla,
    pub border: Hsla,
}

/// Light, then dark.
static PREVIEWS: LazyLock<[Preview; 2]> = LazyLock::new(|| {
    let set: serde_json::Value = serde_json::from_str(THEME).expect("embedded theme.json is valid");
    let read = |mode: &str| {
        let colors = &set["themes"]
            .as_array()
            .and_then(|themes| themes.iter().find(|t| t["mode"] == mode))
            .expect("theme.json has a light and a dark theme")["colors"];
        let color = |key: &str| {
            colors[key]
                .as_str()
                .and_then(|c| try_parse_color(c).ok())
                .unwrap_or_else(|| panic!("theme.json: {mode} {key}"))
        };
        Preview {
            sidebar: color("sidebar.background"),
            background: color("background"),
            primary: color("primary.background"),
            border: color("border"),
        }
    };
    [read("light"), read("dark")]
});

pub(crate) fn preview(mode: ThemeMode) -> Preview {
    PREVIEWS[usize::from(mode.is_dark())]
}

/// The Inter faces the themes name in `font.family`.
pub(crate) const FONTS: [&[u8]; 4] = [
    include_bytes!("../../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../../assets/fonts/Inter-Bold.ttf"),
];

/// Makes the Amarre themes the light and dark themes of the app. Call it right after
/// `gpui_kit::init`, which creates the global `Theme`, and before any `apply_theme`.
///
/// The `ThemeRegistry` is bypassed: `load_themes_from_str` ignores `is_default`, and
/// `Theme::change` reads the registry defaults only when it creates the global. Setting
/// `light_theme` and `dark_theme` once therefore holds across mode changes (spec §3).
pub fn install(cx: &mut App) {
    let text = cx.text_system();
    let loaded = text.add_fonts(FONTS.iter().map(|b| Cow::Borrowed(*b)).collect());
    if loaded.is_err() || !text.all_font_names().iter().any(|n| n == "Inter") {
        tracing::error!("Inter is not registered; the UI falls back to the default font");
    }
    let set: ThemeSet = serde_json::from_str(THEME).expect("embedded theme.json is valid");
    let theme = Theme::global_mut(cx);
    for config in set.themes {
        if config.mode.is_dark() {
            theme.dark_theme = Rc::new(config);
        } else {
            theme.light_theme = Rc::new(config);
        }
    }
}

/// WCAG contrast ratio between two opaque colors.
#[cfg(test)]
pub(crate) fn contrast(a: gpui_kit::Hsla, b: gpui_kit::Hsla) -> f32 {
    fn luminance(c: gpui_kit::Hsla) -> f32 {
        let c = gpui_kit::Rgba::from(c);
        let lin = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    }
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ThemeChoice;
    use crate::ui::window::apply_theme;
    use gpui_kit::component::ActiveTheme;
    use gpui_kit::{TestAppContext, WindowAppearance};

    fn json_color(theme: &str, key: &str) -> Hsla {
        let set: serde_json::Value = serde_json::from_str(THEME).unwrap();
        let theme = set["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == theme)
            .unwrap();
        try_parse_color(theme["colors"][key].as_str().unwrap()).unwrap()
    }

    /// Typographic family (nameID 16), else family (nameID 1), from the sfnt `name` table
    /// (Windows platform, Unicode BMP, UTF-16BE).
    fn family_name(font: &[u8]) -> Option<String> {
        let u16_at = |o: usize| Some(u16::from_be_bytes(font.get(o..o + 2)?.try_into().ok()?));
        let u32_at = |o: usize| Some(u32::from_be_bytes(font.get(o..o + 4)?.try_into().ok()?));
        let name = (0..u16_at(4)? as usize)
            .map(|i| 12 + 16 * i)
            .find(|&r| font.get(r..r + 4) == Some(b"name"))
            .and_then(|r| u32_at(r + 8))? as usize;
        let strings = name + u16_at(name + 4)? as usize;
        let lookup = |id: u16| {
            (0..u16_at(name + 2)? as usize)
                .map(|i| name + 6 + 12 * i)
                .find(|&r| {
                    u16_at(r) == Some(3) && u16_at(r + 2) == Some(1) && u16_at(r + 6) == Some(id)
                })
                .and_then(|r| {
                    let start = strings + u16_at(r + 10)? as usize;
                    let bytes = font.get(start..start + u16_at(r + 8)? as usize)?;
                    let units: Vec<u16> = bytes
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_be_bytes(*c))
                        .collect();
                    String::from_utf16(&units).ok()
                })
        };
        lookup(16).or_else(|| lookup(1))
    }

    #[test]
    fn fonts_declare_inter() {
        // Each embedded TTF is a TrueType/OpenType file whose `name` table gives "Inter" as the
        // typographic family (nameID 16), or as the family (nameID 1) when nameID 16 is absent.
        for bytes in FONTS {
            assert_eq!(family_name(bytes).as_deref(), Some("Inter"));
        }
    }

    #[gpui_kit::test]
    fn theme_uses_inter(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            install(cx)
        });
        for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
            cx.update(|cx| apply_theme(choice, None, cx));
            cx.update(|cx| assert_eq!(cx.theme().font_family.as_ref(), "Inter"));
        }
    }

    #[test]
    fn theme_preview_reads_json() {
        for (mode, name) in [
            (ThemeMode::Light, "Amarre Light"),
            (ThemeMode::Dark, "Amarre Dark"),
        ] {
            let p = preview(mode);
            assert_eq!(p.primary, json_color(name, "primary.background"));
            assert_eq!(p.sidebar, json_color(name, "sidebar.background"));
            assert_eq!(p.background, json_color(name, "background"));
            assert_eq!(p.border, json_color(name, "border"));
        }
    }

    #[test]
    fn theme_json_has_light_and_dark() {
        let set: ThemeSet = serde_json::from_str(THEME).unwrap();
        let modes: Vec<_> = set
            .themes
            .iter()
            .map(|t| (t.name.as_ref(), t.mode))
            .collect();
        assert_eq!(
            modes,
            [
                ("Amarre Light", ThemeMode::Light),
                ("Amarre Dark", ThemeMode::Dark)
            ]
        );
    }

    #[gpui_kit::test]
    fn brand_theme_stays_active_across_modes(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            install(cx)
        });
        let system = match cx.update(|cx| cx.window_appearance()) {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => "Amarre Dark",
            _ => "Amarre Light",
        };
        for (choice, name) in [
            (ThemeChoice::Light, "Amarre Light"),
            (ThemeChoice::Dark, "Amarre Dark"),
            (ThemeChoice::Light, "Amarre Light"),
            (ThemeChoice::System, system),
        ] {
            cx.update(|cx| apply_theme(choice, None, cx));
            cx.update(|cx| {
                assert_eq!(cx.theme().theme_name().as_ref(), name);
                assert_eq!(cx.theme().primary, json_color(name, "primary.background"));
            });
        }
    }

    #[gpui_kit::test]
    fn text_contrast(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            install(cx)
        });
        for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
            cx.update(|cx| {
                apply_theme(choice, None, cx);
                let t = cx.theme();
                for (label, fg, bg) in [
                    ("foreground", t.foreground, t.background),
                    ("muted", t.muted_foreground, t.background),
                    ("muted on card", t.muted_foreground, t.group_box),
                    ("primary", t.primary_foreground, t.primary),
                    ("primary hover", t.primary_foreground, t.primary_hover),
                    ("sidebar", t.foreground, t.sidebar),
                    ("muted on sidebar", t.muted_foreground, t.sidebar),
                    ("link", t.link, t.background),
                    ("danger", t.danger, t.background),
                    ("danger on card", t.danger, t.group_box),
                    ("warning on card", t.warning, t.group_box),
                    ("danger on secondary", t.danger, t.secondary),
                    ("success", t.success, t.background),
                    ("success on card", t.success, t.group_box),
                    ("success on secondary", t.success, t.secondary),
                    (
                        "danger button",
                        t.button_danger_foreground,
                        t.background.blend(t.button_danger),
                    ),
                    (
                        "danger button hover",
                        t.button_danger_foreground,
                        t.background.blend(t.button_danger_hover),
                    ),
                    (
                        "danger button active",
                        t.button_danger_foreground,
                        t.background.blend(t.button_danger_active),
                    ),
                ] {
                    let ratio = contrast(fg, bg);
                    assert!(ratio >= 4.5, "{choice:?} {label}: {ratio:.2}");
                }
                // Non-text parts of a control need 3:1 (WCAG 1.4.11).
                for (label, fg, bg) in [
                    ("switch track on card", t.switch, t.group_box),
                    ("switch thumb", t.switch_thumb, t.switch),
                ] {
                    let ratio = contrast(fg, bg);
                    assert!(ratio >= 3.0, "{choice:?} {label}: {ratio:.2}");
                }
            });
        }
    }
}
