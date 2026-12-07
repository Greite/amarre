# UI checklist

Manual checks an agent cannot perform (clicks, Dock, menus, dialogs, notifications). For gate 2, run all checks against the final `feature/app-gpui` build: a local build on macOS and the `amarre-windows` CI artifact on Windows 11. Check each box only after observing the expected behavior; record failures, unavailable checks (N/A) and their reasons in the result fields below each platform.

Use disposable test profiles, SSH credentials, configuration and mount points; back up existing `config.toml`, `~/.ssh/config` and `~/.ssh/known_hosts` before replacing them, and restore them afterwards. Use a reachable OpenSSH server with an authorized SSH key, a passphrase-protected key and a disposable password account for the connection and prompt checks. Quit Amarre before changing its files outside the app.

## macOS

- Build/version:
- OS version:
- Date:
- Gate 2 result and notes:

### App shell (Task 9)

Start with no profiles. Use `cargo run -p amarre` for the development binary and the development bundle (`bash scripts/macos-dev-bundle.sh`, then `open target/debug/Amarre.app`) for the Finder relaunch. Back up the test config before making it unreadable.

- [ ] `cargo run -p amarre`: the window opens centered at 900 × 600, transparent title bar with traffic lights, two empty panes (sidebar on the left), theme follows the OS.
- [ ] The sidebar is slightly translucent (blurred desktop behind it); the detail pane is opaque; the sidebar text, grey state lines included, stays readable over a dark window behind it in the light theme and over a white one in the dark theme.
- [ ] Switching the OS between light and dark changes the window's theme live.
- [ ] Dragging the divider resizes the sidebar between 180 and 400 points; the window cannot shrink below 720 × 480.
- [ ] Closing the window (red button or ⌘W) removes the Dock icon; the process stays alive (`pgrep -f amarre`).
- [ ] After closing the window, relaunching from the Finder or with `open` on the app brings the window back, in front, with the Dock icon.
- [ ] The menu bar shows an "Amarre" menu ending with "Quit Amarre" ("Quitter Amarre" in French).
- [ ] ⌘Q quits: the process ends.
- [ ] "Quit Amarre" from the menu quits: the process ends.
- [ ] Quit with a mounted volume kept busy (a Terminal `cd` into it): the detail view shows "Unmounting…" at once and the tray glyph follows; the process ends within 15 seconds.
- [ ] `amarre --background` opens no window and shows no Dock icon; the process stays alive. Note whether the Dock icon flashes briefly: the app switches to no Dock icon only once it runs, so a short flash is possible.
- [ ] A second `amarre` while one runs exits at once with code 0; the first one brings its window to the front (opening it if it was closed or started with `--background`) and its mounts are untouched.
- [ ] An unreadable `config.toml` is set aside as `config.invalid-<secs>.toml` and the window shows a notification naming that file.

### Tray (Task 10)

Needs at least two profiles in `config.toml` (create them with the profile form), with working remote folders and distinct mount points; one should need a secret or host-key prompt.

- [ ] The menu bar shows a ring icon that follows the menu bar's light or dark appearance.
- [ ] Its menu lists the profiles in config order, each as "○ <name>", then a separator, "Unmount All", "Open Amarre…", a separator and "Quit" (French: « Tout démonter », « Ouvrir Amarre… », « Quitter »). A name with `&` shows it literally.
- [ ] Clicking a profile mounts it: its glyph goes ◌ then ●; clicking it again unmounts it (◌ then ○). A profile that needs a password or a host key opens the window.
- [ ] With the menu open, ⌘1 toggles the first profile; ⌘1…⌘9 are shown next to the first nine entries.
- [ ] While a mount is reconnecting (turn the Wi-Fi off), the icon shows a dot in its bottom-right corner and the entry shows ◌; a failed mount shows ▲ and keeps the dot; the dot goes away once nothing is reconnecting or failed.
- [ ] "Unmount All" unmounts every mounted profile.
- [ ] "Open Amarre…" opens the window, or brings it to the front.
- [ ] "Quit" unmounts everything, removes the icon and ends the process.

### Sidebar (Task 11)

Same profiles as the tray, plus one with `host = "127.0.0.1"`, `port = 1` (fails at once). For the empty-screen check use no profiles and no concrete hosts in `~/.ssh/config`.

