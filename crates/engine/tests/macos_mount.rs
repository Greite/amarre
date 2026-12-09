#![cfg(target_os = "macos")]

use std::path::{Path, PathBuf};

use engine::error::ErrorKind;
use engine::mount::{cleanup_orphan, mount, preflight, read_mount_table, unmount};
use nfs3_server::memfs::{MemFs, MemFsConfig};
use nfs3_server::tcp::{NFSTcp, NFSTcpListener};

/// Named like a profile: the mount table must still parse with ` on ` in the source.
const EXPORT: &str = "Back on track";

/// Serves a `MemFs` holding `/a.txt` on `127.0.0.1:0` under `/<EXPORT>`; returns the port.
async fn serve() -> u16 {
    let mut config = MemFsConfig::default();
    config.add_file("/a.txt", "hello\n".as_bytes());
    let mut listener = NFSTcpListener::bind("127.0.0.1:0", MemFs::new(config).unwrap())
        .await
        .unwrap();
    listener.with_export_name(EXPORT);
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
    let port = serve().await;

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
    let port = serve().await;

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
