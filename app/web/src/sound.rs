//! The web Sound panel (kept for comparison until PLAN.md phase 4): the window around `macify-audio`.

use std::time::Duration;

use macify_core::log;
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder, WindowEvent};

const LABEL: &str = "sound";
const WIDTH: f64 = 340.0;
/// How long the page's exit animation runs before the window hides (sound.css `panel-out`).
const LEAVE_MS: u64 = 170;
// ---- commands --------------------------------------------------------------------------------------------------------

#[tauri::command]
pub async fn sound_state() -> macify_audio::State {
    tauri::async_runtime::spawn_blocking(macify_audio::state).await.unwrap_or_default()
}

#[tauri::command]
pub async fn sound_set_default(id: String) -> std::result::Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || macify_audio::set_default(&id).map_err(|error| error.to_string()))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn sound_set_volume(level: f32, input: bool) {
    let _ = tauri::async_runtime::spawn_blocking(move || macify_audio::set_volume(level, input)).await;
}

#[tauri::command]
pub async fn sound_set_mute(muted: bool, input: bool) {
    let _ = tauri::async_runtime::spawn_blocking(move || macify_audio::set_mute(muted, input)).await;
}

#[tauri::command]
pub async fn sound_set_app_volume(key: String, level: f32) {
    let _ = tauri::async_runtime::spawn_blocking(move || macify_audio::set_app_volume(&key, level)).await;
}

#[tauri::command]
pub async fn sound_set_app_mute(key: String, muted: bool) {
    let _ = tauri::async_runtime::spawn_blocking(move || macify_audio::set_app_mute(&key, muted)).await;
}
/// The page fits the window to what it shows.
#[tauri::command]
pub fn sound_fit(window: tauri::WebviewWindow, height: f64) {
    if height.is_finite() {
        let _ = window.set_size(LogicalSize::new(WIDTH, height.clamp(120.0, 900.0)));
    }
}

#[tauri::command]
pub fn sound_hide(app: AppHandle) {
    leave(&app);
}

#[tauri::command]
pub fn sound_settings(app: AppHandle) {
    leave(&app);
    macify_winshell::apps::open("ms-settings:sound");
}

fn leave(app: &AppHandle) {
    let _ = app.emit_to(LABEL, "sound:leave", ());
    let later = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(LEAVE_MS));
        if let Some(window) = later.get_webview_window(LABEL) {
            let _ = window.hide();
        }
    });
}

/// Under the Volume icon: its right edge at `x`, its top at `y` (screen pixels).
fn place(window: &tauri::WebviewWindow, x: i32, y: i32) {
    let scale = window.scale_factor().unwrap_or(1.0);
    let wide = (WIDTH * scale) as i32;
    let left = window
        .primary_monitor()
        .ok()
        .flatten()
        .map_or(x - wide, |monitor| (x - wide).clamp(monitor.position().x + 4, monitor.position().x + monitor.size().width as i32 - wide - 4));
    let _ = window.set_position(PhysicalPosition::new(left, y));
}

/// Show the Sound panel at the Volume icon; the same call again hides it.
pub fn toggle(app: &AppHandle, x: i32, y: i32) {
    let app = app.clone();
    std::thread::spawn(move || {
        if let Some(window) = app.get_webview_window(LABEL) {
            if window.is_visible().unwrap_or(false) {
                leave(&app);
                return;
            }
            place(&window, x, y);
            let _ = app.emit_to(LABEL, "sound:show", ());
            std::thread::sleep(Duration::from_millis(30));
            let _ = window.show();
            let _ = window.set_focus();
            return;
        }
        let built = WebviewWindowBuilder::new(&app, LABEL, WebviewUrl::App("sound/index.html".into()))
            .title("Sound")
            .inner_size(WIDTH, 420.0)
            .transparent(true)
            .decorations(false)
            .shadow(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .visible(false)
            .focused(true)
            .build();
        match built {
            Ok(window) => {
                place(&window, x, y);
                let _ = window.show();
                let _ = window.set_focus();
                let handle = app.clone();
                window.on_window_event(move |event| {
                    if let WindowEvent::Focused(false) = event {
                        leave(&handle);
                    }
                });
            }
            Err(error) => log::error(format!("could not open the Sound panel: {error}")),
        }
    });
}
