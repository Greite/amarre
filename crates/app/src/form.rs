//! Profile form model: the draft as typed, and its validation. No GPUI.

use std::path::{Path, PathBuf};

use engine::profile::{Auth, MountTarget, Profile};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq)]
pub enum MountChoice {
    Path(String),
    Drive(Option<char>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum AuthChoice {
    Agent,
    Key(String),
    Password,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub name: String,
    pub host: String,
    pub port: String,
    pub user: String,
    pub remote_path: String,
    pub mount: MountChoice,
    pub auth: AuthChoice,
    pub auto_mount: bool,
    pub hide_macos_metadata: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Host,
    Port,
    User,
    RemotePath,
    MountPoint,
    KeyPath,
}

/// What the validation reads outside the draft. `mount_table` is read once, when the form opens.
pub struct Env<'a> {
    pub id: Uuid,
    /// Every saved profile. The one with `id` is skipped for conflicts and gives the saved mount
    /// point, which `mounted_here` exempts from the "in use" checks.
    pub others: &'a [Profile],
    pub mount_table: &'a [String],
    pub drive_in_use: &'a dyn Fn(char) -> bool,
    pub mounted_here: bool,
}

const PATH_NOT_UTF8: &str = "form.error.path_not_utf8";

/// The only conversion from a `Path` into the draft (pickers, `from_profile`, mount table):
/// `engine::worker::protocol::encode` panics on a non-UTF-8 path.
pub fn path_text(p: &Path) -> Result<String, &'static str> {
    p.to_str().map(str::to_owned).ok_or(PATH_NOT_UTF8)
}

/// Default mount point of a profile `name`, distinct from `taken`: on Windows the first free
/// letter down from Z:, elsewhere ~/Mounts/<name> (then "<name> 2", "<name> 3"…).
pub fn default_mount(name: &str, taken: &[MountTarget]) -> MountChoice {
    #[cfg(windows)]
    {
        use engine::mount::winfsp::{check_drive_free, first_free_drive_letter};
        let _ = name;
        MountChoice::Drive(first_free_drive_letter(|c| {
            taken.contains(&MountTarget::Drive(c)) || check_drive_free(c).is_err()
        }))
    }
    #[cfg(not(windows))]
    {
        let mut text = format!("~/Mounts/{name}");
        let mut n = 1;
        while taken.contains(&MountTarget::Path(expand(&text))) {
            n += 1;
            text = format!("~/Mounts/{name} {n}");
        }
        MountChoice::Path(text)
    }
}

/// The session's user name, empty if unknown.
pub fn current_user() -> String {
    std::env::var(if cfg!(windows) { "USERNAME" } else { "USER" }).unwrap_or_default()
}

