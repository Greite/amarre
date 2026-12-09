//! Signed auto-update from GitHub Releases. The network calls need the `updater` feature; the
//! rest is always compiled.

use std::path::Path;
#[cfg(target_os = "macos")]
use std::process::Command;
use std::time::Duration;

#[cfg(feature = "updater")]
use cargo_packager_updater::{
    Config, Update, UpdaterBuilder, WindowsConfig, WindowsUpdateInstallMode,
};

/// Minisign public key of the release signatures: the base64 of the `.pub` file written by
/// `cargo packager signer generate`.
pub const UPDATE_PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDM5REI5RUM5RTVFN0MzQjUKUldTMXcrZmx5WjdiT1l0Q3RZemlpYXFYZHFndHlBM0lhMnI2aFYwcGQyQTZ5bXVZdStSb0lJRDcK";
pub const UPDATE_ENDPOINT: &str =
    "https://github.com/Greite/amarre/releases/latest/download/latest.json";
pub const UPDATE_FIRST_CHECK: Duration = Duration::from_secs(60);
pub const UPDATE_EVERY: Duration = Duration::from_secs(24 * 3600);

/// A newer release, announced by `latest.json`.
#[derive(Debug)]
pub struct Available {
    pub version: String,
    #[cfg(feature = "updater")]
    update: Update,
}

/// Blocking. Windows installs in passive mode (`/P /R`): the NSIS installer skips the WinFsp
/// chain, so an update never prompts UAC; `/NS` keeps it from recreating the shortcuts the user
/// removed.
#[cfg(feature = "updater")]
pub fn check() -> Result<Option<Available>, String> {
    let version = env!("CARGO_PKG_VERSION")
        .parse()
        .map_err(|e: cargo_packager_updater::semver::Error| e.to_string())?;
    let config = Config {
        endpoints: vec![UPDATE_ENDPOINT.parse().map_err(|e| format!("{e}"))?],
        pubkey: UPDATE_PUBKEY.into(),
        windows: Some(WindowsConfig {
            installer_args: Some(vec!["/NS".into()]),
            install_mode: Some(WindowsUpdateInstallMode::Passive),
        }),
    };
    let update = UpdaterBuilder::new(version, config)
        .build()
        .and_then(|u| u.check())
        .map_err(|e| e.to_string())?;
    Ok(update.map(|update| Available {
        version: update.version.clone(),
        update,
    }))
}

/// Blocking. The package comes back only once its signature is verified.
pub fn download(a: &Available) -> Result<Vec<u8>, String> {
    #[cfg(feature = "updater")]
    return a.update.download().map_err(|e| e.to_string());
    #[cfg(not(feature = "updater"))]
    {
        let _ = a;
        Err("built without the updater feature".into())
    }
}

/// Blocking. macOS replaces the `.app` in place and returns; Windows starts the installer and
/// exits the process.
pub fn install(a: Available, bytes: Vec<u8>) -> Result<(), String> {
    #[cfg(feature = "updater")]
    return a.update.install(bytes).map_err(|e| e.to_string());
    #[cfg(not(feature = "updater"))]
    {
        let _ = (a, bytes);
        Err("built without the updater feature".into())
    }
}

/// `download` and `install`, behind a trait so that the `AppState` tests can fake them.
pub trait Updater: Send + Sync {
    fn download(&self, a: &Available) -> Result<Vec<u8>, String>;
    fn install(&self, a: Available, bytes: Vec<u8>) -> Result<(), String>;
}

/// The real `download` and `install`.
pub struct Release;

impl Updater for Release {
    fn download(&self, a: &Available) -> Result<Vec<u8>, String> {
        download(a)
    }

    fn install(&self, a: Available, bytes: Vec<u8>) -> Result<(), String> {
        install(a, bytes)
    }
}

/// `<bundle>.app` when `exe` is `<bundle>.app/Contents/MacOS/<binary>`: the directory the
/// updater replaces. Outside a bundle, the updater would replace the executable's directory.
pub fn bundle(exe: &Path) -> Option<&Path> {
    let dir = exe.parent()?;
    let app = dir.parent()?.parent()?;
    (dir.ends_with("Contents/MacOS") && app.extension().is_some_and(|e| e == "app")).then_some(app)
}

/// Whether to check for updates. macOS: only from a `.app` on a writable volume; a bundle run
/// from the DMG or translocated by Gatekeeper sits on a read-only volume, and its install would
/// fail after every volume was unmounted. A folder the user cannot write to (a non-admin's
/// `/Applications`) still updates: the updater asks for an administrator. Windows: always.
pub fn updatable(exe: &Path) -> bool {
    #[cfg(target_os = "macos")]
    return bundle(exe).is_some_and(on_writable_volume);
    #[cfg(windows)]
    {
        let _ = exe;
        true
    }
}

/// `statvfs` without `ST_RDONLY`; false if `path` cannot be examined.
#[cfg(target_os = "macos")]
fn on_writable_volume(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;

    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `path` is NUL-terminated and outlives the call; `stat` is written on success only,
    // and read only then.
    unsafe {
        libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) == 0
            && stat.assume_init().f_flag & libc::ST_RDONLY == 0
    }
}

/// Opens `bundle` once process `pid` is gone, from a shell in its own process group.
#[cfg(target_os = "macos")]
pub fn relaunch_command(bundle: &Path, pid: u32) -> Command {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;

    let mut command = Command::new("/bin/sh");
    command
        .args([
            "-c",
            r#"while kill -0 "$1" 2>/dev/null; do sleep 0.2; done; open "$2""#,
            "sh",
        ])
        .arg(pid.to_string())
        .arg(bundle)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    command
}

#[cfg(test)]
impl Available {
    pub(crate) fn fake(version: &str) -> Self {
        Self {
            version: version.into(),
            #[cfg(feature = "updater")]
            update: Update {
                config: Config::default(),
                body: None,
                current_version: env!("CARGO_PKG_VERSION").into(),
                version: version.into(),
                date: None,
                target: String::new(),
                extract_path: Default::default(),
                download_url: "https://example.com/".parse().unwrap(),
                signature: String::new(),
                timeout: None,
                headers: Default::default(),
                format: cargo_packager_updater::UpdateFormat::App,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_is_the_app_around_the_binary() {
        let exe = Path::new("/Applications/Amarre.app/Contents/MacOS/amarre");
        assert_eq!(bundle(exe), Some(Path::new("/Applications/Amarre.app")));
        assert_eq!(bundle(Path::new("/x/target/debug/amarre")), None);
        assert_eq!(bundle(Path::new("/x/Amarre.app/bin/amarre")), None);
        assert_eq!(bundle(Path::new("/x/Contents/MacOS/amarre")), None);
    }

    /// The sealed system volume stands in for a DMG or a translocated app: read-only.
    #[cfg(target_os = "macos")]
    #[test]
    fn read_only_bundle_never_checks() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("Amarre.app/Contents/MacOS/amarre");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        assert!(updatable(&exe));
        assert!(!updatable(&dir.path().join("amarre")));
        assert!(!updatable(Path::new(
            "/System/Applications/Calculator.app/Contents/MacOS/Calculator"
        )));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn relaunch_command_waits_for_pid() {
        let command = relaunch_command(Path::new("/Applications/A \"b\".app"), 4242);
        assert_eq!(command.get_program(), "/bin/sh");
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(
            args,
            [
                "-c",
                r#"while kill -0 "$1" 2>/dev/null; do sleep 0.2; done; open "$2""#,
                "sh",
                "4242",
                "/Applications/A \"b\".app",
            ]
        );
    }
}