- [ ] Each row shows the state shape, the name and the state line in grey: ○ Unmounted, ◌ (turning) while connecting, ● Mounted, ▲ red on failure; the state reads without color.
- [ ] At launch the first profile is selected and the filter field has focus; ⌘F puts the focus back in it from anywhere in the window.
- [ ] Typing in the filter narrows the list by name, host or user, ignoring case; the selection stays while its profile is visible; clearing the field shows every profile again.
- [ ] ↑ and ↓ move the selection (from the filter field too); Enter mounts the selected profile, Enter again unmounts it. A click selects without mounting. With a filter that matches nothing, Enter does nothing; Escape in the filter keeps the selected row highlighted.
- [ ] Tab and Shift+Tab reach the filter, "New Connection" and the Settings button; the focused button shows a focus ring; the filter field shows its caret.
- [ ] Hovering the Settings icon shows the "Settings" tooltip ("Réglages" in French); "New Connection" shows its ⌘N shortcut in its tooltip.
- [ ] With System Settings → Accessibility → Display → Reduce motion on, the connecting spinner is static.
- [ ] With no profiles: "No connections" ("Aucune connexion") and a "New Connection" button, no import button when no concrete SSH hosts exist.

### Profile form (Task 12)

Use the tray profiles, an empty writable mount folder, a non-empty folder and an existing private key; keep one profile mounted for the save/delete checks.

- [ ] Selecting a profile shows its form on the right: Name, Host, Port (with − and + steppers), User, Remote folder, Mount point with "Choose…", Authentication (SSH agent, Key, Password), "Mount at launch", "Hide macOS files (._*, .DS_Store)" with its description; "Delete" and "Save" stay visible at the bottom while the fields scroll.
- [ ] Mount point "Choose…" opens a folder picker; the chosen folder fills the field. Choosing Key shows "Private key" with "Choose…", which opens a file picker; the chosen file fills the field.
- [ ] Errors show in red under their field as you type, and say what to do: empty name, host, user or remote folder; port 0 or above 65535 (letters cannot be typed; record what the port field does with 65536: shows the error, or clamps the value to 65535); a relative mount point; a folder with files in it (a lone `.DS_Store` is fine); a mount point used by another profile; a missing key file.
- [ ] "Save" is disabled until something changes and while an error shows; ⌘S saves like the button, then "Save" is disabled again. Saving a mounted profile shows "Applied at next mount".
- [ ] "Delete" asks for confirmation (dialog appears without animation, "Delete" in red, "Cancel"); Cancel keeps the profile, Delete removes it from the list (a mounted one is unmounted first).
- [ ] In the delete dialog, focus opens on "Cancel"; Enter and Escape both cancel (the profile stays). "Delete" works only by a click, or Tab then Space.
- [ ] ⌘N (or "New Connection") shows a new draft: "New Connection", port 22, your user name, remote folder `~`, mount point `~/Mounts/New Connection`, SSH agent; nothing is saved until "Save", which then selects the new profile in the list.

### Detail view (Task 13)