impl Draft {
    /// Err(path_not_utf8) if a path of the profile is not UTF-8.
    pub fn from_profile(p: &Profile) -> Result<Self, &'static str> {
        Ok(Self {
            name: p.name.clone(),
            host: p.host.clone(),
            port: p.port.to_string(),
            user: p.user.clone(),
            remote_path: p.remote_path.clone(),
            mount: match &p.mount_point {
                MountTarget::Path(path) => MountChoice::Path(path_text(path)?),
                MountTarget::Drive(c) => MountChoice::Drive(Some(*c)),
            },
            auth: match &p.auth {
                Auth::Agent => AuthChoice::Agent,
                Auth::Key { path } => AuthChoice::Key(path_text(path)?),
                Auth::Password => AuthChoice::Password,
            },
            auto_mount: p.auto_mount,
            hide_macos_metadata: p.hide_macos_metadata,
        })
    }

    /// "New Connection", port 22, the session's user, remote path "~", the SSH agent.
    pub fn new_default(taken: &[MountTarget]) -> Self {
        let name = rust_i18n::t!("form.new_name").into_owned();
        Self {
            mount: default_mount(&name, taken),
            name,
            host: String::new(),
            port: "22".into(),
            user: current_user(),
            remote_path: "~".into(),
            auth: AuthChoice::Agent,
            auto_mount: false,
            hide_macos_metadata: false,
        }
    }

    /// Errors per field (i18n key `form.error.*`), or the Profile.
    pub fn validate(&self, env: &Env) -> Result<Profile, Vec<(Field, &'static str)>> {
        let mut errors = Vec::new();
        let mut required = |value: &str, field, key| {
            let value = value.trim();
            if value.is_empty() {
                errors.push((field, key));
            }
            value.to_owned()
        };
        let name = required(&self.name, Field::Name, "form.error.name_empty");
        let host = required(&self.host, Field::Host, "form.error.host_empty");
        let user = required(&self.user, Field::User, "form.error.user_empty");
        let remote_path = required(
            &self.remote_path,
            Field::RemotePath,
            "form.error.remote_path_empty",
        );
        let port = self.port.trim().parse::<u16>().ok().filter(|&p| p != 0);
        if port.is_none() {
            errors.push((Field::Port, "form.error.port_range"));
        }
        let mount_point = check_mount(&self.mount, env)
            .inspect_err(|&key| errors.push((Field::MountPoint, key)))
            .ok();
        let auth = match &self.auth {
            AuthChoice::Agent => Some(Auth::Agent),
            AuthChoice::Password => Some(Auth::Password),
            AuthChoice::Key(text) => {
                let path = expand(text);
                if !path.is_absolute() {
                    errors.push((Field::KeyPath, "form.error.key_relative"));
                    None
                } else if path.is_file() {
                    Some(Auth::Key { path })
                } else {
                    errors.push((Field::KeyPath, "form.error.key_missing"));
                    None
                }
            }
        };
        match (port, mount_point, auth) {
            (Some(port), Some(mount_point), Some(auth)) if errors.is_empty() => Ok(Profile {
                id: env.id,
                name,
                host,
                port,
                user,
                remote_path,
                mount_point,
                auth,
                auto_mount: self.auto_mount,
                hide_macos_metadata: self.hide_macos_metadata,
            }),
            _ => Err(errors),
        }
    }
}

/// `~` and `~/…` (also `~\…` on Windows) under the home folder; anything else as typed.
pub fn expand(text: &str) -> PathBuf {
    let rest = text
        .strip_prefix('~')
        .filter(|r| r.is_empty() || r.starts_with('/') || (cfg!(windows) && r.starts_with('\\')));
    normalize(match (rest, dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest.trim_start_matches(['/', '\\'])),
        _ => PathBuf::from(text),
    })
}

/// Windows: rebuilt from its components, so every separator is `\`. Unix: unchanged.
pub fn normalize(path: PathBuf) -> PathBuf {
    if cfg!(windows) {
        path.components().collect()
    } else {
        path
    }
}

/// Example of a full mount path for `form.error.mount_relative`, with native separators.
pub fn mount_example() -> String {
    let sep = std::path::MAIN_SEPARATOR;
    format!("~{sep}Mounts{sep}{}", rust_i18n::t!("form.mount_example"))
}

fn check_mount(choice: &MountChoice, env: &Env) -> Result<MountTarget, &'static str> {
    let target = match choice {
        MountChoice::Drive(None) => return Err("form.error.drive_missing"),
        MountChoice::Drive(Some(c)) => MountTarget::Drive(c.to_ascii_uppercase()),
        MountChoice::Path(text) => {
            let path = expand(text);
            if !path.is_absolute() || path.file_name().is_none() {
                return Err("form.error.mount_relative");
            }
            MountTarget::Path(path)
        }
    };
    if env
        .others
        .iter()
        .any(|p| p.id != env.id && p.mount_point == target)
    {
        return Err("form.error.mount_taken");
    }
    // The profile's own live mount: the folder is the volume, the letter is in use.
    let saved = env.others.iter().find(|p| p.id == env.id);
    if env.mounted_here && saved.is_some_and(|p| p.mount_point == target) {
        return Ok(target);
    }
    match &target {
        MountTarget::Drive(c) if (env.drive_in_use)(*c) => return Err("form.error.drive_in_use"),
        MountTarget::Drive(_) => {}
        MountTarget::Path(path) if cfg!(windows) => windows_folder(path)?,
        MountTarget::Path(path) => unix_folder(path, env.mount_table)?,
    }
    Ok(target)
}

