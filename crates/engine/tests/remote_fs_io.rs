mod support;

use std::sync::Arc;
use std::time::Duration;

use engine::config::{HANDLE_IDLE, READAHEAD_TTL};
use engine::error::ErrorKind;
use engine::fs::RemoteFs;
use engine::fs::inodes::ROOT;
use sha2::{Digest, Sha256};
use support::{KIB, TestServer, open_session, prime_prefetch};

const MIB: usize = 1 << 20;

async fn mount(server: &TestServer) -> Arc<RemoteFs> {
    let session = open_session(server).await;
    let root = session.resolve_root("/home/test").await.unwrap();
    RemoteFs::new(session, root, false, false)
}

fn sha256(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn server_sha256(server: &TestServer, path: &str) -> String {
    let out = server.exec(&format!("sha256sum {path}"));
    out.split_whitespace().next().unwrap().to_owned()
}

/// Deterministic pseudo-random bytes (xorshift64; no RNG crate).
fn pattern(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

/// Reads `ino` sequentially in `block`-sized reads until EOF.
async fn read_all(fs: &Arc<RemoteFs>, ino: u64, block: u32) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let (d, eof) = fs.read(ino, out.len() as u64, block).await.unwrap();
        assert!(eof || d.len() == block as usize, "short read without eof");
        out.extend_from_slice(&d);
        if eof {
            return out;
        }
    }
}

#[tokio::test]
async fn read_large_file_matches_sha256() {
    let server = TestServer::start();
    server.exec("head -c 268435456 /dev/urandom > big");
    let want = server_sha256(&server, "big");
    let fs = mount(&server).await;
    let ino = fs.lookup(ROOT, b"big").await.unwrap().ino;
    let mut h = Sha256::new();
    let mut off = 0u64;
    loop {
        let (d, eof) = fs.read(ino, off, MIB as u32).await.unwrap();
        assert!(eof || d.len() == MIB, "short read without eof at {off}");
        h.update(&d);
        off += d.len() as u64;
        if eof {
            break;
        }
    }
    assert_eq!(off, 256 * MIB as u64);
    let got: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(got, want);
}

/// At the read-ahead cap each 4 KiB read extends the wanted range by 4 KiB only: a slow
/// reader, whose prefetch is no longer in flight, must not cost one SFTP request per read.
#[tokio::test]
async fn slow_small_sequential_reads_are_batched() {
    let server = TestServer::start();
    // 16 MiB: the first 2 MiB are read with the window at its 8 MiB cap, never clamped.
    server.exec("head -c 16777216 /dev/urandom > f");
    let want = server.exec("head -c 2097152 f | sha256sum");
    let fs = mount(&server).await;
    let ino = fs.lookup(ROOT, b"f").await.unwrap().ino;
    let before = fs.request_count();
    let mut data = Vec::new();
    while data.len() < 2 * MIB {
        let (d, _) = fs.read(ino, data.len() as u64, 4096).await.unwrap();
        assert_eq!(d.len(), 4096);
        data.extend_from_slice(&d);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(sha256(&data), want.split_whitespace().next().unwrap());
    let requests = fs.request_count() - before;
    assert!(requests < 100, "{requests} SFTP requests for 512 reads");
}

#[tokio::test]
async fn write_then_read_back() {
    let server = TestServer::start();
    let fs = mount(&server).await;
    let ino = fs.create(ROOT, b"f", 0o644, false, true).await.unwrap().ino;
    let data = pattern(10 * MIB, 1);
    for (i, block) in data.chunks(MIB).enumerate() {
        let attr = fs.write(ino, (i * MIB) as u64, block).await.unwrap();
        assert_eq!(attr.size, ((i + 1) * MIB) as u64);
    }
    assert_eq!(server_sha256(&server, "f"), sha256(&data));
    assert_eq!(read_all(&fs, ino, MIB as u32).await, data);
}

#[tokio::test]
async fn write_is_acked_before_return() {
    let server = TestServer::start();
    let fs = mount(&server).await;
    let ino = fs.create(ROOT, b"f", 0o644, false, true).await.unwrap().ino;
    let data = pattern(4 * MIB, 2);
    for i in 0..3u64 {
        let offset = i * 5 * MIB as u64;
        fs.write(ino, offset, &data).await.unwrap();
        let size: u64 = server.exec("stat -c %s f").trim().parse().unwrap();
        assert!(
            size >= offset + data.len() as u64,
            "size {size} after write {i}"
        );
    }
}

#[tokio::test]
async fn write_and_read_beyond_4gib() {
    let server = TestServer::start();
    let fs = mount(&server).await;
    let ino = fs.create(ROOT, b"f", 0o644, false, true).await.unwrap().ino;
    let off = 5u64 << 30;
    assert_eq!(fs.write(ino, off, b"tail").await.unwrap().size, off + 4);
    assert_eq!(fs.getattr(ino).await.unwrap().size, off + 4);
    assert_eq!(server.exec("stat -c %s f").trim(), (off + 4).to_string());
    assert_eq!(fs.read(ino, off, 4).await.unwrap().0, b"tail");
    // An end past u64::MAX is refused before any request.
    let before = fs.request_count();
    let e = fs.write(ino, u64::MAX - 1, b"abc").await.unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Io);
    assert_eq!(fs.request_count(), before);
}

