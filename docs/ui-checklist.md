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

## Windows

### App shell (Task 9)

- [ ] `amarre.exe`: the window opens centered at 900 × 600 with the custom title bar (minimize, maximize, close icons drawn), two empty panes, theme follows the OS.
- [ ] Windows 11 22H2 or later: Mica shows through the sidebar; the detail pane is opaque; any text stays readable.
- [ ] Switching the OS between light and dark changes the window's theme live.
- [ ] Dragging the divider resizes the sidebar between 180 and 400 px; the window cannot shrink below 720 × 480.
- [ ] Ctrl+W closes the window; the process stays alive (Task Manager).
- [ ] `amarre.exe --background` opens no window; the process stays alive.
- [ ] A second `amarre.exe` while one runs exits at once and the first one is untouched.
