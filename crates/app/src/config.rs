use engine::profile::Profile;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{fs, io};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub profiles: Vec<Profile>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub launch_at_login: bool,
    pub language: Language,
    pub theme: ThemeChoice,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    Auto,
    Fr,
    En,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, PartialEq)]
pub enum Loaded {
    Fresh(Config),
    Existing(Config),
    /// The unreadable file was renamed to `backup`; `config` is the default.
    Recovered {
        config: Config,
        backup: PathBuf,
    },
}

/// `dirs::config_dir()/amarre/config.toml` : ~/Library/Application Support (macOS), %APPDATA% (Windows).
pub fn default_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("amarre").join("config.toml"))
}

pub fn load(path: &Path) -> io::Result<Loaded> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok(Loaded::Fresh(Config::default()));
        }
        Err(e) => return Err(e),
    };
    match std::str::from_utf8(&bytes)
        .ok()
        .and_then(|text| toml::from_str(text).ok())
    {
        Some(config) => Ok(Loaded::Existing(config)),
        None => {
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let backup = path.with_file_name(format!("config.invalid-{secs}.toml"));
            fs::rename(path, &backup)?;
            Ok(Loaded::Recovered {
                config: Config::default(),
                backup,
            })
        }
    }
}

/// Creates the parent folder, writes and flushes `config.toml.tmp`, then renames it: never a
/// half-written or empty file, even after a power loss.
pub fn save(path: &Path, config: &Config) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = toml::to_string(config).map_err(io::Error::other)?;
    let tmp = path.with_extension("toml.tmp");
    let mut file = fs::File::create(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::profile::{Auth, MountTarget};
    use uuid::Uuid;

    fn profile(name: &str, mount_point: MountTarget, auth: Auth) -> Profile {
        Profile {
            id: Uuid::new_v4(),
            name: name.into(),
            host: "example.com".into(),
            port: 22,
            user: "me".into(),
            remote_path: "/srv".into(),
            mount_point,
            auth,
            auto_mount: true,
            hide_macos_metadata: true,
        }
    }

    #[test]
    fn round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/config.toml");
        let config = Config {
            settings: Settings {
                launch_at_login: true,
                language: Language::Fr,
                theme: ThemeChoice::Dark,
            },
            profiles: vec![
                profile(
                    "a",
                    MountTarget::Path("/Volumes/a".into()),
                    Auth::Key {
                        path: "/k/id_ed25519".into(),
                    },
                ),
                profile("b", MountTarget::Drive('X'), Auth::Password),
            ],
        };
        save(&path, &config).unwrap();
        assert_eq!(load(&path).unwrap(), Loaded::Existing(config));
    }

    #[test]
    fn non_utf8_file_is_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, b"\xff\xfe").unwrap();
        let Loaded::Recovered { backup, .. } = load(&path).unwrap() else {
            panic!("expected Recovered");
        };
        assert_eq!(fs::read(&backup).unwrap(), b"\xff\xfe");
        assert!(!path.exists());
    }

    #[test]
    fn missing_file_is_fresh() {
        let dir = tempfile::tempdir().unwrap();
        let loaded = load(&dir.path().join("config.toml")).unwrap();
        assert_eq!(loaded, Loaded::Fresh(Config::default()));
    }

    #[test]
    fn invalid_file_is_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "profiles = 3").unwrap();
        let Loaded::Recovered { config, backup } = load(&path).unwrap() else {
            panic!("expected Recovered");
        };
        assert_eq!(config, Config::default());
        assert_eq!(backup.parent(), Some(dir.path()));
        assert!(
            backup
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("config.invalid-")
        );
        assert_eq!(fs::read_to_string(&backup).unwrap(), "profiles = 3");
        assert!(!path.exists());
    }

    #[test]
    fn partial_settings_use_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "[settings]\nlanguage = \"fr\"").unwrap();
        let Loaded::Existing(config) = load(&path).unwrap() else {
            panic!("expected Existing");
        };
        assert_eq!(config.settings.language, Language::Fr);
        assert_eq!(config.settings.theme, ThemeChoice::System);
        assert!(!config.settings.launch_at_login);
        assert!(config.profiles.is_empty());
    }
}
