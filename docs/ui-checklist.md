# UI checklist

Manual checks an agent cannot perform (clicks, Dock, menus, dialogs, notifications). For gate 2, run all checks against the final `feature/app-gpui` build: a local build on macOS and, on Windows 11, the installer from the `windows-x86_64` artifact of a release workflow dry run (see "Releases" in CONTRIBUTING.md). Check each box only after observing the expected behavior; record failures, unavailable checks (N/A) and their reasons in the result fields below each platform.

Use disposable test profiles, SSH credentials, configuration and mount points; back up existing `config.toml`, `~/.ssh/config` and `~/.ssh/known_hosts` before replacing them, and restore them afterwards. Use a reachable OpenSSH server with an authorized SSH key, a passphrase-protected key and a disposable password account for the connection and prompt checks. Quit Amarre before changing its files outside the app.

## macOS

- Build/version: local build of `ca064f7`; the failed checks retested on `b766417`.
- OS version: macOS 27.2.1 (26B131).
- Date: 2026-12-07.
- Gate 2 result and notes: passed after fixes.
  - Setup: the OpenSSH server ran in a local container; the reconnect check paused it instead of turning the Wi-Fi off; `config.toml`, `~/.ssh` and `~/Library/LaunchAgents` lived in a temporary `HOME`.
  - Fixed and retested: no system notification for write failures (one notice per failed write, each replacing the previous one before delivery; now coalesced per profile); a cancelled secret prompt shown as "credentials rejected"; "Applied on next mount" kept after unmounting; the mount time redrawn only every 30 seconds while it shows seconds.
  - Left unchecked: the tray glyph during the busy-volume quit was not observed (the rest passed); in the "Amarre" menu, only the entries were checked, not the guard against a second dialog; the log-out check was not run on the real session; "Open Logs Folder" was not checked with a missing folder; the first-notice prompt is N/A: macOS had already recorded the bundle's notification choice, so it cannot ask again. "Launch at login", first checked in a temporary `HOME` only, passed on the real session during gate 3.
  - Minor, for later: with an AZERTY layout the tray shortcuts read ⌘& ⌘é … instead of ⌘1 …; the file pickers show English labels in the French app (the bundle declares no French localization); ◌ is hard to tell from ○ in the tray menu; Reduce motion is read at launch only; hard-wrapped license lines re-wrap raggedly in About; "Cancel" stretches across the force-unmount dialog.

### App shell (Task 9)

Start with no profiles. Use `cargo run -p amarre` for the development binary and the development bundle (built with `cargo packager` as in CONTRIBUTING.md, then `open dist/Amarre.app`) for the Finder relaunch. Back up the test config before making it unreadable.

- [x] `cargo run -p amarre`: the window opens centered at 900 × 600, transparent title bar with traffic lights, two empty panes (sidebar on the left), theme follows the OS.
- [x] The sidebar is slightly translucent (blurred desktop behind it); the detail pane is opaque; the sidebar text, grey state lines included, stays readable over a dark window behind it in the light theme and over a white one in the dark theme.
- [x] Switching the OS between light and dark changes the window's theme live.
- [x] Dragging the divider resizes the sidebar between 180 and 400 points; the window cannot shrink below 720 × 480.
- [x] Closing the window (red button or ⌘W) removes the Dock icon; the process stays alive (`pgrep -f amarre`).
- [x] After closing the window, relaunching from the Finder or with `open` on the app brings the window back, in front, with the Dock icon.
- [x] The menu bar shows an "Amarre" menu ending with "Quit Amarre" ("Quitter Amarre" in French).
- [x] ⌘Q quits: the process ends.
- [x] "Quit Amarre" from the menu quits: the process ends.
- [ ] Quit with a mounted volume kept busy (a Terminal `cd` into it): the detail view shows "Unmounting…" at once and the tray glyph follows; the process ends within 15 seconds.
- [x] `amarre --background` opens no window and shows no Dock icon; the process stays alive. Note whether the Dock icon flashes briefly: the app switches to no Dock icon only once it runs, so a short flash is possible.
- [x] A second `amarre` while one runs exits at once with code 0; the first one brings its window to the front (opening it if it was closed or started with `--background`) and its mounts are untouched.
- [x] An unreadable `config.toml` is set aside as `config.invalid-<secs>.toml` and the window shows a notification naming that file.

### Tray (Task 10)

Needs at least two profiles in `config.toml` (create them with the profile form), with working remote folders and distinct mount points; one should need a secret or host-key prompt.

- [ ] The menu bar shows the bollard silhouette that follows the menu bar's light or dark appearance.
- [x] Its menu lists the profiles in config order, each as "○ <name>", then a separator, "Unmount All", "Open Amarre…", a separator and "Quit" (French: « Tout démonter », « Ouvrir Amarre… », « Quitter »). A name with `&` shows it literally.
- [x] Clicking a profile mounts it: its glyph goes ◌ then ●; clicking it again unmounts it (◌ then ○). A profile that needs a password or a host key opens the window.
- [x] With the menu open, ⌘1 toggles the first profile; ⌘1…⌘9 are shown next to the first nine entries.
- [x] While a mount is reconnecting (turn the Wi-Fi off), the icon shows a dot in its bottom-right corner and the entry shows ◌; a failed mount shows ▲ and keeps the dot; the dot goes away once nothing is reconnecting or failed.
- [x] "Unmount All" unmounts every mounted profile.
- [x] "Open Amarre…" opens the window, or brings it to the front.
- [x] "Quit" unmounts everything, removes the icon and ends the process.

