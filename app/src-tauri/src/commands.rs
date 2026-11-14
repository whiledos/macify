//! Commands of the app itself. The island's own commands live in `macify-island`.

use macify_core::settings::{self, Settings};

/// The whole settings tree (the schema is in `macify-core`).
#[tauri::command]
pub fn settings_get() -> Settings {
    settings::get()
}

/// Set one value by its dotted path (`dock.size`, `island.compactStyle`, ...). The value is
/// validated and clamped, saved 250 ms later, and announced to every window and to the native
/// side. Returns the settings as they now are.
#[tauri::command]
pub fn settings_set(path: String, value: serde_json::Value) -> Result<Settings, String> {
    settings::global().set_path(&path, value)
}
