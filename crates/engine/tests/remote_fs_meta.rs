mod support;

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use engine::error::ErrorKind;
use engine::fs::inodes::ROOT;
use engine::fs::{FileKind, RemoteFs, SetAttr};
use support::{TestServer, open_session};

async fn mount(server: &TestServer, follow_symlinks: bool) -> Arc<RemoteFs> {
    let session = open_session(server).await;
    let root = session.resolve_root("/home/test").await.unwrap();
    RemoteFs::new(session, root, follow_symlinks, false)
}

fn names(fs_listing: &engine::fs::Listing) -> Vec<&[u8]> {
    fs_listing.entries.iter().map(|e| &e.name[..]).collect()
}

#[tokio::test]
async fn readdir_fills_attr_cache() {
    let server = TestServer::start();
    server.exec("printf abc > f && mkdir d");
    let fs = mount(&server, false).await;
    let listing = fs.readdir(ROOT).await.unwrap();
    assert!(names(&listing).contains(&&b"f"[..]));
    assert!(!names(&listing).contains(&&b"."[..]) && !names(&listing).contains(&&b".."[..]));
    let before = fs.request_count();
    for e in &listing.entries {
        assert_eq!(fs.getattr(e.attr.ino).await.unwrap(), e.attr);
    }
    for w in listing.entries.windows(2) {
        assert!(w[0].attr.ino < w[1].attr.ino, "entries sorted by ino");
    }
    assert_eq!(fs.lookup(ROOT, b"f").await.unwrap().size, 3);
    assert_eq!(fs.request_count(), before);
}

#[tokio::test]
async fn negative_lookup_is_cached() {
    let server = TestServer::start();
    let fs = mount(&server, false).await;
    let before = fs.request_count();
    for _ in 0..2 {
        let e = fs.lookup(ROOT, b"absent").await.unwrap_err();
        assert_eq!(e.kind(), ErrorKind::NotFound);
    }
    assert_eq!(fs.request_count() - before, 1);
    // Names that could escape the parent are rejected before any request.
    for bad in [&b""[..], b".", b"..", b"a/b", b"a\0b"] {
        assert_eq!(
            fs.lookup(ROOT, bad).await.unwrap_err().kind(),
            ErrorKind::Io
        );
        assert!(fs.create(ROOT, bad, 0o644, false, false).await.is_err());
    }
    assert_eq!(fs.request_count() - before, 1);
}

#[tokio::test]
async fn own_create_invalidates_negative_and_listing() {
    let server = TestServer::start();
    let fs = mount(&server, false).await;
    assert!(!names(&fs.readdir(ROOT).await.unwrap()).contains(&&b"new"[..]));
    let e = fs.lookup(ROOT, b"new").await.unwrap_err();
    assert_eq!(e.kind(), ErrorKind::NotFound);
    let created = fs.create(ROOT, b"new", 0o640, false, false).await.unwrap();
    assert_eq!(created.kind, FileKind::File);
    assert_eq!(created.perm, 0o640);
    assert_eq!(fs.lookup(ROOT, b"new").await.unwrap().ino, created.ino);
    assert!(names(&fs.readdir(ROOT).await.unwrap()).contains(&&b"new"[..]));
}

#[tokio::test]
async fn server_side_change_visible_after_ttl() {
    let server = TestServer::start();
    let fs = mount(&server, false).await;
    fs.readdir(ROOT).await.unwrap();
    assert!(fs.lookup(ROOT, b"n").await.is_err());
    server.exec("touch /home/test/n");
    // Within the TTL the caches still answer: the change is not visible yet.
    assert!(fs.lookup(ROOT, b"n").await.is_err());
    assert!(!names(&fs.readdir(ROOT).await.unwrap()).contains(&&b"n"[..]));
    fs.expire_metadata();
    assert!(fs.lookup(ROOT, b"n").await.is_ok());
    assert!(names(&fs.readdir(ROOT).await.unwrap()).contains(&&b"n"[..]));
}