### Sidebar (Task 11)

Same profiles as the tray, plus one with `host = "127.0.0.1"`, `port = 1` (fails at once). For the empty-screen check use no profiles and no concrete hosts in `~/.ssh/config`.

- [x] Each row shows the state shape, the name and the state line in grey: ○ Unmounted, ◌ (turning) while connecting, ● Mounted, ▲ red on failure; the state reads without color.
- [x] At launch the first profile is selected and the filter field has focus; ⌘F puts the focus back in it from anywhere in the window.
- [x] Typing in the filter narrows the list by name, host or user, ignoring case; the selection stays while its profile is visible; clearing the field shows every profile again.
- [x] ↑ and ↓ move the selection (from the filter field too); Enter mounts the selected profile, Enter again unmounts it. A click selects without mounting. With a filter that matches nothing, Enter does nothing; Escape in the filter keeps the selected row highlighted.
- [x] Tab and Shift+Tab reach the filter, "New Connection" and the Settings button; the focused button shows a focus ring; the filter field shows its caret.
- [x] Hovering the Settings icon shows the "Settings" tooltip ("Réglages" in French); "New Connection" shows its ⌘N shortcut in its tooltip.
- [x] With System Settings → Accessibility → Display → Reduce motion on, the connecting spinner is static.
- [ ] With no profiles: "Moor your first remote folder" (« Amarrez votre premier dossier distant ») and a "New Connection" button, no import button when no concrete SSH hosts exist.

### Profile form (Task 12)

Use the tray profiles, an empty writable mount folder, a non-empty folder and an existing private key; keep one profile mounted for the save/delete checks.

- [x] Selecting a profile shows its form on the right: Name, Host, Port (with − and + steppers), User, Remote folder, Mount point with "Choose…", Authentication (SSH agent, Key, Password), "Mount at launch", "Hide macOS files (._*, .DS_Store)" with its description; "Delete" and "Save" stay visible at the bottom while the fields scroll.
- [x] Mount point "Choose…" opens a folder picker; the chosen folder fills the field. Choosing Key shows "Private key" with "Choose…", which opens a file picker; the chosen file fills the field.
- [x] Errors show in red under their field as you type, and say what to do: empty name, host, user or remote folder; port 0 or above 65535 (letters cannot be typed; record what the port field does with 65536: shows the error, or clamps the value to 65535); a relative mount point; a folder with files in it (a lone `.DS_Store` is fine); a mount point used by another profile; a missing key file.
- [x] "Save" is disabled until something changes and while an error shows; ⌘S saves like the button, then "Save" is disabled again. Saving a mounted profile shows "Applied at next mount".
- [x] "Delete" asks for confirmation (dialog appears without animation, "Delete" in red, "Cancel"); Cancel keeps the profile, Delete removes it from the list (a mounted one is unmounted first).
- [x] In the delete dialog, focus opens on "Cancel"; Enter and Escape both cancel (the profile stays). "Delete" works only by a click, or Tab then Space.
- [x] ⌘N (or "New Connection") shows a new draft: "New Connection", port 22, your user name, remote folder `~`, mount point `~/Mounts/New Connection`, SSH agent; nothing is saved until "Save", which then selects the new profile in the list.

### Detail view (Task 13)

