use windows::{
    Win32::Graphics::Direct2D::{
        CLSID_D2D1Shadow,
        Common::{
            D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COMPOSITE_MODE_SOURCE_OVER,
            D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
        },
        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_BRUSH_PROPERTIES1, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        D2D1_BITMAP_OPTIONS_CPU_READ, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_MAP_OPTIONS_READ,
        D2D1_BRUSH_PROPERTIES, D2D1_BUFFER_PRECISION_8BPC_UNORM,
        D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED, D2D1_COLOR_SPACE_SRGB, D2D1_EXTEND_MODE_CLAMP,
        D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_INTERPOLATION_MODE_LINEAR,
        D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_PROPERTY_TYPE_FLOAT,
        D2D1_PROPERTY_TYPE_VECTOR4, D2D1_ROUNDED_RECT, D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION,
        D2D1_SHADOW_PROP_COLOR, ID2D1Bitmap1, ID2D1Brush, ID2D1DeviceContext, ID2D1PathGeometry,
    },
    Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
    core::{Interface, Result},
};
use windows_numerics::{Matrix3x2, Vector2};

use macify_core::settings::{DockSettings, IconStyle};
use macify_glass::gfx::{Gfx, color, rect};
use macify_winshell::apps::Pixels;

pub const BLEED: f32 = 0.14;
const SIDE: f32 = 256.0;

/// The look every baked tile gets (Settings > Desktop & Dock > Icon style), as iOS 18 restyles icons.
/// The three choices combine: a tone, glass or not, tinted or not.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    /// The tiles' tone: their own, light or dark.
    pub tone: IconStyle,
    /// Liquid Glass: a see-through tile (a lens in the Dock's glass, see dock.rs).
    pub glass: bool,
    /// The symbol in one colour.
    pub tinted: bool,
    /// Tinted: the colour at full value, straight RGB.
    pub tint: [f32; 3],
    /// The appearance: clear tiles are a little more opaque over a light Dock.
    pub dark: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self { tone: IconStyle::Default, glass: false, tinted: false, tint: [0.4, 0.6, 1.0], dark: true }
    }
}

impl Style {
    pub fn of(settings: &DockSettings, dark: bool) -> Self {
        Self {
            tone: settings.icon_style,
            glass: settings.icon_glass,
            tinted: settings.icon_tinted,
            tint: hue(settings.icon_tint_hue, settings.icon_tint_saturation),
            dark,
        }
    }

    /// The apps' own icons, untouched.
    pub fn plain(&self) -> bool {
        self.tone == IconStyle::Default && !self.glass && !self.tinted
    }

    /// Needs a symbol it can tell from its plate (glass and tint repaint everything but the symbol).
    pub fn symbolic(&self) -> bool {
        self.glass || self.tinted
    }
}

/// HSV with full value: the colour iOS 18's tint sliders pick.
pub fn hue(degrees: f32, saturation: f32) -> [f32; 3] {
    let h = (degrees.rem_euclid(360.0)) / 60.0;
    let s = saturation.clamp(0.0, 1.0);
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    let [r, g, b] = match h as u32 {
        0 => [1.0, x, 0.0],
        1 => [x, 1.0, 0.0],
        2 => [0.0, 1.0, x],
        3 => [0.0, x, 1.0],
        4 => [x, 0.0, 1.0],
        _ => [1.0, 0.0, x],
    };
    [r, g, b].map(|c| 1.0 - s + s * c)
}

static STYLE: std::sync::Mutex<Option<Style>> = std::sync::Mutex::new(None);

/// The style `bake` uses from now on.
pub fn set_style(style: Style) {
    *STYLE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(style);
}

