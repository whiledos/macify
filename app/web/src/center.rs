//! The Notification Center: the notifications Macify has shown, and a few widgets, in a window that
//! slides in at the right edge of the screen when the clock in the menu bar is clicked.

use std::time::Duration;

use macify_core::{log, paths};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder, WindowEvent};

const LABEL: &str = "center";
const WIDTH: f64 = 392.0;
/// How long the page's exit animation runs before the window hides (center.css `center-out` is 200 ms).
const LEAVE_MS: u64 = 220;

/// A notification as the window shows it: the name of the program is looked up here (the history only
/// knows how to draw its icon).
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    time: u64,
    app: String,
    app_name: String,
    title: String,
    body: String,
}

#[tauri::command]
pub async fn center_history() -> Vec<Item> {
    tauri::async_runtime::spawn_blocking(|| {
        crate::link::notifications()
            .into_iter()
            .map(|entry| {
                let app_name = if entry.app.is_empty() {
                    "Macify".to_owned()
                } else {
                    macify_winshell::apps::name(&entry.app)
                };
                Item { time: entry.time, app: entry.app, app_name, title: entry.title, body: entry.body }
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

#[tauri::command]
pub fn center_clear() {
    crate::link::clear_notifications();
}

fn notes_file() -> std::path::PathBuf {
    paths::state_dir().join("notes.txt")
}

#[tauri::command]
pub fn center_notes_get() -> String {
    std::fs::read_to_string(notes_file()).unwrap_or_default()
}

#[tauri::command]
pub fn center_notes_set(text: String) {
    let _ = std::fs::create_dir_all(paths::state_dir());
    let _ = std::fs::write(notes_file(), text.chars().take(20_000).collect::<String>());
}

#[tauri::command]
pub fn center_hide(app: AppHandle) {
    hide(&app);
}

fn hide(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.hide();
    }
}

/// At the right edge, below the menu bar, above the dock.
fn place(window: &tauri::WebviewWindow) {
    let Ok(Some(monitor)) = window.primary_monitor() else { return };
    let scale = monitor.scale_factor();
    let screen = monitor.size();
    // below the 37 pt menu bar with a 6 pt gap, above the dock
    let height = (screen.height as f64 / scale - 43.0 - 118.0).max(320.0);
    let _ = window.set_size(LogicalSize::new(WIDTH, height));
    let x = monitor.position().x + (screen.width as f64 - (WIDTH + 10.0) * scale) as i32;
    let y = monitor.position().y + (43.0 * scale) as i32;
    let _ = window.set_position(PhysicalPosition::new(x, y));
}

/// Show the Notification Center; the same call again hides it.
pub fn toggle(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        if let Some(window) = app.get_webview_window(LABEL) {
            if window.is_visible().unwrap_or(false) {
                let _ = app.emit_to(LABEL, "center:leave", ());
                let later = app.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(LEAVE_MS));
                    hide(&later);
                });
                return;
            }
            place(&window);
            // the page resets to the start of its entrance first, so the old picture never flashes
            let _ = app.emit_to(LABEL, "center:show", ());
            std::thread::sleep(Duration::from_millis(30));
            let _ = window.show();
            let _ = window.set_focus();
            return;
        }
        let built = WebviewWindowBuilder::new(&app, LABEL, WebviewUrl::App("center/index.html".into()))
            .title("Notification Center")
            .inner_size(WIDTH, 700.0)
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
                place(&window);
                let _ = window.show();
                let _ = window.set_focus();
                let handle = app.clone();
                window.on_window_event(move |event| {
                    if let WindowEvent::Focused(false) = event {
                        // let the page slide out first
                        let _ = handle.emit_to(LABEL, "center:leave", ());
                        let later = handle.clone();
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_millis(LEAVE_MS));
                            hide(&later);
                        });
                    }
                });
            }
            Err(error) => log::error(format!("could not open the Notification Center: {error}")),
        }
    });
}
