//! Glass Lab: synthetic backdrops and a catalogue of scenes that show every variant, shape and
//! accessibility mode on light and dark content. `examples/glass_lab.rs` renders them to PNG
//! contact sheets; the tests use the same cells for golden frames and property checks.

use crate::{
    engine::{Look, Scene, Shape, ShapeKind, Variant},
    offscreen::{Image, Offscreen},
};

pub const CELL: (u32, u32) = (320, 190);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backdrop {
    Daylight,
    Night,
    Stripes,
    Document,
    Wallpaper,
}

impl Backdrop {
    pub fn name(self) -> &'static str {
        match self {
            Backdrop::Daylight => "daylight",
            Backdrop::Night => "night",
            Backdrop::Stripes => "stripes",
            Backdrop::Document => "document",
            Backdrop::Wallpaper => "wallpaper",
        }
    }

    pub fn image(self, width: u32, height: u32) -> Image {
        let (w, h) = (width as f32, height as f32);
        match self {
            Backdrop::Daylight => Image::from_fn(width, height, |x, y| {
                let t = y as f32 / h;
                let base = [0.62 + 0.33 * t, 0.78 + 0.18 * t, 0.96 + 0.03 * t];
                blobs(x as f32 / w, y as f32 / h, base, &[(0.2, 0.3, 0.18, [0.3, 0.2, 0.0]), (0.8, 0.7, 0.2, [-0.25, -0.1, 0.0])])
            }),
            Backdrop::Night => Image::from_fn(width, height, |x, y| {
                let t = y as f32 / h;
                let base = [0.05 + 0.03 * t, 0.06 + 0.04 * t, 0.14 + 0.06 * t];
                blobs(
                    x as f32 / w,
                    y as f32 / h,
                    base,
                    &[(0.25, 0.35, 0.22, [0.55, 0.12, 0.35]), (0.75, 0.6, 0.25, [0.05, 0.35, 0.6]), (0.5, 0.95, 0.2, [0.4, 0.3, 0.05])],
                )
            }),
            Backdrop::Stripes => Image::from_fn(width, height, |x, _| match (x / 10) % 4 {
                0 => [24, 24, 28],
                1 => [244, 244, 244],
                2 => [222, 62, 62],
                _ => [48, 92, 224],
            }),
            Backdrop::Document => Image::from_fn(width, height, |x, y| {
                let (line, row) = (y / 17, y % 17);
                let word = x / 9;
                let inked = (4..12).contains(&row)
                    && (14..width.saturating_sub(14)).contains(&x)
                    && hash(line, word) % 6 != 0
                    && hash(line, word / 4 + 100) % 9 != 0;
                if inked { [34, 34, 38] } else { [252, 252, 250] }
            }),
            Backdrop::Wallpaper => Image::from_fn(width, height, |x, y| {
                blobs(
                    x as f32 / w,
                    y as f32 / h,
                    [0.34, 0.40, 0.52],
                    &[(0.15, 0.2, 0.3, [0.4, 0.15, 0.1]), (0.85, 0.25, 0.25, [0.1, 0.3, 0.4]), (0.5, 0.85, 0.35, [0.3, 0.35, 0.05])],
                )
            }),
        }
    }
}

fn hash(a: u32, b: u32) -> u32 {
    let mut h = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^ (h >> 12)
}

