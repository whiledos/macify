# Macify 1.0

The look of macOS Tahoe on Windows 11, in one program: a Dock with magnification, a menu bar, Control Center,
Notification Center, Spotlight, Finder, an app switcher, Mission Control, banners and alerts, all on real Liquid
Glass drawn over the live desktop.

## Install

Run `Macify_1.0.0_x64-setup.exe`. It installs for the current user (no administrator rights) and:

- stops a running Macify, if any, so it can be updated in place;
- installs the SF Pro Text fonts (Medium, Semibold, Bold) for the current user, unless they are already installed;
- installs Macify and its watchdog (`macify-guard.exe`, which puts the taskbar back if Macify ever crashes);
- downloads the Microsoft Edge WebView2 runtime if Windows does not have it yet.

The Visual C++ runtime is built into the program, nothing else is needed. Uninstalling stops Macify and gives the
taskbar back; the fonts stay.

Emergency exit while Macify runs: **Ctrl+Alt+Shift+Esc**. From a command line, `macify.exe --restore` puts the
system back after a crash.

## Build

Rust (stable, MSVC) on Windows 11.

```bash
cargo build --profile quick -p macify -p macify-guard
```

`scripts\build-run.bat` builds, updates the installed copy and starts it; `scripts\test-all.bat` runs the Rust and UI
tests. The setup:

```bash
cargo install tauri-cli --version "^2" --locked
```

```bash
powershell -File tools\build-installer.ps1 -Fonts <folder with SF-Pro-Text-*.otf>
```

## Notes

`PLAN.md` is the plan and the honest status of every part (in Russian); `CREDITS.md` lists whose work Macify builds
on. The SF Pro fonts and the macOS icons are Apple's: this repository is private and they are for personal use.
