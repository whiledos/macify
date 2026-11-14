//! Renders the Glass Lab contact sheets to PNG files.
//!
//!     cargo run -p macify-glass --example glass_lab -- <output-dir>
//!
//! The glass windows of the live shell are excluded from screen capture, so these sheets are the
//! way to look at the material: Regular/Clear at three positions of the Clear <-> Tinted slider on
//! light and dark content, every shape, and the accessibility modes.

use macify_glass::{
    lab::{self, CELL},
    offscreen::{Image, Offscreen},
};

fn save(image: &Image, path: &std::path::Path) {
    image::save_buffer(path, &image.rgba, image.width, image.height, image::ColorType::Rgba8).expect("write png");
    println!("wrote {} ({}x{})", path.display(), image.width, image.height);
}

fn main() {
    let out = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "glass-lab".into()));
    std::fs::create_dir_all(&out).expect("create output directory");
    let offscreen = Offscreen::new().expect("WARP device");

    let (columns, cells) = lab::variants_sheet();
    println!("variants: columns = Regular/Clear x slider 0, 0.5, 1; rows = {}", cells.chunks(columns as usize).map(|row| row[0].name.rsplitn(3, '-').last().unwrap().to_owned()).collect::<Vec<_>>().join(", "));
    save(&lab::render_sheet(&offscreen, columns, &cells).expect("render"), &out.join("variants.png"));

    let (columns, cells) = lab::shapes_sheet();
    println!("shapes: {}", cells.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", "));
    save(&lab::render_sheet(&offscreen, columns, &cells).expect("render"), &out.join("shapes.png"));

    let (columns, cells) = lab::accessibility_sheet();
    println!("accessibility: columns = normal, reduce transparency, increase contrast, both; rows = light, dark");
    save(&lab::render_sheet(&offscreen, columns, &cells).expect("render"), &out.join("accessibility.png"));

    // single cells at full size for a closer look
    for (name, backdrop, dark) in [("close-daylight", lab::Backdrop::Daylight, false), ("close-night", lab::Backdrop::Night, true)] {
        let look = macify_glass::engine::Look { clarity: 0.0, dark, ..Default::default() };
        let scene = lab::typical(macify_glass::engine::Variant::Regular, look);
        let image = offscreen.render(&backdrop.image(CELL.0, CELL.1), &scene).expect("render");
        save(&image, &out.join(format!("{name}.png")));
    }
}
