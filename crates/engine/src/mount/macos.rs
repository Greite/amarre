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

/// Server name in the mount source, which the Finder shows in its sidebar. With the `localhost`
/// option (undocumented, in `mount_nfs` since macOS 13), `mount_nfs` connects to `localhost`
/// whatever server the source names.
const SERVER: &str = "Amarre";

/// Arguments of `mount_nfs` for [`mount_source`] on `target`.
pub fn mount_nfs_args(port: u16, export: &str, target: &Path, read_only: bool) -> Vec<OsString> {
    let mut opts = format!("vers=3,tcp,localhost,port={port},mountport={port},{MOUNT_NFS_OPTIONS}");
    if read_only {
        opts.push_str(",rdonly");
    }
    vec![
        "-o".into(),
        opts.into(),
        mount_source(export).into(),
        target.into(),
    ]
}

/// `Amarre:/<export>`: the source `mount_nfs` gets and the mount table shows.
pub fn mount_source(export: &str) -> String {
    format!("{SERVER}:/{export}")
}

/// Whether `table` lists the mount of `source` on `target`: another volume mounted on the same
/// path since does not count.
pub fn lists(table: &[MountEntry], target: &Path, source: &str) -> bool {
    table
        .iter()
        .any(|e| e.target == target && e.source == source)
}

/// Longest export, in bytes: a file name (`NAME_MAX`).
const EXPORT_MAX: usize = 255;

/// Export for a profile named `name`, which the Finder shows as the volume name. The export is
/// one path component: `/` becomes `:`, which the Finder displays as `/`, and `:` becomes `꞉`
/// (U+A789), since the Finder would display it as `/`. Control characters are dropped and the
/// result is cut to `EXPORT_MAX` bytes; `fallback` when nothing is left.
pub fn export_name(name: &str, fallback: &str) -> String {
    let mut export = String::new();
    for c in name.trim().chars().filter(|c| !c.is_control()) {
        let c = match c {
            '/' => ':',
            ':' => '꞉',
            c => c,
        };
        if export.len() + c.len_utf8() > EXPORT_MAX {
            break;
        }
        export.push(c);
    }
    match export.trim_end() {
        "" => fallback.to_owned(),
        export => export.to_owned(),
    }
}