#[tokio::test]
async fn creator_writes_a_read_only_file() {
    let server = TestServer::start();
    let fs = mount(&server).await;
    // git: open(O_CREAT | O_WRONLY, 0444), then write.
    let ino = fs
        .create(ROOT, b"ro", 0o444, true, false)
        .await
        .unwrap()
        .ino;
    fs.write(ino, 0, b"mine").await.unwrap();
    assert_eq!(server.exec("cat ro; stat -c %a ro"), "mine444\n");
}

#[tokio::test]
async fn write_inside_prefetched_range_is_read_back() {
    let server = TestServer::start();
    server.exec("head -c 4194304 /dev/zero > f");
    let fs = mount(&server).await;
    let ino = fs.lookup(ROOT, b"f").await.unwrap().ino;
    prime_prefetch(&fs, ino).await;
    fs.write(ino, 768 * KIB, b"new bytes").await.unwrap();
    let (d, _) = fs.read(ino, 512 * KIB, 512 * KIB as u32).await.unwrap();
    assert_eq!(&d[256 * KIB as usize..][..9], b"new bytes");
}

#[tokio::test]
async fn prefetched_data_expires_after_ttl() {
    let server = TestServer::start();
    server.exec("head -c 4194304 /dev/zero > f");
    let fs = mount(&server).await;
    let ino = fs.lookup(ROOT, b"f").await.unwrap().ino;
    prime_prefetch(&fs, ino).await;
    server.exec("printf fresh | dd of=f bs=1 seek=786432 conv=notrunc 2>/dev/null");
    tokio::time::sleep(READAHEAD_TTL + Duration::from_millis(500)).await;
    let (d, _) = fs.read(ino, 512 * KIB, 512 * KIB as u32).await.unwrap();
    assert_eq!(&d[256 * KIB as usize..][..5], b"fresh");
}

