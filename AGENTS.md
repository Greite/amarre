# amarre

Rust desktop app that mounts remote SSH/SFTP folders as local volumes: embedded NFSv3 and `mount_nfs` on macOS, WinFsp on Windows. User-facing docs are in README.md; this file only covers what a contributor needs beyond it. Review priorities are in WATCHDOG.md.

Status: engine and headless worker shipped (plan 1). The GPUI app (plan 2) is implemented, pending manual gate 2 on macOS and Windows. Plan 3 covers performance and packaging.

## Commands

```bash
cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace   # CI Linux job; needs Docker
cargo test -p engine --lib fs::cache            # unit tests of one module
cargo test -p engine --test remote_fs_io        # one integration file (OpenSSH in Docker)
cargo test -p engine --test macos_mount         # real NFS mount, macOS only
cargo test -p engine --test winfsp_mount -- --include-ignored   # real WinFsp mount, Windows with WinFsp and a local sshd
AMARRE_TEST_SSH=<user>@127.0.0.1:22 AMARRE_TEST_SSH_KEY=<key> AMARRE_TEST_SMALL_VOLUME=<disposable 64 MiB image> \
  cargo test -p amarre --test e2e_mount -- --include-ignored --test-threads=1 --nocapture   # macOS/Windows E2E
cargo run -p amarre                             # GPUI app (macOS/Windows)
bash scripts/macos-dev-bundle.sh && open target/debug/Amarre.app   # macOS development bundle
```

## Layout

- `crates/engine`: the library, no UI.
  - `ssh/`: `russh` connection, authentication, `known_hosts`, `~/.ssh/config` import, prompts.
  - `fs/`: `RemoteFs` and its parts (`inodes`, `cache`, `handles`, `readahead`, `io`).
  - `nfs.rs` (`cfg(unix)`): `nfs3_server` adapter.
  - `mount/macos.rs`: `mount_nfs`, unmount, orphan cleanup.
  - `mount/winfsp/` (`cfg(windows)`): WinFsp adapter.
  - `worker/`: JSON-lines protocol (`protocol.rs`) and the subprocess loop (`run.rs`).
  - `config.rs`: every tuning constant (TTLs, keepalive, windows, `mount_nfs` options).
- `crates/winfsp-ffi`: hand-written FFI bindings to WinFsp 2.1, loads `winfsp-x64.dll` at runtime.
- `crates/app`: the `amarre` binary, running the desktop app by default and the headless worker with `--mount <id>` or `--test <id>`.
  - `src/ui/`: GPUI window, tray, forms, dialogs, settings and notifications.
  - `src/`: profiles, supervisor, secrets, validation and SSH config import.
  - `locales/`: English and French UI strings.
  - `assets/notices/`: third-party licence notices.
- `crates/engine/tests/fixtures/sshd`: OpenSSH bench (Alpine) for the integration tests. Its keys are public and for tests only.
- `scripts/macos-dev-bundle.sh`: ad hoc signed macOS development bundle for system notifications and login testing.
- `ci/`: sshd setup on the macOS and Windows runners.
- `docs/spikes.md`: spike measurements and real-run results, engine limitations included.
- `docs/ui-checklist.md`: manual UI checks on macOS and Windows.
- `docs/superpowers/`: the design spec (authoritative, kept true) and historical implementation plans. Both, like `docs/spikes.md`, are in French.

## Conventions

- The spec `docs/superpowers/specs/2026-12-01-amarre-design.md` is authoritative. A behaviour change updates it in the same commit; a measured fact goes in `docs/spikes.md`, with its CI run.
- Code, comments, identifiers, README, AGENTS and WATCHDOG in English; the design docs under `docs/` stay in French.
- Every tuning constant lives in `engine::config`, never as a literal elsewhere.
- Every `ErrorKind` has its NFS3 status, `NTSTATUS` and i18n key, through exhaustive `match`es (no `_`).
- A known, accepted ceiling gets a `ponytail:` comment naming the limit and the upgrade path.
- Integration tests run against a real OpenSSH, never a mocked SFTP. A test that needs the environment is `#[ignore]` and panics with a clear message when its variables are missing: never a silent skip.
- Permissive dependencies only, with MPL-2.0 accepted for unmodified files. No GPL/LGPL/AGPL outside a permissive `OR` branch: the `winfsp`/`winfsp-sys` crates are excluded, hence `winfsp-ffi`.
- Public repo: no person name, hostname, private address or personal context in files or commit messages.
- Git: `main` is the only permanent branch, linear history; `feature/*` or `fix/*` branches rebased then merged with `--ff-only`. Every commit builds. Conventional commits in English, no attribution trailer. Annotated CalVer tags.

## Gotchas

- Toolchain: the root pins 1.100 (GPUI needs ≥ 1.100, for `str::trim_prefix`).
- Without Docker, the engine integration tests panic at `docker build`. Docker is not available on the macOS and Windows runners: CI runs `--lib`, the real mounts and the E2E against the local sshd there.
- The E2E write until `AMARRE_TEST_SMALL_VOLUME` is full. It must point to a disposable disk image (`hdiutil` or VHD), never a real disk. They run with `--test-threads=1`.
- `mount_nfs`: `locallocks` alone. Adding `nolocks`, in any order, makes every lock fail with `ENOTSUP`.
- The `generation` given to `bind_with_generation` is both the write verifier and the file-handle prefix. It stays constant for the whole worker lifetime: changing it on reconnect would make every handle `STALE`. Lost writes are covered by the continuity rule (spec §3).
- `nfs3_server` 0.11.1 does not pass the mode requested by `MKDIR`, and its logs go to the worker log file, not to `Log` events.
- The macOS NFS client buffers writes: on a full disk the error reaches a later call and the accepted prefix can be incomplete. Only `O_SYNC` writes and successful `fsync`s guarantee the content on the server.
- Win32-OpenSSH (banner `SSH-2.0-OpenSSH_for_Windows_`) refuses to share handles between reading and writing: `RemoteFs` serializes I/O and drains conflicting handles on that backend only. The Unix path must not pay for it.
- WinFsp: synchronous callbacks on the 16 dispatcher threads, `Handle::block_on` into tokio. No panic may cross the FFI. `#[repr(C)]` layouts are checked at compile time: a field added without its check breaks silently.
- `russh` is built with `ring` instead of `aws-lc-rs`, to avoid cmake and nasm on Windows.
- Lock tests must call the real `flock(2)`/`fcntl(2)` (`/usr/bin/perl`, Python): some agent shells ship a built-in `perl` whose `flock` does nothing.
- `amarre` exits through `std::process::exit`: tokio's stdin does a blocking read that cannot be cancelled, and the exit must not wait for the supervisor.
