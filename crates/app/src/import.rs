//! Import of hosts from `~/.ssh/config` into profiles. No GPUI.
//!
//! ponytail: `Include`d files are read by `ssh2-config` and their `Match` blocks are not
//! neutralised. It is a one-time copy, reviewed by the user in the dialog.

use engine::profile::{Auth, MountTarget, Profile};
pub use engine::ssh::config_import::ImportedHost;
use engine::ssh::config_import::import_ssh_config;
use uuid::Uuid;

use crate::form::{MountChoice, current_user, default_mount, expand, normalize, path_text};

/// Reads ~/.ssh/config (absent or unreadable → empty), then `import_ssh_config`.
pub fn read_hosts() -> Vec<ImportedHost> {
    let text = dirs::home_dir()
        .and_then(|home| std::fs::read_to_string(home.join(".ssh").join("config")).ok())
        .unwrap_or_default();
    import_ssh_config(&text)
}

/// Hosts not imported yet: same (host, port, effective user) as an existing profile → left out.
pub fn candidates(hosts: Vec<ImportedHost>, existing: &[Profile]) -> Vec<ImportedHost> {
    let me = current_user();
    hosts
        .into_iter()
        .filter(|h| {
            let user = h.user.as_deref().unwrap_or(&me);
            !existing
                .iter()
                .any(|p| p.host == h.host && p.port == h.port && p.user == user)
        })
        .collect()
}

/// One profile per host: name = alias, user = User or the current user, remote path "~",
/// `Key` if IdentityFile is a key the form accepts (absolute, UTF-8, a file), else the agent.
/// Mount points from `default_mount`, distinct from `existing` and from each other; a host
/// left without a free drive letter (Windows) is skipped.
pub fn to_profiles(hosts: &[ImportedHost], existing: &[Profile]) -> Vec<Profile> {
    let mut taken: Vec<MountTarget> = existing.iter().map(|p| p.mount_point.clone()).collect();
    let me = current_user();
    let mut out = Vec::with_capacity(hosts.len());
    for h in hosts {
        // A separator in the alias would nest the folder under ~/Mounts.
        let name = h.alias.replace(['/', '\\'], "-");
        let mount_point = match default_mount(&name, &taken) {
            MountChoice::Path(text) => MountTarget::Path(expand(&text)),
            MountChoice::Drive(Some(c)) => MountTarget::Drive(c),
            MountChoice::Drive(None) => continue,
        };
        taken.push(mount_point.clone());
        out.push(Profile {
            id: Uuid::new_v4(),
            name: h.alias.clone(),
            host: h.host.clone(),
            port: h.port,
            user: h.user.clone().unwrap_or_else(|| me.clone()),
            remote_path: "~".into(),
            mount_point,
            auth: h
                .identity_file
                .as_deref()
                .filter(|p| p.is_absolute() && path_text(p).is_ok() && p.is_file())
                .map_or(Auth::Agent, |p| Auth::Key {
                    path: normalize(p.to_path_buf()),
                }),
            auto_mount: false,
            hide_macos_metadata: false,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::PathBuf;

    use engine::profile::{Auth, MountTarget};
    use uuid::Uuid;

    use super::{ImportedHost, candidates, to_profiles};
    use crate::form::current_user;

    fn host(alias: &str, user: Option<&str>, identity_file: Option<PathBuf>) -> ImportedHost {
        ImportedHost {
            alias: alias.into(),
            host: format!("{alias}.example"),
            port: 22,
            user: user.map(Into::into),
            identity_file,
        }
    }

    #[test]
    fn candidates_skip_existing() {
        let mut existing = to_profiles(&[host("a", Some("u"), None)], &[]);
        existing[0].name = "renamed".into();
        let hosts = vec![host("a", Some("u"), None), host("b", Some("u"), None)];
        let left = candidates(hosts.clone(), &existing);
        assert_eq!(left, [hosts[1].clone()]);
        // Same host and user on another port is another host.
        let mut other_port = hosts[0].clone();
        other_port.port = 2222;
        assert_eq!(
            candidates(vec![other_port.clone()], &existing),
            [other_port]
        );
        // Without User, the current user is the effective one.
        existing[0].user = current_user();
        assert!(candidates(vec![host("a", None, None)], &existing).is_empty());
    }

    #[test]
    fn profile_defaults() {
        let key = tempfile::NamedTempFile::new().unwrap();
        let hosts = [
            host("k", Some("deploy"), Some(key.path().to_path_buf())),
            host("a", None, None),
            host("r", None, Some("relative/id".into())),
            host("m", None, Some("/nonexistent/amarre/id".into())),
        ];
        let p = to_profiles(&hosts, &[]);
        assert_eq!(
            (
                p[0].name.as_str(),
                p[0].host.as_str(),
                p[0].port,
                p[0].user.as_str()
            ),
            ("k", "k.example", 22, "deploy")
        );
        let Auth::Key { path } = &p[0].auth else {
            panic!("key auth expected");
        };
        assert_eq!(path.as_os_str(), key.path().as_os_str());
        assert_eq!(p[1].auth, Auth::Agent);
        assert_eq!(p[1].user, current_user());
        // A key the form would refuse (relative, missing) falls back to the agent.
        assert_eq!(p[2].auth, Auth::Agent);
        assert_eq!(p[3].auth, Auth::Agent);
        assert!(
            p.iter()
                .all(|p| p.remote_path == "~" && !p.hide_macos_metadata && !p.auto_mount)
        );
        let ids: HashSet<Uuid> = p.iter().map(|p| p.id).collect();
        assert_eq!(ids.len(), p.len());
    }

    #[test]
    fn distinct_default_mount_points() {
        let existing = to_profiles(&[host("a", None, None)], &[]);
        let hosts = [
            host("a", Some("x"), None),
            host("a", Some("y"), None),
            host("b", None, None),
        ];
        let mut points: Vec<MountTarget> = to_profiles(&hosts, &existing)
            .into_iter()
            .map(|p| p.mount_point)
            .collect();
        points.push(existing[0].mount_point.clone());
        let distinct: HashSet<String> = points.iter().map(|m| format!("{m:?}")).collect();
        assert_eq!(distinct.len(), 4);
    }

    #[cfg(not(windows))]
    #[test]
    fn separators_in_alias_do_not_nest_mount_point() {
        let p = to_profiles(&[host("a/b\\c", None, None)], &[]);
        let MountTarget::Path(path) = &p[0].mount_point else {
            panic!("folder mount point expected");
        };
        assert_eq!(path.file_name().unwrap(), "a-b-c");
        assert_eq!(path.parent().unwrap().file_name().unwrap(), "Mounts");
        assert_eq!(p[0].name, "a/b\\c");
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_key_falls_back_to_agent() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let path = PathBuf::from(OsStr::from_bytes(b"/tmp/amarre-\xff"));
        let p = to_profiles(&[host("a", None, Some(path))], &[]);
        assert_eq!(p[0].auth, Auth::Agent);
    }

    #[cfg(windows)]
    #[test]
    fn import_key_path_is_normalized() {
        let key = tempfile::NamedTempFile::new().unwrap();
        let (dir, file) = (
            key.path().parent().unwrap(),
            key.path().file_name().unwrap(),
        );
        let mixed = PathBuf::from(format!("{}/{}", dir.display(), file.to_string_lossy()));
        let p = to_profiles(&[host("k", None, Some(mixed))], &[]);
        let Auth::Key { path } = &p[0].auth else {
            panic!("key auth expected");
        };
        assert_eq!(path.as_os_str(), key.path().as_os_str());
    }
}
