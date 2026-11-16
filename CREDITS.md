# Credits

Macify is built on other people's work.

## Tahoe Dock — vexar

The native dock, menu bar, popup menus, Control Center, Genie minimize/restore, screenshot mode, tray host and the
first glass shader. Moved, with changes, into `crates/macify-winshell`, `macify-glass`, `macify-dock`,
`macify-menubar` and `macify-compositor`.

*Licence:* upstream ships an MIT licence only for `dock/companion` and says that it does not extend to the rest of
the dock. Written permission from vexar is needed before this code is published anywhere.

## Islet — vexar

The Dynamic Island. `ui/island` is the original frontend (taken from `Islet.exe`); `crates/macify-island` is the
backend reconstructed from it. Same licence status as above.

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

Apple's artwork, fonts and trademarks belong to Apple. This repository is private and they are used for personal,
non-commercial purposes: replace them before any public release.

## Dependencies

Rust crates (Tauri, `windows`, `image` and others) and their licences are listed by `cargo`; the WebView2 runtime is
Microsoft's.
