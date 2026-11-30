//! Colors and metrics of Macify's interface, light and dark, from the same choices as the web kit it replaces
//! (macOS 26/27 UI Kit sizes: 13 pt body text, 28 pt controls, 36 pt toolbar capsules).

use macify_core::settings::{AppearanceMode, Settings};
use macify_glass::engine::Look;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a: 1.0 }
    }

    pub const fn white(a: f32) -> Self {
        Self { r: 1.0, g: 1.0, b: 1.0, a }
    }

    pub const fn black(a: f32) -> Self {
        Self { r: 0.0, g: 0.0, b: 0.0, a }
    }

    pub const fn alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }

    pub fn fade(self, by: f32) -> Self {
        Self { a: self.a * by, ..self }
    }

    /// `t` of the way to `other`.
    pub fn mix(self, other: Color, t: f32) -> Color {
        let t = t.clamp(0.0, 1.0);
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        Color { r: lerp(self.r, other.r), g: lerp(self.g, other.g), b: lerp(self.b, other.b), a: lerp(self.a, other.a) }
    }

    /// `#rrggbb`
    pub fn hex(text: &str) -> Option<Color> {
        let digits = text.strip_prefix('#')?;
        if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(digits, 16).ok()?;
        Some(Color::rgb((value >> 16) as u8, (value >> 8) as u8, value as u8))
    }

    /// Relative luminance (for contrast).
    pub fn luminance(self) -> f32 {
        let linear = |c: f32| if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        0.2126 * linear(self.r) + 0.7152 * linear(self.g) + 0.0722 * linear(self.b)
    }

    /// `self` (possibly translucent) drawn over the opaque `below`.
    pub fn over(self, below: Color) -> Color {
        below.mix(self.alpha(1.0), self.a)
    }
}

/// Contrast ratio of two opaque colors, 1 .. 21.
pub fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (a.luminance(), b.luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub reduce_motion: bool,
    pub reduce_transparency: bool,
    pub increase_contrast: bool,
    /// Outline translucent surfaces and controls (macOS 27 "Show Borders").
    pub show_borders: bool,
    /// The Liquid Glass slider: 0 clear .. 1 tinted.
    pub glass_clarity: f32,
    /// The window is in front.
    pub active: bool,
    pub accent: Color,
    pub ink: Color,
    pub ink_dim: Color,
    pub ink_faint: Color,
    pub on_accent: Color,
    pub window: Color,
    pub sidebar: Color,
    pub card: Color,
    pub line: Color,
    pub fill: Color,
    pub fill_strong: Color,
    pub hover: Color,
    pub selected: Color,
    pub knob: Color,
    pub danger: Color,
    pub shadow: Color,
    /// The fill of a glass capsule where there is no real glass (offscreen, or reduced transparency).
    pub capsule: Color,
    /// The fill of menus and popovers.
    pub menu: Color,
}

impl Theme {
    pub fn new(dark: bool, accent: Color) -> Self {
        let pick = |light: Color, night: Color| if dark { night } else { light };
        let ink = pick(Color::black(0.85), Color::white(0.9));
        // the accent's text color: whichever of white and black reads better
        let on_accent = if contrast(accent, Color::white(1.0)) >= 2.6 { Color::white(1.0) } else { Color::black(0.85) };
        Self {
            dark,
            reduce_motion: false,
            reduce_transparency: false,
            increase_contrast: false,
            show_borders: false,
            glass_clarity: 0.0,
            active: true,
            accent,
            ink,
            ink_dim: pick(Color::black(0.56), Color::white(0.58)),
            ink_faint: pick(Color::black(0.3), Color::white(0.3)),
            on_accent,
            window: pick(Color::rgb(255, 255, 255), Color::rgb(30, 30, 31)),
            sidebar: pick(Color::rgb(236, 237, 239), Color::rgb(40, 41, 44)),
            card: pick(Color::rgb(246, 246, 247), Color::rgb(42, 42, 45)),
            line: pick(Color::black(0.08), Color::white(0.09)),
            fill: pick(Color::black(0.05), Color::white(0.07)),
            fill_strong: pick(Color::black(0.1), Color::white(0.14)),
            hover: pick(Color::black(0.06), Color::white(0.07)),
            selected: pick(Color::black(0.1), Color::white(0.13)),
            knob: Color::rgb(255, 255, 255),
            danger: Color::rgb(245, 47, 50),
            shadow: pick(Color::black(0.14), Color::black(0.35)),
            capsule: pick(Color::white(0.72), Color { r: 0.3, g: 0.3, b: 0.31, a: 0.62 }),
            menu: pick(Color { r: 0.93, g: 0.93, b: 0.94, a: 0.97 }, Color { r: 0.2, g: 0.2, b: 0.22, a: 0.97 }),
        }
    }