pub fn style() -> Style {
    STYLE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 40 px white tile (margin 4) with a black square in the middle, premultiplied BGRA.
    fn tile() -> Vec<u8> {
        let mut data = Vec::new();
        for y in 0..48 {
            for x in 0..48 {
                let inside = (4..44).contains(&x) && (4..44).contains(&y);
                let symbol = (18..30).contains(&x) && (18..30).contains(&y);
                data.extend_from_slice(match (inside, symbol) {
                    (false, _) => &[0, 0, 0, 0],
                    (true, true) => &[0, 0, 0, 255],
                    (true, false) => &[255, 255, 255, 255],
                });
            }
        }
        data
    }

    fn at(data: &[u8], x: usize, y: usize) -> [u8; 4] {
        data[(y * 48 + x) * 4..(y * 48 + x) * 4 + 4].try_into().unwrap()
    }

    #[test]
    fn dark_turns_the_plate_dark_and_the_symbol_light() {
        let mut data = tile();
        restyle(&mut data, 48, 4, 40, Style { tone: IconStyle::Dark, ..Style::default() });
        assert!(at(&data, 8, 24)[1] < 70, "plate {:?}", at(&data, 8, 24));
        assert!(at(&data, 24, 24)[1] > 180, "symbol {:?}", at(&data, 24, 24));
        assert_eq!(at(&data, 0, 0), [0, 0, 0, 0], "the margin stays clear");
    }

    #[test]
    fn tinted_paints_the_symbol_in_the_tint_and_clear_makes_the_plate_see_through() {
        let red = Style { tinted: true, tint: hue(0.0, 1.0), ..Style::default() };
        let mut data = tile();
        restyle(&mut data, 48, 4, 40, red);
        let [b, g, r, _] = at(&data, 24, 24);
        assert!(r > 200 && g < 80 && b < 80, "symbol {:?}", [r, g, b]);
        // Clear + Tinted: a see-through plate, the symbol opaque and red
        let mut data = tile();
        restyle(&mut data, 48, 4, 40, Style { glass: true, ..red });
        assert!(at(&data, 8, 24)[3] < 40, "plate alpha {}", at(&data, 8, 24)[3]);
        let [b, g, r, a] = at(&data, 24, 24);
        assert!(a > 200 && r > 200 && g < 90 && b < 90, "symbol {:?}", [r, g, b, a]);
    }

    #[test]
    fn the_tones_combine_with_glass_and_tint() {
        // Light + Tinted: a light plate, the symbol a deep red
        let red = Style { tone: IconStyle::Light, tinted: true, tint: hue(0.0, 1.0), ..Style::default() };
        let mut data = tile();
        restyle(&mut data, 48, 4, 40, red);
        assert!(at(&data, 8, 24)[1] > 200, "plate {:?}", at(&data, 8, 24));
        let [b, g, r, _] = at(&data, 24, 24);
        assert!(r > 120 && g < 60 && b < 60, "symbol {:?}", [r, g, b]);
        // Dark + Clear: a darker see-through plate than plain Clear, the symbol white
        let mut dark = tile();
        restyle(&mut dark, 48, 4, 40, Style { tone: IconStyle::Dark, glass: true, ..Style::default() });
        let mut clear = tile();
        restyle(&mut clear, 48, 4, 40, Style { glass: true, ..Style::default() });
        assert!(at(&dark, 8, 24)[3] > at(&clear, 8, 24)[3], "the dark glass is denser");
        assert!(at(&dark, 8, 24)[1] < 10, "and black: {:?}", at(&dark, 8, 24));
        assert!(at(&dark, 24, 24)[1] > 200, "symbol {:?}", at(&dark, 24, 24));
    }

    #[test]
    fn default_changes_nothing() {
        let mut data = tile();
        restyle(&mut data, 48, 4, 40, Style::default());
        assert_eq!(data, tile());
    }
}

