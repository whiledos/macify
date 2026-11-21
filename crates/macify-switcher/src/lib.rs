//! App Switcher (PLAN.md phase 5): Alt+Tab as Cmd+Tab - apps, not windows, most recently used
//! first, a glass HUD, Q to quit and H to hide the selected app, Alt+` for the windows of one app.
//! Inside the switcher, ` (or Up/Down) picks one of the selected app's windows, shown as live
//! pictures with their titles under the row of apps. The Dock shows the same cards over an icon.
//!
//! * `model`  - the switcher's state machine and the recency order (pure, tested)
//! * `keys`   - what each key does inside the keyboard hook (pure, tested)
//! * `hook`   - the `WH_KEYBOARD_LL` thread
//! * `hud`    - the glass panel with the app tiles and the window cards
//! * `cards`  - window cards: live DWM pictures and titles (layout pure, tested)
//! * `picker` - the Dock's window picker over an icon

pub mod cards;
pub mod hook;
pub mod hud;
pub mod keys;
pub mod model;
pub mod picker;
