# Contributing

Thanks for your interest in Amarre. The project is pre-alpha: the engine and the command-line mount work, the graphical app is being built. Bug reports from real servers and real workloads are the most useful contribution right now.

## Reporting a bug

Open an [issue](https://github.com/Greite/amarre/issues) with:

- OS and version (macOS version, or Windows build and WinFsp version), and the Amarre commit.
- The SSH server: OpenSSH version and platform (`ssh -V` on the server, or the banner).
- What you did, what you expected, what happened.
- The worker log, from `~/Library/Application Support/amarre/logs/` (macOS) or `%APPDATA%\amarre\logs\` (Windows), and the JSON events printed on stdout.

Logs and events hold host names, user names and paths: replace them before posting. Never post a password, a passphrase or a private key.

For a security problem (exposure of a secret, of a mount, or of files to another local user), do not post the details in a public issue: open an issue asking for a private contact, without details.

## Proposing a change

Open an issue first for anything beyond a small fix, so we can agree on the approach before you write code. The design spec (`docs/superpowers/specs/2026-12-01-amarre-design.md`, in French) is the reference: a change that departs from it updates it in the same pull request.

## Development setup

- Rust: `rust-toolchain.toml` pins the version; `rustup` installs it on the first `cargo` call.
- Docker: the engine integration tests run against OpenSSH in a container.
- Windows: [WinFsp](https://winfsp.dev/rel/) to run real mounts (not needed to build).

```bash
git clone https://github.com/Greite/amarre.git
cd amarre
cargo build
```

### macOS app bundle

System notifications and launch at login need an `.app` bundle. Install [cargo-packager](https://github.com/crabnebula-dev/cargo-packager) once with `cargo install cargo-packager@0.11.8 --locked`, then:

```bash
cargo build -p amarre
cargo packager -p amarre -f app
codesign --force --deep --sign - dist/Amarre.app   # ad hoc signature, local use only
open dist/Amarre.app
```

The packager config lives in `[package.metadata.packager]` of `crates/app/Cargo.toml`, extra Info.plist keys in `crates/app/macos/Info.plist`. It carries no signing identity, so the local bundle is unsigned until the ad hoc `codesign`; the release workflow adds `signing-identity = "Developer ID Application"` before packaging. Output goes to `dist/` (ignored by git).

To build the DMG locally (`-f dmg`), unset `CI` (`env -u CI cargo packager ...`): with `CI=true`, cargo-packager makes create-dmg skip the Finder layout and the DMG has no background or icon positions.

### Windows installer

The NSIS installer embeds the WinFsp 2.2 MSI, which is not committed. Download it into `crates/app/windows/` and check its hash first; the build must stop on a mismatch:

```powershell
$msi = 'crates/app/windows/winfsp-2.2.26323.msi'
Invoke-WebRequest https://github.com/winfsp/winfsp/releases/download/v2.2/winfsp-2.2.26323.msi -OutFile $msi
if ((Get-FileHash $msi -Algorithm SHA256).Hash -ne '36CE01F9EEDBBE6842B7FB4BEDC79D7D4F71983E8ACEB6877B46A07B331C7E19') { throw 'WinFsp MSI hash mismatch' }
cargo build --release -p amarre --target x86_64-pc-windows-msvc
cargo packager -p amarre -f nsis --release --target x86_64-pc-windows-msvc
```

The installer installs for the current user only; `crates/app/windows/winfsp.nsh` runs the WinFsp MSI (one UAC prompt) when the `InstallDir` value under `HKLM\SOFTWARE\WOW6432Node\WinFsp` is missing.

[`AGENTS.md`](AGENTS.md) maps the code, lists every test command (unit, integration, real mounts, end-to-end) and the gotchas that already cost time.

## Checks

These must pass before a pull request is merged; the Linux CI job runs the same commands:

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The Linux job also checks dependency licences and the third-party licence list shown in About. With `cargo install --locked cargo-about@0.9.3 --features cli` and `cargo install --locked cargo-deny@0.22.3`:

```bash
cargo deny check licenses
cargo about generate --workspace --all-features --locked -c about.toml about.hbs -o crates/app/assets/THIRD-PARTY-LICENSES.txt
```

Regenerate and commit the list whenever `Cargo.lock` changes. On Renovate branches, `.github/workflows/licences.yml` commits it, pushing with a GitHub App installed on this repository only (permission Contents: read and write; secrets `LICENCES_APP_CLIENT_ID` and `LICENCES_APP_PRIVATE_KEY`). A licence outside `deny.toml` needs the maintainer's approval.

CI also runs real mounts and end-to-end tests on macOS and Windows runners. Run them locally only against a disposable disk image: they fill `AMARRE_TEST_SMALL_VOLUME` on purpose (see `AGENTS.md`).

## Benchmark

The spec §1 benchmark (`crates/app/tests/bench.rs`) mounts an sshd that adds 20 ms of latency with `tc netem` (`bench/Dockerfile`) and prints a Markdown table; it fails when a threshold is missed. It needs Docker and about 1 GiB of free space in the Docker VM and locally:

```bash
cargo test --release -p amarre --test bench -- --ignored --nocapture
```

The container is published on `127.0.0.1` only: the fixture ships public private keys and a cleartext password.

To bench a remote client (e.g. a Windows VM) against a Docker host:

1. On the Docker host, build the images from the repository root (`docker build -t amarre-test-sshd crates/engine/tests/fixtures/sshd` then `docker build -t amarre-bench-sshd bench`), then start the container on `127.0.0.1:<port>` with the same command as `bench.rs`: `docker run -d --cap-add NET_ADMIN -p 127.0.0.1:<port>:22 amarre-bench-sshd sh -c 'tc qdisc add dev eth0 root netem delay 20ms && exec /usr/sbin/sshd -D -e -h /etc/ssh/ssh_host_ed25519_key'`.
2. Check netem on the Docker host: `docker exec <container> tc qdisc show dev eth0` shows `delay 20ms`.
3. From the Docker host, open an authenticated tunnel to the client: `ssh -N -R 127.0.0.1:<port>:127.0.0.1:<port> <client>`. It listens on the client's loopback only.
4. On the client, set `AMARRE_BENCH_SSH=127.0.0.1:<port>` and `AMARRE_BENCH_RTT_MS` (20 + the median `ping` from the client to the Docker host), then run the command above. The bench runs no `docker` command in this mode.
5. Stop the tunnel, then remove the container.

The reference `scp` goes through the same tunnel, so the read ratio stays comparable.

- The bench binary embeds compile-time paths (`CARGO_BIN_EXE_amarre`, and the fixture key through `CARGO_MANIFEST_DIR`): run it from the tree it was built in, or recreate that path on the client.
- On Windows, OpenSSH for Windows 9.5's `ssh.exe`/`scp.exe` hang when spawned with piped stdout/stderr outside an interactive session (e.g. over an SSH session): start the bench from the interactive desktop session (the console, or a scheduled task with `/it`).

## Tests

- A bug fix comes with a test that fails without it.
- Integration tests talk to a real OpenSSH server (the Docker bench in `crates/engine/tests/fixtures/sshd`), never to a mocked SFTP.
- A test that needs the environment (local sshd, disk image) is `#[ignore]` and panics with a clear message when its variables are missing; it never skips silently.
- A claim about writes or durability is checked by comparing bytes on the server, not by a return code.

## Icons

The sources are the SVG files in `crates/app/icons/` (`icon.svg` for the app icon, `tray.svg` for the tray silhouette) and in `crates/app/packaging/` (the DMG background and the installer's header and sidebar). After changing one, regenerate the PNGs, `icon.icns`, `Assets.car`, `icon.ico`, `tray.rgba` and the installer BMPs, then commit the outputs:

```bash
cargo install resvg --version 0.51.0 --locked
scripts/icons.sh
```

The script needs `python3` and macOS (`sips`, `iconutil`, and `actool` from Xcode 26 or later); CI does not run it. macOS 26 and later draw the app icon from `Assets.car` (`CFBundleIconName` in `crates/app/macos/Info.plist`): an Icon Composer document the script builds from `icon.svg` and compiles with `actool`, which macOS masks itself; an `.icns` alone would sit on a grey plate. `icon.icns` is `icon.svg` as drawn, rounded tile included: earlier macOS versions use it, and so does the DMG volume icon. `actool` stamps UUIDs into `Assets.car`, so every run rewrites it: commit it only when `icon.svg` changed. `docs/assets/logo-light.svg` and `logo-dark.svg` carry a hand copy of `icon.svg`'s drawing: update them with it.
`crates/app/packaging/nsis-header.svg` and `nsis-sidebar.svg` carry a hand copy of it too.

## Pull requests

1. Fork, then branch off `main`: `feature/<topic>` or `fix/<topic>`.
2. Keep the branch up to date by rebasing on `main`; no merge commits.
3. One topic per pull request. Every commit builds on its own: `main` stays bisectable.
4. Describe what changed and how you verified it, on which OS.

Maintainers merge with a fast-forward, so the history stays linear. Review priorities are in [`WATCHDOG.md`](WATCHDOG.md): data written and reported as done must really be on the server, and secrets never leave stdin.

## Commits

[Conventional Commits](https://www.conventionalcommits.org/) in English: `feat(engine): …`, `fix(worker): …`, `docs: …`, `test: …`, `ci: …`. The subject says what changes, in the imperative; the body says why.

No personal data in files or commit messages: no host name, private address or real user name. Examples use `example.org`.

## Releases

[`.github/workflows/release.yml`](.github/workflows/release.yml) builds each platform on its own runner: Apple silicon and Intel DMGs (signed with Developer ID, notarized and stapled), the NSIS installer, the updater archives with their minisign signatures, and `latest.json`. It then creates a **draft** release. A draft is not served by `releases/latest`, so running apps see the update only once a maintainer publishes it by hand.

1. Set `version` in `crates/app/Cargo.toml` (CalVer `YYYY.M.N`: no leading zero on the month, `N` from 0 each month, e.g. `2026.12.0`). Only the `amarre` crate carries the released version. Run `cargo check -p amarre` to update `Cargo.lock`, then commit both files and push to `main`.
2. Create an annotated tag; its message becomes the release notes and the `notes` field of `latest.json`:

   ```bash
   git tag -a v2026.12.0 -m "Amarre 2026.12.0" -m "What changed, for users."
   git push origin v2026.12.0
   ```

   The workflow fails if the tag is not `v` followed by the crate version.
3. Check the draft (DMGs, installer, `.app.tar.gz` and `.sig` files, `latest.json`), then publish it.

To try the whole build without publishing, run the workflow by hand (Actions → Release → Run workflow, or `gh workflow run release.yml --ref <branch>`). It builds, signs and notarizes on every runner and keeps the files as run artifacts for 7 days, but creates no release.

### Release secrets

Set in the repository settings (Settings → Secrets and variables → Actions):

- `APPLE_CERTIFICATE`: the Developer ID Application certificate and its private key, exported from Keychain Access as a `.p12`, in base64: `base64 -i cert.p12 | pbcopy`.
- `APPLE_CERTIFICATE_PASSWORD`: the password chosen at the `.p12` export.
- `APPLE_API_KEY`, `APPLE_API_ISSUER`, `APPLE_API_KEY_P8`: an App Store Connect API key for notarization. In App Store Connect, Users and Access → Integrations → App Store Connect API → Team Keys, create a key with the Developer role and download the `.p8` (it can be downloaded only once). `APPLE_API_KEY` is the Key ID, `APPLE_API_ISSUER` the Issuer ID shown above the key list, `APPLE_API_KEY_P8` the content of the `.p8` file (`pbcopy < AuthKey_<KEY_ID>.p8`).
- `CARGO_PACKAGER_SIGN_PRIVATE_KEY`, `CARGO_PACKAGER_SIGN_PRIVATE_KEY_PASSWORD`: the minisign key that signs updates. `cargo packager signer generate --path amarre.key` asks for the password and writes `amarre.key` and `amarre.key.pub`; the secret is the content of `amarre.key` (`pbcopy < amarre.key`). `UPDATE_PUBKEY` in `crates/app/src/update.rs` is the content of `amarre.key.pub`: a new key pair needs a new app release before updates signed with it are accepted.

The workflow writes no secret to the repository: the signing identity in `crates/app/Cargo.toml` is added in the runner's checkout only, and the certificate goes into a temporary keychain that cargo-packager deletes after signing.

## Dependencies

Only permissively licensed dependencies (MIT, Apache-2.0, BSD, ISC, Zlib and similar), with MPL-2.0 accepted for unmodified files. GPL, LGPL and AGPL crates are refused, including through a transitive dependency, unless a permissive `OR` branch applies. Say why a new dependency is needed and what it costs in build time.

## License

Amarre is licensed under either MIT or Apache-2.0, at your option. Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in Amarre by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
