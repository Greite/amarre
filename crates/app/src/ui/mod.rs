//! GPUI front end (macOS and Windows).

pub mod about;
pub mod app;
pub mod brand;
pub mod detail;
pub mod import_dialog;
pub mod layout;
pub mod login;
pub mod notifications;
pub mod profile_form;
pub mod prompts;
pub mod settings;
pub mod sidebar;
pub mod state;
pub mod status;
pub mod theme;
pub mod tray;
pub mod window;

pub use app::run;

/// A translated label.
pub fn tr(key: &str) -> gpui_kit::SharedString {
    rust_i18n::t!(key).into_owned().into()
}
