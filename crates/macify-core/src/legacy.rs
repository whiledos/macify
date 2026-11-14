//! First-run import of the files left by Tahoe Dock and Islet. Nothing is moved or deleted:
//! the old files are only read (and `pins.txt` / `logo.png` copied), so the originals keep working.

use std::{fs, path::PathBuf};

use serde_json::Value;

use crate::{
    paths,
    settings::{DockSettings, GeneralSettings, IslandSettings, Settings},
};

const CLEAR_GLASS_REVISION: u32 = 1;

pub struct Dirs {
    /// `%APPDATA%\Tahoe`
    pub tahoe: PathBuf,
    /// `%APPDATA%\islet.app`
    pub islet: PathBuf,
    /// `%APPDATA%\Macify`
    pub macify: PathBuf,
}

impl Dirs {
    pub fn system() -> Self {
        Self { tahoe: paths::legacy_tahoe_dir(), islet: paths::legacy_islet_dir(), macify: paths::config_dir() }
    }
}

/// Build the first `Settings` from whatever the two old apps left behind.
pub fn import(dirs: &Dirs) -> Settings {
    // Tahoe Dock: `settings.ini` plus the older stand-alone `size.txt`.
    let legacy_size = fs::read_to_string(dirs.tahoe.join("size.txt"))
        .ok()
        .and_then(|saved| saved.trim().parse().ok())
        .unwrap_or(1.0);
    let ini = fs::read_to_string(dirs.tahoe.join("settings.ini")).unwrap_or_default();
    let (dock, _) = DockSettings::from_ini(&ini, legacy_size);

    // Islet: camelCase `settings.json`; its `startup` flag becomes the single autostart switch.
    let islet: Value = fs::read_to_string(dirs.islet.join("settings.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    let island = serde_json::from_value::<IslandSettings>(islet.clone()).unwrap_or_default();
    let open_at_login = islet.get("startup").and_then(Value::as_bool).unwrap_or(false);

    // The dock's own data files, copied under the new name.
    for name in ["pins.txt", "logo.png"] {
        let (from, to) = (dirs.tahoe.join(name), dirs.macify.join(name));
        if from.is_file() && !to.exists() {
            let _ = fs::create_dir_all(&dirs.macify);
            let _ = fs::copy(from, to);
        }
    }

    Settings { general: GeneralSettings { open_at_login, ..Default::default() }, dock, island, ..Settings::default() }.sanitized()
}

impl DockSettings {
    /// Parse Tahoe Dock's `settings.ini`. The flag reports that the file predates the
    /// current glass tuning, in which case `frost` is reset to its default.
    pub(crate) fn from_ini(text: &str, legacy_size: f32) -> (Self, bool) {
        let mut settings = Self { size: legacy_size, ..Self::default() };
        let mut glass_revision = 0;
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let key = key.trim();
            let value = value.trim();
            let number = value.parse::<f32>().ok().filter(|value| value.is_finite());
            let flag = match value { "true" | "1" => Some(true), "false" | "0" => Some(false), _ => None };
            match key {
                "clear_glass_revision" => if let Ok(value) = value.parse::<u32>() { glass_revision = value; },
                "size" => if let Some(value) = number { settings.size = value; },
                "magnification" => if let Some(value) = number { settings.magnification = value; },
                "hover_range" => if let Some(value) = number { settings.hover_range = value; },
                "spacing" => if let Some(value) = number { settings.spacing = value; },
                "frost" => if let Some(value) = number { settings.frost = value; },
                "labels" => if let Some(value) = flag { settings.labels = value; },
                "indicators" => if let Some(value) = flag { settings.indicators = value; },
                "bounce" => if let Some(value) = flag { settings.bounce = value; },
                "reduced_motion" => if let Some(value) = flag { settings.reduced_motion = value; },
                "window_effects" => if let Some(value) = flag { settings.window_effects = value; },
                "window_effect_ms" => if let Some(value) = number { settings.window_effect_ms = value; },
                // Ignore the obsolete custom close fade. Closing stays native
                // so an app cannot receive two successive close transitions.
                "window_close_effects" => {},
                _ => {}
            }
        }
        let migrated = glass_revision < CLEAR_GLASS_REVISION;
        if migrated { settings.frost = Self::default().frost; }
        (settings.sanitized(), migrated)
    }
}

#[cfg(test)]
mod tests {
    use super::DockSettings;

    #[test]
    fn legacy_glass_migration_preserves_other_preferences() {
        let (settings, migrated) = DockSettings::from_ini(
            "size=1.3\nmagnification=2.1\nhover_range=300\nspacing=24\nfrost=0.8\nlabels=false\nindicators=false\nbounce=false\nreduced_motion=true\n",
            0.75,
        );
        assert!(migrated);
        assert_eq!(settings, DockSettings {
            size: 1.3, magnification: 2.1, hover_range: 300.0, spacing: 24.0,
            frost: 0.10, labels: false, indicators: false, bounce: false,
            reduced_motion: true, ..DockSettings::default()
        });
    }

    #[test]
    fn migrated_glass_keeps_subsequent_frost_adjustments() {
        let (settings, migrated) = DockSettings::from_ini(
            "clear_glass_revision=1\nfrost=0.65\n", 1.3,
        );
        assert!(!migrated);
        assert_eq!(settings.frost, 0.65);
        assert_eq!(settings.size, 1.3);
    }

    #[test]
    fn window_effect_preferences_preserve_existing_glass_and_dock_values() {
        let (settings, migrated) = DockSettings::from_ini(
            "clear_glass_revision=1\nsize=1.25\nfrost=0.32\nwindow_effects=false\nwindow_effect_ms=560\nwindow_close_effects=false\nreduced_motion=true\n",
            1.0,
        );
        assert!(!migrated);
        assert_eq!(settings.size, 1.25);
        assert_eq!(settings.frost, 0.32);
        assert!(!settings.window_effects);
        assert_eq!(settings.window_effect_ms, 560.0);
        assert!(settings.reduced_motion);
    }

    #[test]
    fn window_effect_duration_handles_legacy_missing_and_invalid_values() {
        let defaults = DockSettings::default();
        let (legacy, _) = DockSettings::from_ini("clear_glass_revision=1\nfrost=0.4\n", 1.3);
        assert!(legacy.window_effects);
        assert_eq!(legacy.window_effect_ms, defaults.window_effect_ms);
        assert_eq!(legacy.frost, 0.4);
        for (input, expected) in [("-10", 180.0), ("9000", 800.0), ("NaN", 380.0), ("inf", 380.0)] {
            let text = format!("clear_glass_revision=1\nwindow_effect_ms={input}\n");
            let (settings, _) = DockSettings::from_ini(&text, 1.0);
            assert_eq!(settings.window_effect_ms, expected, "duration {input}");
        }
    }

    #[test]
    fn legacy_close_fade_cannot_reenable_a_second_close_transition() {
        let (settings, migrated) = DockSettings::from_ini(
            "clear_glass_revision=1\nwindow_close_effects=true\n", 1.0,
        );
        assert!(!migrated);
        assert_eq!(settings, DockSettings::default());
    }
}

#[cfg(test)]
mod import_tests {
    use super::*;

    fn dirs(name: &str) -> Dirs {
        let base = std::env::temp_dir().join(format!("macify-legacy-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let dirs = Dirs { tahoe: base.join("Tahoe"), islet: base.join("islet.app"), macify: base.join("Macify") };
        fs::create_dir_all(&dirs.tahoe).unwrap();
        fs::create_dir_all(&dirs.islet).unwrap();
        dirs
    }

    #[test]
    fn nothing_to_import_gives_defaults() {
        assert_eq!(import(&dirs("empty")), Settings::default());
    }

    #[test]
    fn imports_both_apps_and_copies_the_dock_files() {
        let dirs = dirs("both");
        fs::write(dirs.tahoe.join("settings.ini"), "clear_glass_revision=1\nsize=1.4\nspacing=20\nlabels=false\n").unwrap();
        fs::write(dirs.tahoe.join("pins.txt"), "C:\\a.exe\nC:\\b.exe").unwrap();
        fs::write(dirs.tahoe.join("logo.png"), [1, 2, 3]).unwrap();
        fs::write(
            dirs.islet.join("settings.json"),
            r#"{ "hideIdle": true, "hidePopup": false, "compactStyle": "stacked", "startup": true }"#,
        )
        .unwrap();

        let settings = import(&dirs);
        assert_eq!((settings.dock.size, settings.dock.spacing, settings.dock.labels), (1.4, 20.0, false));
        assert!(settings.island.hide_idle);
        assert!(!settings.island.hide_popup);
        assert_eq!(settings.island.compact_style, "stacked");
        assert!(settings.island.glow, "fields missing from the old file keep their defaults");
        assert!(settings.general.open_at_login, "Islet's startup flag becomes the single autostart switch");

        assert_eq!(fs::read_to_string(dirs.macify.join("pins.txt")).unwrap(), "C:\\a.exe\nC:\\b.exe");
        assert_eq!(fs::read(dirs.macify.join("logo.png")).unwrap(), [1, 2, 3]);
        assert!(dirs.tahoe.join("pins.txt").exists(), "the originals stay where they were");
    }

    #[test]
    fn the_older_standalone_size_file_is_used_when_there_is_no_ini() {
        let dirs = dirs("size");
        fs::write(dirs.tahoe.join("size.txt"), "1.35").unwrap();
        assert_eq!(import(&dirs).dock.size, 1.35);
    }

    #[test]
    fn existing_macify_files_are_not_overwritten() {
        let dirs = dirs("keep");
        fs::create_dir_all(&dirs.macify).unwrap();
        fs::write(dirs.macify.join("pins.txt"), "mine").unwrap();
        fs::write(dirs.tahoe.join("pins.txt"), "theirs").unwrap();
        import(&dirs);
        assert_eq!(fs::read_to_string(dirs.macify.join("pins.txt")).unwrap(), "mine");
    }
}
