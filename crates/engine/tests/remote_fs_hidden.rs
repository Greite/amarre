mod support;

use std::sync::Arc;

use engine::config::HIDDEN_OVERLAY_MAX;
use engine::error::ErrorKind;
use engine::fs::inodes::ROOT;
use engine::fs::{FileKind, RemoteFs, SetAttr};
use support::{TestServer, open_session};

async fn mount(server: &TestServer, hide_macos_metadata: bool) -> Arc<RemoteFs> {
    let session = open_session(server).await;
    let root = session.resolve_root("/home/test").await.unwrap();
    RemoteFs::new(session, root, false, hide_macos_metadata)
}

async fn names(fs: &RemoteFs, dir: &[u8]) -> Vec<Vec<u8>> {
    let ino = fs.lookup_path(dir).await.unwrap().ino;
    let mut names: Vec<_> = fs
        .readdir(ino)
        .await
        .unwrap()
        .entries
        .iter()
        .map(|e| e.name.clone())
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn hidden_entries_are_invisible() {
    let server = TestServer::start();
    server.exec("mkdir t && touch t/a t/._a t/.DS_Store");
    let fs = mount(&server, true).await;
    assert_eq!(names(&fs, b"t").await, [b"a".to_vec()]);
    let t = fs.lookup_path(b"t").await.unwrap().ino;
    let before = fs.request_count();
    assert_eq!(
        fs.lookup(t, b"._a").await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        fs.lookup_path(b"t/.DS_Store").await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        fs.remove(t, b"._a").await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        fs.rename(t, b"._a", t, b"b").await.unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(
        fs.request_count(),
        before,
        "no SFTP request for hidden names"
    );
    server.exec("test -e t/._a && test -e t/.DS_Store");
}

#[tokio::test]
async fn hidden_files_live_in_memory() {
    let server = TestServer::start();
    server.exec("mkdir t && touch t/a");
    let fs = mount(&server, true).await;
    let t = fs.lookup_path(b"t").await.unwrap().ino;
    let before = fs.request_count();
    let x = fs.create(t, b"._x", 0o644, true, false).await.unwrap();
    assert_eq!(
        fs.create(t, b"._x", 0o644, true, false)
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::AlreadyExists
    );
    assert_eq!(fs.write(x.ino, 0, b"apple").await.unwrap().size, 5);
    fs.write(x.ino, 5, b"double").await.unwrap();
    fs.fsync(x.ino).await.unwrap();
    assert_eq!(
        fs.read(x.ino, 0, 64).await.unwrap(),
        (b"appledouble".to_vec(), true)
    );
    assert_eq!(
        fs.read(x.ino, 5, 3).await.unwrap(),
        (b"dou".to_vec(), false)
    );
    let set = SetAttr {
        size: Some(5),
        perm: Some(0o600),
        ..SetAttr::default()
    };
    let a = fs.setattr(x.ino, set).await.unwrap();
    assert_eq!((a.kind, a.size, a.perm), (FileKind::File, 5, 0o600));
    assert_eq!(fs.getattr(x.ino).await.unwrap(), a);
    assert_eq!(fs.lookup(t, b"._x").await.unwrap(), a);

    fs.rename(t, b"._x", t, b"._y").await.unwrap();
    assert_eq!(
        fs.lookup(t, b"._x").await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
    let y = fs.lookup(t, b"._y").await.unwrap();
    assert_eq!(y.ino, x.ino);
    assert_eq!(fs.read(y.ino, 0, 64).await.unwrap().0, b"apple");
    fs.remove(t, b"._y").await.unwrap();
    assert_eq!(
        fs.lookup(t, b"._y").await.unwrap_err().kind(),
        ErrorKind::NotFound
    );

    let denied = [
        fs.mkdir(t, b".DS_Store", 0o755).await.unwrap_err(),
        fs.symlink(t, b"._l", b"a").await.unwrap_err(),
        fs.rename(t, b"a", t, b"._a").await.unwrap_err(),
    ];
    for e in denied {
        assert_eq!(e.kind(), ErrorKind::PermissionDenied);
    }
    assert_eq!(
        fs.request_count(),
        before,
        "no SFTP request for hidden names"
    );
    assert_eq!(server.exec("ls -A t"), "a\n");
}

#[tokio::test]
async fn hidden_files_follow_their_directory() {
    let server = TestServer::start();
    server.exec("mkdir d && touch d/f");
    let fs = mount(&server, true).await;
    let d = fs.lookup_path(b"d").await.unwrap().ino;
    let p = fs.create(d, b"._f", 0o644, false, false).await.unwrap();
    fs.write(p.ino, 0, b"meta").await.unwrap();
    assert_eq!(names(&fs, b"d").await, [b"f".to_vec()]);
    fs.rename(ROOT, b"d", ROOT, b"e").await.unwrap();
    let e = fs.lookup_path(b"e").await.unwrap().ino;
    let moved = fs.lookup(e, b"._f").await.unwrap();
    assert_eq!(fs.read(moved.ino, 0, 16).await.unwrap().0, b"meta");
    fs.remove(e, b"f").await.unwrap();
    fs.rmdir(ROOT, b"e").await.unwrap();
    server.exec("test ! -e e && test ! -e d");
    let e = fs.mkdir(ROOT, b"e", 0o755).await.unwrap().ino;
    assert_eq!(
        fs.lookup(e, b"._f").await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
}

#[tokio::test]
async fn hidden_files_are_capped() {
    let server = TestServer::start();
    let fs = mount(&server, true).await;
    let half = vec![0; (HIDDEN_OVERLAY_MAX / 2) as usize];
    let mut files = Vec::new();
    for name in [b"._a", b"._b"] {
        let f = fs.create(ROOT, name, 0o644, false, false).await.unwrap();
        fs.write(f.ino, 0, &half).await.unwrap();
        files.push(f.ino);
    }
    // `._a` becomes the most recently modified: `._b` goes first.
    fs.write(files[0], 0, b"x").await.unwrap();
    let c = fs.create(ROOT, b"._c", 0o644, false, false).await.unwrap();
    fs.write(c.ino, 0, b"x").await.unwrap();
    assert_eq!(
        fs.lookup(ROOT, b"._b").await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        fs.getattr(files[1]).await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        fs.lookup(ROOT, b"._a").await.unwrap().size,
        HIDDEN_OVERLAY_MAX / 2
    );
    // Only a single file past the cap is refused, and it evicts nothing.
    let grow = SetAttr {
        size: Some(HIDDEN_OVERLAY_MAX + 1),
        ..SetAttr::default()
    };
    let refused = [
        fs.write(c.ino, HIDDEN_OVERLAY_MAX, b"x").await.unwrap_err(),
        fs.setattr(c.ino, grow).await.unwrap_err(),
    ];
    for e in refused {
        assert_eq!(e.kind(), ErrorKind::NoSpace);
    }
    fs.lookup(ROOT, b"._a").await.unwrap();
    // The whole budget for one file evicts every other one.
    fs.write(c.ino, HIDDEN_OVERLAY_MAX - 1, b"x").await.unwrap();
    assert_eq!(
        fs.lookup(ROOT, b"._a").await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert_eq!(fs.getattr(c.ino).await.unwrap().size, HIDDEN_OVERLAY_MAX);
}

#[tokio::test]
async fn rmdir_removes_only_hidden_leftovers() {
    let server = TestServer::start();
    server.exec("mkdir d e && touch d/._f d/.DS_Store e/._f e/g");
    let fs = mount(&server, true).await;
    let root = fs.lookup_path(b"").await.unwrap().ino;
    fs.rmdir(root, b"d").await.unwrap();
    server.exec("test ! -e d");
    assert_eq!(
        fs.rmdir(root, b"e").await.unwrap_err().kind(),
        ErrorKind::NotEmpty
    );
    server.exec("test -e e/._f && test -e e/g");
}

#[tokio::test]
async fn disabled_option_changes_nothing() {
    let server = TestServer::start();
    server.exec("mkdir t && touch t/a t/._a t/.DS_Store");
    let fs = mount(&server, false).await;
    assert_eq!(
        names(&fs, b"t").await,
        [b".DS_Store".to_vec(), b"._a".to_vec(), b"a".to_vec()]
    );
    let t = fs.lookup_path(b"t").await.unwrap().ino;
    fs.create(t, b"._x", 0o644, false, false).await.unwrap();
    server.exec("test -e t/._x");
}
