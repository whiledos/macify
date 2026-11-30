//! Settings, glass and the other commands every page may use.

use macify_core::settings::{self, Settings};
use macify_ipc::{Event, Glass, message::MAX_REGIONS};

use crate::link;

/// The whole settings tree (the schema is in `macify-core`).
#[tauri::command]
pub fn settings_get() -> Settings {
    settings::get()
}

/// Set one value by its dotted path (`dock.size`, `island.compactStyle`, ...). The shell validates and clamps it,
/// saves it and announces it everywhere. Returns the settings as they now are.
#[tauri::command]
pub fn settings_set(path: String, value: serde_json::Value) -> Result<Settings, String> {
    link::settings_set(&path, value)
}

/// Glass Regions: the page reports the shapes that should be glass (in CSS pixels); the shell draws real glass for
/// them under this (transparent) window. Send an empty list to remove it.
#[tauri::command]
pub fn glass_set_regions(window: tauri::WebviewWindow, mut regions: Vec<Glass>) -> Result<(), String> {
    let hwnd = window.hwnd().map_err(|error| error.to_string())?;
    let scale = window.scale_factor().map_err(|error| error.to_string())? as f32;
    regions.truncate(MAX_REGIONS);
    link::event(Event::GlassRegions { window: hwnd.0 as isize as i64, scale, regions });
    Ok(())
}

/// Put one section of the settings back to its defaults.
#[tauri::command]
pub fn settings_reset(section: String) -> Result<Settings, String> {
    link::settings_reset(&section)
}

#[derive(serde::Serialize)]
pub struct AppInfo {
    name: &'static str,
    version: &'static str,
}

#[tauri::command]
pub fn app_info() -> AppInfo {
    AppInfo { name: "Macify", version: env!("CARGO_PKG_VERSION") }
}

/// Open the Settings window (optionally at a panel: `general`, `appearance`, `dock`, ...).
#[tauri::command]
pub fn open_settings(app: tauri::AppHandle, panel: Option<String>) {
    crate::views::open_settings(&app, panel.as_deref());
}
