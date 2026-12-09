//! Spec §1 benchmark: `git status`, sequential read and `stat` latency against an sshd behind
//! `tc netem`. Run with `cargo test --release -p amarre --test bench -- --ignored --nocapture`.
#![cfg(any(target_os = "macos", windows))]

use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;
use std::process::Command as Process;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use engine::profile::{Auth, MountTarget, Profile};
#[cfg(windows)]
use tempfile::TempDir;
use tempfile::TempPath;
use uuid::Uuid;

#[cfg(windows)]
use engine::mount::winfsp::{check_drive_free, first_free_drive_letter};

mod support;
use support::Worker;

const NETEM_DELAY: Duration = Duration::from_millis(20);
const GIT_STATUS_MAX: Duration = Duration::from_secs(2);
const READ_MIN_RATIO: f64 = 0.8;
const STAT_MAX_RTT_FACTOR: f64 = 1.5;
const RUNS: usize = 3;
const BIG_LEN: u64 = 1 << 30;
const STAT_EVERY: Duration = Duration::from_millis(100);
/// `stat/f0..f99`, each touched once: 10 for the idle reference, 30 per copy run.
const STAT_IDLE: usize = 10;
const STAT_PER_RUN: usize = 30;
const SETUP: &str = "set -e; rm -rf bench; mkdir -p bench/stat bench/repo; cd bench
for i in $(seq 0 99); do echo $i > stat/f$i; done
head -c 1073741824 /dev/urandom > big
cd repo; git init -q
for d in $(seq 0 99); do mkdir d$d; for f in $(seq 0 99); do echo $d $f > d$d/f$f; done; done
git add -A
GIT_AUTHOR_NAME=bench GIT_AUTHOR_EMAIL=bench@example.invalid \
GIT_COMMITTER_NAME=bench GIT_COMMITTER_EMAIL=bench@example.invalid git commit -qm bench";
#[cfg(windows)]
const NULL: &str = "NUL";
#[cfg(not(windows))]
const NULL: &str = "/dev/null";

struct Server {
    host: String,
    port: u16,
    rtt: Duration,
    key: TempPath,
    container: Option<String>,
}

impl Server {
    fn start() -> Self {
        let key = private_key();
        if let Ok(address) = std::env::var("AMARRE_BENCH_SSH") {
            let rtt = std::env::var("AMARRE_BENCH_RTT_MS")
                .expect("AMARRE_BENCH_SSH needs AMARRE_BENCH_RTT_MS (20 + client-host ping)");
            let (host, port) = address
                .rsplit_once(':')
                .expect("AMARRE_BENCH_SSH=host:port");
            return Self {
                host: host.into(),
                port: port.parse().unwrap_or_else(|e| {
                    panic!("AMARRE_BENCH_SSH: expected host:port with a numeric port: {e}")
                }),
                rtt: Duration::from_millis(rtt.parse().unwrap_or_else(|e| {
                    panic!("AMARRE_BENCH_RTT_MS: expected an integer in milliseconds: {e}")
                })),
                key,
                container: None,
            };
        }
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/tests/fixtures/sshd");
        let bench = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench");
        docker(&[
            "build",
            "-q",
            "-t",
            "amarre-test-sshd",
            fixture.to_str().unwrap(),
        ]);
        docker(&[
            "build",
            "-q",
            "-t",
            "amarre-bench-sshd",
            "-f",
            bench.join("Dockerfile").to_str().unwrap(),
            bench.to_str().unwrap(),
        ]);
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let delay = format!("{}ms", NETEM_DELAY.as_millis());
        // Loopback only: the fixture ships public private keys and a cleartext password.
        let id = docker(&[
            "run",
            "-d",
            "--cap-add",
            "NET_ADMIN",
            "-p",
            &format!("127.0.0.1:{port}:22"),
            "amarre-bench-sshd",
            "sh",
            "-c",
            &format!(
                "tc qdisc add dev eth0 root netem delay {delay} && exec /usr/sbin/sshd -D -e -h /etc/ssh/ssh_host_ed25519_key"
            ),
        ]);
        let server = Self {
            host: "127.0.0.1".into(),
            port,
            rtt: NETEM_DELAY,
            key,
            container: Some(id.trim().into()),
        };
        server.wait_banner();
        let qdisc = docker(&[
            "exec",
            server.container.as_deref().unwrap(),
            "tc",
            "qdisc",
            "show",
            "dev",
            "eth0",
        ]);
        assert!(
            qdisc.contains(&format!("delay {delay}")),
            "netem missing: {qdisc}"
        );
        server
    }