#[tokio::test]
async fn mkdir_rmdir_symlink_readlink() {
    let server = TestServer::start();
    let fs = mount(&server, false).await;
    let d = fs.mkdir(ROOT, b"d", 0o750).await.unwrap();
    // The home directory is setgid: new directories inherit the bit.
    assert_eq!((d.kind, d.perm & 0o777), (FileKind::Dir, 0o750));
    assert_eq!(
        fs.mkdir(ROOT, b"d", 0o750).await.unwrap_err().kind(),
        ErrorKind::AlreadyExists
    );
    fs.create(d.ino, b"f", 0o644, true, false).await.unwrap();
    server.exec("printf abc > d/f");
    assert_eq!(
        fs.rmdir(ROOT, b"d").await.unwrap_err().kind(),
        ErrorKind::NotEmpty
    );

    let l = fs.symlink(ROOT, b"l", b"d/f").await.unwrap();
    assert_eq!(fs.readlink(l.ino).await.unwrap(), b"d/f");
    assert_eq!(fs.getattr(l.ino).await.unwrap().kind, FileKind::Symlink);
    assert_eq!(
        fs.symlink(ROOT, b"l", b"x").await.unwrap_err().kind(),
        ErrorKind::AlreadyExists
    );
    fs.symlink(ROOT, b"broken", b"nowhere").await.unwrap();

    let follow = mount(&server, true).await;
    // Follow mode: one lstat for a plain entry or a miss, a stat on top only for links.
    let before = follow.request_count();
    assert_eq!(follow.lookup(ROOT, b"d").await.unwrap().kind, FileKind::Dir);
    assert!(follow.lookup(ROOT, b"zz").await.is_err());
    assert_eq!(follow.request_count() - before, 2);
    assert_eq!(
        follow.lookup(ROOT, b"broken").await.unwrap().kind,
        FileKind::Symlink
    );
    assert_eq!(
        follow.lookup(ROOT, b"l").await.unwrap().kind,
        FileKind::File
    );
    let listing = follow.readdir(ROOT).await.unwrap();
    let attr = |name: &[u8]| {
        listing
            .entries
            .iter()
            .find(|e| e.name == name)
            .unwrap()
            .attr
    };
    assert_eq!((attr(b"l").kind, attr(b"l").size), (FileKind::File, 3));
    assert_eq!(attr(b"broken").kind, FileKind::Symlink);

    let f = fs.lookup(d.ino, b"f").await.unwrap();
    fs.remove(d.ino, b"f").await.unwrap();
    assert_eq!(
        fs.lookup(d.ino, b"f").await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        fs.getattr(f.ino).await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
    fs.rmdir(ROOT, b"d").await.unwrap();

    let s = fs.statfs().await.unwrap();
    assert!(s.total > 0 && s.free <= s.total && s.block_size > 0);
    assert_eq!(
        fs.lookup(ROOT, b"d").await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
}

#[tokio::test]
async fn refused_remove_keeps_ino() {
    let server = TestServer::start();
    server.exec("mkdir ro && touch ro/f && chmod 555 ro");
    let fs = mount(&server, false).await;
    let f = fs.lookup_path(b"ro/f").await.unwrap();
    let ro = fs.lookup(ROOT, b"ro").await.unwrap();
    assert_eq!(
        fs.remove(ro.ino, b"f").await.unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(fs.getattr(f.ino).await.unwrap().ino, f.ino);
    server.exec("chmod 755 ro");
}

#[tokio::test]
async fn rename_dir_clears_negative_entries_below_target() {
    let server = TestServer::start();
    server.exec("mkdir d e && touch e/x");
    let fs = mount(&server, false).await;
    let d = fs.lookup(ROOT, b"d").await.unwrap();
    assert_eq!(
        fs.lookup(d.ino, b"x").await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
    fs.rename(ROOT, b"e", ROOT, b"d").await.unwrap();
    fs.lookup_path(b"d/x").await.unwrap();
}

#[tokio::test]
async fn dir_rename_across_parents_keeps_subtree_inos() {
    let server = TestServer::start();
    server.exec("mkdir -p a/sub b && touch a/sub/f");
    let fs = mount(&server, false).await;
    let sub = fs.lookup_path(b"a/sub").await.unwrap();
    let f = fs.lookup_path(b"a/sub/f").await.unwrap();
    let (a, b) = (
        fs.lookup(ROOT, b"a").await.unwrap(),
        fs.lookup(ROOT, b"b").await.unwrap(),
    );
    fs.rename(a.ino, b"sub", b.ino, b"sub").await.unwrap();
    assert_eq!(fs.lookup_path(b"b/sub").await.unwrap().ino, sub.ino);
    assert_eq!(fs.lookup_path(b"b/sub/f").await.unwrap().ino, f.ino);
    assert_eq!(
        fs.lookup_path(b"a/sub/f").await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert_eq!(server.exec("ls b/sub"), "f\n");
}

#[tokio::test]
async fn rename_overwrites_existing_target() {
    let server = TestServer::start();
    server.exec("printf AAAA > a && printf B > b");
    let fs = mount(&server, false).await;
    let a = fs.lookup(ROOT, b"a").await.unwrap();
    fs.lookup(ROOT, b"b").await.unwrap();
    fs.readdir(ROOT).await.unwrap();
    fs.rename(ROOT, b"a", ROOT, b"b").await.unwrap();
    assert_eq!(server.exec("cat b"), "AAAA");
    assert_eq!(
        fs.lookup(ROOT, b"a").await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
    let b = fs.lookup(ROOT, b"b").await.unwrap();
    assert_eq!((b.ino, b.size), (a.ino, 4));
    let listing = fs.readdir(ROOT).await.unwrap();
    assert!(names(&listing).contains(&&b"b"[..]) && !names(&listing).contains(&&b"a"[..]));
}

#[tokio::test]
async fn create_exclusive_on_existing_fails() {
    let server = TestServer::start();
    server.exec("printf abc > f");
    let fs = mount(&server, false).await;
    assert_eq!(
        fs.create(ROOT, b"f", 0o644, true, true)
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::AlreadyExists
    );
    assert_eq!(server.exec("cat f"), "abc");
}

#[tokio::test]
async fn create_truncates_only_when_asked() {
    let server = TestServer::start();
    server.exec("printf abc > f");
    let fs = mount(&server, false).await;
    let a = fs.create(ROOT, b"f", 0o644, false, false).await.unwrap();
    assert_eq!(a.size, 3);
    assert_eq!(server.exec("cat f"), "abc");
    let a = fs.create(ROOT, b"f", 0o644, false, true).await.unwrap();
    assert_eq!(a.size, 0);
    assert_eq!(server.exec("wc -c < f").trim(), "0");
}

#[tokio::test]
async fn non_utf8_and_nfd_names_round_trip() {
    let server = TestServer::start();
    server.exec(r"touch $(printf '\377\376') $(printf 'cafe\314\201')");
    let fs = mount(&server, false).await;
    let listing = fs.readdir(ROOT).await.unwrap();
    for name in [&b"\xff\xfe"[..], b"cafe\xcc\x81"] {
        assert!(names(&listing).contains(&name), "{name:?} missing");
        fs.lookup(ROOT, name).await.unwrap();
    }
    assert_eq!(
        fs.lookup(ROOT, b"caf\xc3\xa9").await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
    fs.mkdir(ROOT, b"d\xff", 0o755).await.unwrap();
    assert_eq!(fs.lookup_path(b"d\xff").await.unwrap().kind, FileKind::Dir);
}

#[tokio::test]
async fn setattr_truncate_and_mtime() {
    let server = TestServer::start();
    server.exec("mkdir d && printf abc > d/f");
    let fs = mount(&server, false).await;
    let f = fs.lookup_path(b"d/f").await.unwrap();
    assert_eq!(f.size, 3);
    let a = fs
        .setattr(
            f.ino,
            SetAttr {
                size: Some(0),
                ..SetAttr::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(a.size, 0);
    assert_eq!(fs.getattr(f.ino).await.unwrap().size, 0);

    let mtime = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    fs.setattr(
        f.ino,
        SetAttr {
            mtime: Some(mtime),
            perm: Some(0o600),
            ..SetAttr::default()
        },
    )
    .await
    .unwrap();
    let a = fs.getattr(f.ino).await.unwrap();
    assert_eq!((a.mtime, a.perm), (mtime, 0o600));
    assert_eq!(server.exec("stat -c %Y d/f").trim(), "1000000000");
}

#[tokio::test]
async fn fallback_rename_without_posix_rename() {
    let server = TestServer::start_with_sftp_flags("-P posix-rename");
    server.exec("printf AAAA > a && printf B > b");
    let session = open_session(&server).await;
    assert!(!session.extensions().posix_rename);
    let root = session.resolve_root("/home/test").await.unwrap();
    let fs = RemoteFs::new(session, root, false, false);

    fs.rename(ROOT, b"a", ROOT, b"b").await.unwrap();
    assert_eq!(server.exec("cat b"), "AAAA");
    assert_eq!(
        fs.lookup(ROOT, b"a").await.unwrap_err().kind(),
        ErrorKind::NotFound
    );

    // A missing source must not cost the existing target.
    assert_eq!(
        fs.rename(ROOT, b"gone", ROOT, b"b")
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::NotFound
    );
    assert_eq!(server.exec("cat b"), "AAAA");

    fs.rename(ROOT, b"b", ROOT, b"b").await.unwrap();
    assert_eq!(server.exec("cat b"), "AAAA");
    assert_eq!(fs.lookup(ROOT, b"b").await.unwrap().size, 4);
}
