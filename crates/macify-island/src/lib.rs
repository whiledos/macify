//! Dynamic Island backend (Islet by vexar, reconstructed from its decompilation).
//!
//! Threads: `shell` (window placement, hover/click-through and the 16 ms input loop), `audio`
//! (volume, meter, devices), `media` (SMTC), `calls` (microphone sessions, camera). The UI is
//! `ui/island` and talks to us through [`commands`] and the events each module emits.
//! Settings live in `macify-core`; the tray and the window itself belong to the app.

pub mod audio;
mod calls;
pub mod commands;
mod explicit;
mod media;
pub mod shelf;
pub mod shell;
pub mod state;

use tauri::{AppHandle, Emitter, Manager};

/// Label of the island's WebView window (declared in `tauri.conf.json`).
pub const WINDOW: &str = "island";

/// Push the island section of the settings to the island UI (event `settings`, camelCase —
/// the shape the original frontend expects).
pub fn emit_settings(app: &AppHandle) {
    let _ = app.emit("settings", &macify_core::settings::island());
}

/// Register the shared state, place the window and start the worker threads.
pub fn start(app: &AppHandle) {
    // Lets WinRT (SMTC, HttpClient) work from plain worker threads.
    unsafe {
        let _ = windows::Win32::System::Com::CoIncrementMTAUsage();
    }
    let st = state::Shared::new();
    app.manage(st.clone());

    shell::place_window(app);
    shell::spawn(app.clone(), st.clone());
    audio::spawn(app.clone(), st.clone());
    media::spawn(app.clone(), st.clone());
    calls::spawn(app.clone(), st);
}
