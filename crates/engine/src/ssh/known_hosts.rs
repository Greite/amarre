use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use russh::keys::PublicKey;
use russh::keys::known_hosts::{known_host_keys_path, learn_known_hosts_path};
use uuid::Uuid;

use crate::error::{Error, Result};

pub(crate) fn io_err(e: impl std::fmt::Display) -> Error {
    Error::Io(e.to_string())
}

// ponytail: serialize engine writers in this process. Other processes can still
// race the final verification and rename; ordinary known_hosts has no shared lock.
static WRITE_LOCK: Mutex<()> = Mutex::new(());

#[derive(PartialEq, Eq)]
struct Snapshot {
    target: PathBuf,
    text: String,
    permissions: Permissions,
}

fn changed() -> io::Error {
    io::Error::other("known_hosts changed while connecting; retry the connection")
}

impl Snapshot {
    fn read(path: &Path) -> io::Result<Self> {
        // Replace the symlink's target, not the symlink itself.
        let target = path.canonicalize()?;
        let mut file = File::open(&target)?;
        let permissions = file.metadata()?.permissions();
        let mut text = String::new();
        file.read_to_string(&mut text)?;
        Ok(Self {
            target,
            text,
            permissions,
        })
    }

    fn verify(&self, path: &Path) -> io::Result<()> {
        match Self::read(path) {
            Ok(current) if current == *self => Ok(()),
            Ok(_) => Err(changed()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Err(changed()),
            Err(e) => Err(e),
        }
    }
}

pub(super) struct Replacement {
    pub previous: PublicKey,
    line: usize,
    snapshot: Snapshot,
}

pub(super) enum Check {
    Trusted,
    Unknown,
    Changed(Box<Replacement>),
}

pub(super) fn check(
    path: &Path,
    host: &str,
    port: u16,
    key: &PublicKey,
) -> std::result::Result<Check, russh::keys::Error> {
    let mut trusted = false;
    // As in russh::check_known_hosts_path, any mismatch of the same algorithm
    // takes precedence over a matching key.
    for (line, previous) in known_host_keys_path(host, port, path)? {
        if previous.algorithm() != key.algorithm() {
            continue;
        }
        if previous != *key {
            let snapshot = Snapshot::read(path)?;
            // Capture the file before prompting, but verify that the key and
            // line seen by the first check still describe this snapshot.
            if !known_host_keys_path(host, port, &snapshot.target)?
                .iter()
                .any(|(l, k)| *l == line && *k == previous)
            {
                return Err(changed().into());
            }
            snapshot.verify(path)?;
            return Ok(Check::Changed(Box::new(Replacement {
                previous,
                line,
                snapshot,
            })));
        }
        trusted = true;
    }
    Ok(if trusted {
        Check::Trusted
    } else {
        Check::Unknown
    })
}

pub(super) fn learn(path: &Path, host: &str, port: u16, key: &PublicKey) -> Result<()> {
    let _guard = WRITE_LOCK.lock().unwrap();
    learn_known_hosts_path(host, port, key, path).map_err(io_err)
}

/// Replace only the key the user was shown, if the file is still unchanged.
/// Stage beside the resolved target, preserving its permissions, then rename.
pub(super) fn replace(
    path: &Path,
    replacement: Replacement,
    host: &str,
    port: u16,
    key: &PublicKey,
) -> Result<()> {
    let _guard = WRITE_LOCK.lock().unwrap();
    let Replacement { line, snapshot, .. } = replacement;
    let entry = key.to_openssh().map_err(io_err)?;
    let tmp = snapshot
        .target
        .with_file_name(format!(".amarre-{}.tmp", Uuid::new_v4()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(&tmp).map_err(io_err)?;
    let result = (|| -> io::Result<()> {
        let mut file = BufWriter::new(file);
        // russh numbers lines from 1 and does not count `#` comment lines.
        let mut n = 0;
        let mut ends_in_newline = false;
        for l in snapshot.text.split_inclusive('\n') {
            if !l.starts_with('#') {
                n += 1;
                if n == line {
                    continue;
                }
            }
            file.write_all(l.as_bytes())?;
            ends_in_newline = l.ends_with('\n');
        }
        if !ends_in_newline {
            file.write_all(b"\n")?;
        }
        if port == 22 {
            write!(file, "{host} ")?;
        } else {
            write!(file, "[{host}]:{port} ")?;
        }
        writeln!(file, "{entry}")?;
        file.flush()?;
        file.get_ref()
            .set_permissions(snapshot.permissions.clone())?;
        file.get_ref().sync_all()?;
        drop(file);

        snapshot.verify(path)?;
        fs::rename(&tmp, &snapshot.target)
    })();
    if let Err(error) = result {
        #[cfg(windows)]
        #[allow(
            clippy::permissions_set_readonly_false,
            reason = "Windows clears the read-only attribute without changing ACLs"
        )]
        if snapshot.permissions.readonly() {
            // A read-only temporary file cannot be removed on Windows.
            let mut permissions = snapshot.permissions;
            permissions.set_readonly(false);
            let _ = fs::set_permissions(&tmp, permissions);
        }
        if let Err(cleanup) = fs::remove_file(&tmp)
            && cleanup.kind() != io::ErrorKind::NotFound
        {
            return Err(io_err(format!(
                "{error}; could not remove temporary known_hosts file: {cleanup}"
            )));
        }
        return Err(io_err(error));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::check_known_hosts_path;

    const OLD: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ";
    const NEW: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILIG2T/B0l0gaqj3puu510tu9N1OkQ4znY3LYuEm5zCF";
    const OTHER: &str = "other.example ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIA6rWI3G2sz07DnfFlrouTcysQlj2P+jpNSOEWD9OJ3X";

    fn replacement(path: &Path, new: &PublicKey) -> Replacement {
        match check(path, "h", 2222, new).unwrap() {
            Check::Changed(replacement) => *replacement,
            _ => panic!("expected changed host key"),
        }
    }

    #[test]
    fn replace_drops_the_reported_line_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known_hosts");
        std::fs::write(&path, format!("# comment\n{OTHER}\n[h]:2222 {OLD}\n")).unwrap();
        let new = PublicKey::from_openssh(NEW).unwrap();
        let change = replacement(&path, &new);

        replace(&path, change, "h", 2222, &new).unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(&format!("# comment\n{OTHER}\n")), "{text}");
        assert!(!text.contains(OLD));
        assert!(check_known_hosts_path("h", 2222, &new, &path).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn replace_preserves_relative_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known_hosts");
        let target = dir.path().join("target");
        std::fs::write(&target, format!("{OTHER}\n[h]:2222 {OLD}\n")).unwrap();
        std::os::unix::fs::symlink("target", &path).unwrap();
        let new = PublicKey::from_openssh(NEW).unwrap();
        let change = replacement(&path, &new);

        replace(&path, change, "h", 2222, &new).unwrap();

        assert_eq!(std::fs::read_link(&path).unwrap(), Path::new("target"));
        assert!(check_known_hosts_path("h", 2222, &new, &target).unwrap());
        assert!(std::fs::read_to_string(&target).unwrap().contains(OTHER));
    }

    #[cfg(unix)]
    #[test]
    fn replace_preserves_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known_hosts");
        std::fs::write(&path, format!("[h]:2222 {OLD}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();
        let new = PublicKey::from_openssh(NEW).unwrap();
        let change = replacement(&path, &new);

        replace(&path, change, "h", 2222, &new).unwrap();

        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o400
        );
        assert!(check_known_hosts_path("h", 2222, &new, &path).unwrap());
    }

    #[test]
    fn replace_preserves_other_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known_hosts");
        let other = dir.path().join("known_hosts.amarre-tmp");
        std::fs::write(&path, format!("[h]:2222 {OLD}\n")).unwrap();
        std::fs::write(&other, "another writer").unwrap();
        let new = PublicKey::from_openssh(NEW).unwrap();
        let change = replacement(&path, &new);

        replace(&path, change, "h", 2222, &new).unwrap();

        assert_eq!(std::fs::read_to_string(&other).unwrap(), "another writer");
        assert!(check_known_hosts_path("h", 2222, &new, &path).unwrap());
    }

