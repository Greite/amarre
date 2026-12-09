# Amarre

Mount a remote SSH/SFTP folder as a local volume on macOS and Windows, without installing `sshfs` or macFUSE.

Amarre combines the client (like `sshfs`) and the connection manager (like `sshfs-win-manager`) in a single Rust application:

- **macOS**: a small embedded NFSv3 server, mounted with `mount_nfs` over loopback. No kernel extension, no administrator rights.
- **Windows**: [WinFsp](https://github.com/winfsp/winfsp), mounted on a drive letter or a folder.

> **Status: first release, 2026.12.0.** macOS 13 or later (Apple silicon and Intel): a signed and notarized DMG. Windows 10 and 11 x64: a per-user installer that installs WinFsp 2.2 on the first install if it is missing. The Windows installer is not Authenticode-signed, so SmartScreen warns on first run (see [Installation](#installation)).

## What works today

- SSH connection through the agent, a private key (with passphrase) or a password; host keys checked against `~/.ssh/known_hosts`.
- Read and write, create, rename, delete, symbolic links.
- Metadata caches (60 s: a change made on the server shows within 65 s), sequential read-ahead up to 8 MiB, several SFTP channels in parallel.
- Automatic reconnection after a network drop or sleep, without unmounting.
- Read-only mount when the server cannot make writes durable (no `fsync@openssh.com`).
- Tested in CI against OpenSSH on macOS and Windows: 1 GiB copy, `git clone` of 2,000 files, full remote disk.
- Connection profiles, native credential storage, SSH config import, menu bar/tray controls, automatic mounts and launch at login.

## Requirements

- macOS 13 or later (Apple silicon or Intel), or Windows 10 or 11 x64.
- Windows: [WinFsp](https://winfsp.dev/rel/) 2.1 or later. The Windows installer installs WinFsp 2.2 when it is missing, after one administrator prompt.
- An OpenSSH server with the SFTP subsystem.
- To build: Rust (the version is pinned by `rust-toolchain.toml`).

## Installation

Download the file for your machine from the [latest release](https://github.com/Greite/amarre/releases/latest):

| Machine | File |
|---|---|
| Mac with Apple silicon | `Amarre_<version>_aarch64.dmg` |
| Mac with an Intel processor | `Amarre_<version>_x86_64.dmg` |
| Windows x64 | `amarre_<version>_x64-setup.exe` |

- **macOS**: open the DMG, drag Amarre to Applications, then open it from Applications. The app is notarized: it opens without a Gatekeeper warning. Amarre lives in the menu bar.
- **Windows**: run the installer. It installs Amarre for the current user, without administrator rights; if WinFsp is missing, it offers to install it, which asks for administrator rights once. SmartScreen shows "Windows protected your PC" because the installer is not signed: choose **More info**, then **Run anyway**. Amarre lives in the notification area.

## Try the app

From the repository root:

```bash
cargo run -p amarre
```

On macOS, use the development bundle to test system notifications and launch at login:

```bash
cargo build -p amarre
cargo packager -p amarre -f app
codesign --force --deep --sign - dist/Amarre.app
open dist/Amarre.app
```

Install the packaging tool once with `cargo install cargo-packager@0.11.8 --locked`. Quit any running instance before switching builds. See [CONTRIBUTING.md](CONTRIBUTING.md#macos-app-bundle) for details.

Profiles and settings live in `config.toml`; secrets saved by the app are stored separately in the OS credential store. The app and its workers share a logs folder, also accessible from Settings.

| Platform | Configuration | Logs |
|---|---|---|
| macOS | `~/Library/Application Support/amarre/config.toml` | `~/Library/Application Support/amarre/logs` |
| Windows | `%APPDATA%\amarre\config.toml` | `%APPDATA%\amarre\logs` |

## Try it from the command line

The same `amarre` binary can also run as a headless worker: it reads JSON commands (one per line) on stdin and writes events on stdout.

```bash
cargo build --release
./target/release/amarre --mount 0b6f3a52-8f0e-4b8e-9a51-3c2d1e0f4a7b
```

Then paste the `start` command on a single line. The profile `id` must match the argument, and the mount point must be an absolute path, missing or empty (Windows: `{"kind":"drive","value":"Z"}` for a drive letter).

```json
{"type":"start","secret":null,"profile":{"id":"0b6f3a52-8f0e-4b8e-9a51-3c2d1e0f4a7b","name":"server","host":"example.org","port":22,"user":"me","remote_path":"/srv/data","mount_point":{"kind":"path","value":"/Users/me/Mounts/server"},"auth":{"kind":"agent"},"auto_mount":false}}
```

The worker answers with events:

- `{"type":"state","state":{"mounted":{"path":"…","read_only":false}}}`: the volume is mounted.
- `{"type":"prompt","id":1,"kind":{"host_key":{…}}}`: unknown host key; answer `{"type":"prompt_reply","id":1,"answer":"accept"}` or `"reject"`.
- For a passphrase or a password: `{"type":"prompt_reply","id":1,"answer":{"secret":{"value":"…"}}}`.

To unmount, send `{"type":"unmount","force":false}` or close stdin (Ctrl-D). `--test <id>` connects and checks the remote path without mounting.

Secrets only travel through stdin, never on the command line.

## Updates

Released builds check for a new version one minute after launch, then after each day of use (time asleep does not count): one HTTPS request to GitHub. A new version appears in the menu bar/tray menu; installing it asks first, downloads and verifies the signed package, unmounts every volume, then installs and restarts Amarre. On Windows the update runs the installer in passive mode: a progress bar, no administrator prompt, and the shortcuts you removed stay removed. Builds without the `updater` feature, such as `cargo run -p amarre`, never check, nor does a macOS app run from a read-only volume, such as the disk image.

## Known limitations

- **Buffered writes on macOS.** The macOS NFS client can accept a write before sending it. If the remote disk is full, the error reaches a later call, and part of the data already accepted can be missing. `O_SYNC` writes and successful `fsync`s do guarantee the content on the server. On Windows, the error reaches `WriteFile` immediately.
- **Shared Mac.** The NFS server listens on loopback only and serves only your UID, but NFSv3 does not strongly authenticate local processes. Do not use Amarre on a Mac shared with untrusted local accounts.
- **Permissions of new folders (macOS).** The mode requested when creating a folder is ignored: it is created as 0755 minus the remote umask. Run `chmod` afterwards if needed.
- **Non-atomic rename** on a server without `posix-rename@openssh.com`: the target is deleted before the rename.
- **After a reconnection**, the first `fsync` of a file that had unsynced writes fails once: the server may have restarted in between.
- macOS writes `._*` and `.DS_Store` files to the server, as with `sshfs`, unless "Hide macOS files" is enabled for the profile. With that option on, tools whose temporary files start with `._` cannot rename them into place: `rsync` of a file whose name starts with `_` (`.__init__.py.XXXXXX`) or an atomic save of `_name` fails.
- No Linux, no Windows arm64, no ProxyJump or two-factor authentication yet.

## Roadmap

1. ~~SSH/SFTP engine, macOS and Windows mounts, write-failure tests~~
2. Application: window, menu bar, profiles, keychain, `~/.ssh/config` import, auto-mount (implemented; manual checks pending)
3. Performance: 20 ms latency bench, warm `git status` on 10,000 files under 2 s
4. Distribution: signed installers, notarization, automatic updates

The detailed design is in [`docs/superpowers/specs/2026-12-01-amarre-design.md`](docs/superpowers/specs/2026-12-01-amarre-design.md), the measurements in [`docs/spikes.md`](docs/spikes.md) (both in French).

## Contributing

See [`CONTRIBUTING.md`](CONTRIBUTING.md) to report a bug or propose a change, [`AGENTS.md`](AGENTS.md) for commands and conventions, and [`WATCHDOG.md`](WATCHDOG.md) for review priorities.

## Licence

Amarre is licensed under either [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

On Windows, Amarre uses WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos ([github.com/winfsp/winfsp](https://github.com/winfsp/winfsp)), licensed under GPLv3 with a FLOSS exception. Amarre loads the WinFsp DLL installed on the machine at runtime. The Windows installer includes the unmodified WinFsp 2.2 installer (`winfsp-2.2.26323.msi`); its source code is at [github.com/winfsp/winfsp/tree/v2.2](https://github.com/winfsp/winfsp/tree/v2.2).
