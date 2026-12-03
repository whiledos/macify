//! Shared foundation: the settings store, the rollback journal that lets the system be
//! restored after a crash, single-instance and autostart, and the guard protocol.
//! See PLAN.md section 2.4 (settings) and 2.5 (system safety).

pub mod autostart;
pub mod diagnostics;
pub mod guard;
pub mod instance;
pub mod legacy;
pub mod log;
pub mod paths;
pub mod rollback;
pub mod settings;
pub mod zorder;
