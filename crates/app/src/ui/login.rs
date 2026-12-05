//! Launch at login: a LaunchAgent on macOS, an `HKCU\…\Run` value on Windows, both starting
//! `amarre --background`.

use auto_launch::{AutoLaunch, AutoLaunchBuilder, MacOSLaunchMode, WindowsEnableMode};

use crate::ui::app::APP_ID;

fn auto_launch() -> Result<AutoLaunch, auto_launch::Error> {
    let exe = std::env::current_exe()?;
    let exe = exe
        .to_str()
        .ok_or_else(|| std::io::Error::other("non UTF-8 executable path"))?;
    AutoLaunchBuilder::new()
        .set_app_name(APP_ID)
        .set_app_path(exe)
        .set_args(&["--background"])
        .set_macos_launch_mode(MacOSLaunchMode::LaunchAgent)
        .set_windows_enable_mode(WindowsEnableMode::CurrentUser)
        .build()
}

pub fn set(enabled: bool) -> Result<(), auto_launch::Error> {
    let launch = auto_launch()?;
    if enabled {
        launch.enable()
    } else {
        launch.disable()
    }
}

/// At startup: enabled → written again (the executable may have moved); disabled → removed if
/// present.
pub fn reconcile(enabled: bool) {
    let result = auto_launch().and_then(|launch| {
        if enabled {
            launch.enable()
        } else if launch.is_enabled()? {
            launch.disable()
        } else {
            Ok(())
        }
    });
    if let Err(e) = result {
        tracing::warn!("cannot reconcile launch at login (enabled: {enabled}): {e}");
    }
}
