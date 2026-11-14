use windows::{
    Win32::Graphics::Direct2D::{
        CLSID_D2D1Shadow,
        Common::{
            D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COMPOSITE_MODE_SOURCE_OVER,
            D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
        },
        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_BRUSH_PROPERTIES1, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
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

use macify_glass::gfx::{Gfx, color, rect};
use macify_winshell::apps::Pixels;

pub const BLEED: f32 = 0.14;
const SIDE: f32 = 256.0;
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

pub fn bake(gfx: &Gfx, art: Art) -> Result<ID2D1Bitmap1> {
    let dc = &gfx.dc;
    let margin = SIDE * BLEED;
    let whole = (SIDE + margin * 2.0) as u32;
    unsafe {
        let target = dc.CreateBitmap(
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
        )?;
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
            if glazed {
                let sheen = [(0.0, [1.0, 1.0, 1.0, 0.55]), (0.42, [1.0, 1.0, 1.0, 0.0]), (1.0, [0.0, 0.0, 0.0, 0.18])];
                let inner = squircle(dc, margin + 1.5, SIDE - 3.0)?;
                dc.DrawGeometry(&inner, &gradient(dc, margin, margin + SIDE, &sheen)?, 3.0, None);
            }
            Ok(())
        })();
        dc.EndDraw(None, None)?;
        list.Close()?;
        drawn?;

        dc.SetTarget(&target);
        dc.BeginDraw();
        dc.Clear(None);
        let shadow = dc.CreateEffect(&CLSID_D2D1Shadow)?;
        shadow.SetInput(0, &list, true);
        shadow.SetValue(
            D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32,
            D2D1_PROPERTY_TYPE_FLOAT,
            &(SIDE * 0.035).to_ne_bytes(),
        )?;
        let dim = [0.0f32, 0.0, 0.0, 0.42].map(f32::to_ne_bytes).concat();
        shadow.SetValue(D2D1_SHADOW_PROP_COLOR.0 as u32, D2D1_PROPERTY_TYPE_VECTOR4, &dim)?;
        dc.DrawImage(
            &shadow.GetOutput()?,
            Some(&Vector2::new(0.0, SIDE * 0.04)),
            None,
            D2D1_INTERPOLATION_MODE_LINEAR,
            D2D1_COMPOSITE_MODE_SOURCE_OVER,
        );
        dc.DrawImage(&list, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
        dc.EndDraw(None, None)?;
        dc.SetTarget(None);
        Ok(target)
    }
}
