//! Where Macify keeps its files.

use std::path::PathBuf;

fn env_dir(variable: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(variable).unwrap_or_else(|| ".".into()))
}

/// `%APPDATA%\Macify` — roaming user data: `settings.json`, `pins.txt`, `logo.png`.
pub fn config_dir() -> PathBuf {
    env_dir("APPDATA").join("Macify")
}

pub fn settings_file() -> PathBuf {
    config_dir().join("settings.json")
}

/// `%LOCALAPPDATA%\Macify` — machine-local state that must not roam (the rollback journal).
pub fn state_dir() -> PathBuf {
    env_dir("LOCALAPPDATA").join("Macify")
}

pub fn rollback_file() -> PathBuf {
    state_dir().join("rollback.json")
}

/// `%APPDATA%\Tahoe` — where vexar's Tahoe Dock kept `settings.ini`, `size.txt`, `pins.txt`, `logo.png`.
pub fn legacy_tahoe_dir() -> PathBuf {
    env_dir("APPDATA").join("Tahoe")
}

/// `%APPDATA%\islet.app` — Islet's Tauri config directory (`settings.json`).
pub fn legacy_islet_dir() -> PathBuf {
    env_dir("APPDATA").join("islet.app")
}
