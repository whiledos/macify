//! App Switcher (PLAN.md phase 5): Alt+Tab as Cmd+Tab - apps, not windows, most recently used
//! first, a glass HUD, Q to quit and H to hide the selected app, Alt+` for the windows of one app.
//!
//! * `model`  - the switcher's state machine and the recency order (pure, tested)
//! * `keys`   - what each key does inside the keyboard hook (pure, tested)
//! * `hook`   - the `WH_KEYBOARD_LL` thread
//! * `hud`    - the glass panel with the app tiles

pub mod hook;
pub mod hud;
pub mod keys;
pub mod model;