fn smooth(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn luma(c: [f32; 3]) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

/// Restyle a tile drawn without its sheen: premultiplied BGRA, `width` pixels square, the tile itself from `margin`
/// to `margin + side`. The tile's plate is found along its edges; what is near a plate colour is background, the
/// rest is the symbol. The choices combine:
/// - the tone: Dark turns the background near-black and the symbol keeps its colours (a white symbol on a coloured
///   plate takes the plate's colour, a dark one on a light plate turns light); Light is its mirror (a near-white
///   background, a dark symbol on a dark plate turns dark);
/// - Tinted: the symbol in one colour, on a tile of that tone (a tinted icon with the apps' own tone is dark);
/// - Glass: the tile is see-through (a lens in the Dock's glass, see dock.rs), lightly tinted by the tone, and the
///   symbol white (dark on a Light tile, or in the tint).
pub fn restyle(data: &mut [u8], width: usize, margin: usize, side: usize, style: Style) {
    if style.plain() || side < 8 {
        return;
    }
    let straight = |at: usize| -> Option<[f32; 3]> {
        let p = &data[at * 4..at * 4 + 4];
        let a = p[3] as f32 / 255.0;
        (a > 0.9).then(|| [p[2], p[1], p[0]].map(|c| (c as f32 / 255.0 / a).min(1.0)))
    };
    // the plate along each edge (the middle of the edge: the corners are rounded off)
    let inset = margin + side * 9 / 100;
    let far = margin + side - 1 - side * 9 / 100;
    let mut plates = Vec::new();
    for edge in 0..4 {
        let (mut sum, mut count) = ([0.0f32; 3], 0.0);
        for step in (side * 3 / 10..side * 7 / 10).step_by(2) {
            let along = margin + step;
            let (x, y) = match edge {
                0 => (along, inset),
                1 => (along, far),
                2 => (inset, along),
                _ => (far, along),
            };
            if let Some(c) = straight(y * width + x) {
                (0..3).for_each(|i| sum[i] += c[i]);
                count += 1.0;
            }
        }
        if count > 4.0 {
            plates.push(sum.map(|v| v / count));
        }
    }
    // no plate (an icon of its own shape, like the trash can): all of it is the symbol
    let shaped = plates.is_empty();
    if shaped {
        plates.push([0.1, 0.1, 0.1]);
    }
    let plate = plates.iter().fold([0.0; 3], |acc, p| [0, 1, 2].map(|i| acc[i] + p[i] / plates.len() as f32));
    let spread = |c: [f32; 3]| c.iter().cloned().fold(0.0, f32::max) - c.iter().cloned().fold(1.0, f32::min);
    let colourful_plate = spread(plate) > 0.22;
    let light_plate = luma(plate) > 0.55;
    // the plate's colour for a white symbol on it: brightened on a dark tile, deepened on a light one
    let tinted_as = |lightness: f32| {
        let l = luma(plate).max(0.05);
        plate.map(|c| (c * (lightness / l)).min(1.0))
    };
    let (bright, deep) = (tinted_as(0.78), tinted_as(0.42));
    let light = style.tone == IconStyle::Light;
    let rows = data.len() / 4 / width.max(1);
    for y in 0..rows {
        // the tiles have the plates' soft top light: dark 0.20 at the top to 0.08 at the bottom, light 0.99 to 0.89
        let down = ((y as f32 - margin as f32) / side as f32).clamp(0.0, 1.0);
        let gray = 0.2 - 0.12 * down;
        let pale = 0.99 - 0.1 * down;
        for x in 0..width {
            let at = y * width + x;
            let p = &mut data[at * 4..at * 4 + 4];
            if p[3] == 0 {
                continue;
            }
            let a = p[3] as f32 / 255.0;
            let c = [p[2], p[1], p[0]].map(|v| (v as f32 / 255.0 / a).min(1.0));
            let near = plates.iter().map(|q| ((0..3).map(|i| (c[i] - q[i]).powi(2)).sum::<f32>() / 3.0).sqrt()).fold(1.0, f32::min);
            let background = if shaped { 0.0 } else { 1.0 - smooth(0.06, 0.22, near) };
            let ink = 1.0 - background;
            let l = luma(c);
            let neutral = spread(c) < 0.18;
            // the symbol on a dark tile, and on a light one
            let on_dark = if colourful_plate && neutral && l > 0.6 {
                mix(bright, [1.0; 3], (l - 0.6) * 0.4)
            } else if light_plate && neutral {
                let v = 0.06 + 0.9 * (1.0 - l);
                c.map(|ch| (ch + v - l).clamp(0.0, 1.0))
            } else {
                c
            };
            let on_light = if colourful_plate && neutral && l > 0.6 {
                deep
            } else if !light_plate && neutral {
                let v = 0.08 + 0.85 * (1.0 - l);
                c.map(|ch| (ch + v - l).clamp(0.0, 1.0))
            } else {
                c
            };
            let (out, alpha) = if style.glass {
                // a see-through tile tinted by the tone; the symbol white, dark on a Light tile, or in the tint
                let (tile, tile_alpha) = match style.tone {
                    IconStyle::Dark => ([0.0; 3], 0.28),
                    IconStyle::Light => ([1.0; 3], 0.34),
                    IconStyle::Default => ([1.0; 3], if style.dark { 0.06 } else { 0.1 }),
                };
                let symbol = match (style.tinted, light) {
                    (true, false) => mix(style.tint, [1.0; 3], 0.1),
                    (true, true) => mix(style.tint, [0.0; 3], 0.3),
                    (false, false) => [1.0; 3],
                    (false, true) => [0.12; 3],
                };
                let ink = smooth(0.15, 0.55, ink);
                let alpha = tile_alpha + (0.97 - tile_alpha) * ink;
                // straight colour of the tile and the symbol laid over each other
                let out = mix(tile, symbol, ink * 0.97 / alpha.max(1e-3));
                (out, a * alpha)
            } else if style.tinted {
                if light {
                    let strength = ink * (0.6 + 0.4 * (1.0 - luma(on_light)).powf(0.8));
                    let low = mix([pale; 3], style.tint, 0.08);
                    let high = mix(style.tint, [0.0; 3], 0.25);
                    (mix(low, high, strength.clamp(0.0, 1.0)), a)
                } else {
                    let strength = ink * (0.55 + 0.45 * luma(on_dark).max(l).powf(0.8));
                    let low = mix([gray * 0.6; 3], style.tint.map(|t| t * gray), 0.35);
                    let high = mix(style.tint, [1.0; 3], 0.12 * luma(on_dark));
                    (mix(low, high, strength.clamp(0.0, 1.0)), a)
                }
            } else if light {
                (mix(on_light, mix([pale; 3], plate, 0.06), background), a)
            } else {
                (mix(on_dark, mix([gray; 3], plate.map(|ch| ch * gray * 2.0), 0.08), background), a)
            };
            p[3] = (alpha * 255.0).round() as u8;
            for (i, ch) in [2, 1, 0].into_iter().enumerate() {
                p[i] = (out[ch].clamp(0.0, 1.0) * alpha * 255.0).round() as u8;
            }
        }
    }
}
const GRID: [[f32; 3]; 9] = [
    [1.0, 0.27, 0.23],
    [1.0, 0.62, 0.04],
    [1.0, 0.84, 0.04],
    [0.2, 0.78, 0.35],
    [0.39, 0.82, 1.0],
    [0.04, 0.52, 1.0],
    [0.37, 0.36, 0.9],
    [0.75, 0.35, 0.95],
    [1.0, 0.22, 0.37],
];

pub enum Art<'a> {
    Icon(&'a Pixels),
    Bare(&'a Pixels),
    Grid,
    /// The Finder: a two-tone face.
    Finder,
}

enum Fit {
    Cover(f32, [f32; 3], Pixels),
    Plate(bool, f32),
}

fn classify(pixels: &Pixels) -> Fit {
    let (width, height) = (pixels.width as usize, pixels.height as usize);
    let inset = (width.min(height) / 28).max(2);
    let opaque = |pixel: &[u8]| pixel[3] > 235;
    let (mut solid, mut bright, mut rim) = (0usize, 0.0f32, Vec::new());
    let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
    for (y, row) in pixels.data.chunks_exact(width * 4).enumerate() {
        for pixel in row.chunks_exact(4).filter(|pixel| opaque(pixel)) {
            solid += 1;
            bright += (pixel[2] as f32 * 0.299 + pixel[1] as f32 * 0.587 + pixel[0] as f32 * 0.114) / 255.0;
        }
        let first = row.chunks_exact(4).position(opaque);
        let last = row.chunks_exact(4).rposition(opaque);
        if let (Some(first), Some(last)) = (first, last) {
            (left, right) = (left.min(first), right.max(last + 1));
            (top, bottom) = (top.min(y), y + 1);
        }
        if let (Some(first), Some(last)) = (first, last)
            && last > first + inset * 4
        {
            rim.extend([first + inset, last - inset].map(|spot| &row[spot * 4..spot * 4 + 4]).into_iter().filter(|pixel| opaque(pixel)));
        }
    }
    if right <= left {
        return Fit::Plate(false, 0.68);
    }
    let (wide, tall) = (right - left, bottom - top);
    let cover = solid as f32 / (wide * tall) as f32;
    let square = (wide as f32 / tall as f32 - 1.0).abs() < 0.12;
    let body = || Pixels {
        width: wide as u32,
        height: tall as u32,
        data: (top..bottom).flat_map(|y| pixels.data[(y * width + left) * 4..(y * width + right) * 4].iter().copied()).collect(),
    };
    let count = rim.len().max(1) as f32;
    let mean = [2, 1, 0].map(|channel| rim.iter().map(|pixel| pixel[channel] as f32).sum::<f32>() / count);
    let spread = rim
        .iter()
        .map(|pixel| (0..3).map(|i| (pixel[2 - i] as f32 - mean[i]).abs()).sum::<f32>())
        .sum::<f32>()
        / count;
    let plate = mean.map(|channel| channel / 255.0);
    if square && cover > 0.86 {
        return Fit::Cover(1.0, plate, body());
    }
    if square && cover > 0.72 && spread < 120.0 {
        return Fit::Cover(1.12, plate, body());
    }
    Fit::Plate(bright / solid.max(1) as f32 > 0.8, if cover > 0.6 { 0.76 } else { 0.68 })
}

fn soften(pixels: &Pixels) -> Pixels {
    let (width, height) = (pixels.width as usize, pixels.height as usize);
    let reach = (width.min(height) / 30).max(2);
    let window = |source: &[u8], across: bool, shrink: bool| {
        let mut out = vec![0u8; source.len()];
        for y in 0..height {
            for x in 0..width {
                let (spot, limit) = if across { (x, width) } else { (y, height) };
                let at = |step: usize| if across { source[y * width + step] } else { source[step * width + x] };
                let range = spot.saturating_sub(reach)..(spot + reach + 1).min(limit);
                out[y * width + x] = if !shrink {
                    (range.map(|step| at(step) as usize).sum::<usize>() / (reach * 2 + 1)) as u8
                } else if spot < reach || spot + reach >= limit {
                    0
                } else {
                    range.map(at).min().unwrap_or(0)
                };
            }
        }
        out
    };
    let alpha: Vec<u8> = pixels.data.chunks_exact(4).map(|pixel| pixel[3]).collect();
    let eroded = window(&window(&alpha, true, true), false, true);
    let feathered = window(&window(&eroded, true, false), false, false);
    let mut data = pixels.data.clone();
    for (pixel, keep) in data.chunks_exact_mut(4).zip(feathered) {
        for channel in pixel {
            *channel = (*channel as u32 * keep as u32 / 255) as u8;
        }
    }
    Pixels { width: pixels.width, height: pixels.height, data }
}

unsafe fn squircle(dc: &ID2D1DeviceContext, origin: f32, side: f32) -> Result<ID2D1PathGeometry> {
    unsafe {
        let shape = dc.GetFactory()?.CreatePathGeometry()?;
        let sink = shape.Open()?;
        let (middle, reach) = (origin + side / 2.0, side / 2.0);
        let point = |step: usize| {
            let (sine, cosine) = (step as f32 / 128.0 * std::f32::consts::TAU).sin_cos();
            Vector2::new(
                middle + reach * cosine.signum() * cosine.abs().powf(0.4),
                middle + reach * sine.signum() * sine.abs().powf(0.4),
            )
        };
        sink.BeginFigure(point(0), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLines(&(1..128).map(point).collect::<Vec<_>>());
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        Ok(shape)
    }
}

unsafe fn gradient(dc: &ID2D1DeviceContext, top: f32, bottom: f32, stops: &[(f32, [f32; 4])]) -> Result<ID2D1Brush> {
    unsafe {
        let stops: Vec<D2D1_GRADIENT_STOP> = stops
            .iter()
            .map(|&(position, [r, g, b, a])| D2D1_GRADIENT_STOP { position, color: color(r, g, b, a) })
            .collect();
        let collection = dc.CreateGradientStopCollection(
            &stops,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_BUFFER_PRECISION_8BPC_UNORM,
            D2D1_EXTEND_MODE_CLAMP,
            D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
        )?;
        dc.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2::new(0.0, top),
                endPoint: Vector2::new(0.0, bottom),
            },
            None,
            &collection,
        )?
        .cast()
    }
}

unsafe fn picture(gfx: &Gfx, pixels: &Pixels, left: f32, top: f32, scale: (f32, f32)) -> Result<ID2D1Brush> {
    unsafe {
        let bitmap = gfx.bitmap(pixels.width, pixels.height, &pixels.data)?;
        gfx.dc
            .CreateBitmapBrush(
                &bitmap,
                Some(&D2D1_BITMAP_BRUSH_PROPERTIES1 {
                    extendModeX: D2D1_EXTEND_MODE_CLAMP,
                    extendModeY: D2D1_EXTEND_MODE_CLAMP,
                    interpolationMode: D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                }),
                Some(&D2D1_BRUSH_PROPERTIES {
                    opacity: 1.0,
                    transform: Matrix3x2::scale(scale.0, scale.1) * Matrix3x2::translation(left, top),
                }),
            )?
            .cast()
    }
}

unsafe fn fitted(gfx: &Gfx, pixels: &Pixels, origin: f32, side: f32) -> Result<()> {
    unsafe {
        let fit = side / pixels.width.max(pixels.height) as f32;
        let (width, height) = (pixels.width as f32 * fit, pixels.height as f32 * fit);
        let (left, top) = (origin + (side - width) / 2.0, origin + (side - height) / 2.0);
        let brush = picture(gfx, pixels, left, top, (fit, fit))?;
        gfx.dc.FillRectangle(&rect(left, top, left + width, top + height), &brush);
        Ok(())
    }
}

/// A tile in the current icon style (`set_style`).
pub fn bake(gfx: &Gfx, art: Art) -> Result<ID2D1Bitmap1> {
    bake_as(gfx, art, style())
}

/// The pixels of a bitmap drawn on the GPU.
unsafe fn read_back(gfx: &Gfx, bitmap: &ID2D1Bitmap1, side: u32) -> Result<Vec<u8>> {
    unsafe {
        let cpu = gfx.dc.CreateBitmap(
            D2D_SIZE_U { width: side, height: side },
            None,
            0,
            &D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            },
        )?;
        cpu.CopyFromBitmap(None, bitmap, None)?;
        let mapped = cpu.Map(D2D1_MAP_OPTIONS_READ)?;
        let row = side as usize * 4;
        let mut out = vec![0u8; row * side as usize];
        for y in 0..side as usize {
            let from = std::slice::from_raw_parts(mapped.bits.add(y * mapped.pitch as usize), row);
            out[y * row..(y + 1) * row].copy_from_slice(from);
        }
        cpu.Unmap()?;
        Ok(out)
    }
}