    #[test]
    fn replace_refuses_unrelated_edit_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known_hosts");
        std::fs::write(&path, format!("[h]:2222 {OLD}\n")).unwrap();
        let new = PublicKey::from_openssh(NEW).unwrap();
        let change = replacement(&path, &new);
        let edited = format!("[h]:2222 {OLD}\n{OTHER}\n");
        std::fs::write(&path, &edited).unwrap();

        let error = replace(&path, change, "h", 2222, &new).unwrap_err();

        assert!(error.to_string().contains("known_hosts changed"), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), edited);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn replace_refuses_retargeted_symlink_even_with_identical_contents() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known_hosts");
        let first = dir.path().join("first");
        let second = dir.path().join("second");
        let text = format!("[h]:2222 {OLD}\n");
        std::fs::write(&first, &text).unwrap();
        std::fs::write(&second, &text).unwrap();
        symlink("first", &path).unwrap();
        let new = PublicKey::from_openssh(NEW).unwrap();
        let change = replacement(&path, &new);
        std::fs::remove_file(&path).unwrap();
        symlink("second", &path).unwrap();

        let error = replace(&path, change, "h", 2222, &new).unwrap_err();

        assert!(error.to_string().contains("known_hosts changed"), "{error}");
        assert_eq!(std::fs::read_link(&path).unwrap(), Path::new("second"));
        assert_eq!(std::fs::read_to_string(&first).unwrap(), text);
        assert_eq!(std::fs::read_to_string(&second).unwrap(), text);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3);
    }
}
