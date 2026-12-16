#![cfg(target_os = "macos")]

use std::path::{Path, PathBuf};

use engine::error::ErrorKind;
use engine::mount::{
    FsEvents, cleanup_orphan, detached, lists, mount, mount_source, preflight, read_mount_table,
    unmount,
};
use nfs3_server::memfs::{MemFs, MemFsConfig};
use nfs3_server::tcp::{Builder, NFSTcp};

/// Named like a profile: the mount table must still parse with ` on ` in the source.
const EXPORT: &str = "Back on track";

/// Serves a `MemFs` holding `/a.txt` on `127.0.0.1:0` under `/<export>`; returns the port.
async fn serve(export: &str) -> u16 {
    let mut config = MemFsConfig::default();
    config.add_file("/a.txt", "hello\n".as_bytes());
    let listener = Builder::new()
        .filesystem(MemFs::new(config).unwrap())
        .export_name(export)
        .bind(([127, 0, 0, 1], 0).into())
        .await
        .unwrap();
    let port = listener.get_listen_port();
    tokio::spawn(async move { listener.handle_forever().await });
    port
}

/// Force-unmounts on drop, panic included; a no-op once the test unmounted.
struct MountGuard(PathBuf);

impl Drop for MountGuard {
    fn drop(&mut self) {
        let _ = std::process::Command::new("/sbin/umount")
            .arg("-f")
            .arg(&self.0)
            .stderr(std::process::Stdio::null())
            .status();
    }
}

fn is_mounted(canonical: &Path) -> bool {
    read_mount_table()
        .unwrap()
        .iter()
        .any(|e| e.target == canonical)
}

// The server task must keep running while the test blocks on std I/O in the mount.
#[tokio::test(flavor = "multi_thread")]
async fn mount_table_holds_canonical_target() {
    let tmp = tempfile::tempdir().unwrap();
    // TMPDIR sits under /var, a link to /private/var: the path is not canonical.
    let target = tmp.path().join("Mounts/My Server");
    let port = serve(EXPORT).await;

    preflight(&target, &read_mount_table().unwrap()).unwrap();
    let canonical = target.canonicalize().unwrap();
    assert_ne!(canonical, target);
    let _guard = MountGuard(canonical.clone());

    mount(port, EXPORT, &target, false).await.unwrap();
    assert!(is_mounted(&canonical));
    assert_eq!(
        std::fs::read_to_string(canonical.join("a.txt")).unwrap(),
        "hello\n"
    );

    assert!(cleanup_orphan(&target).await.unwrap());
    assert!(!is_mounted(&canonical));
}

#[tokio::test(flavor = "multi_thread")]
async fn open_file_makes_unmount_busy() {
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("web");
    let port = serve(EXPORT).await;

    preflight(&target, &read_mount_table().unwrap()).unwrap();
    let _guard = MountGuard(target.canonicalize().unwrap());
    mount(port, EXPORT, &target, false).await.unwrap();

    let file = std::fs::File::open(target.join("a.txt")).unwrap();
    let err = unmount(&target, false).await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::MountPointBusy, "{err}");

    drop(file);
    unmount(&target, false).await.unwrap();
    assert!(!is_mounted(&target.canonicalize().unwrap()));
}

/// Unmounted outside Amarre (a Finder eject, `umount` in a shell): the watch wakes up, and
/// Amarre's own unmount, clean or forced, then succeeds instead of failing.
#[tokio::test(flavor = "multi_thread")]
async fn external_unmount_is_seen() {
    let wake = std::time::Duration::from_secs(5);
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("web");
    let port = serve(EXPORT).await;

    preflight(&target, &read_mount_table().unwrap()).unwrap();
    let canonical = target.canonicalize().unwrap();
    let _guard = MountGuard(canonical.clone());
    let mut events = FsEvents::new().unwrap();
    mount(port, EXPORT, &target, false).await.unwrap();
    tokio::time::timeout(wake, events.changed())
        .await
        .expect("mount seen")
        .unwrap();
    assert!(!detached(&canonical));

    let status = std::process::Command::new("/sbin/umount")
        .arg(&canonical)
        .status()
        .unwrap();
    assert!(status.success());
    tokio::time::timeout(wake, events.changed())
        .await
        .expect("unmount seen")
        .unwrap();
    assert!(detached(&canonical));

    unmount(&canonical, false).await.unwrap();
    unmount(&canonical, true).await.unwrap();
}

/// A volume ejected, then another mounted on the same path: the table tells them apart, so a
/// worker never takes the new one for its own.
#[tokio::test(flavor = "multi_thread")]
async fn another_volume_on_the_same_path_is_not_ours() {
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("web");
    preflight(&target, &read_mount_table().unwrap()).unwrap();
    let canonical = target.canonicalize().unwrap();
    let _guard = MountGuard(canonical.clone());
    let (a, b) = (mount_source(EXPORT), mount_source("Other"));

    mount(serve(EXPORT).await, EXPORT, &target, false)
        .await
        .unwrap();
    assert!(lists(&read_mount_table().unwrap(), &canonical, &a));
    let status = std::process::Command::new("/sbin/umount")
        .arg(&canonical)
        .status()
        .unwrap();
    assert!(status.success());

    mount(serve("Other").await, "Other", &target, false)
        .await
        .unwrap();
    let table = read_mount_table().unwrap();
    assert!(!lists(&table, &canonical, &a));
    assert!(lists(&table, &canonical, &b));
}
