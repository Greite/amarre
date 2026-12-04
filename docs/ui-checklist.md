# UI checklist

Manual checks an agent cannot perform (clicks, Dock, menus, dialogs, notifications). Run on a build of `feature/app-gpui`; each UI task adds its lines.

## macOS

### App shell (Task 9)

- [ ] `cargo run -p amarre`: the window opens centered at 900 × 600, transparent title bar with traffic lights, two empty panes (sidebar on the left), theme follows the OS.
- [ ] The sidebar is slightly translucent (blurred desktop behind it); the detail pane is opaque; any text stays readable.
- [ ] Switching the OS between light and dark changes the window's theme live.
- [ ] Dragging the divider resizes the sidebar between 180 and 400 points; the window cannot shrink below 720 × 480.
- [ ] Closing the window (red button or ⌘W) removes the Dock icon; the process stays alive (`pgrep -f amarre`).
- [ ] After closing the window, relaunching from the Finder or with `open` on the app brings the window back, in front, with the Dock icon.
- [ ] The menu bar shows an "Amarre" menu with "Quit Amarre" ("Quitter Amarre" in French) only.
- [ ] ⌘Q quits: the process ends.
- [ ] "Quit Amarre" from the menu quits: the process ends.
- [ ] `amarre --background` opens no window and shows no Dock icon; the process stays alive.
- [ ] A second `amarre` while one runs exits at once with code 0 and the first one is untouched.
- [ ] An unreadable `config.toml` is set aside as `config.invalid-<secs>.toml` and the window shows a notification naming that file.

### Tray (Task 10)

Needs at least two profiles in `config.toml` (the profile form comes with Task 12).

- [ ] The menu bar shows a ring icon that follows the menu bar's light or dark appearance.
- [ ] Its menu lists the profiles in config order, each as "○ <name>", then a separator, "Unmount All", "Open Amarre…", a separator and "Quit" (French: « Tout démonter », « Ouvrir Amarre… », « Quitter »). A name with `&` shows it literally.
- [ ] Clicking a profile mounts it: its glyph goes ◌ then ●; clicking it again unmounts it (◌ then ○). A profile that needs a password or a host key opens the window.
- [ ] With the menu open, ⌘1 toggles the first profile; ⌘1…⌘9 are shown next to the first nine entries.
- [ ] While a mount is reconnecting (turn the Wi-Fi off), the icon shows a dot in its bottom-right corner and the entry shows ◌; a failed mount shows ▲ and keeps the dot; the dot goes away once nothing is reconnecting or failed.
- [ ] "Unmount All" unmounts every mounted profile.
- [ ] "Open Amarre…" opens the window, or brings it to the front.
- [ ] "Quit" unmounts everything, removes the icon and ends the process.

## Windows

### App shell (Task 9)

- [ ] `amarre.exe`: the window opens centered at 900 × 600 with the custom title bar (minimize, maximize, close icons drawn), two empty panes, theme follows the OS.
- [ ] Windows 11 22H2 or later: Mica shows through the sidebar; the detail pane is opaque; any text stays readable.
- [ ] Switching the OS between light and dark changes the window's theme live.
- [ ] Dragging the divider resizes the sidebar between 180 and 400 px; the window cannot shrink below 720 × 480.
- [ ] Ctrl+W closes the window; the process stays alive (Task Manager).
- [ ] `amarre.exe --background` opens no window; the process stays alive.
- [ ] A second `amarre.exe` while one runs exits at once and the first one is untouched.

### Tray (Task 10)

- [ ] The notification area shows a blue ring icon, readable on light and dark taskbars.
- [ ] Its menu lists the profiles as "1 ○ <name>"… with the digit underlined; pressing "1" with the menu open toggles the first profile; the 10th entry has no digit.
- [ ] Clicking a profile mounts it, clicking it again unmounts it; the glyph follows (◌, ●, ○).
- [ ] While a mount is reconnecting or failed, the icon shows a dot in its bottom-right corner.
- [ ] "Unmount All", "Open Amarre…" and "Quit" behave as on macOS; "Quit" removes the icon.