    /// Docker's port proxy accepts connections before sshd listens.
    fn wait_banner(&self) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            if let Ok(mut s) = TcpStream::connect((self.host.as_str(), self.port)) {
                s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut buf = [0u8; 7];
                if s.read_exact(&mut buf).is_ok() && &buf == b"SSH-2.0" {
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("sshd on port {} never sent its banner", self.port);
    }

    fn ssh(&self, command: &str) {
        let output = Process::new("ssh")
            .arg("-i")
            .arg(&self.key)
            .args(["-p", &self.port.to_string()])
            .args(self.no_host_check())
            .arg(format!("test@{}", self.host))
            .arg(command)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "ssh: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn no_host_check(&self) -> [String; 5] {
        [
            "-o".into(),
            "StrictHostKeyChecking=no".into(),
            "-o".into(),
            format!("UserKnownHostsFile={NULL}"),
            "-oBatchMode=yes".into(),
        ]
    }

    fn scp_big(&self) -> Duration {
        let start = Instant::now();
        let output = Process::new("scp")
            .args(["-P", &self.port.to_string(), "-i"])
            .arg(&self.key)
            .args(self.no_host_check())
            .arg(format!("test@{}:/home/test/bench/big", self.host))
            .arg(NULL)
            .output()
            .unwrap();
        let elapsed = start.elapsed();
        assert!(
            output.status.success(),
            "scp: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        elapsed
    }

    fn mount(&self) -> Worker {
        #[cfg(target_os = "macos")]
        let (home, path, target) = {
            let home = tempfile::tempdir().unwrap();
            let path = home.path().canonicalize().unwrap().join("Mount");
            fs::create_dir(&path).unwrap();
            (Some(home), path.clone(), MountTarget::Path(path))
        };
        #[cfg(windows)]
        let (home, path, target) = {
            let letter =
                first_free_drive_letter(|c| check_drive_free(c).is_err()).expect("free drive");
            (
                None::<TempDir>,
                PathBuf::from(format!("{letter}:\\")),
                MountTarget::Drive(letter),
            )
        };
        let profile = Profile {
            id: Uuid::new_v4(),
            name: "bench".into(),
            host: self.host.clone(),
            port: self.port,
            user: "test".into(),
            remote_path: "/home/test/bench".into(),
            mount_point: target,
            auth: Auth::Key {
                path: self.key.to_path_buf(),
            },
            auto_mount: false,
            hide_macos_metadata: false,
        };
        Worker::start(profile, None, path, home)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(id) = &self.container {
            let _ = Process::new("docker").args(["rm", "-f", id]).output();
        }
    }
}

fn docker(args: &[&str]) -> String {
    let output = Process::new("docker").args(args).output().unwrap();
    assert!(
        output.status.success(),
        "docker {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Copy of the fixture key that only the current user can read, as ssh demands.
fn private_key() -> TempPath {
    let file = tempfile::NamedTempFile::new().unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/tests/fixtures/sshd/id_ed25519");
    // A CRLF checkout (git autocrlf on Windows) breaks ssh key parsing.
    let key = fs::read_to_string(fixture).unwrap().replace("\r\n", "\n");
    fs::write(file.path(), key).unwrap();
    #[cfg(windows)]
    {
        let user = std::env::var("USERNAME").unwrap();
        let status = Process::new("icacls")
            .arg(file.path())
            .args(["/inheritance:r", "/grant:r", &format!("{user}:F")])
            .output()
            .unwrap()
            .status;
        assert!(status.success(), "icacls on the key copy");
    }
    file.into_temp_path()
}

fn git_status(repo: &Path) -> Duration {
    let start = Instant::now();
    let output = Process::new("git")
        .args(["-c", "safe.directory=*", "status", "--porcelain"])
        .current_dir(repo)
        .output()
        .unwrap();
    let elapsed = start.elapsed();
    assert!(
        output.status.success() && output.stdout.is_empty(),
        "git status: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    elapsed
}

fn read_big(server: &Server) -> Duration {
    let mut worker = server.mount();
    let file = File::open(worker.path.join("big")).unwrap();
    let start = Instant::now();
    let n = io::copy(
        &mut BufReader::with_capacity(1 << 20, file),
        &mut io::sink(),
    )
    .unwrap();
    let elapsed = start.elapsed();
    assert_eq!(n, BIG_LEN);
    worker.unmount();
    elapsed
}

fn stat_series(
    mount: &Path,
    names: impl Iterator<Item = usize>,
    busy: &AtomicBool,
) -> Vec<Duration> {
    let mut samples = Vec::new();
    for i in names {
        if !busy.load(Ordering::Relaxed) {
            break;
        }
        let start = Instant::now();
        fs::metadata(mount.join(format!("stat/f{i}"))).unwrap();
        samples.push(start.elapsed());
        std::thread::sleep(STAT_EVERY.saturating_sub(start.elapsed()));
    }
    samples
}

/// One `stat` series while `big` is copied to a local file, on a fresh mount.
fn stat_during_copy(server: &Server, names: std::ops::Range<usize>) -> Vec<Duration> {
    let mut worker = server.mount();
    let local = tempfile::NamedTempFile::new().unwrap();
    let busy = AtomicBool::new(true);
    let samples = std::thread::scope(|s| {
        let copy = s.spawn(|| {
            let n = fs::copy(worker.path.join("big"), local.path());
            busy.store(false, Ordering::Relaxed);
            n
        });
        // Let the copy reach steady state before sampling.
        std::thread::sleep(Duration::from_secs(1));
        let samples = stat_series(&worker.path, names, &busy);
        assert_eq!(copy.join().unwrap().unwrap(), BIG_LEN);
        samples
    });
    assert!(!samples.is_empty(), "copy ended before the first stat");
    worker.unmount();
    samples
}

fn median(mut values: Vec<Duration>) -> Duration {
    values.sort();
    values[values.len() / 2]
}

fn percentile(values: &[Duration], p: usize) -> Duration {
    let mut values = values.to_vec();
    values.sort();
    values[(values.len() * p).div_ceil(100).saturating_sub(1)]
}

fn ms(d: Duration) -> String {
    format!("{:.1} ms", d.as_secs_f64() * 1e3)
}

fn mib_s(d: Duration) -> f64 {
    BIG_LEN as f64 / (1 << 20) as f64 / d.as_secs_f64()
}

#[test]
#[ignore]
fn bench() {
    let server = Server::start();
    server.ssh(SETUP);
    let mut rows = Vec::new();
    let mut ok = true;
    let mut row = |name: &str, value: String, threshold: String, pass: Option<bool>| {
        let verdict = match pass {
            Some(true) => "OK",
            Some(false) => "KO",
            None => "-",
        };
        ok &= pass != Some(false);
        rows.push(format!("| {name} | {value} | {threshold} | {verdict} |"));
    };

    let mut worker = server.mount();
    let repo = worker.path.join("repo");
    // Cold, then one untimed warm run: the cold one takes minutes, longer than the metadata
    // TTL, so the first warm run would refetch what has expired since.
    git_status(&repo);
    git_status(&repo);
    let status = median((0..RUNS).map(|_| git_status(&repo)).collect());
    worker.unmount();
    row(
        "git status (warm, 10,000 files)",
        ms(status),
        format!("< {}", ms(GIT_STATUS_MAX)),
        Some(status < GIT_STATUS_MAX),
    );

    let scp = mib_s(median((0..RUNS).map(|_| server.scp_big()).collect()));
    let read = mib_s(median((0..RUNS).map(|_| read_big(&server)).collect()));
    row("scp of big", format!("{scp:.1} MiB/s"), "-".into(), None);
    row(
        "sequential read of big",
        format!("{read:.1} MiB/s ({:.2} × scp)", read / scp),
        format!("≥ {READ_MIN_RATIO} × scp"),
        Some(read >= READ_MIN_RATIO * scp),
    );

    let mut idle_worker = server.mount();
    let idle = stat_series(&idle_worker.path, 0..STAT_IDLE, &AtomicBool::new(true));
    idle_worker.unmount();
    let runs: Vec<_> = (0..RUNS)
        .map(|r| {
            let first = STAT_IDLE + r * STAT_PER_RUN;
            stat_during_copy(&server, first..first + STAT_PER_RUN)
        })
        .collect();
    let all: Vec<_> = runs.concat();
    let stat = median(runs.into_iter().map(median).collect());
    let max_stat = server.rtt.mul_f64(STAT_MAX_RTT_FACTOR);
    row(
        "stat, idle (reference)",
        format!(
            "median {}, p95 {}, max {}",
            ms(median(idle.clone())),
            ms(percentile(&idle, 95)),
            ms(*idle.iter().max().unwrap())
        ),
        "-".into(),
        None,
    );
    row(
        "stat during a copy of big",
        format!(
            "median {}, p95 {}, max {}",
            ms(stat),
            ms(percentile(&all, 95)),
            ms(*all.iter().max().unwrap())
        ),
        format!("median < {} ({STAT_MAX_RTT_FACTOR} × RTT)", ms(max_stat)),
        Some(stat < max_stat),
    );

    println!("\nRTT {}\n", ms(server.rtt));
    println!("| Measure | Value | Threshold | Result |\n|---|---|---|---|");
    for r in &rows {
        println!("{r}");
    }
    assert!(ok, "a spec §1 threshold was missed");
}