    /// The theme for the settings; `system_dark` and `system_contrast` are what Windows asks for.
    pub fn from_settings(settings: &Settings, system_dark: bool, system_contrast: bool) -> Self {
        let dark = match settings.appearance.mode {
            AppearanceMode::Auto => system_dark,
            AppearanceMode::Light => false,
            AppearanceMode::Dark => true,
        };
        let accent = Color::hex(&settings.appearance.accent_color).unwrap_or(Color::rgb(127, 157, 185));
        let mut theme = Theme::new(dark, accent);
        theme.reduce_motion = settings.dock.reduced_motion;
        theme.reduce_transparency = settings.accessibility.reduce_transparency;
        theme.show_borders = settings.accessibility.show_borders;
        theme.glass_clarity = settings.appearance.liquid_glass.clamp(0.0, 1.0);
        if settings.accessibility.increase_contrast || system_contrast {
            theme.increase();
        }
        theme
    }

    /// The theme now: the settings, and what Windows asks for (read again after it says its settings changed).
    pub fn current(settings: &Settings) -> Self {
        macify_glass::look::refresh_system();
        let look = macify_glass::look::current();
        let mut theme = Theme::from_settings(settings, macify_winshell::shell::dark_theme(), look.increase_contrast);
        theme.reduce_transparency |= look.reduce_transparency;
        theme
    }

    /// How glass inside a window looks with this theme.
    pub fn look(&self) -> Look {
        Look { clarity: self.glass_clarity, dark: self.dark, reduce_transparency: self.reduce_transparency, increase_contrast: self.increase_contrast }
    }

    fn increase(&mut self) {
        self.increase_contrast = true;
        let strong = if self.dark { Color::white(1.0) } else { Color::black(1.0) };
        self.ink = strong;
        self.ink_dim = strong.alpha(0.8);
        self.ink_faint = strong.alpha(0.55);
        self.line = strong.alpha(0.35);
        self.fill_strong = strong.alpha(0.2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_reads_on_every_surface_in_both_themes() {
        for dark in [false, true] {
            let theme = Theme::new(dark, Color::rgb(10, 132, 255));
            for surface in [theme.window, theme.sidebar, theme.card] {
                assert!(contrast(theme.ink.over(surface), surface) >= 7.0, "body text, dark={dark}");
                assert!(contrast(theme.ink_dim.over(surface), surface) >= 3.0, "secondary text, dark={dark}");
            }
        }
    }

    #[test]
    fn a_pale_accent_gets_dark_text() {
        assert_eq!(Theme::new(false, Color::rgb(255, 230, 120)).on_accent, Color::black(0.85));
        assert_eq!(Theme::new(false, Color::rgb(10, 100, 220)).on_accent, Color::white(1.0));
    }

    #[test]
    fn settings_choose_the_theme_and_contrast_can_come_from_windows() {
        let mut settings = Settings::default();
        settings.appearance.mode = AppearanceMode::Auto;
        assert!(Theme::from_settings(&settings, true, false).dark);
        settings.appearance.mode = AppearanceMode::Light;
        settings.appearance.accent_color = "#102030".into();
        let theme = Theme::from_settings(&settings, true, true);
        assert!(!theme.dark && theme.increase_contrast);
        assert_eq!(theme.accent, Color::rgb(0x10, 0x20, 0x30));
        assert_eq!(theme.ink, Color::black(1.0));
        assert_eq!(Color::hex("#12345"), None);
        assert_eq!(Color::hex("red"), None);
    }
}
