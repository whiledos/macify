//! The menu bar's key line, as macOS 27.2.1 (26B131) sets it up: MenuBarAgent's built-in settings
//! (`sources/macos27-reverse/evidence/menubar-built-in-defaults.json`, initializer `0x1003c60c4`):
//!
//! | field | value |
//! |---|---|
//! | `menuBar.keyLineThickness` | 1.0 |
//! | `keyLine.fixedLstar` | 50.0 |
//! | `keyLine.lightBackgroundOpacity` | 1.0 |
//! | `keyLine.darkBackgroundOpacity` | 0.35 |
//! | `keyLine.lumaDarkThreshold` / `lumaLightThreshold` | 0.05 / 0.05 |
//! | `menuBar.showMenuItemsOnHover` | false |
//!
//! A 1 pt line along the bottom of the bar in a fixed mid grey (CIE L* 50), fully opaque over a light
//! backdrop and at 35 % over a dark one. The two thresholds are read as a hysteresis band around that same
//! grey's luminance, so the style does not flicker while the backdrop sits near it; which luminance the
//! thresholds are measured against is not in the reverse. The style change is animated in macOS by
//! `keyLine.styleTransitionSpring`, whose parameters were not recovered; Macify switches at once.

pub const THICKNESS: f32 = 1.0;
pub const FIXED_LSTAR: f32 = 50.0;
pub const LIGHT_BACKGROUND_OPACITY: f32 = 1.0;
pub const DARK_BACKGROUND_OPACITY: f32 = 0.35;
pub const LUMA_DARK_THRESHOLD: f32 = 0.05;
pub const LUMA_LIGHT_THRESHOLD: f32 = 0.05;
/// MenuBarAgent does not open menus on hover alone (a click opens the first, then hovering switches).
pub const SHOW_MENU_ITEMS_ON_HOVER: bool = false;

/// CIE L* (0..100) to relative luminance Y (0..1).
pub fn luminance_of_lstar(lstar: f32) -> f32 {
    let f = (lstar + 16.0) / 116.0;
    if f > 6.0 / 29.0 { f * f * f } else { 3.0 * (6.0f32 / 29.0).powi(2) * (f - 4.0 / 29.0) }
}

/// sRGB encoding of a linear value.
pub fn encode(linear: f32) -> f32 {
    if linear <= 0.003_130_8 { 12.92 * linear } else { 1.055 * linear.powf(1.0 / 2.4) - 0.055 }
}

/// sRGB decoding to a linear value.
pub fn decode(encoded: f32) -> f32 {
    if encoded <= 0.040_45 { encoded / 12.92 } else { ((encoded + 0.055) / 1.055).powf(2.4) }
}

/// The key line's grey, sRGB 0..1.
pub fn grey() -> f32 {
    encode(luminance_of_lstar(FIXED_LSTAR))
}

/// Whether the backdrop counts as dark now. `luma` is the backdrop's gamma-encoded luma (0..1), `was_dark`
/// the previous decision: it only flips once the backdrop is clearly past the grey on the other side.
pub fn backdrop_is_dark(luma: f32, was_dark: bool) -> bool {
    let y = decode(luma.clamp(0.0, 1.0));
    let middle = luminance_of_lstar(FIXED_LSTAR);
    if was_dark { y < middle + LUMA_LIGHT_THRESHOLD } else { y < middle - LUMA_DARK_THRESHOLD }
}

/// The key line's opacity over a backdrop of that style.
pub fn opacity(dark_backdrop: bool) -> f32 {
    if dark_backdrop { DARK_BACKGROUND_OPACITY } else { LIGHT_BACKGROUND_OPACITY }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lstar_fifty_is_the_familiar_mid_grey() {
        assert!((luminance_of_lstar(50.0) - 0.1842).abs() < 1e-3);
        assert!((grey() * 255.0 - 119.0).abs() < 1.0, "L* 50 is sRGB 119, got {}", grey() * 255.0);
        assert!((luminance_of_lstar(100.0) - 1.0).abs() < 1e-5 && luminance_of_lstar(0.0).abs() < 1e-5);
    }

    #[test]
    fn the_style_switches_with_a_band_of_hysteresis() {
        // far from the grey both ways
        assert!(backdrop_is_dark(0.1, false) && backdrop_is_dark(0.1, true));
        assert!(!backdrop_is_dark(0.9, false) && !backdrop_is_dark(0.9, true));
        // right at the grey the previous style holds
        let at = grey();
        assert!(backdrop_is_dark(at, true));
        assert!(!backdrop_is_dark(at, false));
    }

    #[test]
    fn opacities_are_the_agents() {
        assert_eq!((opacity(false), opacity(true)), (1.0, 0.35));
        assert_eq!(THICKNESS, 1.0);
        assert!(!SHOW_MENU_ITEMS_ON_HOVER);
    }
}
