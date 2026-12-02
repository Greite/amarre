//! macOS mount through `mount_nfs` against the embedded NFSv3 server.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::config::MOUNT_NFS_OPTIONS;
use crate::error::{Error, Result};

/// One line of `/sbin/mount`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountEntry {
    pub source: String,
    pub target: PathBuf,
    pub fstype: String,
}

/// Arguments of `mount_nfs` for `localhost:/<export>` on `target`.
pub fn mount_nfs_args(port: u16, export: &str, target: &Path, read_only: bool) -> Vec<OsString> {
    let mut opts = format!("vers=3,tcp,port={port},mountport={port},{MOUNT_NFS_OPTIONS}");
    if read_only {
        opts.push_str(",rdonly");
    }
    vec![
        "-o".into(),
        opts.into(),
        format!("localhost:/{export}").into(),
        target.into(),
    ]
}

/// Parses `<source> on <target> (<fstype>, <flags>…)` lines. Split on the first ` on ` and
/// the last ` (`: the target may hold spaces.
pub fn parse_mount_table(out: &str) -> Vec<MountEntry> {
    out.lines()
        .filter_map(|line| {
            let (source, rest) = line.split_once(" on ")?;
            let (target, flags) = rest.rsplit_once(" (")?;
            let fstype = flags.split([',', ')']).next()?;
            Some(MountEntry {
                source: source.into(),
                target: target.into(),
                fstype: fstype.into(),
            })
        })
        .collect()
}

/// Splits an absolute mount point into its parent and last component; rejects a relative
/// path, `/` and a path ending in `..`.
fn split_target(target: &Path) -> Result<(&Path, &std::ffi::OsStr)> {
    match (target.is_absolute(), target.parent(), target.file_name()) {
        (true, Some(parent), Some(name)) => Ok((parent, name)),
        _ => Err(Error::Io(format!(
            "invalid mount point {}: an absolute path to a named folder is required",
            target.display()
        ))),
    }
}

/// Creates `target` if missing (`mount_nfs` fails on an absent path), then rejects it when
/// already mounted or not empty. A lone `.DS_Store` (dropped by the Finder) does not count.
pub fn preflight(target: &Path, table: &[MountEntry]) -> Result<()> {
    split_target(target)?;
    let busy = || Error::MountPointBusy(target.display().to_string());
    std::fs::create_dir_all(target).map_err(io)?;
    let canonical = target.canonicalize().map_err(io)?;
    if table.iter().any(|e| e.target == canonical) {
        return Err(busy());
    }
    for entry in std::fs::read_dir(&canonical).map_err(io)? {
        if entry.map_err(io)?.file_name() != ".DS_Store" {
            return Err(busy());
        }
    }
    Ok(())
}

/// Runs `/sbin/mount` and parses its output.
#[cfg(target_os = "macos")]
pub fn read_mount_table() -> Result<Vec<MountEntry>> {
    let out = std::process::Command::new("/sbin/mount")
        .output()
        .map_err(io)?;
    check(&out)?;
    Ok(parse_mount_table(&String::from_utf8_lossy(&out.stdout)))
}

/// Mounts `localhost:/<export>` served on `port` at `target` (see [`preflight`]).
#[cfg(target_os = "macos")]
pub async fn mount(port: u16, export: &str, target: &Path, read_only: bool) -> Result<()> {
    let out = tokio::process::Command::new("/sbin/mount_nfs")
        .args(mount_nfs_args(port, export, target, read_only))
        .output()
        .await
        .map_err(io)?;
    check(&out)
}

/// `umount`, or `diskutil unmount force` when `force`. An open file in the mount makes
/// `umount` fail with `EBUSY`: `MountPointBusy`.
#[cfg(target_os = "macos")]
pub async fn unmount(target: &Path, force: bool) -> Result<()> {
    let out = if force {
        tokio::process::Command::new("/usr/sbin/diskutil")
            .kill_on_drop(true)
            .args(["unmount", "force"])
            .arg(target)
            .output()
            .await
    } else {
        tokio::process::Command::new("/sbin/umount")
            .kill_on_drop(true)
            .arg(target)
            .output()
            .await
    }
    .map_err(io)?;
    if !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("Resource busy") {
        return Err(Error::MountPointBusy(target.display().to_string()));
    }
    check(&out)
}