#[tokio::test]
async fn rename_over_cached_file_serves_new_content() {
    let server = TestServer::start();
    let fs = mount(&server).await;
    let a = fs.create(ROOT, b"a", 0o644, false, true).await.unwrap().ino;
    fs.write(a, 0, b"old").await.unwrap();
    assert_eq!(fs.read(a, 0, 16).await.unwrap(), (b"old".to_vec(), true));
    let tmp = fs
        .create(ROOT, b"tmp", 0o644, false, true)
        .await
        .unwrap()
        .ino;
    fs.write(tmp, 0, b"new").await.unwrap();
    fs.rename(ROOT, b"tmp", ROOT, b"a").await.unwrap();
    let old = a;
    let a = fs.lookup(ROOT, b"a").await.unwrap().ino;
    assert_eq!(fs.read(a, 0, 16).await.unwrap(), (b"new".to_vec(), true));
    assert_eq!(
        fs.read(old, 0, 16).await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        fs.getattr(old).await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
}

#[tokio::test]
async fn fsync_calls_extension() {
    let server = TestServer::start();
    let fs = mount(&server).await;
    assert!(fs.can_fsync());
    let ino = fs.create(ROOT, b"f", 0o644, false, true).await.unwrap().ino;
    fs.write(ino, 0, b"durable").await.unwrap();
    for _ in 0..3 {
        let before = fs.request_count();
        fs.fsync(ino).await.unwrap();
        assert_eq!(fs.request_count() - before, 1);
    }
}

#[tokio::test]
async fn idle_handles_are_closed() {
    let server = TestServer::start();
    server.exec("printf data > f");
    let fds = || server.exec_root("for p in $(pgrep sftp-server); do ls /proc/$p/fd; done | wc -l");
    let fs = mount(&server).await;
    let ino = fs.lookup(ROOT, b"f").await.unwrap().ino;
    let n0 = fds();
    assert_eq!(fs.read(ino, 0, 4).await.unwrap().0, b"data");
    assert_ne!(fds(), n0, "the read handle is cached");
    tokio::time::sleep(HANDLE_IDLE + Duration::from_secs(2)).await;
    assert_eq!(fds(), n0);
}

/// A file removed behind our back keeps its ino and cached handles: a successful exclusive
/// create proves them stale (both modes), and I/O must reach the new file.
#[tokio::test]
async fn exclusive_create_replaces_stale_handles() {
    let server = TestServer::start();
    let fs = mount(&server).await;
    let ino = fs.create(ROOT, b"f", 0o644, false, true).await.unwrap().ino;
    fs.write(ino, 0, b"old").await.unwrap();
    assert_eq!(fs.read(ino, 0, 16).await.unwrap().0, b"old");
    server.exec("rm f");
    let again = fs.create(ROOT, b"f", 0o644, true, false).await.unwrap().ino;
    assert_eq!(again, ino);
    fs.write(ino, 0, b"new").await.unwrap();
    assert_eq!(server.exec("cat f"), "new");
    assert_eq!(fs.read(ino, 0, 16).await.unwrap(), (b"new".to_vec(), true));
}

/// Prefetched bytes expire `READAHEAD_TTL` after their own fetch, even while later fetches
/// keep the buffer fed. Reads of one SFTP step each (`L`): the read at 3L fetches 4L..6L, the
/// read at 4L (3 s later) fetches 6L..9L, the read at 5L (3 s later again) must not get the
/// 6 s old bytes of 5L, which the server overwrote meanwhile.
#[tokio::test]
async fn prefetched_chunk_expires_while_buffer_is_fed() {
    let server = TestServer::start();
    server.exec("head -c 16777216 /dev/zero > f");
    let session = open_session(&server).await;
    let step = session.extensions().read_len;
    let root = session.resolve_root("/home/test").await.unwrap();
    let fs = RemoteFs::new(session, root, false, false);
    let ino = fs.lookup(ROOT, b"f").await.unwrap().ino;
    let at = |k: u64| k * u64::from(step);
    for k in 0..4 {
        fs.read(ino, at(k), step).await.unwrap();
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    server.exec(&format!(
        "printf fresh | dd of=f bs=1 seek={} conv=notrunc 2>/dev/null",
        at(5)
    ));
    tokio::time::sleep(Duration::from_secs(3)).await;
    fs.read(ino, at(4), step).await.unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;
    let (d, _) = fs.read(ino, at(5), step).await.unwrap();
    assert_eq!(&d[..5], b"fresh");
}

/// An `lstat` answered before our write lands after it: its old size must not replace the
/// write's in the cache.
#[tokio::test]
async fn fetch_answered_before_a_write_keeps_the_written_size() {
    let server = TestServer::start();
    server.exec("printf abc > f");
    let fs = mount(&server).await;
    let ino = fs.lookup(ROOT, b"f").await.unwrap().ino;
    fs.expire_metadata();
    let (reached, go) = fs.pause_next_fetch();
    let fetch = tokio::spawn({
        let fs = fs.clone();
        async move { fs.getattr(ino).await }
    });
    reached.await.unwrap();
    assert_eq!(fs.write(ino, 0, b"longer data").await.unwrap().size, 11);
    go.send(()).unwrap();
    assert_eq!(fetch.await.unwrap().unwrap().size, 11);
    assert_eq!(fs.getattr(ino).await.unwrap().size, 11);
}

/// Same race with a listing of the parent: neither the listing nor the entry's attributes
/// keep the size from before the write.
#[tokio::test]
async fn listing_answered_before_a_write_keeps_the_written_size() {
    let server = TestServer::start();
    server.exec("printf abc > f");
    let fs = mount(&server).await;
    let ino = fs.lookup(ROOT, b"f").await.unwrap().ino;
    fs.expire_metadata();
    let (reached, go) = fs.pause_next_fetch();
    let list = tokio::spawn({
        let fs = fs.clone();
        async move { fs.readdir(ROOT).await }
    });
    reached.await.unwrap();
    fs.write(ino, 0, b"longer data").await.unwrap();
    go.send(()).unwrap();
    let size =
        |l: &engine::fs::Listing| l.entries.iter().find(|e| e.name == b"f").unwrap().attr.size;
    assert_eq!(size(&list.await.unwrap().unwrap()), 11);
    assert_eq!(size(&fs.readdir(ROOT).await.unwrap()), 11);
    assert_eq!(fs.getattr(ino).await.unwrap().size, 11);
}

/// A listing overlapping an unrelated mutation returns what the server said, not an older
/// cached attribute: only our own writes make the cache newer than a fetch.
#[tokio::test]
async fn fetch_overlapping_an_unrelated_mutation_returns_the_server_attr() {
    let server = TestServer::start();
    server.exec("printf abc > f");
    let fs = mount(&server).await;
    assert_eq!(fs.lookup(ROOT, b"f").await.unwrap().size, 3);
    server.exec("printf 12345678 > f");
    let (reached, go) = fs.pause_next_fetch();
    let list = tokio::spawn({
        let fs = fs.clone();
        async move { fs.readdir(ROOT).await }
    });
    reached.await.unwrap();
    fs.create(ROOT, b"g", 0o644, false, false).await.unwrap();
    go.send(()).unwrap();
    let listing = list.await.unwrap().unwrap();
    let f = listing.entries.iter().find(|e| e.name == b"f").unwrap();
    assert_eq!(f.attr.size, 8);
}
