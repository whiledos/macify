//! The optional switch of the Windows theme along with Macify's appearance.

use macify_core::{
    log,
    settings::{self, AppearanceMode},
};
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_SET_VALUE},
};

/// What `AppsUseLightTheme` and `SystemUsesLightTheme` should be for a mode; `None` leaves Windows alone.
pub fn light_flag(mode: AppearanceMode) -> Option<u32> {
    match mode {
        AppearanceMode::Light => Some(1),
        AppearanceMode::Dark => Some(0),
        AppearanceMode::Auto => None,
    }
}

fn apply_windows_theme(mode: AppearanceMode) {
    use windows::Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE},
    };
    let Some(flag) = light_flag(mode) else { return };
    let personalize = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", KEY_SET_VALUE);
    let Ok(key) = personalize else { return };
    for name in ["AppsUseLightTheme", "SystemUsesLightTheme"] {
        if let Err(error) = key.set_value(name, &flag) {
            log::warn(format!("could not set {name}: {error}"));
        }
    }
    let area: Vec<u16> = "ImmersiveColorSet\0".encode_utf16().collect();
    unsafe {
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(area.as_ptr() as isize), SMTO_ABORTIFHUNG, 200, None);
    }
}

/// Follow `appearance.mode` into Windows while `syncWindowsTheme` is on.
pub fn start_sync() {
    let last = std::sync::Mutex::new((false, AppearanceMode::Auto));
    settings::global().subscribe(move |now| {
        let wanted = (now.appearance.sync_windows_theme, now.appearance.mode);
        let mut before = last.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if *before != wanted {
            *before = wanted;
            if wanted.0 {
                // Windows tells every window about the new theme and waits for them: not on the caller's thread
                std::thread::spawn(move || apply_windows_theme(wanted.1));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_light_and_dark_touch_windows() {
        assert_eq!(light_flag(AppearanceMode::Light), Some(1));
        assert_eq!(light_flag(AppearanceMode::Dark), Some(0));
        assert_eq!(light_flag(AppearanceMode::Auto), None);
    }
}
