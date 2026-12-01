<p align="center">
  <img src="docs/icon.png" width="128" height="128" alt="Macify icon">
</p>

<h1 align="center">Macify</h1>

<p align="center">
  The look of macOS 27 Golden Gate on Windows 11, in one program.<br>
  A Dock, a menu bar, Control Center, Spotlight, Finder, an App Switcher and Mission Control,<br>
  all on real Liquid Glass drawn over the live desktop.
</p>

<p align="center">
  <a href="https://git.whiledo.xyz/whileAI/macify/releases"><b>Download</b></a> ·
  <a href="#install">Install</a> ·
  <a href="#keyboard">Keyboard</a> ·
  <a href="#build">Build</a> ·
  <a href="https://git.whiledo.xyz/whileAI/macify/src/branch/main/CREDITS.md">Credits</a>
</p>

---

> **This is the `v2` branch**, the work towards Macify 2.0 (now **alpha 2**). It is not released and has no setup
> yet; what [Releases](https://git.whiledo.xyz/whileAI/macify/releases) offer is 1.5. Macify is split into separate
> processes (see [Build](#build)) and draws its windows with its own native engine: Settings, Spotlight, Sound, the
> Notification Center and the Glass Lab are native; Finder is still a web page, and the new apps are not written yet.

## What you get

| | |
|---|---|
| **Dock** | Magnification, bouncing launches, the Genie and Scale effects, running indicators, recent apps, drag to reorder or remove, autohide. Icon styles: Default, Light, Dark, Clear (Liquid Glass) and Tinted. |
| **Window previews** | Rest the pointer on an app with two or more windows: after a moment a glass frame rises over its icon with every window as a live picture and its title under it. Click one to bring it forward. |
| **Menu bar** | The app menu of the window in front, the clock, the status icons and the volume. |
| **Control Center** | Wi-Fi, Bluetooth, sound, brightness and the rest, in Liquid Glass. A Sound panel with devices and per-app levels. |
| **Notifications** | Banners for the notifications of other programs, Notification Center, and alerts in place of Windows message boxes. |
| **Spotlight** | Apps, files, settings and calculations, and an Apps view (Launchpad). |
| **Finder** | Macify's own file manager with Liquid Glass windows, or File Explorer if you prefer. |
| **App Switcher** | Alt+Tab through apps, not windows, most recently used first. The selected app's windows are shown under the row of apps, with their titles; pick one without touching the mouse. |
| **Mission Control** | Every window as a live thumbnail; App Exposé for one app; Hot Corners. |
| **Tiling** | Drag a window to an edge or a corner of the screen to tile it. |
| **Dynamic Island** | Music, calls and volume in an island at the top of the screen. |
| **Settings** | One window for all of it, in English, Russian or Ukrainian, with search; Windows' own pages show their current state. |

## Install

Download the setup from [Releases](https://git.whiledo.xyz/whileAI/macify/releases): the file is called
`Macify-X.X.exe` (for example `Macify-1.1.exe`). It installs for the current user, without administrator rights, and:

- stops a running Macify, if any, so it can be updated in place;
- installs the SF Pro Text fonts (Medium, Semibold, Bold) for the current user, unless they are already there;
- installs Macify and its watchdog (`macify-guard.exe`, which puts the taskbar back if Macify ever crashes);
- downloads the Microsoft Edge WebView2 runtime if Windows does not have it yet.

The Visual C++ runtime is built into the program; nothing else is needed. Uninstalling stops Macify and gives the
taskbar back; the fonts stay.

## Keyboard

### App Switcher

Switch it on in **Settings → App Switcher**. Hold **Alt** the whole time; three keys do everything:

| Keys | What they do |
|---|---|
| **Alt + Tab** | Next app (**Shift** goes back). A quick tap switches to the previous app without showing anything. |
| **Alt + `** | Next window of the selected app (**Shift** goes back). **↓ / ↑** do the same. |
| **← / →** | Previous / next app. |
| Let go of **Alt** | Bring the selected app forward, or only the picked window. |
| **Q** / **H** | Quit / hide the selected app. |
| **Esc** | Close the switcher without switching. |

Outside the switcher, **Alt + `** goes through the windows of the app in front.

### Everything else

| Keys | What they do |
|---|---|
| **Alt + Space** | Spotlight (the shortcut can be changed in Settings). |
| **Ctrl + Alt + Shift + Esc** | Emergency exit: Macify quits and gives Windows its taskbar back. |

From a command line, `macify.exe --restore` puts the system back after a crash.

## Settings worth knowing

- **Desktop & Dock → Show window previews on hover** and **Window preview delay** (1 s by default).
- **App Switcher → Show the windows of the selected app**: the window cards in Alt+Tab. They appear one after
  another once an app has stayed selected for a moment (**Windows appear after**, 0.5 s by default); **`** shows
  them at once.
- **Appearance → Liquid Glass**: from Clear to Tinted.
- **Desktop & Dock → Icon style**: Default, Light or Dark, plus Clear and Tinted.

## Build

Rust (stable, MSVC) on Windows 11.

```bash
cargo build --profile quick -p macify -p macify-island -p macify-web -p macify-apps -p macify-guard
```

`scripts\build-run.bat` builds every program and starts the new `macify.exe` from `target\quick` (the installed
Macify is left alone); `scripts\test-all.bat` runs the Rust tests, a smoke test of the built programs and the UI tests.
`scripts\kit-demo.bat` shows the control gallery of the UI engine (`kit-demo prototype` its test window).
`cargo run --release -p macify-measure` measures what a running Macify uses. `MACIFY_WEB_UI=1` shows the old web
screens instead of the native ones, for comparing them.

The 2.0 setup is not built yet. Setups of 1.5 are made on the `main` branch.

### Processes

| Program | What it does |
|---|---|
| `macify.exe` | The native shell: Dock, menu bar, menus, Control Center, banners, App Switcher, Mission Control, tray, updates, and the panels: Spotlight, Sound, Notification Center and the Glass Lab. It runs the others and restarts one that fails. |
| `macify-island.exe` | The Dynamic Island, while it is switched on. |
| `macify-web.exe` | Finder, still a web page; started when wanted, closed after two idle minutes. |
| `macify-apps.exe` | One process per native app: Settings so far. |
| `macify-guard.exe` | The watchdog that restores Windows if the shell dies. |

They talk over a named pipe that only the current user can open; no network port is opened.

### Layout

| Path | What is there |
|---|---|
| `app/shell`, `app/island`, `app/web`, `app/apps`, `app/guard` | The programs above. |
| `apps/settings` | The Settings app. |
| `crates/macify-ui` | The native UI engine: windows, layout, controls, text and IME, animations, accessibility. |
| `crates/macify-panels` | Spotlight, Sound, the Notification Center and the Glass Lab on that engine. |
| `crates/macify-audio` | Windows' sound devices and levels. |
| `crates/macify-ipc` | The messages between them. |
| `crates/macify-store` | Data: SQLite with migrations and backups, the copy of 1.5's settings, secrets. |
| `crates/macify-compositor` | The native thread that owns every glass surface and the frame loop. |
| `crates/macify-glass` | Liquid Glass: desktop capture, the glass shader, the look. |
| `crates/macify-dock` | The Dock, its icons and the Genie effect. |
| `crates/macify-menubar` | The menu bar, its menus and Control Center. |
| `crates/macify-switcher` | The App Switcher, its keyboard hook, and the window cards the Dock shares. |
| `crates/macify-spaces` | Mission Control, Hot Corners and tiling. |
| `crates/macify-notify` | Banners, alerts and the volume overlay. |
| `ui/` | The web pages of the island and of Finder (and the old screens kept for comparison until Finder is native). |
| `tools/measure` | `macify-measure`. |

See [CREDITS.md](CREDITS.md) for whose work Macify builds on.
