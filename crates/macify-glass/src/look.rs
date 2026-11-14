//! Which look glass gets right now: the Settings choices (Appearance, the Liquid Glass slider,
//! the accessibility switches) combined with what Windows itself asks for (light or dark theme,
//! transparency effects off, high contrast on).
//!
//! The Windows values are read once and cached; call [`refresh_system`] when Windows announces a
//! change (`WM_SETTINGCHANGE`), then redraw.

use std::sync::atomic::{AtomicBool, Ordering};

use macify_core::settings::{self, AppearanceMode};
use windows::Win32::UI::{
    Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
    WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW},
};

use crate::engine::Look;

static SYSTEM_DARK: AtomicBool = AtomicBool::new(false);
static SYSTEM_NO_TRANSPARENCY: AtomicBool = AtomicBool::new(false);
static SYSTEM_HIGH_CONTRAST: AtomicBool = AtomicBool::new(false);

fn transparency_enabled() -> bool {
    use windows::{
        Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
        core::w,
    };
    let mut enabled = 1u32;
    let mut size = 4u32;
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut enabled as *mut _ as _),
            Some(&mut size),
        );
    }
    enabled != 0
}

fn high_contrast() -> bool {
    let mut info = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    unsafe {
        let read = SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            info.cbSize,
            Some(&mut info as *mut _ as _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        read.is_ok() && info.dwFlags.contains(HCF_HIGHCONTRASTON)
    }
}

/// Re-read the Windows theme, transparency and high-contrast settings.
pub fn refresh_system() {
    SYSTEM_DARK.store(macify_winshell::shell::dark_theme(), Ordering::Relaxed);
    SYSTEM_NO_TRANSPARENCY.store(!transparency_enabled(), Ordering::Relaxed);
    SYSTEM_HIGH_CONTRAST.store(high_contrast(), Ordering::Relaxed);
}

/// Pure combination rule, kept apart so it can be tested without Windows or a store.
pub fn combine(
    mode: AppearanceMode,
    system_dark: bool,
    clarity: f32,
    reduce_setting: bool,
    contrast_setting: bool,
    system_no_transparency: bool,
    system_high_contrast: bool,
) -> Look {
    Look {
        clarity: if clarity.is_finite() { clarity.clamp(0.0, 1.0) } else { 0.0 },
        dark: match mode {
            AppearanceMode::Auto => system_dark,
            AppearanceMode::Light => false,
            AppearanceMode::Dark => true,
        },
        reduce_transparency: reduce_setting || system_no_transparency,
        increase_contrast: contrast_setting || system_high_contrast,
    }
}

/// The look to draw with now.
pub fn current() -> Look {
    let settings = settings::try_get().unwrap_or_default();
    combine(
        settings.appearance.mode,
        SYSTEM_DARK.load(Ordering::Relaxed),
        settings.appearance.liquid_glass,
        settings.accessibility.reduce_transparency,
        settings.accessibility.increase_contrast,
        SYSTEM_NO_TRANSPARENCY.load(Ordering::Relaxed),
        SYSTEM_HIGH_CONTRAST.load(Ordering::Relaxed),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_follows_windows_and_the_explicit_modes_do_not() {
        let at = |mode, system_dark| combine(mode, system_dark, 0.0, false, false, false, false).dark;
        assert!(at(AppearanceMode::Auto, true) && !at(AppearanceMode::Auto, false));
        assert!(!at(AppearanceMode::Light, true) && at(AppearanceMode::Dark, false));
    }

    #[test]
    fn windows_can_force_the_accessibility_modes_on_but_never_off() {
        let look = |reduce, contrast, no_transparency, high_contrast| {
            combine(AppearanceMode::Auto, false, 0.3, reduce, contrast, no_transparency, high_contrast)
        };
        let plain = look(false, false, false, false);
        assert!(!plain.reduce_transparency && !plain.increase_contrast);
        assert!(look(false, false, true, false).reduce_transparency, "transparency effects off in Windows");
        assert!(look(false, false, false, true).increase_contrast, "high contrast on in Windows");
        let own = look(true, true, false, false);
        assert!(own.reduce_transparency && own.increase_contrast, "the Macify switches work on their own");
    }

    #[test]
    fn the_slider_is_clamped_and_garbage_falls_back_to_clear() {
        let slider = |value| combine(AppearanceMode::Light, false, value, false, false, false, false).clarity;
        assert_eq!((slider(-1.0), slider(0.4), slider(5.0), slider(f32::NAN)), (0.0, 0.4, 1.0, 0.0));
    }
}