/// Parses `<source> on <target> (<fstype>, <flags>…)` lines. Split on the first ` on /` and
/// the last ` (`: the source may hold ` on ` (an export named after its profile), the target
/// may hold spaces, and the target is absolute.
pub fn parse_mount_table(out: &str) -> Vec<MountEntry> {
    out.lines()
        .filter_map(|line| {
            let (source, rest) = line.split_once(" on /")?;
            let (target, flags) = rest.rsplit_once(" (")?;
            let fstype = flags.split([',', ')']).next()?;
            Some(MountEntry {
                source: source.into(),
                target: Path::new("/").join(target),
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

/// Whether the mount table no longer lists `target`, canonical as the table lists it; `false`
/// when the table cannot be read.
#[cfg(target_os = "macos")]
pub fn detached(target: &Path) -> bool {
    read_mount_table().is_ok_and(|table| !table.iter().any(|e| e.target == target))
}

/// Wakes on every file system event (kqueue `EVFILT_FS`): a volume mounted or unmounted
/// anywhere, an NFS server not responding.
#[cfg(target_os = "macos")]
pub struct FsEvents(tokio::io::unix::AsyncFd<std::os::fd::OwnedFd>);

#[cfg(target_os = "macos")]
impl FsEvents {
    pub fn new() -> Result<Self> {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        // SAFETY: no arguments; a negative result is checked.
        let kq = unsafe { libc::kqueue() };
        if kq < 0 {
            return Err(io(std::io::Error::last_os_error()));
        }
        // SAFETY: a fresh descriptor, owned from here on.
        let kq = unsafe { OwnedFd::from_raw_fd(kq) };
        let change = libc::kevent {
            ident: 0,
            filter: libc::EVFILT_FS,
            flags: libc::EV_ADD | libc::EV_CLEAR,
            fflags: 0,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        // SAFETY: one valid change and no event buffer.
        let added = unsafe {
            libc::kevent(
                kq.as_raw_fd(),
                &change,
                1,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
            )
        };
        if added < 0 {
            return Err(io(std::io::Error::last_os_error()));
        }
        // SAFETY: `kq` is owned by the AsyncFd and stays open as long as it. A kqueue can only
        // be read: write interest would fail with EINVAL.
        let fd = unsafe {
            tokio::io::unix::AsyncFd::register_with_interest(kq, tokio::io::Interest::READABLE)
        };
        Ok(Self(fd.map_err(|e| io(e.into()))?))
    }

    /// Waits for the next events.
    pub async fn changed(&mut self) -> Result<()> {
        use std::os::fd::AsRawFd;
        loop {
            let mut ready = self.0.readable().await.map_err(io)?;
            // SAFETY: kevent is plain data; zeroed is a valid value.
            let mut events: [libc::kevent; 8] = unsafe { std::mem::zeroed() };
            let now = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            // SAFETY: no changes; the buffer holds `events.len()` entries; no wait.
            let n = unsafe {
                libc::kevent(
                    self.0.get_ref().as_raw_fd(),
                    std::ptr::null(),
                    0,
                    events.as_mut_ptr(),
                    events.len() as libc::c_int,
                    &now,
                )
            };
            if n < 0 {
                return Err(io(std::io::Error::last_os_error()));
            }
            if n > 0 {
                return Ok(());
            }
            ready.clear_ready();
        }
    }
}

/// Mounts `Amarre:/<export>` served on `port` at `target` (see [`preflight`]).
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
    unmount_inner(target, force, None).await.map(|_| ())
}

/// Same operation, but cancellation kills and reaps the child before returning `Ok(false)`.
#[cfg(target_os = "macos")]
pub(crate) async fn unmount_cancelable(
    target: &Path,
    force: bool,
    cancel: tokio::sync::oneshot::Receiver<()>,
) -> Result<bool> {
    unmount_inner(target, force, Some(cancel)).await
}

#[cfg(target_os = "macos")]
async fn unmount_inner(
    target: &Path,
    force: bool,
    cancel: Option<tokio::sync::oneshot::Receiver<()>>,
) -> Result<bool> {
    use std::process::Stdio;
    let mut command = if force {
        let mut command = tokio::process::Command::new("/usr/sbin/diskutil");
        command.args(["unmount", "force"]);
        command
    } else {
        tokio::process::Command::new("/sbin/umount")
    };
    let child = command
        .arg(target)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(io)?;
    let Some(out) = output_until_cancel(child, cancel).await.map_err(io)? else {
        return Ok(false);
    };
    if !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("Resource busy") {
        return Err(Error::MountPointBusy(target.display().to_string()));
    }
    if !out.status.success() && detached(target) {
        // Already gone: ejected in the Finder, or unmounted from a shell.
        return Ok(true);
    }
    check(&out)?;
    Ok(true)
}

#[cfg(target_os = "macos")]
async fn output_until_cancel(
    mut child: tokio::process::Child,
    cancel: Option<tokio::sync::oneshot::Receiver<()>>,
) -> std::io::Result<Option<std::process::Output>> {
    use tokio::io::AsyncReadExt;
    let mut stderr = child.stderr.take().expect("piped stderr");
    let mut bytes = Vec::new();
    let status = tokio::select! {
        biased;
        result = async { tokio::join!(child.wait(), stderr.read_to_end(&mut bytes)) } => {
            let (status, stderr) = result;
            stderr?;
            Some(status?)
        }
        _ = async {
            match cancel {
                Some(cancel) => { let _ = cancel.await; }
                None => std::future::pending().await,
            }
        } => None,
    };
    if let Some(status) = status {
        return Ok(Some(std::process::Output {
            status,
            stdout: Vec::new(),
            stderr: bytes,
        }));
    }
    // Sending a signal is not enough: don't start diskutil until the clean child is reaped.
    if child.try_wait()?.is_none() {
        // The child may have exited just before the kill; wait regardless.
        let _ = child.start_kill();
        child.wait().await?;
    }
    Ok(None)
}

/// Force-unmounts a mount left by a previous run: an Amarre mount (see [`is_amarre_mount`]) on
/// `target`. Returns whether it unmounted something.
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
        .any(|e| e.target == canonical && is_amarre_mount(e));
    if orphan {
        unmount(&canonical, true).await?;
    }
    Ok(orphan)
}

/// Whether `entry` was mounted by Amarre: `nfs` from `Amarre:/…`, or from `localhost:/…` as
/// earlier versions did.
#[cfg(any(target_os = "macos", test))]
fn is_amarre_mount(entry: &MountEntry) -> bool {
    entry.fstype == "nfs"
        && [SERVER, "localhost"].iter().any(|server| {
            entry
                .source
                .strip_prefix(server)
                .is_some_and(|rest| rest.starts_with(":/"))
        })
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

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn cancelled_unmount_child_is_reaped() {
        use std::process::Stdio;
        // A deliberately blocked child exercising the exact unmount subprocess path.
        let child = tokio::process::Command::new("/bin/sleep")
            .arg("30")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let pid = child.id().unwrap() as libc::pid_t;
        let (tx, rx) = tokio::sync::oneshot::channel();
        tx.send(()).unwrap();
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            output_until_cancel(child, Some(rx)),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(result.is_none());
        // SAFETY: signal 0 probes existence without signalling the process. It must no longer
        // exist, even as a zombie, when the forced unmount could start.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
    }

    #[test]
    fn mount_args_are_exact() {
        let opts = "vers=3,tcp,localhost,port=4242,mountport=4242,locallocks,soft,intr,timeo=400,retrans=2,rsize=1048576,wsize=1048576,acregmax=5,acdirmax=5";
        assert_eq!(
            mount_nfs_args(4242, "abc", Path::new("/Users/u/Mounts/web"), false),
            ["-o", opts, "Amarre:/abc", "/Users/u/Mounts/web"].map(OsString::from)
        );
        assert_eq!(
            mount_nfs_args(4242, "abc", Path::new("/Users/u/Mounts/web"), true)[1],
            OsString::from(format!("{opts},rdonly"))
        );
    }

    #[test]
    fn amarre_mounts_include_earlier_sources() {
        let entry = |source: &str, fstype: &str| MountEntry {
            source: source.into(),
            target: "/Users/u/Mounts/web".into(),
            fstype: fstype.into(),
        };
        assert!(is_amarre_mount(&entry("Amarre:/Dev container", "nfs")));
        assert!(is_amarre_mount(&entry("localhost:/6a1f0c52", "nfs")));
        assert!(!is_amarre_mount(&entry("nas.example.com:/photos", "nfs")));
        assert!(!is_amarre_mount(&entry("Amarre:/web", "smbfs")));
    }

    #[test]
    fn kernel_attribute_ttl_is_kernel_attr_ttl() {
        let secs = crate::config::KERNEL_ATTR_TTL.as_secs();
        let opts: Vec<_> = MOUNT_NFS_OPTIONS.split(',').collect();
        assert!(opts.contains(&format!("acregmax={secs}").as_str()));
        assert!(opts.contains(&format!("acdirmax={secs}").as_str()));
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
        let o = parse_mount_table(
            "localhost:/Back on track on /Users/u/Back on track (nfs, nodev, nosuid, mounted by u)\n",
        );
        assert_eq!(o[0].source, "localhost:/Back on track");
        assert_eq!(o[0].target, PathBuf::from("/Users/u/Back on track"));
    }

    #[test]
    fn export_name_follows_the_profile_name() {
        assert_eq!(export_name(" Dev container ", "6a1f0c52"), "Dev container");
        assert_eq!(export_name("Photos/2026", "6a1f0c52"), "Photos:2026");
        assert_eq!(export_name("Prod: web", "6a1f0c52"), "Prod꞉ web");
        assert_eq!(export_name("a\tb\n", "6a1f0c52"), "ab");
        assert_eq!(export_name(" \u{7} ", "6a1f0c52"), "6a1f0c52");
        let long = export_name(&"é".repeat(200), "6a1f0c52");
        assert_eq!((long.len(), long.chars().count()), (254, 127));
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
