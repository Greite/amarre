#![cfg(any(target_os = "macos", windows))]

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use engine::profile::{Auth, MountTarget, Profile};
use engine::worker::protocol::{Event, LogLevel};
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use uuid::Uuid;

#[cfg(target_os = "macos")]
use engine::mount::cleanup_orphan;
#[cfg(windows)]
use engine::mount::winfsp::{check_drive_free, first_free_drive_letter};

// The runner has one small volume and one set of drive letters. A test owns these resources
// until its worker is gone, including when an assertion panics.
static SERIAL: Mutex<()> = Mutex::new(());
mod support;
use support::Worker;

struct Server {
    user: String,
    host: String,
    port: u16,
    key: PathBuf,
    root: TempDir,
    _serial: MutexGuard<'static, ()>,
}

impl Server {
    fn new(small: bool) -> Self {
        let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let ssh = std::env::var("AMARRE_TEST_SSH")
            .expect("AMARRE_TEST_SSH must be set to user@host:port (local sshd)");
        let key = std::env::var_os("AMARRE_TEST_SSH_KEY")
            .expect("AMARRE_TEST_SSH_KEY must be set to an authorized private key");
        let (user, address) = ssh.rsplit_once('@').expect("user@host:port");
        let (host, port) = address.rsplit_once(':').expect("host:port");
        let parent =
            if small {
                PathBuf::from(std::env::var_os("AMARRE_TEST_SMALL_VOLUME").expect(
                    "AMARRE_TEST_SMALL_VOLUME must point to the disposable 64 MiB test volume",
                ))
            } else {
                dirs::home_dir().unwrap()
            };
        let root = tempfile::tempdir_in(parent).unwrap();
        Self {
            user: user.into(),
            host: host.into(),
            port: port.parse().unwrap(),
            key: PathBuf::from(key).canonicalize().unwrap(),
            root,
            _serial: serial,
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    #[cfg(target_os = "macos")]
    fn ssh_process(&self, command: &str) -> Process {
        let mut process = Process::new("ssh");
        process
            .args([
                "-o",
                "BatchMode=yes",
                "-o",
                "StrictHostKeyChecking=yes",
                "-i",
            ])
            .arg(&self.key)
            .args([
                "-p",
                &self.port.to_string(),
                &format!("{}@{}", self.user, self.host),
                command,
            ]);
        process
    }

    #[cfg(target_os = "macos")]
    fn ssh(&self, command: &str) -> Vec<u8> {
        let output = self.ssh_process(command).output().unwrap();
        assert!(
            output.status.success(),
            "ssh {command}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    #[cfg(target_os = "macos")]
    fn quoted(&self, name: &str) -> String {
        format!(
            "'{}'",
            self.path(name).to_str().unwrap().replace('\'', "'\\''")
        )
    }

    fn assert_contents(&self, name: &str, expected: &[u8]) {
        #[cfg(target_os = "macos")]
        let actual = self.ssh(&format!("cat {}", self.quoted(name)));
        #[cfg(windows)]
        let actual = {
            let mut bytes = Vec::new();
            self.open(name).read_to_end(&mut bytes).unwrap();
            bytes
        };
        assert_eq!(actual, expected, "server file {name}");
    }

    #[cfg(windows)]
    fn open(&self, name: &str) -> File {
        // Win32 OpenSSH's cached write handle excludes an independent NTFS reader.
        // Only direct server verification may wait for idle-handle expiry; mounted I/O may not.
        use engine::config::{HANDLE_IDLE, HANDLE_SWEEP};
        let path = self.path(name);
        let deadline = Instant::now() + HANDLE_IDLE + HANDLE_SWEEP * 2;
        loop {
            match File::open(&path) {
                Err(e) if e.raw_os_error() == Some(32) && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                result => return result.unwrap(),
            }
        }
    }

    fn assert_absent(&self, name: &str) {
        #[cfg(target_os = "macos")]
        self.ssh(&format!("test ! -e {}", self.quoted(name)));
        #[cfg(windows)]
        assert!(!self.path(name).try_exists().unwrap(), "server path {name}");
    }

    fn assert_directory(&self, name: &str) {
        #[cfg(target_os = "macos")]
        self.ssh(&format!("test -d {}", self.quoted(name)));
        #[cfg(windows)]
        assert!(self.path(name).is_dir(), "server directory {name}");
    }

    fn len(&self, name: &str) -> u64 {
        #[cfg(target_os = "macos")]
        {
            String::from_utf8(self.ssh(&format!("stat -f %z {}", self.quoted(name))))
                .unwrap()
                .trim()
                .parse()
                .unwrap()
        }
        #[cfg(windows)]
        {
            self.open(name).metadata().unwrap().len()
        }
    }

    fn hash(&self, name: &str, prefix: Option<u64>) -> String {
        #[cfg(target_os = "macos")]
        {
            let path = self.quoted(name);
            let command = match prefix {
                Some(n) => format!("head -c {n} {path} | shasum -a 256"),
                None => format!("shasum -a 256 {path}"),
            };
            String::from_utf8(self.ssh(&command))
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap()
                .into()
        }
        #[cfg(windows)]
        {
            let mut file = self.open(name);
            match prefix {
                Some(n) => hash_reader(file.take(n)),
                None => hash_reader(&mut file),
            }
        }
    }

    fn diagnose_fill(&self, acknowledged: u64, block_len: usize) {
        #[cfg(target_os = "macos")]
        {
            let mut ssh = self
                .ssh_process(&format!("head -c {acknowledged} {}", self.quoted("fill")))
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            diagnose_pattern(ssh.stdout.take().unwrap(), block_len);
            assert!(ssh.wait().unwrap().success());
        }
        #[cfg(windows)]
        diagnose_pattern(self.open("fill").take(acknowledged), block_len);
    }
}

impl Worker {
    fn mount(server: &Server, ds_store: bool) -> Self {
        Self::mount_with(server, ds_store, false)
    }

    fn mount_with(server: &Server, ds_store: bool, hide_macos_metadata: bool) -> Self {
        #[cfg(target_os = "macos")]
        let home = tempfile::tempdir().unwrap();
        let id = Uuid::new_v4();
        #[cfg(target_os = "macos")]
        let (target, path, remote_path) = {
            let path = home.path().canonicalize().unwrap().join("Mount");
            fs::create_dir(&path).unwrap();
            if ds_store {
                fs::write(path.join(".DS_Store"), b"metadata").unwrap();
            }
            (
                MountTarget::Path(path.clone()),
                path,
                server
                    .root
                    .path()
                    .canonicalize()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_owned(),
            )
        };
        #[cfg(windows)]
        let (target, path, remote_path) = {
            let _ = ds_store;
            let letter =
                first_free_drive_letter(|c| check_drive_free(c).is_err()).expect("free drive");
            (
                MountTarget::Drive(letter),
                PathBuf::from(format!("{letter}:\\")),
                format!(
                    "/{}",
                    server.root.path().to_str().unwrap().replace('\\', "/")
                ),
            )
        };
        let profile = Profile {
            id,
            name: "e2e".into(),
            host: server.host.clone(),
            port: server.port,
            user: server.user.clone(),
            remote_path,
            mount_point: target,
            auth: Auth::Key {
                path: server.key.clone(),
            },
            auto_mount: false,
            hide_macos_metadata,
        };
        Self::start(
            profile,
            None,
            path,
            #[cfg(target_os = "macos")]
            Some(home),
            #[cfg(windows)]
            None,
        )
    }
}

fn hash_reader(mut reader: impl Read) -> String {
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        let n = reader.read(&mut buffer).unwrap();
        if n == 0 {
            return hash_hex(hash);
        }
        hash.update(&buffer[..n]);
    }
}

fn hash_hex(hash: Sha256) -> String {
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn diagnose_pattern(mut reader: impl Read, block_len: usize) {
    let mut buffer = vec![0; block_len];
    let mut offset = 0;
    let mut first = None;
    let mut wrong = 0;
    let mut zeroed = 0;
    loop {
        let n = reader.read(&mut buffer).unwrap();
        if n == 0 {
            break;
        }
        for (i, &actual) in buffer[..n].iter().enumerate() {
            let pos = offset + i;
            let expected = ((pos % block_len + pos / block_len) % 251) as u8;
            if actual != expected {
                first.get_or_insert((pos, actual, expected));
                wrong += 1;
                zeroed += usize::from(actual == 0);
            }
        }
        offset += n;
    }
    eprintln!(
        "disk-full: first differing (offset, actual, expected)={first:?}, mismatching bytes={wrong}, zero mismatches={zeroed}, compared={offset}"
    );
}

#[test]
#[ignore]
fn mount_ops_unmount() {
    let server = Server::new(false);
    let mut worker = Worker::mount(&server, true);
    let dir = worker.path.join("directory");
    fs::create_dir(&dir).unwrap();
    server.assert_directory("directory");
    let a = dir.join("a");
    let b = dir.join("b");
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o644);
    }
    let mut file = options.open(&a).unwrap();
    assert_eq!(
        options.open(&a).unwrap_err().kind(),
        std::io::ErrorKind::AlreadyExists
    );
    file.write_all(b"hello").unwrap();
    file.sync_all().unwrap();
    drop(file);
    server.assert_contents("directory/a", b"hello");
    #[cfg(target_os = "macos")]
    assert_eq!(
        server.ssh(&format!("stat -f %Lp {}", server.quoted("directory/a"))),
        b"644\n"
    );
    fs::write(&b, b"old").unwrap();
    server.assert_contents("directory/b", b"old");
    fs::rename(&a, &b).unwrap();
    server.assert_absent("directory/a");
    server.assert_contents("directory/b", b"hello");
    fs::remove_file(&b).unwrap();
    server.assert_absent("directory/b");
    fs::remove_dir(&dir).unwrap();
    server.assert_absent("directory");
    worker.unmount();
    #[cfg(target_os = "macos")]
    assert_eq!(
        fs::read(worker.path.join(".DS_Store")).unwrap(),
        b"metadata"
    );
}

#[cfg(target_os = "macos")]
#[test]
#[ignore]
fn readdir_amid_unlinks() {
    use std::collections::BTreeSet;
    let server = Server::new(false);
    let dir = server.path("many");
    fs::create_dir(&dir).unwrap();
    let expected: BTreeSet<_> = (0..2000).map(|n| format!("file-{n:04}")).collect();
    for name in &expected {
        File::create(dir.join(name)).unwrap();
    }
    let mut worker = Worker::mount(&server, false);
    let mut seen = BTreeSet::new();
    for entry in fs::read_dir(worker.path.join("many")).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        assert!(seen.insert(name), "READDIR repeated a name after unlink");
        fs::remove_file(entry.path()).unwrap();
    }
    assert_eq!(seen, expected, "READDIR omitted entries after unlink");
    assert_eq!(server.ssh(&format!("ls -A {}", server.quoted("many"))), b"");
    worker.unmount();
}

#[cfg(target_os = "macos")]
#[test]
#[ignore]
fn finder_style_copy_with_hidden_metadata() {
    let server = Server::new(false);
    let local = tempfile::tempdir().unwrap();
    let f = local.path().join("f");
    fs::write(&f, b"payload").unwrap();
    let xattr = Process::new("xattr")
        .args(["-w", "com.example.k", "v"])
        .arg(&f)
        .status()
        .unwrap();
    assert!(xattr.success());
    let mut worker = Worker::mount_with(&server, false, true);
    let cp = Process::new("cp")
        .arg(&f)
        .arg(worker.path.join("f"))
        .output()
        .unwrap();
    assert!(
        cp.status.success(),
        "cp: {}",
        String::from_utf8_lossy(&cp.stderr)
    );
    server.assert_contents("f", b"payload");
    server.assert_absent("._f");
    let read = Process::new("xattr")
        .args(["-p", "com.example.k"])
        .arg(worker.path.join("f"))
        .output()
        .unwrap();
    assert!(
        read.status.success(),
        "xattr -p: {}",
        String::from_utf8_lossy(&read.stderr)
    );
    assert_eq!(read.stdout, b"v\n");
    let mv = Process::new("mv")
        .arg(worker.path.join("f"))
        .arg(worker.path.join("g"))
        .output()
        .unwrap();
    assert!(
        mv.status.success(),
        "mv: {}",
        String::from_utf8_lossy(&mv.stderr)
    );
    server.assert_contents("g", b"payload");
    server.assert_absent("._g");
    // The server root is local: create the hidden leftovers behind the mount's back.
    fs::create_dir(server.path("d")).unwrap();
    for name in ["._g", ".DS_Store", "g"] {
        fs::write(server.path("d").join(name), b"x").unwrap();
    }
    let rm = Process::new("rm")
        .arg("-r")
        .arg(worker.path.join("d"))
        .output()
        .unwrap();
    assert!(
        rm.status.success(),
        "rm -r: {}",
        String::from_utf8_lossy(&rm.stderr)
    );
    server.assert_absent("d");
    worker.unmount();
}

fn git(args: &[&str], cwd: &Path) -> Vec<u8> {
    let output = Process::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

#[test]
#[ignore]
fn git_clone_and_status() {
    let server = Server::new(false);
    let source = tempfile::tempdir().unwrap();
    git(&["init", "--initial-branch=main"], source.path());
    // A deterministic fixture commit without changing the user's Git identity/configuration.
    let mut import = Process::new("git")
        .arg("fast-import")
        .current_dir(source.path())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = import.stdin.take().unwrap();
    writeln!(input, "blob\nmark :1\ndata 6\nhello\n\ncommit refs/heads/main\ncommitter Fixture <fixture@example.invalid> 1 +0000\ndata 7\nfixture").unwrap();
    for n in 0..2000 {
        writeln!(input, "M 100644 :1 file-{n:04}").unwrap();
    }
    writeln!(input, "\ndone").unwrap();
    drop(input);
    assert!(import.wait().unwrap().success());
    let mut worker = Worker::mount(&server, false);
    git(
        &[
            "clone",
            "--no-local",
            "--config",
            "core.autocrlf=false",
            source.path().to_str().unwrap(),
            "clone",
        ],
        &worker.path,
    );
    assert!(git(&["status", "--porcelain"], &worker.path.join("clone")).is_empty());
    worker.unmount();
    server.assert_contents("clone/file-0000", b"hello\n");
    server.assert_contents("clone/file-1999", b"hello\n");
}

/// A server-side change shows through the mount within `CACHE_TTL + KERNEL_ATTR_TTL`, even
/// when the kernel first asks for the attribute near the end of its `RemoteFs` life (spec §3).
#[test]
#[ignore]
fn remote_change_visible_within_bound() {
    use engine::config::{CACHE_TTL, KERNEL_ATTR_TTL};
    let server = Server::new(false);
    // Written before mounting, so that no root listing cached at mount time can miss it.
    fs::write(server.path("f"), b"1234").unwrap();
    let mut worker = Worker::mount(&server, false);
    let f = worker.path.join("f");
    // The listing caches `f`'s attributes in RemoteFs without a stat through the kernel.
    assert!(
        fs::read_dir(&worker.path)
            .unwrap()
            .any(|e| e.unwrap().file_name() == "f")
    );
    let listed = Instant::now();
    fs::write(server.path("f"), b"12345678").unwrap();
    // The first access through the kernel gets RemoteFs's attribute 2 s before it expires.
    std::thread::sleep(CACHE_TTL - Duration::from_secs(2));
    let file = File::open(&f).unwrap();
    assert_eq!(
        file.metadata().unwrap().len(),
        4,
        "the worst case needs the stale attribute"
    );
    // On the open handle: reopening the path would bypass WinFsp's FileInfo cache.
    let bound = CACHE_TTL + KERNEL_ATTR_TTL + Duration::from_secs(3);
    loop {
        let len = file.metadata().unwrap().len();
        let seen = listed.elapsed();
        assert!(
            seen <= bound,
            "server-side change still hidden {seen:?} after the listing"
        );
        if len == 8 {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    drop(file);
    worker.unmount();
}

#[test]
#[ignore]
fn copy_1gib_matches_hash() {
    let server = Server::new(false);
    let source = tempfile::tempdir().unwrap();
    let path = source.path().join("source");
    let mut file = File::create(&path).unwrap();
    let mut block = vec![0; 1024 * 1024];
    for (i, byte) in block.iter_mut().enumerate() {
        *byte = (i % 251) as u8;
    }
    for i in 0..1024u32 {
        block[..4].copy_from_slice(&i.to_le_bytes());
        file.write_all(&block).unwrap();
    }
    drop(file);
    let expected = hash_reader(File::open(&path).unwrap());
    let mut worker = Worker::mount(&server, false);
    assert_eq!(
        fs::copy(&path, worker.path.join("copy")).unwrap(),
        1024 * 1024 * 1024
    );
    OpenOptions::new()
        .write(true)
        .open(worker.path.join("copy"))
        .unwrap()
        .sync_all()
        .unwrap();
    worker.unmount();
    assert_eq!(server.hash("copy", None), expected);
}

#[test]
#[ignore]
fn disk_full_reports_error_to_app() {
    eprintln!("disk-full: default mount");
    check_disk_full(OpenOptions::new(), cfg!(windows));
}

#[cfg(target_os = "macos")]
#[test]
#[ignore]
fn disk_full_synchronous_writes_match_server() {
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = OpenOptions::new();
    options.custom_flags(libc::O_SYNC);
    eprintln!("disk-full: O_SYNC file on default mount");
    check_disk_full(options, true);
}

fn check_disk_full(mut options: OpenOptions, strict_ack: bool) {
    let server = Server::new(true);
    let mut worker = Worker::mount(&server, false);
    worker.errors.clear();
    let mut file = options
        .write(true)
        .create(true)
        .truncate(true)
        .open(worker.path.join("fill"))
        .unwrap();
    let mut block = vec![0; 128 * 1024];
    let mut acknowledged = 0;
    let mut hash = Sha256::new();
    let mut write_error = None;
    let mut synced_len = 0;
    let mut synced_hash = Sha256::new();
    let mut batch_sync_error = None;
    // Bound the write even on a misconfigured fixture. A 64 MiB volume cannot fit 128 MiB.
    'fill: for n in 0..1024u32 {
        for (i, byte) in block.iter_mut().enumerate() {
            *byte = ((i as u32 + n) % 251) as u8;
        }
        let mut remaining = block.as_slice();
        while !remaining.is_empty() {
            match file.write(remaining) {
                Ok(0) => panic!("nonempty write returned zero bytes before disk-full error"),
                Ok(n) => {
                    acknowledged += n as u64;
                    hash.update(&remaining[..n]);
                    remaining = &remaining[n..];
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    write_error = Some(e);
                    break 'fill;
                }
            }
        }
        // On the default XNU NFS mount, successful write() can mean kernel-buffered data.
        // Establish a durable prefix in 8 MiB batches before the first writeback error.
        if !strict_ack && (n + 1).is_multiple_of(64) {
            match file.sync_all() {
                Ok(()) => {
                    synced_len = acknowledged;
                    synced_hash = hash.clone();
                }
                Err(e) => {
                    batch_sync_error = Some(e);
                    break 'fill;
                }
            }
        }
    }
    let sync = file.sync_all();
    #[cfg(target_os = "macos")]
    let close = {
        use std::os::fd::IntoRawFd;
        // SAFETY: ownership of this descriptor was transferred out of File; close it once.
        let result = unsafe { libc::close(file.into_raw_fd()) };
        if result == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    };
    #[cfg(windows)]
    drop(file);
    eprintln!(
        "disk-full: acknowledged={acknowledged}, explicitly synced prefix={synced_len}, write={write_error:?}, batch sync={batch_sync_error:?}, final sync={sync:?}"
    );
    #[cfg(target_os = "macos")]
    eprintln!("disk-full: close={close:?}");
    {
        // Give the worker's asynchronous write-error subscription time to deliver its
        // event before sending Unmount, which would otherwise race that subscription.
        let deadline = Instant::now() + Duration::from_secs(10);
        while !worker.errors.iter().any(|msg| is_fill_error(msg)) {
            match worker
                .events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(Event::Log {
                    level: LogLevel::Error,
                    msg,
                }) => {
                    eprintln!("worker write error: {msg}");
                    worker.errors.push(msg);
                }
                Ok(Event::Log { .. }) => {}
                Ok(Event::WriteFailed { path, .. }) => worker.write_failures.push(path),
                Ok(event) => panic!("unexpected event after the disk-full write: {event:?}"),
                Err(_) => break,
            }
        }
    }
    worker.unmount();
    let remote_len = server.len("fill");
    eprintln!("disk-full: server stored {remote_len} bytes");
    assert!(acknowledged > 0, "no writes succeeded before volume filled");
    let compared = remote_len.min(acknowledged);
    let actual = server.hash("fill", Some(compared));
    let expected = hash_hex(hash);
    if remote_len < acknowledged || actual != expected {
        eprintln!(
            "disk-full: SHA-256 of {compared} remote bytes={actual}, expected for {acknowledged} POSIX-acknowledged bytes={expected}"
        );
        server.diagnose_fill(compared, block.len());
    }
    if strict_ack {
        // WinFsp's immediate WriteFile result and macOS O_SYNC acknowledgments are strict.
        assert!(remote_len >= acknowledged, "server lost acknowledged bytes");
        assert_eq!(actual, expected, "server lost acknowledged bytes");
    } else {
        // A later EIO may refer to previous buffered writes, but not to a successful fsync.
        assert!(synced_len > 0, "no sync succeeded before volume filled");
        assert!(remote_len >= synced_len, "server lost synced bytes");
        assert_eq!(
            server.hash("fill", Some(synced_len)),
            hash_hex(synced_hash),
            "server lost synced bytes"
        );
    }
    assert!(
        worker.errors.iter().any(|msg| is_fill_error(msg)),
        "worker did not emit a remote write failure for fill: {:?}",
        worker.errors
    );
    assert!(
        worker.write_failures.iter().any(|path| path == "fill"),
        "worker did not emit WriteFailed for fill: {:?}",
        worker.write_failures
    );
    #[cfg(target_os = "macos")]
    assert!(
        write_error.is_some() || batch_sync_error.is_some() || sync.is_err() || close.is_err(),
        "no disk-full error reached the application"
    );
    #[cfg(windows)]
    assert!(
        write_error.as_ref().and_then(std::io::Error::raw_os_error) == Some(1117),
        "WriteFile did not report ERROR_IO_DEVICE: {write_error:?}"
    );
}

fn is_fill_error(msg: &str) -> bool {
    msg.contains("remote write failed") && msg.contains("path=fill")
}

#[test]
#[ignore]
fn stdin_eof_unmounts() {
    let server = Server::new(false);
    let mut worker = Worker::mount(&server, false);
    drop(worker.child.stdin.take());
    worker.finish();
}

#[cfg(target_os = "macos")]
#[tokio::test]
#[ignore]
async fn killed_worker_is_cleaned_up() {
    let server = Server::new(false);
    let mut worker = Worker::mount(&server, false);
    assert!(worker.is_mounted());
    worker.child.kill().unwrap();
    assert!(!worker.child.wait().unwrap().success());
    assert!(
        worker.is_mounted(),
        "expected a dead NFS mount after SIGKILL"
    );
    assert!(cleanup_orphan(&worker.path).await.unwrap());
    worker.assert_unmounted();
}

#[cfg(windows)]
#[test]
#[ignore]
fn killed_worker_is_cleaned_up() {
    let server = Server::new(false);
    let mut worker = Worker::mount(&server, false);
    worker.child.kill().unwrap();
    assert!(!worker.child.wait().unwrap().success());
    worker.assert_unmounted();
}
