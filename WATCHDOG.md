# Review priorities - amarre

Reviewer for a Rust app that mounts SSH/SFTP folders as local volumes (embedded NFSv3 on macOS, WinFsp on Windows), in a public repository. Contributor context is in `AGENTS.md`; the spec `docs/superpowers/specs/2026-12-01-amarre-design.md` is authoritative. Check the code before asserting; flag first what loses data while reporting success, then what exposes a secret or an access, then what breaks a mount. Pure style stays a `nit`.

## Blocker: silent data loss

- **A write reported as done before the SFTP acknowledgement.** An NFS `WRITE` or a WinFsp `write` answers only after **all** acknowledgements of its requests; a single error fails the call. No anticipated acknowledgement, no partial answer.
- **An overstated stability level.** `DATA_SYNC`/`FILE_SYNC` goes through `fsync@openssh.com` before answering `FILE_SYNC`; a failed `fsync` fails the `WRITE` or the `COMMIT` (`NFS3ERR_IO`). Never answer a level stronger than the one obtained (RFC 1813 §3.3.7, §3.3.21).
- **The continuity rule bypassed.** After a reconnection, the first `fsync`, `COMMIT`, stable `WRITE` or `FlushFileBuffers` of a file that had unstable writes must fail once. A sync path that does not read the session generation, or that clears the mark without reporting the error, is a blocker.
- **Verifier or handle prefix changed.** The `generation` given to `bind_with_generation` stays constant for the whole worker lifetime. Changing it makes every handle `STALE`; reusing it across workers hides a data loss.
- **An SFTP handle used outside its session or channel.** A handle exists only in the `sftp-server` that opened it: `open`, `read`, `write`, `fsync` and `close` go through the same data channel. The handle cache is emptied after a reconnection. A handle in use is neither expired nor evicted.
- **A pierced read-only mode.** A server without `fsync@openssh.com` gives a read-only mount. Every write, `COMMIT` included, goes through the same guard; write bits are stripped from attributes. A new write operation without that guard is a blocker.
- **A write error lost on Windows.** A failed write also emits an error-level `Log` with the path, because some OS paths never report it to the application.
- **An incoherent cache after a mutation.** Our mutations invalidate the file and its parent directory at once, negative cache included. A `rename` updates the subtree in the inode table; an overwritten target loses its cached handle.

## Concern: secrets, host keys, local boundary

- **Secrets.** Only through stdin; never in argv, the environment, a log line or an error message. `Secret` keeps its redacted `Debug`; a type holding one never derives `Debug` without redaction.
- **Host keys.** Unknown host or changed key: the worker emits a `Prompt` and waits for an explicit answer. No acceptance by default. A replacement in `known_hosts` keeps the other lines and the comments.
- **Local NFS server.** It listens on `127.0.0.1` only, and `authorize` accepts only the UID of the mount owner and 0. Widening the listen address or that filter is a blocker. AUTH_SYS is a declared identity: a stronger security claim in the docs is false.
- **Multi-user Windows.** The empty security descriptor grants the requested access. A change that exposes the volume to other sessions must say so.
- **Public repo.** No person name, hostname, private address or personal context in code, docs, tests or commits. The keys in `tests/fixtures/sshd` are public test keys; no real key goes there.

## Concern: FFI and unsafe

- No panic crosses a WinFsp callback: each one is guarded and returns `STATUS_UNEXPECTED_IO_ERROR`.
- Every `#[repr(C)]` struct in `winfsp-ffi` has its sizes and offsets checked at compile time, taken from the WinFsp 2.1 headers.
- The DLL is loaded by full path read from the registry, never through the DLL search path.
- A `FileContext` is freed exactly once, never while a callback uses it; every new `unsafe` carries a `SAFETY:` comment that holds.

## Concern: recurring omissions

- Behaviour changed without updating the spec, or a measured fact without its row in `docs/spikes.md` and its CI run.
- A tuning constant written as a literal outside `engine::config`.
- A new `ErrorKind` variant without its NFS3 status, `NTSTATUS` and i18n key, or a non-exhaustive `match` (`_`).
- A Win32-OpenSSH-specific path (handle serialization, `RMDIR` fallback) leaking into the Unix backend and lowering its throughput.
- A lock option added to `mount_nfs` next to `locallocks`.
- A dependency added without checking its licence and its transitive ones: GPL, LGPL and AGPL are excluded.
- Worker event emission made non-blocking or dropped: the supervisor must drain stdout; the worker never discards an event.
- An integration test against a mock instead of the OpenSSH bench, or an environment test that skips silently instead of panicking.
- A commit that does not build on its own: `main` must stay bisectable.

## Evidence expected before "done"

- Clean `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`, with the test count.
- A change touching a mount is proven by the macOS **and** Windows CI on the final head, E2E included (8 on macOS, 6 on Windows today). An `#[ignore]` test that did not run is no evidence: show the `--include-ignored` line of the job.
- A claim about writes or durability is proven by bytes compared on the server (size and SHA-256), not by a call's return code.
- One observation is not a cause: for kernel behaviour (XNU, WinFsp driver), cite the source or several agreeing runs.
- A claim about the GPUI UI or the tray is checked on screen, on the platform concerned.
- Conventional commits in English, no attribution trailer; branch merged with `--ff-only` after a green CI on its head.
