# Credits

Macify is built on other people's work.

## Tahoe Dock — vexar

vexar's Tahoe Dock gave Macify its base: the native dock, menu bar, popup menus, Control Center, Genie
minimize/restore, screenshot mode, tray host and the first glass shader. That base was first modified, then reworked
completely; what is in `crates/macify-winshell`, `macify-glass`, `macify-dock`, `macify-menubar` and
`macify-compositor` today grew out of it.

*Licence:* upstream ships an MIT licence only for `dock/companion` and says that it does not extend to the rest of
the dock. vexar agreed to this repository being public and helps with the project
([Discord](https://discord.com/users/1387821227699208375)).

## Islet — vexar

The base of the Dynamic Island: `ui/island` started as Islet's frontend (taken from `Islet.exe`) and
`app/island` (formerly `crates/macify-island`) as a backend reconstructed from it; both were modified and later
reworked. Same licence status as above.

## MacOS Minimize Animation 3.2.1 — Abdullah Masood

Behavioural reference for the minimize animation (also credits Potassiumuncher and MrCrustyToast), as stated in
Tahoe Dock's `companion/NOTICE.txt`. No code from it is included.

## Apple

macOS 27 Golden Gate is Apple's design. Macify re-implements its look; no Apple code or binaries are included.

- **Liquid Glass and the Dock's magnification:** numbers and formulas studied from macOS 27.2.1 (RenderBox glass
  shaders, MenuBarAgent's glass settings, the Dock's fisheye curve), re-implemented in
  `crates/macify-glass/src/recipe.rs` and `crates/macify-dock/src/fisheye.rs`.
- **Design files:** the menu bar, Dock, context menus and alerts follow Apple's macOS design templates (Desktop
  Templates, Context, Alerts); the menu bar symbols (Apple logo, Wi-Fi, Search, Control Center) are their outlines.
- **Icons:** the Dock's Finder and Apps icons (`crates/macify-dock/assets`) and the app icons used through
  `%LOCALAPPDATA%\Macify\icons` come from the same templates. Third-party app icons come from fan-made sets on
  <https://macosicons.com>.
- **SF Pro Text** (Medium, Semibold, Bold): installed by the setup when missing; the interface uses it when present,
  otherwise Segoe UI Variable.
- **SF Symbols** outlines in `ui/island/sf.js`.

Apple's artwork, fonts and trademarks belong to Apple; Macify is a free, non-commercial fan project and is not
affiliated with or endorsed by Apple.

## Dependencies

Rust crates (Tauri, `windows`, `image` and others) and their licences are listed by `cargo`; the WebView2 runtime is
Microsoft's.