/// Force-unmounts a mount left by a previous run: `target` mounted from `localhost:/…` in
/// `nfs`. Returns whether it unmounted something.
#[cfg(target_os = "macos")]
pub async fn cleanup_orphan(target: &Path) -> Result<bool> {
    // Canonicalize the parent only: a stat of the mount point itself hangs on a dead server.
    // ponytail: a symlinked mount point, or a last component differing in case/normalization
    // from the table's realpath, is not matched; resolve it with read_link before
    // canonicalizing the parent if that matters.
    let (parent, name) = split_target(target)?;
    let Ok(parent) = parent.canonicalize() else {
        return Ok(false); // no parent, nothing mounted there
    };
    let canonical = parent.join(name);
    let orphan = read_mount_table()?
        .iter()
        .any(|e| e.target == canonical && e.fstype == "nfs" && e.source.starts_with("localhost:/"));
    if orphan {
        unmount(&canonical, true).await?;
    }
    Ok(orphan)
}

#[cfg(target_os = "macos")]
fn check(out: &std::process::Output) -> Result<()> {
    if out.status.success() {
        return Ok(());
    }
    Err(Error::Io(
        String::from_utf8_lossy(&out.stderr).trim().to_owned(),
    ))
}

fn io(e: std::io::Error) -> Error {
    Error::Io(e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;

    #[test]
    fn mount_args_are_exact() {
        let opts = "vers=3,tcp,port=4242,mountport=4242,locallocks,soft,intr,timeo=400,retrans=2,rsize=1048576,wsize=1048576,acregmax=5,acdirmax=5";
        assert_eq!(
            mount_nfs_args(4242, "abc", Path::new("/Users/u/Mounts/web"), false),
            ["-o", opts, "localhost:/abc", "/Users/u/Mounts/web"].map(OsString::from)
        );
        assert_eq!(
            mount_nfs_args(4242, "abc", Path::new("/Users/u/Mounts/web"), true)[1],
            OsString::from(format!("{opts},rdonly"))
        );
    }

    #[test]
    fn parses_macos_mount_output() {
        let t = parse_mount_table(
            "localhost:/abc on /Users/u/Mounts/web (nfs, nodev, nosuid, mounted by u)\n/dev/disk3s1 on / (apfs, local)\n",
        );
        assert_eq!(
            t[0],
            MountEntry {
                source: "localhost:/abc".into(),
                target: "/Users/u/Mounts/web".into(),
                fstype: "nfs".into()
            }
        );
        assert_eq!(t[1].fstype, "apfs");
        let s = parse_mount_table(
            "localhost:/abc on /Users/u/Mounts/My Server (nfs, nodev, nosuid, mounted by u)\n",
        );
        assert_eq!(s[0].target, PathBuf::from("/Users/u/Mounts/My Server"));
    }

    #[test]
    fn preflight_rejects_non_empty_and_mounted() {
        let tmp = tempfile::tempdir().unwrap();

        let full = tmp.path().join("full");
        std::fs::create_dir(&full).unwrap();
        std::fs::write(full.join("f"), b"x").unwrap();
        let err = preflight(&full, &[]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::MountPointBusy);

        let mounted = tmp.path().join("mounted");
        std::fs::create_dir(&mounted).unwrap();
        let table = [MountEntry {
            source: "localhost:/abc".into(),
            target: mounted.canonicalize().unwrap(),
            fstype: "nfs".into(),
        }];
        let err = preflight(&mounted, &table).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::MountPointBusy);

        let absent = tmp.path().join("a/b");
        preflight(&absent, &table).unwrap();
        assert!(absent.is_dir());
    }

    #[test]
    fn preflight_ignores_a_lone_ds_store() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join(".DS_Store"), b"x").unwrap();
        preflight(tmp.path(), &[]).unwrap();
        std::fs::write(tmp.path().join("f"), b"x").unwrap();
        let err = preflight(tmp.path(), &[]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::MountPointBusy);
    }

    #[test]
    fn rejects_relative_or_dotdot_targets() {
        for bad in ["Mounts/web", "/Users/u/Mounts/..", "/"] {
            let err = split_target(Path::new(bad)).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::Io, "{bad}");
            assert_eq!(
                preflight(Path::new(bad), &[]).unwrap_err().kind(),
                ErrorKind::Io
            );
        }
        #[cfg(unix)] // not absolute on Windows
        {
            let (parent, name) = split_target(Path::new("/Users/u/Mounts/My Server")).unwrap();
            assert_eq!(
                (parent, name),
                (Path::new("/Users/u/Mounts"), "My Server".as_ref())
            );
        }
    }
}
