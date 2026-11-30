//! The `invoke(...)` commands of the island frontend (unchanged contract).

use std::sync::atomic::Ordering;

use tauri::{AppHandle, Manager, State as TauriState, WebviewWindow};
use windows::Win32::Media::Audio::{eCapture, eRender};

use crate::{audio, calls, emit_settings, explicit, media, shelf, shell, state, state::State};

/// The UI finished booting: send the initial snapshots and show the window.
#[tauri::command]
pub fn ready(app: AppHandle, st: TauriState<'_, State>) {
    st.ready.store(true, Ordering::Relaxed);
    emit_settings(&app);
    shell::emit_snapshot(&app, &st);
    audio::emit_volume_snapshot(&app);
    if let Some(win) = app.get_webview_window(crate::WINDOW) {
        let _ = win.show();
    }
}

/// Keep the window interactive while the UI is dragging (scrub bar).
#[tauri::command]
pub fn set_capture(on: bool, st: TauriState<'_, State>) {
    st.capture.store(on, Ordering::Relaxed);
}

/// Enable/disable the output level meter (waveform).
#[tauri::command]
pub fn set_meter(on: bool, st: TauriState<'_, State>) {
    st.meter.store(on, Ordering::Relaxed);
}

/// The island's hit rectangle in CSS pixels; everything outside is click-through.
#[tauri::command]
pub fn set_hit_rect(x: i32, y: i32, w: i32, h: i32, st: TauriState<'_, State>) {
    *st.hit.lock().unwrap() = state::HitRect { x, y, w, h };
}

#[tauri::command]
pub fn set_volume(level: f32) {
    audio::set_volume(level);
}

#[tauri::command]
pub fn media_cmd(cmd: String) {
    media::command(&cmd);
}

#[tauri::command]
pub fn media_seek(position: f64) {
    media::seek(position);
}

#[tauri::command]
pub fn toggle_mic() {
    audio::toggle_mute(eCapture);
}

#[tauri::command]
pub fn toggle_sound() {
    audio::toggle_mute(eRender);
}

#[tauri::command]
pub fn call_focus() {
    calls::focus();
}

/// Headphone / output battery announcement hook (the UI re-emits `output` locally).
#[tauri::command]
pub fn announce_output(app: AppHandle) {
    audio::emit_volume_snapshot(&app);
}

#[tauri::command]
pub async fn explicit_lookup(title: String, artist: String) -> bool {
    tauri::async_runtime::spawn_blocking(move || explicit::lookup(&title, &artist))
        .await
        .unwrap_or(false)
}

#[tauri::command]
pub fn shelf_info(paths: Vec<String>) -> Vec<shelf::ShelfItem> {
    shelf::info(paths)
}

#[tauri::command]
pub fn shelf_drag(app: AppHandle, window: WebviewWindow, paths: Vec<String>, preview: Option<String>) {
    shelf::drag(&app, window, paths, preview);
}

#[tauri::command]
pub fn shelf_import(app: AppHandle, name: String, path: Option<String>, bytes: Vec<u8>) -> Result<String, String> {
    shelf::import(&app, &name, path, bytes)
}
