use std::path::Path;

use russh::keys::PublicKey;
use russh::keys::known_hosts::learn_known_hosts_path;

use crate::error::{Error, Result};

pub(crate) fn io_err(e: impl std::fmt::Display) -> Error {
    Error::Io(e.to_string())
}

/// Replaces entry `line` (as numbered by russh's `KeyChanged { line }`) with `key`.
/// Atomic: the new file is written next to `path`, then renamed over it.
pub(crate) fn replace(
    path: &Path,
    line: usize,
    host: &str,
    port: u16,
    key: &PublicKey,
) -> Result<()> {
    let text = std::fs::read_to_string(path).map_err(io_err)?;
    // russh numbers lines from 1 and does not count `#` comment lines.
    let mut n = 0;
    let kept: String = text
        .split_inclusive('\n')
        .filter(|l| {
            if l.starts_with('#') {
                return true;
            }
            n += 1;
            n != line
        })
        .collect();
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".amarre-tmp");
    std::fs::write(&tmp, kept).map_err(io_err)?;
    learn_known_hosts_path(host, port, key, &tmp).map_err(io_err)?;
    std::fs::rename(&tmp, path).map_err(io_err)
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

    #[test]
    fn replace_drops_the_reported_line_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known_hosts");
        std::fs::write(&path, format!("# comment\n{OTHER}\n[h]:2222 {OLD}\n")).unwrap();
        let new = PublicKey::from_openssh(NEW).unwrap();
        let line = match check_known_hosts_path("h", 2222, &new, &path) {
            Err(russh::keys::Error::KeyChanged { line }) => line,
            r => panic!("expected KeyChanged, got {r:?}"),
        };

        replace(&path, line, "h", 2222, &new).unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(&format!("# comment\n{OTHER}\n")), "{text}");
        assert!(!text.contains(OLD));
        assert!(check_known_hosts_path("h", 2222, &new, &path).unwrap());
    }
}
