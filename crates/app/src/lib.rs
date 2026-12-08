rust_i18n::i18n!("locales", fallback = "en");

pub mod cli;
pub mod config;
pub mod form;
pub mod i18n;
pub mod import;
pub mod instance;
pub mod supervisor;
#[cfg(any(target_os = "macos", windows))]
pub mod ui;
#[cfg(any(target_os = "macos", windows))]
pub mod update;
pub mod vault;
