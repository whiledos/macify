<p align="center">
  <img src="docs/logo.png" width="128" height="128" alt="Macify icon">
</p>

<h1 align="center">Macify</h1>

<p align="center">The look of macOS 27 Golden Gate on Windows 11, with real Liquid Glass over your live desktop.</p>

<p align="center">
  <a href="https://github.com/whiledos/macify/releases/latest"><b>⬇ Download</b></a>
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#what-you-get">What you get</a> ·
  <a href="#keyboard">Keyboard</a> ·
  <a href="#settings">Settings</a> ·
  <a href="#something-went-wrong">Help</a> ·
  <a href="#build-from-source">Build</a> ·
  <a href="CREDITS.md">Credits</a>
</p>

## Install

1. Download `Macify-X.X.X.exe` from the [latest release](https://github.com/whiledos/macify/releases/latest).
2. Run it. The setup is not signed, so Windows may warn you: choose **More info → Run anyway**.
3. Macify starts by itself. No administrator rights are needed.

**You need** Windows 11. The Dynamic Island also needs the Microsoft Edge WebView2 Runtime, which Windows 11 has.

**Coming from 1.5?** Run the new setup over it. A copy of your settings is made first, and the old programs are kept
in `%LOCALAPPDATA%\Macify\previous`.

**To remove it,** use **Windows Settings → Apps → Installed apps → Macify → Uninstall**. The Windows taskbar comes back.

## What you get

| | |
|---|---|
| **Dock** | Magnification, Genie and Scale minimizing, window previews, recent apps, autohide, five icon styles. |
| **Menu bar** | The menu of the app in front, the clock, status icons and the volume. |
| **Control Center** | Wi-Fi, Bluetooth, brightness and sound, with a panel for devices and per-app levels. |
| **Notifications** | Macify banners and a Notification Center. |
| **Spotlight** | Apps, files, settings and calculations, plus an Apps view. |
| **Finder** | A file manager in Liquid Glass. File Explorer stays available. |
| **App Switcher** | Alt+Tab through apps, with the windows of the selected one. |
| **Mission Control** | Every window as a live thumbnail, App Exposé and Hot Corners. |
| **Tiling** | Drag a window to an edge or a corner. |
| **Dynamic Island** | Music, calls and volume at the top of the screen. |

The interface is in English, Russian and Ukrainian. Macify uses the SF Pro font if you have it, and Segoe UI if not.

## Two displays

Choose **Extend** in Windows display settings. Macify follows the arrangement and scale of each screen,
including displays above or to the left of the primary one.

- Each display has a menu bar. The active one is brighter. Menus, Control Center and Notification Center open on the screen you use.
- There is one Dock. Rest the pointer against the bottom edge of the other screen for about 0.35 seconds to bring it there. The corners are reserved for Hot Corners.
- Mission Control groups windows by display. Spotlight opens on the pointer’s screen and Alt+Tab follows the active window.
- A fullscreen video or game hides the bars on its display. The other display stays available.
- Dynamic Island stays on the primary display. Genie animates windows on the same screen as the Dock. Windows on another screen minimize directly.

## Keyboard

| Keys | What they do |
|---|---|
| **Alt + Space** | Spotlight (can be changed in Settings). |
| **Alt + Tab** | Next app. **Shift** goes back. Turn it on in **Settings → App Switcher**. |
| **Alt + `** | Next window of the same app. |
| **← / →**, with Alt held | Previous or next app in the switcher. |
| **Q** / **H**, with Alt held | Quit or hide the selected app. |
| **Esc** | Close the switcher without switching. |
| **Ctrl + Alt + Shift + Esc** | Emergency exit: Macify quits and gives Windows its taskbar back. |

## Settings

Open them from the menu bar logo → **System Settings…**

| To change | Go to |
|---|---|
| Light or dark, accent colour, how clear the glass is | **Appearance** |
| Dock size, magnification, icon style, window previews | **Desktop & Dock** |
| Alt+Tab | **App Switcher** |
| Corners of the screen | **Mission Control & Hot Corners** |
| Less motion or transparency, more contrast | **Accessibility** |
| Start with Windows, language | **General** |

## Something went wrong

- **The taskbar is gone or the screen looks wrong:** press **Ctrl + Alt + Shift + Esc**, or run:

  ```powershell
  & "$env:LOCALAPPDATA\Macify\macify.exe" --restore
  ```

- **The App Switcher does not see a window:** windows running as administrator are hidden from it.
- **Found a bug?** [Open an issue](https://github.com/whiledos/macify/issues) and say what you did and what you saw.

Macify checks for a new release when it starts and asks before updating.

## Build from source

Rust (stable, MSVC) on Windows 11:

```powershell
cargo build --profile quick -p macify -p macify-island -p macify-apps -p macify-guard
```

| Command | What it does |
|---|---|
| `scripts\build-run.bat` | Builds and starts Macify from `target\quick`. |
| `scripts\test-all.bat` | Tests and a smoke test of the built programs. |
| `tools\build-installer.ps1` | Makes the setup (needs NSIS). |

<details>
<summary><b>How it is put together</b></summary>

| Program | What it does |
|---|---|
| `macify.exe` | The native shell: Dock, menu bar, Control Center, switcher, banners, tray, updates and panels. |
| `macify-apps.exe` | Finder and Settings, one process each. |
| `macify-island.exe` | The Dynamic Island, the only web view. |
| `macify-guard.exe` | Restores Windows if the shell dies. |

They talk over a named pipe that only the current user can open. No network port is opened.

| Path | What is there |
|---|---|
| `app/` | The four programs and the installer. |
| `apps/` | The Finder and Settings apps. |
| `crates/macify-ui` | The native UI engine. |
| `crates/macify-glass`, `macify-compositor` | Liquid Glass and the frame loop. |
| `crates/` (the rest) | Dock, menu bar, switcher, Spaces, files, audio, data and messages. |
| `ui/island` | The page of the Dynamic Island. |

</details>

## Credits

Built on other people's work: see [CREDITS.md](CREDITS.md). Macify is a free fan project, not affiliated with Apple.
