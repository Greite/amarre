#![cfg(windows)]

mod support;

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::windows::fs::{symlink_dir, symlink_file};
use std::path::PathBuf;

use engine::error::Error;
use engine::fs::RemoteFs;
use engine::mount::winfsp::{WinFspMount, check_drive_free, first_free_drive_letter, preflight};
use engine::profile::{Auth, MountTarget, Profile};
use engine::ssh::{ConnectOptions, Session, SessionConfig, connect};

#[test]
#[ignore]
fn mounted_filesystem() {
    let ssh =
        std::env::var("AMARRE_TEST_SSH").expect("AMARRE_TEST_SSH must be set to user@host:port");
    let key = std::env::var_os("AMARRE_TEST_SSH_KEY").expect("AMARRE_TEST_SSH_KEY must be set");
    let (user, address) = ssh.rsplit_once('@').expect("user@host:port");
    let (host, port) = address.rsplit_once(':').expect("host:port");
    // CI's sshd is the local Windows OpenSSH server. Isolate the mount's remote root in
    // a fresh directory below its user's home and check the symlink without using WinFsp.
    let tmp = tempfile::tempdir_in(std::env::home_dir().unwrap()).unwrap();
    fs::write(tmp.path().join("link-target"), b"follow me").unwrap();
    symlink_file(tmp.path().join("link-target"), tmp.path().join("link")).unwrap();
    fs::create_dir(tmp.path().join("dir-target")).unwrap();
    fs::write(tmp.path().join("dir-target").join("child"), b"keep me").unwrap();
    symlink_dir(tmp.path().join("dir-target"), tmp.path().join("dir-link")).unwrap();
    fs::write(tmp.path().join("append"), b"one").unwrap();
    let remote_path = format!("/{}", tmp.path().to_str().unwrap().replace('\\', "/"));
    let letter = first_free_drive_letter(|c| check_drive_free(c).is_err()).expect("free drive");
    let target = MountTarget::Drive(letter);
    preflight(&target).unwrap();
    let profile = Profile {
        id: uuid::Uuid::new_v4(),
        name: "amarre-test".into(),
        host: host.into(),
        port: port.parse().unwrap(),
        user: user.into(),
        remote_path: remote_path.clone(),
        mount_point: target.clone(),
        auth: Auth::Key { path: key.into() },
        auto_mount: false,
    };
    let rt = tokio::runtime::Runtime::new().unwrap();
    let remote = rt.block_on(async {
        let opts = ConnectOptions {
            known_hosts: tmp.path().join("known_hosts"),
            ..ConnectOptions::default_paths()
        };
        let (handle, _) = connect(
            &profile,
            None,
            &opts,
            &support::AutoPrompter::new(true, None),
        )
        .await
        .unwrap();
        let session = Session::open(
            handle,
            SessionConfig::default(),
            Box::new(|| Box::pin(async { Err(Error::SessionLost) })),
        )
        .await
        .unwrap();
        RemoteFs::new(session, remote_path.into_bytes(), cfg!(windows))
    });
    assert!(remote.can_fsync(), "server must announce fsync@openssh.com");
    // Win32-OpenSSH's write handle excludes readers, and neither kind shares DELETE.
    // Overlapping read/write intervals on different portions of a file must both succeed.
    rt.block_on(async {
        use engine::fs::inodes::ROOT;
        let a = remote
            .create(
                ROOT,
                b"concurrent",
                engine::config::DEFAULT_FILE_PERM,
                true,
                false,
            )
            .await
            .unwrap();
        remote.write(a.ino, 0, b"abcdef").await.unwrap();
        let (read, write) = tokio::join!(remote.read(a.ino, 0, 3), remote.write(a.ino, 3, b"xyz"),);
        assert_eq!(read.unwrap().0, b"abc");
        write.unwrap();
        assert_eq!(remote.read(a.ino, 0, 6).await.unwrap().0, b"abcxyz");
        remote.fsync(a.ino).await.unwrap();
        remote.remove(ROOT, b"concurrent").await.unwrap();
    });
    let mount = WinFspMount::start(remote, rt.handle().clone(), &target, "amarre").unwrap();
    let root = PathBuf::from(format!("{letter}:\\"));
    assert_eq!(fs::metadata(root.join("link")).unwrap().len(), 9);
    assert_eq!(fs::read(root.join("link")).unwrap(), b"follow me");
    assert!(fs::metadata(root.join("dir-link")).unwrap().is_dir());
    fs::remove_dir(root.join("dir-link")).unwrap();
    assert!(!root.join("dir-link").exists());
    assert_eq!(
        fs::read(root.join("dir-target").join("child")).unwrap(),
        b"keep me"
    );

    // Cache the old size, then append outside the mount before appending through it.
    let mut file = OpenOptions::new()
        .append(true)
        .open(root.join("append"))
        .unwrap();
    assert_eq!(file.metadata().unwrap().len(), 3);
    OpenOptions::new()
        .append(true)
        .open(tmp.path().join("append"))
        .unwrap()
        .write_all(b"two")
        .unwrap();
    file.write_all(b"three").unwrap();
    file.sync_all().unwrap();
    drop(file);
    assert_eq!(fs::read(root.join("append")).unwrap(), b"onetwothree");

    let dir = root.join("directory");
    fs::create_dir(&dir).unwrap();
    let a = dir.join("a");
    let b = dir.join("b");
    fs::write(&a, b"hello").unwrap();
    assert_eq!(fs::read(&a).unwrap(), b"hello");
    fs::write(&b, b"old").unwrap();
    fs::rename(&a, &b).unwrap();
    assert!(!a.exists());
    assert_eq!(fs::read(&b).unwrap(), b"hello");

    let f = File::create(&b).unwrap();
    assert_eq!(f.metadata().unwrap().len(), 0);
    f.set_len(8192).unwrap();
    assert_eq!(f.metadata().unwrap().len(), 8192);
    f.set_len(3).unwrap();
    assert_eq!(f.metadata().unwrap().len(), 3);
    f.sync_all().unwrap();
    drop(f);

    fs::write(dir.join("c"), b"c").unwrap();
    fs::create_dir(dir.join("d")).unwrap();
    let mut names: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["b", "c", "d"]);
    fs::remove_dir_all(&dir).unwrap();
    assert!(!dir.exists());
    // Outstanding contexts may not receive Close when WinFsp stops its queue.
    let file = File::open(root.join("link")).unwrap();
    let mut listing = fs::read_dir(&root).unwrap();
    assert!(listing.next().unwrap().is_ok());
    mount.stop();
    drop(file);
    drop(listing);
    check_drive_free(letter).unwrap();
    assert!(!tmp.path().join("directory").exists());
}