/// A smooth base colour with Gaussian colour blobs (`(x, y, radius)` as fractions of the image).
fn blobs(x: f32, y: f32, base: [f32; 3], list: &[(f32, f32, f32, [f32; 3])]) -> [u8; 3] {
    let mut c = base;
    for &(cx, cy, r, color) in list {
        let d2 = ((x - cx) * (x - cx) + (y - cy) * (y - cy)) / (r * r);
        let k = (-d2).exp();
        for i in 0..3 {
            c[i] += color[i] * k;
        }
    }
    [0, 1, 2].map(|i| (c[i].clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
}

pub struct Cell {
    pub name: String,
    pub backdrop: Backdrop,
    pub scene: Scene,
}

fn size() -> [f32; 2] {
    [CELL.0 as f32, CELL.1 as f32]
}

/// A small button, a panel and a dock-like capsule: the three sizes of glass the shell uses.
pub fn typical(variant: Variant, look: Look) -> Scene {
    Scene::new(size(), 1.0, look)
        .with(Shape::new(ShapeKind::Circle, [58.0, 58.0], [30.0, 30.0]).variant(variant))
        .with(Shape::rounded([218.0, 60.0], [84.0, 40.0], 22.0).variant(variant))
        .with(Shape::rounded([160.0, 148.0], [138.0, 28.0], 24.0).variant(variant))
}

/// Rows: backdrop and appearance. Columns: Regular / Clear at three positions of the slider.
pub fn variants_sheet() -> (u32, Vec<Cell>) {
    let rows = [
        (Backdrop::Daylight, false),
        (Backdrop::Daylight, true),
        (Backdrop::Night, false),
        (Backdrop::Night, true),
        (Backdrop::Stripes, false),
        (Backdrop::Document, false),
    ];
    let columns = [
        (Variant::Regular, 0.0),
        (Variant::Clear, 0.0),
        (Variant::Regular, 0.5),
        (Variant::Clear, 0.5),
        (Variant::Regular, 1.0),
        (Variant::Clear, 1.0),
    ];
    let mut cells = Vec::new();
    for (backdrop, dark) in rows {
        for (variant, clarity) in columns {
            let look = Look { clarity, dark, ..Look::default() };
            cells.push(Cell {
                name: format!("{}-{}-{:?}-{}", backdrop.name(), if dark { "dark" } else { "light" }, variant, clarity),
                backdrop,
                scene: typical(variant, look),
            });
        }
    }
    (columns.len() as u32, cells)
}

/// Every shape kind, then three shapes melting into one another.
pub fn shapes_sheet() -> (u32, Vec<Cell>) {
    let kinds = [
        ShapeKind::Capsule,
        ShapeKind::Circle,
        ShapeKind::RoundRect,
        ShapeKind::Squircle,
        ShapeKind::Star,
        ShapeKind::Heart,
        ShapeKind::Hexagon,
        ShapeKind::Blob,
        ShapeKind::Ring,
    ];
    let mut cells = Vec::new();
    for kind in kinds {
        let half = if kind == ShapeKind::Capsule || kind == ShapeKind::RoundRect { [120.0, 46.0] } else { [64.0, 64.0] };
        cells.push(Cell {
            name: format!("shape-{kind:?}"),
            backdrop: Backdrop::Wallpaper,
            scene: Scene::new(size(), 1.0, Look { clarity: 0.0, ..Look::default() })
                .with(Shape::new(kind, [160.0, 95.0], half).variant(Variant::Regular)),
        });
    }
    let mut merged = Scene::new(size(), 1.0, Look { clarity: 0.0, ..Look::default() });
    merged.merge = 26.0;
    cells.push(Cell {
        name: "merge".into(),
        backdrop: Backdrop::Wallpaper,
        scene: merged
            .with(Shape::new(ShapeKind::Circle, [110.0, 95.0], [44.0, 44.0]))
            .with(Shape::new(ShapeKind::Circle, [190.0, 95.0], [44.0, 44.0]))
            .with(Shape::rounded([160.0, 150.0], [70.0, 22.0], 22.0)),
    });
    // the dock caption: a second element at partial opacity, not merged
    cells.push(Cell {
        name: "caption-half-faded".into(),
        backdrop: Backdrop::Daylight,
        scene: Scene::new(size(), 1.0, Look::default())
            .with(Shape::rounded([160.0, 150.0], [138.0, 28.0], 24.0).variant(Variant::Clear))
            .with(Shape::rounded([160.0, 80.0], [54.0, 18.0], 10.0).variant(Variant::Regular).adapt(0.0).opacity(0.5)),
    });
    (3, cells)
}

/// Normal, Reduce Transparency, Increase Contrast and both - light on the top row, dark below.
pub fn accessibility_sheet() -> (u32, Vec<Cell>) {
    let mut cells = Vec::new();
    for dark in [false, true] {
        for (name, reduce, contrast) in [("normal", false, false), ("reduce-transparency", true, false), ("increase-contrast", false, true), ("both", true, true)] {
            let look = Look { clarity: 0.25, dark, reduce_transparency: reduce, increase_contrast: contrast };
            cells.push(Cell {
                name: format!("{}-{}", if dark { "dark" } else { "light" }, name),
                backdrop: Backdrop::Stripes,
                scene: typical(Variant::Regular, look),
            });
        }
    }
    (4, cells)
}

/// Render the cells into one contact sheet with `columns` columns.
pub fn render_sheet(offscreen: &Offscreen, columns: u32, cells: &[Cell]) -> windows::core::Result<Image> {
    let rows = (cells.len() as u32).div_ceil(columns);
    let (width, height) = (columns * CELL.0, rows * CELL.1);
    let mut sheet = Image::solid(width, height, [128, 128, 128]);
    for (index, cell) in cells.iter().enumerate() {
        let (cx, cy) = (index as u32 % columns * CELL.0, index as u32 / columns * CELL.1);
        let piece = offscreen.render(&cell.backdrop.image(CELL.0, CELL.1), &cell.scene)?;
        for y in 0..CELL.1 {
            let from = (y * CELL.0 * 4) as usize;
            let to = (((cy + y) * width + cx) * 4) as usize;
            sheet.rgba[to..to + (CELL.0 * 4) as usize].copy_from_slice(&piece.rgba[from..from + (CELL.0 * 4) as usize]);
        }
    }
    Ok(sheet)
}