/// macOS and Linux (`engine::mount::preflight`): not mounted, and absent or a folder holding at
/// most a `.DS_Store`.
fn unix_folder(path: &Path, mount_table: &[String]) -> Result<(), &'static str> {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if mount_table.iter().any(|t| Path::new(t) == canonical) {
        return Err("form.error.mount_mounted");
    }
    let entries = match std::fs::read_dir(path) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) if !path.is_dir() => return Err("form.error.mount_not_folder"),
        Err(_) => return Err("form.error.mount_unreadable"),
    };
    for entry in entries {
        let entry = entry.map_err(|_| "form.error.mount_unreadable")?;
        if entry.file_name() != ".DS_Store" {
            return Err("form.error.mount_not_empty");
        }
    }
    Ok(())
}

/// WinFsp's directory rule (`prepare_dir_target`), without its removal of an empty folder: the
/// parent exists, and the target is absent or an empty folder (a `.DS_Store` counts).
fn windows_folder(path: &Path) -> Result<(), &'static str> {
    if !path.parent().is_some_and(Path::is_dir) {
        return Err("form.error.mount_no_parent");
    }
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(m) if m.is_dir() => match std::fs::read_dir(path).map(|mut e| e.next().is_none()) {
            Ok(true) => Ok(()),
            Ok(false) => Err("form.error.mount_not_empty"),
            Err(_) => Err("form.error.mount_unreadable"),
        },
        _ => Err("form.error.mount_not_folder"),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use engine::profile::{Auth, MountTarget, Profile};
    use uuid::Uuid;

    use super::{AuthChoice, Draft, Env, Field, MountChoice, path_text, windows_folder};

    fn no_drive(_: char) -> bool {
        false
    }

    fn env<'a>(id: Uuid, others: &'a [Profile], table: &'a [String]) -> Env<'a> {
        Env {
            id,
            others,
            mount_table: table,
            drive_in_use: &no_drive,
            mounted_here: false,
        }
    }

    fn draft(mount: &Path) -> Draft {
        Draft {
            name: "Work".into(),
            host: "files.example.com".into(),
            port: "2222".into(),
            user: "alice".into(),
            remote_path: "/srv".into(),
            mount: MountChoice::Path(path_text(mount).unwrap()),
            auth: AuthChoice::Agent,
            auto_mount: true,
            hide_macos_metadata: true,
        }
    }

    fn profile(id: Uuid, mount_point: MountTarget) -> Profile {
        Profile {
            id,
            name: "Work".into(),
            host: "files.example.com".into(),
            port: 2222,
            user: "alice".into(),
            remote_path: "/srv".into(),
            mount_point,
            auth: Auth::Agent,
            auto_mount: true,
            hide_macos_metadata: true,
        }
    }

    fn errors(d: &Draft, env: &Env) -> Vec<(Field, &'static str)> {
        d.validate(env).expect_err("draft should be invalid")
    }

    #[test]
    fn validation_table() {
        let tmp = tempfile::tempdir().unwrap();
        let mount = tmp.path().join("m");
        let id = Uuid::new_v4();
        let other = profile(Uuid::new_v4(), MountTarget::Path(tmp.path().join("other")));
        let others = [other.clone()];
        let env = env(id, &others, &[]);

        let valid = draft(&mount);
        assert_eq!(
            valid.validate(&env),
            Ok(profile(id, MountTarget::Path(mount.clone())))
        );

        let missing_key = tmp.path().join("id_missing");
        let other_dir = tmp.path().join("other");
        type Edit = Box<dyn Fn(&mut Draft)>;
        let cases: Vec<(Edit, Field, &str)> = vec![
            (
                Box::new(|d| d.name = "  ".into()),
                Field::Name,
                "form.error.name_empty",
            ),
            (
                Box::new(|d| d.host = String::new()),
                Field::Host,
                "form.error.host_empty",
            ),
            (
                Box::new(|d| d.user = " ".into()),
                Field::User,
                "form.error.user_empty",
            ),
            (
                Box::new(|d| d.remote_path = String::new()),
                Field::RemotePath,
                "form.error.remote_path_empty",
            ),
            (
                Box::new(|d| d.port = "0".into()),
                Field::Port,
                "form.error.port_range",
            ),
            (
                Box::new(|d| d.port = "65536".into()),
                Field::Port,
                "form.error.port_range",
            ),
            (
                Box::new(|d| d.port = "ssh".into()),
                Field::Port,
                "form.error.port_range",
            ),
            (
                Box::new(|d| d.mount = MountChoice::Path("Mounts/web".into())),
                Field::MountPoint,
                "form.error.mount_relative",
            ),
            (
                Box::new(|d| d.mount = MountChoice::Path("/".into())),
                Field::MountPoint,
                "form.error.mount_relative",
            ),
            (
                Box::new(move |d| d.mount = MountChoice::Path(path_text(&other_dir).unwrap())),
                Field::MountPoint,
                "form.error.mount_taken",
            ),
            (
                Box::new(|d| d.mount = MountChoice::Drive(None)),
                Field::MountPoint,
                "form.error.drive_missing",
            ),
            (
                Box::new(move |d| d.auth = AuthChoice::Key(path_text(&missing_key).unwrap())),
                Field::KeyPath,
                "form.error.key_missing",
            ),
            (
                Box::new(|d| d.auth = AuthChoice::Key("id_ed25519".into())),
                Field::KeyPath,
                "form.error.key_relative",
            ),
        ];
        for (edit, field, key) in cases {
            let mut d = valid.clone();
            edit(&mut d);
            assert_eq!(errors(&d, &env), [(field, key)], "{d:?}");
        }

        // `~/` is expanded; an existing key file is accepted.
        let key = tmp.path().join("id_ed25519");
        fs::write(&key, "k").unwrap();
        let mut d = valid.clone();
        d.mount = MountChoice::Path("~/amarre-form-test-absent".into());
        d.auth = AuthChoice::Key(path_text(&key).unwrap());
        let p = d.validate(&env).unwrap();
        assert_eq!(
            p.mount_point,
            MountTarget::Path(dirs::home_dir().unwrap().join("amarre-form-test-absent"))
        );
        assert_eq!(p.auth, Auth::Key { path: key });
    }

    #[test]
    fn mount_point_rules() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("m");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join(".DS_Store"), "x").unwrap();
        let id = Uuid::new_v4();
        let d = draft(&dir);
        let mount_err = |d: &Draft, env: &Env| -> Option<&'static str> {
            d.validate(env).err().map(|e| e[0].1)
        };

        #[cfg(not(windows))]
        {
            assert_eq!(mount_err(&d, &env(id, &[], &[])), None);
            let table = [path_text(&dir.canonicalize().unwrap()).unwrap()];
            assert_eq!(
                mount_err(&d, &env(id, &[], &table)),
                Some("form.error.mount_mounted")
            );
            // Its own live mount: the folder is the volume.
            let saved = [profile(id, MountTarget::Path(dir.clone()))];
            let own = Env {
                mounted_here: true,
                ..env(id, &saved, &table)
            };
            assert_eq!(mount_err(&d, &own), None);
            fs::write(dir.join("f"), "x").unwrap();
            assert_eq!(
                mount_err(&d, &env(id, &[], &[])),
                Some("form.error.mount_not_empty")
            );
            assert_eq!(mount_err(&d, &own), None);
            let file = draft(&dir.join("f"));
            assert_eq!(
                mount_err(&file, &env(id, &[], &[])),
                Some("form.error.mount_not_folder")
            );
        }
        #[cfg(windows)]
        {
            assert_eq!(
                mount_err(&d, &env(id, &[], &[])),
                Some("form.error.mount_not_empty")
            );
            let absent = draft(&tmp.path().join("absent"));
            assert_eq!(mount_err(&absent, &env(id, &[], &[])), None);
            let orphan = draft(&tmp.path().join("no/parent"));
            assert_eq!(
                mount_err(&orphan, &env(id, &[], &[])),
                Some("form.error.mount_no_parent")
            );
        }

        // The Windows folder rule is plain std::fs: checked on every OS.
        assert_eq!(windows_folder(&dir), Err("form.error.mount_not_empty"));
        assert_eq!(windows_folder(&tmp.path().join("absent")), Ok(()));
        assert_eq!(
            windows_folder(&tmp.path().join("no/parent")),
            Err("form.error.mount_no_parent")
        );
        let empty = tmp.path().join("empty");
        fs::create_dir(&empty).unwrap();
        assert_eq!(windows_folder(&empty), Ok(()));
        let file = tmp.path().join("file");
        fs::write(&file, "x").unwrap();
        assert_eq!(windows_folder(&file), Err("form.error.mount_not_folder"));
    }

    #[test]
    fn drive_rules() {
        let id = Uuid::new_v4();
        let in_use = |c: char| c == 'X';
        let mut d = draft(Path::new("/unused"));
        d.mount = MountChoice::Drive(Some('X'));
        let with = |others: &[Profile], mounted_here: bool| -> Result<Profile, Vec<_>> {
            d.validate(&Env {
                id,
                others,
                mount_table: &[],
                drive_in_use: &in_use,
                mounted_here,
            })
        };
        assert_eq!(
            with(&[], false).unwrap_err(),
            [(Field::MountPoint, "form.error.drive_in_use")]
        );
        let saved = [profile(id, MountTarget::Drive('X'))];
        assert_eq!(with(&saved, true), Ok(saved[0].clone()));
        assert!(with(&saved, false).is_err());

        let mut y = d.clone();
        y.mount = MountChoice::Drive(Some('Y'));
        let other = [profile(Uuid::new_v4(), MountTarget::Drive('Y'))];
        assert_eq!(
            y.validate(&Env {
                id,
                others: &other,
                mount_table: &[],
                drive_in_use: &in_use,
                mounted_here: false,
            })
            .unwrap_err(),
            [(Field::MountPoint, "form.error.mount_taken")]
        );
    }

    #[test]
    fn round_trip_profile() {
        let tmp = tempfile::tempdir().unwrap();
        let key = tmp.path().join("id_ed25519");
        fs::write(&key, "k").unwrap();
        let id = Uuid::new_v4();
        let mut with_key = profile(id, MountTarget::Path(tmp.path().join("m")));
        with_key.auth = Auth::Key { path: key };
        let mut drive = profile(id, MountTarget::Drive('W'));
        drive.auth = Auth::Password;
        drive.auto_mount = false;
        for p in [with_key, drive] {
            let d = Draft::from_profile(&p).unwrap();
            let saved = [p.clone()];
            assert_eq!(d.validate(&env(id, &saved, &[])), Ok(p));
        }
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_paths_are_rejected() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let bad = Path::new(OsStr::from_bytes(b"/tmp/amarre-\xff"));
        assert_eq!(path_text(bad), Err("form.error.path_not_utf8"));
        let id = Uuid::new_v4();
        let p = profile(id, MountTarget::Path(bad.to_path_buf()));
        assert_eq!(Draft::from_profile(&p), Err("form.error.path_not_utf8"));
        let mut k = profile(id, MountTarget::Drive('X'));
        k.auth = Auth::Key {
            path: bad.to_path_buf(),
        };
        assert_eq!(Draft::from_profile(&k), Err("form.error.path_not_utf8"));
    }

    #[cfg(windows)]
    #[test]
    fn normalize_uses_native_separators() {
        assert_eq!(
            super::normalize(r"C:\Users\dev\.ssh/key".into()).as_os_str(),
            Path::new(r"C:\Users\dev\.ssh\key").as_os_str()
        );
    }

    #[test]
    fn mount_relative_example_matches_os() {
        let _lock = crate::i18n::locale_lock(crate::config::Language::Fr);
        let fr = super::mount_example();
        crate::i18n::apply(crate::config::Language::En);
        let en = super::mount_example();
        let (en_want, fr_want) = if cfg!(windows) {
            (r"~\Mounts\server", r"~\Mounts\serveur")
        } else {
            ("~/Mounts/server", "~/Mounts/serveur")
        };
        assert_eq!((en.as_str(), fr.as_str()), (en_want, fr_want));
        let text = rust_i18n::t!("form.error.mount_relative", example = en);
        assert!(text.contains(en_want), "{text}");
    }
}
