mod support;

use std::sync::Arc;

use engine::error::ErrorKind;
use engine::fs::RemoteFs;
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
        ErrorKind::NotFound
    );
    assert_eq!(
        fs.request_count(),
        before,
        "no SFTP request for hidden names"
    );
    server.exec("test -e t/._a && test -e t/.DS_Store");
}

#[tokio::test]
async fn creating_hidden_names_is_refused() {
    let server = TestServer::start();
    server.exec("mkdir t && touch t/a");
    let fs = mount(&server, true).await;
    let t = fs.lookup_path(b"t").await.unwrap().ino;
    let before = fs.request_count();
    let denied = [
        fs.create(t, b"._x", 0o644, false, false).await.unwrap_err(),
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