pub fn bake_as(gfx: &Gfx, art: Art, style: Style) -> Result<ID2D1Bitmap1> {
    let dc = &gfx.dc;
    let margin = SIDE * BLEED;
    let whole = (SIDE + margin * 2.0) as u32;
    let styled = !style.plain();
    unsafe {
        let canvas = || {
            dc.CreateBitmap(
                D2D_SIZE_U { width: whole, height: whole },
                None,
                0,
                &D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                    ..Default::default()
                },
            )
        };
        let target = canvas()?;
        let shape = squircle(dc, margin, SIDE)?;
        let light = [(0.0, [1.0, 1.0, 1.0, 1.0]), (1.0, [0.87, 0.88, 0.9, 1.0])];
        let dark = [(0.0, [0.27, 0.27, 0.29, 1.0]), (1.0, [0.12, 0.12, 0.13, 1.0])];
        let plate = |stops: &[(f32, [f32; 4])]| -> Result<()> {
            dc.FillGeometry(&shape, &gradient(dc, margin, margin + SIDE, stops)?, None);
            Ok(())
        };

        let list = dc.CreateCommandList()?;
        dc.SetTarget(&list);
        dc.BeginDraw();
        let mut glazed = true;
        let drawn = (|| -> Result<()> {
            match art {
                Art::Bare(pixels) => {
                    glazed = false;
                    fitted(gfx, pixels, margin, SIDE)?;
                }
                Art::Grid => {
                    plate(&dark)?;
                    let (cell, pitch) = (SIDE * 0.185, SIDE * 0.255);
                    let start = margin + SIDE / 2.0 - pitch - cell / 2.0;
                    for (index, [r, g, b]) in GRID.into_iter().enumerate() {
                        let (x, y) = (start + (index % 3) as f32 * pitch, start + (index / 3) as f32 * pitch);
                        dc.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT { rect: rect(x, y, x + cell, y + cell), radiusX: cell * 0.3, radiusY: cell * 0.3 },
                            gfx.ink(color(r, g, b, 1.0)),
                        );
                    }
                }
                Art::Finder => {
                    // Left half light blue, right half deeper blue, the same squircle as every tile.
                    let face = |stops: &[(f32, [f32; 4])]| -> Result<()> {
                        dc.FillGeometry(&shape, &gradient(dc, margin, margin + SIDE, stops)?, None);
                        Ok(())
                    };
                    face(&[(0.0, [0.55, 0.85, 1.0, 1.0]), (1.0, [0.22, 0.62, 0.98, 1.0])])?;
                    dc.PushAxisAlignedClip(&rect(margin + SIDE / 2.0, margin, margin + SIDE, margin + SIDE), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    face(&[(0.0, [0.16, 0.55, 0.96, 1.0]), (1.0, [0.06, 0.34, 0.86, 1.0])])?;
                    dc.PopAxisAlignedClip();
                    let at = |x: f32, y: f32| Vector2::new(margin + SIDE * x, margin + SIDE * y);
                    let ink = [0.06, 0.16, 0.34];
                    let stroke = SIDE * 0.045;
                    // eyes, the nose, the smile
                    for x in [0.31, 0.69] {
                        dc.DrawLine(at(x, 0.27), at(x, 0.43), gfx.ink(color(ink[0], ink[1], ink[2], 0.92)), stroke, None);
                    }
                    let nose = [(0.55, 0.30), (0.53, 0.42), (0.50, 0.54), (0.47, 0.62), (0.52, 0.66)];
                    for pair in nose.windows(2) {
                        dc.DrawLine(at(pair[0].0, pair[0].1), at(pair[1].0, pair[1].1), gfx.ink(color(ink[0], ink[1], ink[2], 0.92)), stroke * 0.8, None);
                    }
                    let smile: Vec<Vector2> = (0..=16)
                        .map(|step| {
                            let t = step as f32 / 16.0;
                            at(0.22 + 0.56 * t, 0.70 + 0.13 * (1.0 - (2.0 * t - 1.0).powi(2)))
                        })
                        .collect();
                    for pair in smile.windows(2) {
                        dc.DrawLine(pair[0], pair[1], gfx.ink(color(ink[0], ink[1], ink[2], 0.92)), stroke * 0.9, None);
                    }
                }
                Art::Icon(pixels) => match classify(pixels) {
                    Fit::Cover(scale, [r, g, b], body) => {
                        let soft = soften(&body);
                        let side = SIDE * scale;
                        let fit = side / soft.width.max(soft.height) as f32;
                        let left = margin + (SIDE - soft.width as f32 * fit) / 2.0;
                        let top = margin + (SIDE - soft.height as f32 * fit) / 2.0;
                        dc.FillGeometry(&shape, gfx.ink(color(r, g, b, 1.0)), None);
                        dc.FillGeometry(&shape, &picture(gfx, &soft, left, top, (fit, fit))?, None);
                    }
                    Fit::Plate(pale, share) => {
                        plate(if pale { &dark } else { &light })?;
                        fitted(gfx, pixels, margin + SIDE * (1.0 - share) / 2.0, SIDE * share)?;
                    }
                },
            }
            // a restyled tile gets its sheen after the restyle (the restyle would take the sheen for the symbol)
            if glazed && !styled {
                let sheen = [(0.0, [1.0, 1.0, 1.0, 0.55]), (0.42, [1.0, 1.0, 1.0, 0.0]), (1.0, [0.0, 0.0, 0.0, 0.18])];
                let inner = squircle(dc, margin + 1.5, SIDE - 3.0)?;
                dc.DrawGeometry(&inner, &gradient(dc, margin, margin + SIDE, &sheen)?, 3.0, None);
            }
            Ok(())
        })();
        dc.EndDraw(None, None)?;
        list.Close()?;
        drawn?;

        // the icon style: the tile is drawn, read back and its pixels restyled
        let image: windows::Win32::Graphics::Direct2D::ID2D1Image = if styled {
            let plain = canvas()?;
            dc.SetTarget(&plain);
            dc.BeginDraw();
            dc.Clear(None);
            dc.DrawImage(&list, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            dc.EndDraw(None, None)?;
            dc.SetTarget(None);
            let mut pixels = read_back(gfx, &plain, whole)?;
            restyle(&mut pixels, whole as usize, margin as usize, SIDE as usize, style);
            gfx.bitmap(whole, whole, &pixels)?.cast()?
        } else {
            list.cast()?
        };
        let clear = style.glass;

        dc.SetTarget(&target);
        dc.BeginDraw();
        dc.Clear(None);
        let shadow = dc.CreateEffect(&CLSID_D2D1Shadow)?;
        shadow.SetInput(0, &image, true);
        shadow.SetValue(
            D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32,
            D2D1_PROPERTY_TYPE_FLOAT,
            &(SIDE * 0.035).to_ne_bytes(),
        )?;
        // a Clear tile is glass in the Dock's glass: only its white symbol casts a soft shadow, which keeps it
        // readable over bright wallpaper
        let dim = [0.0f32, 0.0, 0.0, if clear { 0.38 } else { 0.42 }].map(f32::to_ne_bytes).concat();
        shadow.SetValue(D2D1_SHADOW_PROP_COLOR.0 as u32, D2D1_PROPERTY_TYPE_VECTOR4, &dim)?;
        if clear {
            shadow.SetValue(D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &(SIDE * 0.018).to_ne_bytes())?;
        }
        dc.DrawImage(
            &shadow.GetOutput()?,
            Some(&Vector2::new(0.0, SIDE * if clear { 0.012 } else { 0.04 })),
            None,
            D2D1_INTERPOLATION_MODE_LINEAR,
            D2D1_COMPOSITE_MODE_SOURCE_OVER,
        );
        dc.DrawImage(&image, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
        if styled && glazed && !clear {
            // the dark tiles keep a softer top light
            let sheen = [(0.0, [1.0, 1.0, 1.0, 0.28]), (0.42, [1.0, 1.0, 1.0, 0.0]), (1.0, [1.0, 1.0, 1.0, 0.06])];
            let inner = squircle(dc, margin + 1.5, SIDE - 3.0)?;
            dc.DrawGeometry(&inner, &gradient(dc, margin, margin + SIDE, &sheen)?, 3.0, None);
        }
        dc.EndDraw(None, None)?;
        dc.SetTarget(None);
        Ok(target)
    }
}
