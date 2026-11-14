//! Commands of the app itself. The island's own commands live in `macify-island`.

use macify_compositor::{Region, Variant};
use macify_core::settings::{self, Settings};
use serde::Deserialize;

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

/// One area of glass, as a page describes it: CSS pixels relative to the page.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegionArg {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    #[serde(default)]
    radius: f32,
    /// "regular" (default) or "clear"
    #[serde(default)]
    variant: Option<String>,
    #[serde(default)]
    frost: Option<f32>,
    #[serde(default)]
    adapt: Option<f32>,
    #[serde(default)]
    opacity: Option<f32>,
}

impl RegionArg {
    fn into_region(self, scale: f32) -> Option<Region> {
        let finite = [self.x, self.y, self.width, self.height, self.radius].iter().all(|v| v.is_finite());
        if !finite || self.width < 1.0 || self.height < 1.0 {
            return None;
        }
        let clear = self.variant.as_deref() == Some("clear");
        let mut region = Region::new(
            [self.x * scale, self.y * scale, self.width * scale, self.height * scale],
            self.radius.max(0.0) * scale,
        );
        region.variant = if clear { Variant::Clear } else { Variant::Regular };
        region.frost = self.frost.filter(|v| v.is_finite());
        region.adapt = self.adapt.filter(|v| v.is_finite()).unwrap_or(1.0);
        region.opacity = self.opacity.filter(|v| v.is_finite()).unwrap_or(1.0);
        Some(region)
    }
}

/// Glass Regions: the page reports the shapes that should be glass; the compositor draws real
/// glass for them under this (transparent) window. Send an empty list to remove it.
#[tauri::command]
pub fn glass_set_regions(window: tauri::WebviewWindow, regions: Vec<RegionArg>) -> Result<(), String> {
    let hwnd = window.hwnd().map_err(|error| error.to_string())?;
    let scale = window.scale_factor().map_err(|error| error.to_string())? as f32;
    let regions: Vec<Region> = regions.into_iter().filter_map(|region| region.into_region(scale)).collect();
    macify_compositor::set_glass_regions(hwnd.0 as isize, scale, regions);
    Ok(())
}
/// Put one section of the settings back to its defaults.
#[tauri::command]
pub fn settings_reset(section: String) -> Result<Settings, String> {
    settings::global().reset_section(&section)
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
    crate::tray::open_settings(&app, panel.as_deref());
}
