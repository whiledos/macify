//! Resolve real installed families before asking DirectWrite to lay out text.
//! Merely requesting an unavailable face silently falls back, which made the
//! previous UI claim a family without actually using it. Font files are never
//! bundled, downloaded, or installed by Tahoe.

use std::sync::OnceLock;
use windows::{
    Win32::Graphics::DirectWrite::{
        DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory,
    },
    core::{BOOL, HSTRING},
};

#[derive(Clone, Copy)]
struct Families {
    text: &'static str,
    display: &'static str,
}

static FAMILIES: OnceLock<Families> = OnceLock::new();

fn select(mut installed: impl FnMut(&str) -> bool) -> Families {
    const TEXT: [&str; 7] = [
        "SF Pro Text", "SF Pro", "SF Pro Display", "Segoe UI Variable Text",
        "Segoe UI Variable", "Segoe UI", "Arial",
    ];
    const DISPLAY: [&str; 7] = [
        "SF Pro Display", "SF Pro", "SF Pro Text", "Segoe UI Variable Display",
        "Segoe UI Variable", "Segoe UI", "Arial",
    ];
    Families {
        text: TEXT.into_iter().find(|name| installed(name)).unwrap_or("Segoe UI"),
        display: DISPLAY.into_iter().find(|name| installed(name)).unwrap_or("Segoe UI"),
    }
}

fn families() -> &'static Families {
    FAMILIES.get_or_init(|| unsafe {
        let factory: windows::core::Result<IDWriteFactory> = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED);
        let mut collection = None;
        if let Ok(factory) = factory {
            let _ = factory.GetSystemFontCollection(&mut collection, false);
        }
        select(|name| {
            let Some(collection) = &collection else { return false };
            let mut index = 0;
            let mut exists = BOOL::from(false);
            collection.FindFamilyName(&HSTRING::from(name), &mut index, &mut exists).is_ok()
                && exists.as_bool()
        })
    })
}

/// Resolve Tahoe's existing text roles, leaving icon and custom faces alone.
pub fn resolve(font: &str) -> &str {
    match font {
        "Segoe UI Variable Text" => families().text,
        "Segoe UI Variable Display" => families().display,
        _ => font,
    }
}

/// Also usable by the native settings dialog's LOGFONT/CreateFontW path.
pub fn text_family() -> &'static str {
    families().text
}

/// Show the selected face itself; never label a fallback as SF Pro.
pub fn description() -> &'static str {
    text_family()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_matching_optical_families_when_both_are_installed() {
        let chosen = select(|name| matches!(name, "SF Pro Text" | "SF Pro Display" | "Segoe UI"));
        assert_eq!(chosen.text, "SF Pro Text");
        assert_eq!(chosen.display, "SF Pro Display");
    }

    #[test]
    fn variable_sf_family_is_valid_for_both_roles() {
        let chosen = select(|name| matches!(name, "SF Pro" | "Segoe UI Variable Text"));
        assert_eq!(chosen.text, "SF Pro");
        assert_eq!(chosen.display, "SF Pro");
    }

    #[test]
    fn absent_sf_uses_an_installed_windows_face() {
        let chosen = select(|name| matches!(name, "Segoe UI Variable Text" | "Segoe UI Variable Display"));
        assert_eq!(chosen.text, "Segoe UI Variable Text");
        assert_eq!(chosen.display, "Segoe UI Variable Display");
    }
}