Against a reachable local sshd (e.g. the engine's test image `amarre-test-sshd`, its host key in `~/.ssh/known_hosts`), plus a profile on `127.0.0.1` port 1 and a password profile for the draft test.

- [ ] Above the form: the profile name, then `user@host:path` in monospace, then a card with the state shape and text, the mount point in monospace, "Mount" and "Open" (disabled).
- [ ] "Test" sits next to "Save"; clicking it shows a spinner with "Testing…" under the form while "Test" is disabled, then "Connection successful" in green. On the port-1 profile it shows the full error in red ("The server cannot be reached. Check the host, the port and your network, then try again."). Editing any field afterwards hides the result.
- [ ] While unmounting, "Unmount" is disabled.
- [ ] "Test" on a draft whose host or user differs from the saved profile asks for the password or passphrase without "Remember" (password profiles; needs the prompt dialog of Task 14).
- [ ] "Mount" mounts: the card shows ● "Mounted for 0 s", the live mount point, and the button becomes "Unmount"; "Open" is enabled.
- [ ] "Open" and ⌘O open the mounted folder in the Finder; ⌘O does nothing while unmounted.
- [ ] Left alone, the mount time advances by itself ("for 1 min", "for 2 min"…) without moving the mouse.
- [ ] "Unmount" unmounts: back to ○ "Unmounted" with "Mount".
- [ ] Mounting the port-1 profile shows ▲ "Failed · server unreachable", the full error in red and "Retry", which mounts again.
- [ ] ⌘N with one profile selected: the sidebar highlights nothing; clicking that profile (or any other) leaves the draft and shows its detail. Draft edits are dropped without asking.

### Prompt dialogs (Task 14)

Against the local sshd of Task 13, with a password profile and a key profile whose key has a passphrase. Every dialog appears without animation and its buttons are labelled in the app's language.

- [ ] Unknown host (remove the server's line from `~/.ssh/known_hosts`), then "Mount": "Unknown host: <host>" with the SHA256 fingerprint in monospace, which can be selected and copied; Enter (or "Trust") mounts and adds the key; Escape (or "Cancel") fails with "unknown server key".
- [ ] Changed key (replace the key in the server's `known_hosts` line with another valid key): a warning triangle, "Server key changed: <host>", the saved and the new fingerprints and the risk explained. Enter cancels, Escape cancels, and Enter with "Replace Key" focused (Tab) still cancels; "Replace Key" (red) replaces the key only on a click or on Tab then Space.
- [ ] Password: "Password for <name>" with a masked field, the eye button that shows it, and "Remember" unchecked; typing it and pressing Enter (or "Connect") mounts. Escape (or "Cancel") fails without asking again.
- [ ] With "Remember" checked, unmount then mount again: no password asked. A draft whose host differs (Test) shows no "Remember".
- [ ] Passphrase: "Passphrase for <name>" with the key path in monospace above the field; the rest as for a password.
- [ ] Two profiles asking at once (mount both from the tray): their dialogs come one after the other, each for its own profile.
- [ ] A prompt left open while the worker dies (`pkill -f 'amarre --mount'`): the dialog closes by itself.
- [ ] With the window closed, a mount from the tray that needs a password opens the window with its dialog.
- [ ] Closing the window with the red button while a password dialog is open cancels it: the mount fails at once (no endless "Connecting…" in the tray), and the next mount that needs a password opens the window again. ⌘W does nothing while a dialog is shown (a modal blocks it, as in other macOS apps).
- [ ] Force unmount: open the mounted folder in the Terminal (`cd` into it), then "Unmount": "Force unmount <name>?" with "Files are open on <name>. Forcing the unmount may lose unsaved changes." Enter and Escape cancel (the volume stays mounted); "Force" (red) unmounts.

### Import from ~/.ssh/config (Task 15)

With no profile and a `~/.ssh/config` holding a few concrete hosts (one with `User` and `IdentityFile`, one without either). The dialog appears without animation and its buttons are labelled in the app's language.

- [ ] The empty screen shows "Import N hosts" (tooltip "Import from ~/.ssh/config") under "New Connection", N being the number of concrete `Host` aliases; with one host it reads "Import 1 host"; without `~/.ssh/config` (or without a concrete host) the button is absent.
- [ ] Clicking it opens "Import from ~/.ssh/config": one checked box per host with its alias and `user@host:port` in monospace (the session's user when `User` is absent). Unchecking a box lowers the count of "Import N"; with every box unchecked the button is disabled. "Cancel" and Escape close without importing.
- [ ] "Import N" creates one profile per checked host and selects the first: name = alias, remote path "~", mount point ~/Mounts/<alias> (distinct, "<alias> 2" when taken; a `/` in the alias becomes `-`), key authentication with the `IdentityFile` when that file exists, the SSH agent otherwise.
- [ ] A second import (Settings, Task 16) no longer offers the imported hosts; when every host is imported it shows "No new host in ~/.ssh/config." and only "Cancel".

### Settings, launch at login, About (Task 16)

Launch from the development bundle, with a working profile set to mount at launch; use a disposable account or restore LaunchAgents permissions and disable launch at login when finished. Have concrete unimported hosts in `~/.ssh/config` for the import check. Every dialog appears without animation and its buttons are labelled in the app's language.

- [ ] The "Amarre" menu shows "About Amarre", "Settings…", a separator, then "Quit Amarre" (French: « À propos d'Amarre », « Réglages… », « Quitter Amarre »); each opens its dialog over the window. With a dialog already open (a password prompt, Settings), choosing either does nothing.
- [ ] The sidebar's Settings button opens "Settings": "Launch at login" switch, "Language" (Automatic, Français, English), "Theme" (System, Light, Dark), "Open Logs Folder", "Import from ~/.ssh/config" and "About Amarre".
- [ ] Turning "Launch at login" on creates `~/Library/LaunchAgents/io.github.greite.amarre.plist` (runs the executable with `--background`); turning it off removes it.
- [ ] With `~/Library/LaunchAgents` made read-only (`chmod a-w`, restored afterwards), turning "Launch at login" on shows the error "Launch at login could not be changed" and the switch stays off.
- [ ] With "Launch at login" on and a profile with "Mount at launch", log out and back in: Amarre starts with no window and no Dock icon, its tray icon appears and the profile is mounted. On Wi-Fi the network may not be up yet: auto-mount has no retry in v1, so the profile may show as failed (▲); use a wired network, or click "Retry", and record it.
- [ ] Picking "English" then "Français" switches the window, the open dialog, the tray menu and the "Amarre" menu at once; "Automatic" follows the system language. The choice survives a restart.
- [ ] Picking "Dark", "Light" then "System" changes the theme at once; "System" follows the OS again when it switches. The choice survives a restart.
- [ ] "Open Logs Folder" opens `~/Library/Application Support/amarre/logs` in the Finder (created if missing), holding the `app.*.log` and worker logs.
- [ ] "Import from ~/.ssh/config" closes Settings and opens the import dialog.
- [ ] "About Amarre" shows the name, "Version 0.1.0", "License: MIT OR Apache-2.0", the repository link (opens the browser) and the BSD-3-Clause notices, `nfs3_server` included, in a scrolling list.

### Notifications (Task 17)

System notifications need the development bundle: `bash scripts/macos-dev-bundle.sh`, then launch with `open target/debug/Amarre.app` (quit any `cargo run` instance first). Full-disk failure: a mounted profile whose remote folder sits on the throwaway 64 MiB disk image of plan 1 (`/Volumes/amarre-small`, served by the local sshd).

- [ ] First notice after launching the bundle: macOS asks to allow notifications from "Amarre"; allow them, then trigger the failure again (the notice posted while macOS was asking is probably not shown).
- [ ] Filling the mounted folder (copy a file larger than 64 MiB into it) shows a red toast in the window, "A write failed on <name>" with the path and cause, and a system notification with the same text.
- [ ] Repeated failures on the same profile keep one toast and one entry in Notification Center for that profile (the newest replaces the older), not a burst.
- [ ] With the window closed (⌘W), the same failure still shows the system notification; clicking it opens the window with that profile selected. With the window open on another profile, clicking it selects the failing profile.
- [ ] An unreadable `config.toml` (as in Task 9) also posts a system notification "The settings file could not be read"; clicking it opens the window.

## Windows

- Build/version (CI run/artifact):
- OS version:
- Date:
- Gate 2 result and notes:

Extract `amarre-windows` to a stable location, install [WinFsp](https://winfsp.dev/rel/) 2.1 or later, and use a local sshd with a writable test folder. For checks referring to macOS, use the equivalent Windows paths and shortcuts. The opaque fallback check below is N/A on Windows 11 22H2 or later unless an older system is also available.

### App shell (Task 9)

Start with no profiles and no running Amarre process.

- [ ] `amarre.exe`: the window opens centered at 900 × 600 with the custom title bar (minimize, maximize, close icons drawn), two empty panes, theme follows the OS.
- [ ] Windows 11 22H2 or later: Mica shows through the sidebar; the detail pane is opaque; any text stays readable.
- [ ] Windows 10, or Windows 11 before 22H2 (build < 22621): the window is opaque, nothing from the desktop or other windows shows through the sidebar.
- [ ] Switching the OS between light and dark changes the window's theme live.
- [ ] Dragging the divider resizes the sidebar between 180 and 400 px; the window cannot shrink below 720 × 480.
- [ ] Ctrl+W closes the window; the process stays alive (Task Manager).
- [ ] `amarre.exe --background` opens no window; the process stays alive.
- [ ] A second `amarre.exe` while one runs exits at once; the first one brings its window to the front (opening it if it was closed or started with `--background`) and its mounts are untouched.

### Tray (Task 10)

Create at least ten disposable profiles with distinct mount points; use two working profiles for mounting and a prompt-requiring profile as on macOS.

- [ ] The notification area shows a blue ring icon, readable on light and dark taskbars.
- [ ] Its menu lists the profiles as "1 ○ <name>"… with the digit underlined; pressing "1" with the menu open toggles the first profile; the 10th entry has no digit.
- [ ] Clicking a profile mounts it, clicking it again unmounts it; the glyph follows (◌, ●, ○).
- [ ] While a mount is reconnecting or failed, the icon shows a dot in its bottom-right corner.
- [ ] "Unmount All", "Open Amarre…" and "Quit" behave as on macOS; "Quit" removes the icon.

### Sidebar (Task 11)

Use the tray profiles and a failing profile (`127.0.0.1`, port 1); clear profiles and concrete SSH hosts for the empty-screen check.

- [ ] Rows, filter, ↑ ↓ Enter, Tab focus (ring on buttons, caret in the filter) and the empty screen behave as on macOS, with Ctrl+F and Ctrl+N.
- [ ] The sidebar text stays readable over Mica in light and dark themes (secondary grey line included).
- [ ] With Settings → Accessibility → Visual effects → Animation effects off, the connecting spinner is static.

### Profile form (Task 12)

Use the tray profiles, free and taken drive letters, empty and non-empty test folders and an existing private key.

- [ ] Mount point offers "Drive letter" and "Folder": "Drive letter" shows a list of free letters (labelled "Choose a letter"), "Folder" a path with "Choose…" (folder picker).
- [ ] A new draft (Ctrl+N) gets the highest free letter, from Z: down; a letter used by another profile or already in use shows an error under the field.
- [ ] Folder mode: a missing parent folder, a non-empty folder (even one holding only `.DS_Store`) or a file shows an error; an absent folder whose parent exists is accepted.
- [ ] Key picker, inline errors and Ctrl+S behave as on macOS; in the delete dialog Enter and Escape cancel, "Delete" works only by a click or Tab then Space. There is no "Hide macOS files" switch.

### Detail view (Task 13)

Use a working SSH profile and a port-1 profile, as in the macOS detail view.

- [ ] Header, state card, "Test" with its result, "Mount"/"Unmount"/"Retry" and the mount time behave as on macOS; the mount point shows "Z:" (mounted or not) for a drive letter, or the folder.
- [ ] "Open" and Ctrl+O open the mounted drive or folder in the Explorer.

### Prompt dialogs (Task 14)

Use disposable `known_hosts` entries and the password and passphrase-protected key profiles from the macOS prompt prerequisites.

- [ ] Unknown host, changed key (Enter, Escape and Tab then Enter cancel; only a click or Tab then Space on "Replace Key" replaces it), password and passphrase with "Remember" behave as on macOS. There is no force unmount dialog on Windows.

### Import from ~/.ssh/config (Task 15)

Start with no profiles and concrete hosts in `%USERPROFILE%\.ssh\config`, including one with `User` and `IdentityFile`; for the shortage check, have more checked hosts than available drive letters.

- [ ] With `%USERPROFILE%\.ssh\config`, the empty screen's "Import N hosts", the dialog, the created profiles (each on its own free drive letter, from Z: down) and a second import behave as on macOS.
- [ ] With fewer free drive letters than checked hosts, "Import N" creates one profile per free letter and shows a warning "<k> hosts were not imported" that says to free a drive letter or use a folder mount point.

### Settings, launch at login, About (Task 16)

Run the extracted executable from its stable path; set a working profile to mount at launch and have concrete unimported SSH hosts. Disable launch at login when finished.

- [ ] Settings opens from the sidebar's Settings button; its controls, the language and theme switches and "Import from ~/.ssh/config" behave as on macOS.
- [ ] Turning "Launch at login" on creates the value `io.github.greite.amarre` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (the executable with `--background`); turning it off removes it.
- [ ] With "Launch at login" on and a profile with "Mount at launch", sign out and back in: Amarre starts with no window, its tray icon appears and the profile is mounted. On Wi-Fi the network may not be up yet: auto-mount has no retry in v1, so the profile may show as failed (▲); use a wired network, or click "Retry", and record it.
- [ ] "Open Logs Folder" opens `%APPDATA%\amarre\logs` in the Explorer.
- [ ] "About Amarre" (in Settings) shows the version, the license, the repository link, "WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos" with the link https://github.com/winfsp/winfsp, and the BSD-3-Clause notices (`sha1_smol` included, no `nfs3_server`).

### Notifications (Task 17)

Use a mounted profile exporting a disposable 64 MiB VHD through local sshd, provisioned as in the CI Windows job; never fill a real disk. Enable Windows notifications for Amarre.

- [ ] The plan-1 full-disk failure (64 MiB VHD as `S:`, `WriteFile` then `CloseHandle` without flush on the mounted drive) shows the red toast in the window and a Windows notification from "Amarre" with the same text (no bundle or installer needed).
- [ ] Repeated failures on the same profile replace its notification instead of stacking; clicking the notification opens the window on that profile, also when the window was closed. Clicking it later from the Action Center (after the banner timed out) may do nothing: record it.
