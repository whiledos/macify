# Credits

Macify is built on other people's work. This list is also what Settings → About and the
"About Macify" menu item will show (PLAN.md section 4.4).

## Tahoe Dock — vexar

The native dock, menu bar, popup menus, Control Center, Genie minimize/restore, screenshot mode,
tray host and the glass shader. Moved, with minimal changes, into `crates/macify-winshell`,
`macify-glass`, `macify-dock`, `macify-menubar` and `macify-compositor`.

*Licence status:* upstream ships an MIT licence only for `dock/companion`, and says explicitly
that it does not extend to the rest of the dock. Written permission from vexar is needed before
this code is published anywhere (PLAN.md 0.2).

## Islet — vexar

The Dynamic Island. `ui/island` is the original frontend (taken 1:1 from `Islet.exe`);
`crates/macify-island` is the backend reconstructed from its decompilation. Same licence status
as above.

## MacOS Minimize Animation 3.2.1 — Abdullah Masood

Behavioural reference for the minimize animation (also credits Potassiumuncher and MrCrustyToast),
as stated in Tahoe Dock's `companion/NOTICE.txt`. No code from it is included.

## Liquid Glass shader — own prototype

`liquid-glass` (Desktop Duplication, SDF shapes, merge radius, regular/clear). Its shapes, merge and
backdrop handling are still the base of `macify-glass`; its optics were the look until the macOS 27 port.

## Liquid Glass optics, Dock magnification — own static reverse of macOS 27.2.1

`sources/macos27-reverse` (local only, not in git): the RenderBox glass shaders, MenuBarAgent's glass
settings and the Dock's fisheye curve, recovered from the user's own IPSW. `crates/macify-glass/src/recipe.rs`
and `crates/macify-dock/src/fisheye.rs` carry the numbers and formulas with their sources. Apple's numbers and
algorithms, re-implemented; no Apple code or binaries are included.

---

## Third-party material that must be replaced before any public release

| Where | What | Why |
|---|---|---|
| `ui/island/sf.js` | SF Symbols outlines (Apple) | Not redistributable outside Apple platforms (PLAN.md 0.3). Replace with an own vector set. |
| — | SF Pro fonts | **Not bundled.** The UI uses SF Pro when it is installed on the machine, otherwise Inter / Segoe UI Variable. |
| `app/src-tauri/icons/icon.ico` | Placeholder icon | Own work (`tools/make-icon.ps1`); replace with real artwork. |

## Dependencies

Rust crates and their licences are listed by `cargo`; the full licence texts are collected for the
installer in phase 11.

## macOS icons

`crates/macify-dock/assets/finder.png` and `apps.png` are the macOS 26 (Tahoe) Finder and Apps icons, taken from the
GitHub repository zagnut531/macOS-26-Icons (PNGs exported from a Mac) and reduced to 256 px. They are Apple's artwork:
this repository is private and the icons are for personal use; do not publish or redistribute them. If the project is ever
released, replace them (the dock falls back to its own drawn tiles when the files are missing or unreadable).