Against a reachable local sshd (e.g. the engine's test image `amarre-test-sshd`, its host key in `~/.ssh/known_hosts`), plus a profile on `127.0.0.1` port 1 and a password profile for the draft test.

- [x] Above the form: the profile name, then `user@host:path` in monospace, then a card with the state shape and text, the mount point in monospace, "Mount" and "Open" (disabled).
- [x] "Test" sits next to "Save"; clicking it shows a spinner with "Testing…" under the form while "Test" is disabled, then "Connection successful" in green. On the port-1 profile it shows the full error in red ("The server cannot be reached. Check the host, the port and your network, then try again."). Editing any field afterwards hides the result.
- [x] While unmounting, "Unmount" is disabled.
- [x] "Test" on a draft whose host or user differs from the saved profile asks for the password or passphrase without "Remember" (password profiles; needs the prompt dialog of Task 14).
- [x] "Mount" mounts: the card shows ● "Mounted for 0 s", the live mount point, and the button becomes "Unmount"; "Open" is enabled.
- [x] "Open" and ⌘O open the mounted folder in the Finder; ⌘O does nothing while unmounted.
- [x] Left alone, the mount time advances by itself ("for 1 min", "for 2 min"…) without moving the mouse.
- [x] "Unmount" unmounts: back to ○ "Unmounted" with "Mount".
- [ ] macOS: ejecting the volume in the Finder sidebar (or `diskutil unmount`) brings the detail header pill back to ○ "Unmounted" with "Mount", without an error.
- [x] Mounting the port-1 profile shows ▲ "Failed · server unreachable", the full error in red and "Retry", which mounts again.
- [x] ⌘N with one profile selected: the sidebar highlights nothing; clicking that profile (or any other) leaves the draft and shows its detail. Draft edits are dropped without asking.

### Prompt dialogs (Task 14)

Against the local sshd of Task 13, with a password profile and a key profile whose key has a passphrase. Every dialog appears without animation and its buttons are labelled in the app's language.

- [x] Unknown host (remove the server's line from `~/.ssh/known_hosts`), then "Mount": "Unknown host: <host>" with the SHA256 fingerprint in monospace, which can be selected and copied; Enter (or "Trust") mounts and adds the key; Escape (or "Cancel") fails with "unknown server key".
- [x] Changed key (replace the key in the server's `known_hosts` line with another valid key): a warning triangle, "Server key changed: <host>", the saved and the new fingerprints and the risk explained. Enter cancels, Escape cancels, and Enter with "Replace Key" focused (Tab) still cancels; "Replace Key" (red) replaces the key only on a click or on Tab then Space.
- [x] Password: "Password for <name>" with a masked field, the eye button that shows it, and "Remember" unchecked; typing it and pressing Enter (or "Connect") mounts. Escape (or "Cancel") fails without asking again.
- [x] With "Remember" checked, unmount then mount again: no password asked. A draft whose host differs (Test) shows no "Remember".
- [x] Passphrase: "Passphrase for <name>" with the key path in monospace above the field; the rest as for a password.
- [x] Two profiles asking at once (mount both from the tray): their dialogs come one after the other, each for its own profile.
- [x] A prompt left open while the worker dies (`pkill -f 'amarre --mount'`): the dialog closes by itself.
- [x] With the window closed, a mount from the tray that needs a password opens the window with its dialog.
- [x] Closing the window with the red button while a password dialog is open cancels it: the mount fails at once (no endless "Connecting…" in the tray), and the next mount that needs a password opens the window again. ⌘W does nothing while a dialog is shown (a modal blocks it, as in other macOS apps).
- [x] Force unmount: open the mounted folder in the Terminal (`cd` into it), then "Unmount": "Force unmount <name>?" with "Files are open on <name>. Forcing the unmount may lose unsaved changes." Enter and Escape cancel (the volume stays mounted); "Force" (red) unmounts.

### Import from ~/.ssh/config (Task 15)

With no profile and a `~/.ssh/config` holding a few concrete hosts (one with `User` and `IdentityFile`, one without either). The dialog appears without animation and its buttons are labelled in the app's language.

- [x] The empty screen shows "Import N hosts" (tooltip "Import from ~/.ssh/config") under "New Connection", N being the number of concrete `Host` aliases; with one host it reads "Import 1 host"; without `~/.ssh/config` (or without a concrete host) the button is absent.
- [x] Clicking it opens "Import from ~/.ssh/config": one checked box per host with its alias and `user@host:port` in monospace (the session's user when `User` is absent). Unchecking a box lowers the count of "Import N"; with every box unchecked the button is disabled. "Cancel" and Escape close without importing.
- [x] "Import N" creates one profile per checked host and selects the first: name = alias, remote path "~", mount point ~/Mounts/<alias> (distinct, "<alias> 2" when taken; a `/` in the alias becomes `-`), key authentication with the `IdentityFile` when that file exists, the SSH agent otherwise.
- [x] A second import (Settings, Task 16) no longer offers the imported hosts; when every host is imported it shows "No new host in ~/.ssh/config." and only "Cancel".

### Settings, launch at login, About (Task 16)

Launch from the development bundle, with a working profile set to mount at launch; use a disposable account or restore LaunchAgents permissions and disable launch at login when finished. Have concrete unimported hosts in `~/.ssh/config` for the import check. Every dialog appears without animation and its buttons are labelled in the app's language.

- [ ] The "Amarre" menu shows "About Amarre", "Settings…", a separator, then "Quit Amarre" (French: « À propos d'Amarre », « Réglages… », « Quitter Amarre »); each opens its dialog over the window. With a dialog already open (a password prompt, Settings), choosing either does nothing.
- [x] The sidebar's Settings button opens "Settings": "Launch at login" switch, "Language" (Automatic, Français, English), "Theme" (System, Light, Dark), "Open Logs Folder", "Import from ~/.ssh/config" and "About Amarre".
- [x] Turning "Launch at login" on creates `~/Library/LaunchAgents/io.github.greite.amarre.plist` (runs the executable with `--background`); turning it off removes it.
- [x] With `~/Library/LaunchAgents` made read-only (`chmod a-w`, restored afterwards), turning "Launch at login" on shows the error "Launch at login could not be changed" and the switch stays off.
- [ ] With "Launch at login" on and a profile with "Mount at launch", log out and back in: Amarre starts with no window and no Dock icon, its tray icon appears and the profile is mounted. On Wi-Fi the network may not be up yet: an unreachable server is retried after 5, 10, 20 then 40 s, so the profile may show as failed (▲) for a moment before it mounts; record how long it took.
- [x] Picking "English" then "Français" switches the window, the open dialog, the tray menu and the "Amarre" menu at once; "Automatic" follows the system language. The choice survives a restart.
- [x] Picking "Dark", "Light" then "System" changes the theme at once; "System" follows the OS again when it switches. The choice survives a restart.
- [ ] Settings › Support › "Open Folder" (Logs row) opens `~/Library/Application Support/amarre/logs` in the Finder (created if missing), holding the `app.*.log` and worker logs.
- [x] "Import from ~/.ssh/config" closes Settings and opens the import dialog.
- [x] "About Amarre" shows the name, "Version 0.1.0", "License: MIT OR Apache-2.0", the repository link (opens the browser) and the BSD-3-Clause notices, `nfs3_server` included, in a scrolling list.

### Notifications (Task 17)

System notifications need the development bundle: built with `cargo packager` as in CONTRIBUTING.md, then launch with `open dist/Amarre.app` (quit any `cargo run` instance first). Full-disk failure: a mounted profile whose remote folder sits on the throwaway 64 MiB disk image of plan 1 (`/Volumes/amarre-small`, served by the local sshd).

- [ ] First notice after launching the bundle: macOS asks to allow notifications from "Amarre"; allow them, then trigger the failure again (the notice posted while macOS was asking is probably not shown).
- [x] Filling the mounted folder (copy a file larger than 64 MiB into it) shows a red toast in the window, "A write failed on <name>" with the path and cause, and a system notification with the same text.
- [x] Repeated failures on the same profile keep one toast and one entry in Notification Center for that profile (the newest replaces the older), not a burst.
- [x] With the window closed (⌘W), the same failure still shows the system notification; clicking it opens the window with that profile selected. With the window open on another profile, clicking it selects the failing profile.
- [x] An unreadable `config.toml` (as in Task 9) also posts a system notification "The settings file could not be read"; clicking it opens the window.

## Windows

- Build/version (CI run/artifact): `amarre-windows` from CI run 47922286433 (`96f546b`); the fixes retested on runs 48004307341 (`8d7b6d3`, About) and 48009137539 (`09e0919`, second instance).
- OS version: Windows 11 Enterprise Evaluation 26H2 (build 26300) in a VM without GPU; WinFsp 2.2.
- Date: 2026-12-07; retests 2026-12-08.
- Gate 2 result and notes: passed after fixes.
  - Setup: the OpenSSH server ran in a container on another machine; the notification checks used a profile whose remote folder is a 64 MiB tmpfs instead of a local VHD, so the failing `Write` reports an input/output error rather than a full disk.
  - Fixed and retested: the window woken after `--background` opened behind the active app (a new window was shown but never activated); at 900 × 600, About's nested notices list never received the mouse wheel (now a single scroll area).
  - N/A: Mica (the VM renders no backdrop; the opaque fallback stays readable); the pre-22H2 fallback (no older system available); the sign-out check (not run on the test VM).
  - Left unchecked: sidebar readability over Mica: Mica is not rendered in the VM. Over the opaque fallback, the sidebar text and grey secondary lines stay readable in light and dark.
  - Retested during gate 3 (2026-12-09, release 2026.12.0), now passing:
    - "Choose a letter" shows when a folder profile is switched to "Drive letter".
    - The `S:` VHD full-disk scenario: writing 80 MiB to the mounted drive shows the red toast "A write failed on <name>" with "The remote disk is full…" and a Windows notification from "Amarre" with the same text.
  - Minor, for later: the unknown-host dialog draws the focus ring on "Cancel" while Enter trusts; an imported key path mixes separators (`C:\Users\…\.ssh/key`); the empty screen's Settings button sits bottom-left; the folder error example reads `~/Mounts/server`; Windows lists the tray icon as "amarre.exe"; a toast shown before a language switch keeps its old text; the warning toast stays until dismissed; a dropped connection is noticed only on the next file access; ◌ looks like ○; Animation effects are read at launch only; the tray menu's digit underline shows only with "Underline access keys" on (OS policy).

Run `amarre_<version>_x64-setup.exe` from the `windows-x86_64` artifact of a release workflow dry run (it installs WinFsp 2.2 when missing), and use a local sshd with a writable test folder. For checks referring to macOS, use the equivalent Windows paths and shortcuts. The opaque fallback check below is N/A on Windows 11 22H2 or later unless an older system is also available.

### App shell (Task 9)

Start with no profiles and no running Amarre process.

- [x] `amarre.exe`: the window opens centered at 900 × 600 with the custom title bar (minimize, maximize, close icons drawn), two empty panes, theme follows the OS.
- [ ] Windows 11 22H2 or later: Mica shows through the sidebar; the detail pane is opaque; any text stays readable.
- [ ] Windows 10, or Windows 11 before 22H2 (build < 22621): the window is opaque, nothing from the desktop or other windows shows through the sidebar.
- [x] Switching the OS between light and dark changes the window's theme live.
- [x] Dragging the divider resizes the sidebar between 180 and 400 px; the window cannot shrink below 720 × 480.
- [x] Ctrl+W closes the window; the process stays alive (Task Manager).
- [x] `amarre.exe --background` opens no window; the process stays alive.
- [x] A second `amarre.exe` while one runs exits at once; the first one brings its window to the front (opening it if it was closed or started with `--background`) and its mounts are untouched.

### Tray (Task 10)

Create at least ten disposable profiles with distinct mount points; use two working profiles for mounting and a prompt-requiring profile as on macOS.

- [ ] The notification area shows the bollard silhouette, readable on light and dark taskbars.
- [x] Its menu lists the profiles as "1 ○ <name>"… with the digit underlined; pressing "1" with the menu open toggles the first profile; the 10th entry has no digit.
- [x] Clicking a profile mounts it, clicking it again unmounts it; the glyph follows (◌, ●, ○).
- [x] While a mount is reconnecting or failed, the icon shows a dot in its bottom-right corner.
- [x] "Unmount All", "Open Amarre…" and "Quit" behave as on macOS; "Quit" removes the icon.

### Sidebar (Task 11)

Use the tray profiles and a failing profile (`127.0.0.1`, port 1); clear profiles and concrete SSH hosts for the empty-screen check.

- [x] Rows, filter, ↑ ↓ Enter, Tab focus (ring on buttons, caret in the filter) and the empty screen behave as on macOS, with Ctrl+F and Ctrl+N.
- [ ] The sidebar text stays readable over Mica in light and dark themes (secondary grey line included).
- [x] With Settings → Accessibility → Visual effects → Animation effects off, the connecting spinner is static.

### Profile form (Task 12)

Use the tray profiles, free and taken drive letters, empty and non-empty test folders and an existing private key.

- [x] Mount point offers "Drive letter" and "Folder": "Drive letter" shows a list of free letters, "Folder" a path with "Choose…" (folder picker). The "Choose a letter" placeholder shows only when a folder profile is switched to "Drive letter" (a new draft already has a letter).
- [x] A new draft (Ctrl+N) gets the highest free letter, from Z: down; a letter used by another profile or already in use shows an error under the field.
- [x] Folder mode: a missing parent folder, a non-empty folder (even one holding only `.DS_Store`) or a file shows an error; an absent folder whose parent exists is accepted.
- [x] Key picker, inline errors and Ctrl+S behave as on macOS; in the delete dialog Enter and Escape cancel, "Delete" works only by a click or Tab then Space. There is no "Hide macOS files" switch.

### Detail view (Task 13)

Use a working SSH profile and a port-1 profile, as in the macOS detail view.

- [x] Header, state card, "Test" with its result, "Mount"/"Unmount"/"Retry" and the mount time behave as on macOS; the mount point shows "Z:" (mounted or not) for a drive letter, or the folder.
- [x] "Open" and Ctrl+O open the mounted drive or folder in the Explorer.

### Prompt dialogs (Task 14)

Use disposable `known_hosts` entries and the password and passphrase-protected key profiles from the macOS prompt prerequisites.

- [x] Unknown host, changed key (Enter, Escape and Tab then Enter cancel; only a click or Tab then Space on "Replace Key" replaces it), password and passphrase with "Remember" behave as on macOS. There is no force unmount dialog on Windows.

### Import from ~/.ssh/config (Task 15)

Start with no profiles and concrete hosts in `%USERPROFILE%\.ssh\config`, including one with `User` and `IdentityFile`; for the shortage check, have more checked hosts than available drive letters.

- [x] With `%USERPROFILE%\.ssh\config`, the empty screen's "Import N hosts", the dialog, the created profiles (each on its own free drive letter, from Z: down) and a second import behave as on macOS.
- [x] With fewer free drive letters than checked hosts, "Import N" creates one profile per free letter and shows a warning "<k> hosts were not imported" that says to free a drive letter or use a folder mount point.

### Settings, launch at login, About (Task 16)

Run the extracted executable from its stable path; set a working profile to mount at launch and have concrete unimported SSH hosts. Disable launch at login when finished.

- [x] Settings opens from the sidebar's Settings button; its controls, the language and theme switches and "Import from ~/.ssh/config" behave as on macOS.
- [x] Turning "Launch at login" on creates the value `io.github.greite.amarre` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (the executable with `--background`); turning it off removes it.
- [ ] With "Launch at login" on and a profile with "Mount at launch", sign out and back in: Amarre starts with no window, its tray icon appears and the profile is mounted. On Wi-Fi the network may not be up yet: an unreachable server is retried after 5, 10, 20 then 40 s, so the profile may show as failed (▲) for a moment before it mounts; record how long it took.
- [x] "Open Logs Folder" opens `%APPDATA%\amarre\logs` in the Explorer.
- [x] "About Amarre" (in Settings) shows the version, the license, the repository link, "WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos" with the link https://github.com/winfsp/winfsp, and the BSD-3-Clause notices (`sha1_smol` included, no `nfs3_server`).

### Notifications (Task 17)

Use a mounted profile exporting a disposable 64 MiB VHD through local sshd, provisioned as in the CI Windows job; never fill a real disk. Enable Windows notifications for Amarre.

- [x] The plan-1 full-disk failure (64 MiB VHD as `S:`, `WriteFile` then `CloseHandle` without flush on the mounted drive) shows the red toast in the window and a Windows notification from "Amarre" with the same text (no bundle or installer needed).
- [x] Repeated failures on the same profile replace its notification instead of stacking; clicking the notification opens the window on that profile, also when the window was closed. Clicking it later from the Action Center (after the banner timed out) may do nothing: record it.

## Visual identity

Run the DMG and the installer of a release dry run, on macOS and on Windows. Checks without a platform prefix run on both platforms.

- [x] Title bar: the brand (icon and name) sits after the traffic lights on macOS and at the left on Windows.
- [x] The empty screen shows the 96 px icon.
- [x] A selected row's text stays readable over a dark and a light wallpaper.
- [x] Inter is loaded: the app log (Settings → "Open Logs Folder", file `app.<date>.log`) does not contain `Inter is not registered`, on macOS and on Windows.
- [x] `⌘`, `…` and French accents render in Inter on GPUI-drawn surfaces (shortcut tooltips, buttons, Settings selects); native menus (app menu, tray menu) are drawn by the OS and excluded.
- [x] macOS: the tray bollard silhouette follows the light and dark menu bar, and the badge appears during a reconnection.
- [x] Windows: Inter Medium and SemiBold render as real weights, not synthesized bold (DirectWrite groups them by nameID 16).
- [x] Windows: the notification-area bollard silhouette is readable on light and dark taskbars, and its badge appears during a reconnection.
- [x] macOS: the DMG window shows its background and icon positions, including the dry-run DMG downloaded from CI (proves the Finder layout ran on the runner).
- [ ] macOS 26 or later: the Dock shows the app icon (from `Assets.car`) in the system's rounded shape, without a grey plate around it.
- [ ] macOS: the mounted DMG shows a rounded volume icon on the desktop.
- [ ] macOS before 26: the app icon shows rounded, from `icon.icns`.
- [x] Windows: the installer's welcome page shows the sidebar image and its pages show the header bitmap at the left.
- [ ] Windows 10: the window background is opaque; Windows 11 22H2 (build 22621) or later: Mica shows through; Windows 11 21H2 stays opaque.

Visual identity gate:

- Build: release dry run of `feature/visual-identity` (version 2026.12.2), its arm64 DMG and its Windows installer. Date: 2026-12-10.
- macOS: macOS 27.2.1 on Apple silicon. Windows: Windows 11 Enterprise Evaluation (build 26300) in a VM without GPU, 1024 × 768.
- Result: passed, except the Mica check, not verifiable in the VM.
  - Mica: the VM's display adapter has no GPU, and the sidebar paints its opaque `sidebar` colour although transparency effects are on. Check it on real hardware.
  - macOS menu bar: light on a white wallpaper, dark on the default one. The silhouette is drawn dark on the light bar and light on the dark bar, and the badge appears while the only profile is reconnecting. A full-screen app gives a black bar, not a light one.
  - Windows Inter weights: checked in the VM by a small C++ program that repeats GPUI's DirectWrite path (`gpui-pre-windows` 0.3.15) on the four bundled TTFs. It registers them through an in-memory loader into a font set builder, matches with `IDWriteFontSet::GetMatchingFonts`, then draws through `CreateTextFormat` and `CreateTextLayout`. For 400, 500, 600 and 700, the face drawn is Regular, Medium, SemiBold and Bold, at its own weight, with `GetSimulations()` returning `DWRITE_FONT_SIMULATIONS_NONE`.
  - Windows badge: shown while reconnecting, with a failed profile also present, so the reconnection alone was not isolated. `badge_rule` covers the rule.
  - macOS Dock icon (added after 2026.12.3, which showed a grey plate): seen without a plate on macOS 27.2.1, from a local `cargo packager` bundle running beside 2026.12.3. The release dry run of `fix/macos-icon-plate` (run 48569964272) ships the same `icon.icns`, byte for byte.

## Gate 3

Checks without a platform prefix run on both platforms: check them only once both have passed.

- Windows build/version: installer of release `v2026.12.0`, updated to `v2026.12.1` by the updater; About retested on 2026.12.1.
- Windows OS version: Windows 11 Enterprise Evaluation (build 26100) in a VM without GPU, 1024 × 768, English UI with a French keyboard; WinFsp 2.2.
- Windows date: 2026-12-09.
- Windows gate 3 result and notes: passed after one fix.
  - Setup: the OpenSSH server ran on another machine of the local network. The dialog checks used the VM's own sshd. "Reduce motion" is Windows' Animation effects, switched off while Amarre ran. The network cut was an outbound firewall rule blocking `amarre.exe` except on the local network, so the mounted volume stayed connected.
  - The checks without a platform prefix passed on Windows first, then on macOS, except the toast entrance under "Reduce motion" (known limit), not checked on Windows.
  - Fixed and retested: About's third-party licence list did not scroll vertically, because the dialog body took the mouse wheel. Fixed in 2026.12.1.
  - N/A on Windows: the force-unmount dialog (none on Windows) and the AZERTY known limit (macOS only). The toast entrance under "Reduce motion" (known limit) was not re-checked.
  - Uninstall also: the uninstaller offers to close a running Amarre; `%APPDATA%\amarre` (configuration and logs) is kept.
  - Minor, for later:
    - After the WinFsp UAC prompt (accepted or declined), the installer windows fall behind the Explorer.
    - The installer shows the default NSIS images.
    - With the Windows ssh-agent service disabled, an agent profile fails before the host-key check with the generic "An input/output error occurred".
    - After a failed settings save, the theme radio shows the unsaved choice.
    - An error toast shown before the update dialog covers part of it.
- macOS build/version: release `v2026.12.1` (signed and notarized) installed from its DMG; the updater checks used `v2026.12.0` from its arm64 DMG, updated to 2026.12.1.
- macOS OS version: macOS 27.2.1 on Apple silicon, system in French with an AZERTY keyboard.
- macOS date: 2026-12-09.
- macOS gate 3 result and notes: passed.
  - Setup: the same OpenSSH server. The dialog checks used the Windows VM's sshd: its `known_hosts` lines removed for the unknown host, a fake ed25519 line for the changed key. "Reduce motion" was switched in System Settings; `defaults write` does not reach a running app. The network cut was a local HTTPS proxy passed at launch (`open --env HTTPS_PROXY=…`) and switched to refuse connections; the SFTP connection does not use it.
  - Gatekeeper: with the quarantine attribute set, the DMG and the app were accepted as "Notarized Developer ID"; the first launch showed the usual "downloaded from the Internet" prompt, with Apple's malware check passed.
  - The bundle check ran on the released bundle (built by `cargo packager` in the release workflow), not on a local `dist/Amarre.app`. Notifications were off for Amarre in System Settings (an earlier choice): turned on for the check, then off again.
  - Not run: the x86_64 DMG (no Intel Mac).
  - The toast entrance under "Reduce motion" does not reproduce the known limit on macOS. The settings-save failure toast was recorded at 60 fps: without "Reduce motion" it slides in over about 15 frames; with it, the toast appears complete and in its final place in a single frame, with no slide and no fade.
  - A quarantined copy not moved by the Finder runs translocated and, like the DMG, shows no update entry.
  - Minor, for later:
    - System notifications and the Notifications settings show a blank grey icon instead of the app icon.
    - The first unmount asks to let "Amarre.app" access files on a network volume.
    - A failed profile save shows its error in the form footer; in French the text pushes "Tester" and "Enregistrer" out of the window.

- [x] Discard dialog: edit a profile's name, click another profile in the sidebar; "Unsaved changes" opens. Enter keeps the edited draft and the selection; Tab then Space on "Discard changes" shows the other profile.
- [x] With an edited draft, ↑/↓ in the sidebar ask the same way, and Cancel puts the highlight back on the edited profile.
- [x] With an edited draft, typing a sidebar filter that hides the shown profile opens no discard dialog and keeps the draft.
- [x] Unknown host dialog: the focus ring is on "Trust" when it opens; "Cancel" and "Trust" keep their natural width, as do "Cancel" and the red button of the changed-key, force-unmount and discard dialogs.
- [x] Turn on the system's "Reduce motion" while Amarre runs, then reactivate its window: the connecting ring is static.
- [x] The "hosts not imported" toast (Windows, import without a free drive letter) disappears on its own.
- [x] Switching the language in Settings removes every toast shown.
- [x] Tray: a connecting profile shows ◐. With no profile, the settings gear sits at the right of the sidebar footer.
- [ ] Known limit, not fixed: toasts still slide in under "Reduce motion"; gpui-component codes that entrance without checking `reduce_motion`, and the repository does not fork it.
- [x] Known limit, not fixed: on AZERTY the tray shortcuts show as `⌘&`; macOS shows the key of the current layout, and the shortcut stays the "1" key.
- [x] About: the third-party licence list scrolls vertically and horizontally, one line per row with no irregular wrapping, in light and dark themes; on Windows the WinFsp notice stays above it.
- [x] Windows: the tray shows as "Amarre" in Settings > Personalization > Taskbar.
- [x] Windows: amarre.exe shows the app icon in Explorer.
- [x] macOS: `dist/Amarre.app` built with `cargo packager` (CONTRIBUTING.md) launches from Finder, and system notifications work as with the old development bundle.
- [x] macOS: with the app and the system both in French, the file picker (NSOpenPanel) is in French.
- [x] Windows installer, on a VM without WinFsp: a single UAC prompt (for WinFsp), then Amarre is installed and mounts a profile.
- [x] Windows installer, on the same VM now with WinFsp: no UAC prompt.
- [x] Windows installer, on a VM without WinFsp: declining the WinFsp UAC prompt shows a message in the installer's language (English or French), the install continues, and the app shows the WinFsp link when mounting.
- [x] Windows update (passive install) on a VM without WinFsp: no UAC prompt.
- [x] Windows installer: SmartScreen warns about an unrecognized app (the installer is not signed); this is expected.
- [x] Windows uninstall: Amarre's files and shortcuts are removed. Known limit, not fixed: the launch-at-login `Run` value stays in the registry.
- [x] Updater (release built with `--features updater`, older version installed): about a minute after launch the tray shows "Update to <version>…" above "Quit"; the dialog shows Cancel and Install, and Cancel keeps the entry.
- [x] Updater, network cut before clicking Install: an error toast and notification appear, every volume stays mounted, and the tray entry stays.
- [x] Updater, Install with a mounted profile: the volume unmounts, then macOS replaces `/Applications/Amarre.app` and reopens it on the new version; Windows runs the passive installer (progress bar, no UAC) and restarts Amarre.
- [x] Updater, macOS: Amarre opened straight from the mounted DMG shows no update entry, even with a newer release published.
- [x] Check for Updates…, macOS (debug build with `--features updater` in a `.app` on a writable volume): the Amarre menu lists it under About, and About shows it next to the version. On the latest version it shows "Amarre is up to date" with that version; on an older one, About's button opens the Cancel/Install update dialog. Not yet checked on Windows (About only).

## UI redesign

Spec: `docs/superpowers/specs/2026-12-10-refonte-interface-design.md`. It replaces the tinted status card and the separate About dialog checked above. Checks without a platform prefix run on both platforms, in light and dark themes, in French and in English.

- [x] At 720 × 480, the detail header shows the name, the status pill and the actions without truncation or horizontal overflow: the pill wraps under the name, whole; the route `user@host:path → mount point` wraps too, in monospace. Same in French and in English, with "Mounted · read-only (server without fsync) · 3 min".
- [ ] The status pill and the sidebar tile badge show each state's shape (● mounted, spinning ring while connecting, reconnecting and unmounting, ▲ failed, ○ unmounted), in light and dark themes; the pill is neutral when unmounted; a failure shows "Failed" in the pill and the full cause under the route. Partial: the unmounting ring was not observed on either platform, nor the reconnecting ring on Windows; the rest passed on both.
- [x] When mounted, the `folder-open` button opens the mount point and its tooltip reads "Open in Finder" (macOS) or "Open in Explorer" (Windows); no open button when failed.
- [x] A long host name in the sidebar subtitle: record how the text is truncated (ellipsis, clipping) and that the badge and name stay readable.
- [x] The form shows the Server, Authentication and Mount sections; the port field takes digits only; the password method shows its help text.
- [x] macOS: the "?" help beside "Hide macOS files" opens on hover and from the keyboard (Tab to it, then Enter or Space); with the option on, the warning about Finder tags and comments stays visible under the row.
- [x] Windows: the Mount section's Drive letter / Folder segment switches between the letter list and the folder field with "Choose…".
- [x] Settings shows five sections (General, Appearance, Connections, Support, About); `↑` / `↓` move in the section column, Tab reaches the panel; without the updater (or from a read-only DMG) Support shows the version without "Check Now".
- [x] With the updater (`--features updater`, writable volume): Settings › Support › "Check Now" reports "Amarre is up to date" on the latest version and opens the update dialog on an older one.
- [x] Appearance: the three theme thumbnails (System, Light, Dark) can be selected with the keyboard alone, with a visible focus.
- [x] "About Amarre" from the app menu opens Settings on About (64 px logo, name, version, licence, links, WinFsp notice on Windows, scrolling third-party licences). Also open it while Settings is already open: record what happens.
- [x] Each dialog shows its icon tile: `key-round` for a password or passphrase, `shield-alert` for an unknown host key, `download` for an update, `triangle-alert` in `danger` for a changed host key, force unmount, unsaved changes and delete. The import dialog has no tile.
- [x] In risky dialogs (changed host key, force unmount, unsaved changes, delete), "Cancel" is the primary button.
- [ ] Password and passphrase prompts: the "Remember in Keychain" (macOS) or "Remember in Credential Manager" (Windows) box is unchecked by default and absent when the vault cannot store the secret.
- [x] Import dialog with many hosts in `~/.ssh/config`: the list scrolls and stays inside the dialog frame; "Import N" counts the checked hosts.
- [x] Empty screen, with and without importable hosts: logo, title, the per-OS sentence, "New Connection", and "Import N hosts" only when N > 0.

UI redesign gate:

- macOS build: local builds of `feature/ui-redesign` (debug binary, `cargo packager` bundle, and a debug build with `--features updater` in a `.app` on a writable volume), each run with its own `HOME` so the real configuration, `known_hosts` and `~/.ssh/config` stay untouched. macOS 27.2.1 on Apple silicon, system in French with an AZERTY keyboard.
- Windows build: installer of the release dry run of `feature/ui-redesign` (run 48610962351, version 2026.12.4), over 2026.12.2. Windows 11 Enterprise Evaluation (build 26100) in a VM without GPU, 1024 × 768, English UI with a French keyboard; the SSH servers were the test fixture's OpenSSH containers on another machine of the local network.
- Date: 2026-12-10, update dialog on Windows on 2026-12-11. Result: passed after fixes, with two checks left partial (unchecked above): the unmounting and Windows reconnecting rings, and the vault-absent case of the "Remember" box.
- Fixed during the gate and retested on macOS: the header actions stay together on the right when the pill wraps; the switch track reaches 3:1 on cards; the settings section titles are left-aligned; "Cancel" keeps its natural width in the delete and import dialogs; the "Hide macOS files" help wraps; the sidebar footer kept "New Connection" whole and pushed the settings gear out of a narrow sidebar (720 px window in French, on both platforms): the label now ends in an ellipsis and the gear stays. The last fix is in the release build, not in the Windows dry run.
- Notes:
  - Long host: the host ends in an ellipsis, the state after it stays whole (`192.168.1… · Mounted` at 720 px), the badge and the name stay readable.
  - Port: letters are dropped as they are typed; an out-of-range value shows "Enter a port between 1 and 65535 (SSH uses 22)".
  - Rings: seen while connecting and reconnecting on macOS and while connecting on Windows; no screenshot caught the unmounting ring on either platform (an unmount ends too fast).
  - Windows has no app menu and its tray menu has no About: About is reached through Settings › About, with the WinFsp notice. On macOS, "About Amarre" while Settings is open does nothing: Settings stays on its page, as for every menu action while a dialog is open (`open_in_main_window`).
  - The Windows release build has the updater, so its Support page shows "Check Now"; it reported "Amarre is up to date" for 2026.12.4 while that was the latest version. Once 2026.12.5 was out, "Check Now" on the same build opened "Update Amarre to 2026.12.5?" with the `download` tile, "Cancel" and "Install"; Cancel closed it without installing. The "Amarre is up to date" dialog shows an `info` tile.
  - Theme thumbnails: Tab moves the focus ring between them and Space selects; Enter closes Settings instead.
  - Windows: there is no force-unmount dialog, so that check ran on macOS only.
  - "Remember" box: unchecked by default in both prompts ("Remember in Keychain" on macOS; "Remember in Credential Manager" and "Mémoriser dans le Gestionnaire d'identification" on Windows). The vault-absent case was not produced: the Keychain and the Credential Manager were available.
  - Empty screen: on Windows, "Importer 30 hôtes" with 30 hosts in `~/.ssh/config` and no import button without the file; the sentence ends in "on this Mac" or "on this PC" per OS.
