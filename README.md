<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo-dark.svg">
    <img src="docs/assets/logo-light.svg" alt="Amarre" width="360">
  </picture>
</p>

<p align="center">
  Mount a remote SSH/SFTP folder as a local volume on macOS and Windows.<br>
  No <code>sshfs</code> or macFUSE to install; on macOS, no kernel extension either.
</p>

<p align="center">
  <a href="https://github.com/Greite/amarre/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/Greite/amarre"></a>
  <a href="https://github.com/Greite/amarre/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/Greite/amarre/actions/workflows/ci.yml/badge.svg"></a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/window-dark.png">
    <img src="docs/assets/window-light.png" alt="The Amarre window: a list of connections, one of them mounted" width="720">
  </picture>
</p>

Amarre combines the client (like `sshfs`) and the connection manager (like `sshfs-win-manager`) in a single Rust application:

- **macOS**: a small embedded NFSv3 server, mounted with `mount_nfs` over loopback. No kernel extension, no administrator rights.
- **Windows**: [WinFsp](https://github.com/winfsp/winfsp), mounted on a drive letter or a folder.

## Installation

Download the file for your machine from the [latest release](https://github.com/Greite/amarre/releases/latest):

| Machine | File |
|---|---|
| Mac with Apple silicon | `Amarre_<version>_aarch64.dmg` |
| Mac with an Intel processor | `Amarre_<version>_x86_64.dmg` |
| Windows x64 | `amarre_<version>_x64-setup.exe` |

- **macOS 13 or later**: open the DMG, drag Amarre to Applications, then open it from Applications. The app is notarized: it opens without a Gatekeeper warning. Amarre lives in the menu bar.
- **Windows 10 or 11 x64**: run the installer. It installs Amarre for the current user, without administrator rights. Amarre needs [WinFsp](https://winfsp.dev/rel/) 2.1 or later: if it is missing, the installer offers to install WinFsp 2.2, which asks for administrator rights once. SmartScreen shows "Windows protected your PC" because the installer is not Authenticode-signed: choose **More info**, then **Run anyway**. Amarre lives in the notification area.

The server needs OpenSSH with the SFTP subsystem.

## Usage

<img src="docs/assets/menu.png" alt="The Amarre menu in the macOS menu bar" width="190" align="right">

1. Open Amarre from the menu bar (macOS) or the notification area (Windows), then choose **New Connection**.
2. Enter the host, port, user and remote folder, then the mount point: an empty or missing folder, or a drive letter on Windows. Choose how to authenticate: SSH agent, private key or password.
3. **Test** connects and checks the remote folder without mounting. **Save** keeps the connection.
4. **Mount**. The volume appears in the Finder or the File Explorer; **Open** shows it.

On the first connection to a server, Amarre shows its key fingerprint: compare it with the one your administrator gave you before choosing **Trust**. Passwords and key passphrases can be remembered in the macOS Keychain or the Windows Credential Manager, never in the settings file.

The menu mounts or unmounts a connection in one click, and **Unmount All** releases every volume. In the window, Enter does the same on the selected connection.

Hosts from `~/.ssh/config` can be imported from the empty screen or from **Settings › Connections**. Each connection can also be mounted at launch and, on macOS, hide the `._*` and `.DS_Store` files the Finder would write to the server. **Settings** also holds launch at login, language (English or French), theme and the logs folder.

Profiles and settings live in `config.toml`:

| Platform | Configuration | Logs |
|---|---|---|
| macOS | `~/Library/Application Support/amarre/config.toml` | `~/Library/Application Support/amarre/logs` |
| Windows | `%APPDATA%\amarre\config.toml` | `%APPDATA%\amarre\logs` |

## Features

- SSH connection through the agent, a private key (with passphrase) or a password; host keys checked against `~/.ssh/known_hosts`.
- Read and write, create, rename, delete, symbolic links.
- Metadata caches (60 s: a change made on the server shows within 65 s), sequential read-ahead up to 8 MiB, several SFTP channels in parallel.
- Automatic reconnection after a network drop or sleep, without unmounting.
- Read-only mount when the server cannot make writes durable (no `fsync@openssh.com`).
- Tested in CI against OpenSSH on macOS and Windows: 1 GiB copy, `git clone` of 2,000 files, full remote disk.
- Automatic updates of released builds (see [Updates](#updates)).

## Performance

Measured against OpenSSH with 20 ms of added latency (`tc netem`), median of three passes. On macOS the server ran in a local Docker container; on Windows, on a Raspberry Pi 4 on the wired LAN. `git status` runs on a warm repository of 10,000 files; the read is a 1 GiB sequential copy, compared with `scp` on the same link.

| | macOS (Apple M3 Pro) | Windows 11 (virtual machine) | Target |
|---|---|---|---|
| `git status`, warm, 10,000 files | 0.75 s | 1.6 s | < 2 s |
| Sequential read, relative to `scp` | 1.4 × | 0.83 × | ≥ 0.8 × |
| `stat` during the copy, median | 29 ms | 31 ms | < 1.5 × RTT |

The bench is `crates/app/tests/bench.rs`; the method, the full results and the tuning that led to them are in [`docs/spikes.md`](docs/spikes.md) (in French).

## Updates

Released builds check for a new version one minute after launch, then after each day of use (time asleep does not count): one HTTPS request to GitHub. **Check for Updates…**, in the Amarre menu on macOS, and **Check Now** in Settings › Support, checks right away and says when Amarre is up to date. A new version appears in the menu bar/tray menu; installing it asks first, downloads and verifies the signed package, unmounts every volume, then installs and restarts Amarre. On Windows the update runs the installer in passive mode: a progress bar, no administrator prompt, and the shortcuts you removed stay removed. Builds without the `updater` feature, such as `cargo run -p amarre`, never check and show no Check for Updates…, nor does a macOS app run from a read-only volume, such as the disk image.

## Known limitations

- **Buffered writes on macOS.** The macOS NFS client can accept a write before sending it. If the remote disk is full, the error reaches a later call, and part of the data already accepted can be missing. `O_SYNC` writes and successful `fsync`s do guarantee the content on the server. On Windows, the error reaches `WriteFile` immediately.
- **Shared Mac.** The NFS server listens on loopback only and serves only your UID, but NFSv3 does not strongly authenticate local processes. Do not use Amarre on a Mac shared with untrusted local accounts.
- **Permissions of new folders (macOS).** The mode requested when creating a folder is ignored: it is created as 0755 minus the remote umask. Run `chmod` afterwards if needed.
- **Non-atomic rename** on a server without `posix-rename@openssh.com`: the target is deleted before the rename.
- **After a reconnection**, the first `fsync` of a file that had unsynced writes fails once: the server may have restarted in between.
- macOS writes `._*` and `.DS_Store` files to the server, as with `sshfs`, unless "Hide macOS files" is enabled for the connection. With that option on, tools whose temporary files start with `._` cannot rename them into place: `rsync` of a file whose name starts with `_` (`.__init__.py.XXXXXX`) or an atomic save of `_name` fails.
- No Linux, no Windows arm64, no ProxyJump or two-factor authentication yet.

## Build from source

Rust is the only requirement; the version is pinned by `rust-toolchain.toml`. From the repository root:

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

### Headless worker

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

## Design

The detailed design is in [`docs/superpowers/specs/2026-12-01-amarre-design.md`](docs/superpowers/specs/2026-12-01-amarre-design.md), the measurements in [`docs/spikes.md`](docs/spikes.md) (both in French).

## Contributing

See [`CONTRIBUTING.md`](CONTRIBUTING.md) to report a bug or propose a change, [`AGENTS.md`](AGENTS.md) for commands and conventions, and [`WATCHDOG.md`](WATCHDOG.md) for review priorities.

## Licence

Amarre is licensed under either [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

The wordmark in the logo is drawn from [Inter](https://github.com/rsms/inter), and the app embeds Inter for its interface; Inter is licensed under the SIL Open Font License 1.1.

On Windows, Amarre uses WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos ([github.com/winfsp/winfsp](https://github.com/winfsp/winfsp)), licensed under GPLv3 with a FLOSS exception. Amarre loads the WinFsp DLL installed on the machine at runtime. The Windows installer includes the unmodified WinFsp 2.2 installer (`winfsp-2.2.26323.msi`); its source code is at [github.com/winfsp/winfsp/tree/v2.2](https://github.com/winfsp/winfsp/tree/v2.2).
