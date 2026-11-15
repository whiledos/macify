//! Renders the Control Center's glass over a dark app-like backdrop to PNG files, to look at the outlines and
//! the transparency without touching a desktop. Not a check: it only writes pictures when `MACIFY_PREVIEW_DIR`
//! is set (a folder), and passes otherwise.

use macify_glass::{
    engine::{Look, Scene, Shape},
    offscreen::{Image, Offscreen},
};

const W: u32 = 380;
const H: u32 = 520;
const LEFT: f32 = 21.0;
const TOP: f32 = 21.0;

/// The glass pieces of the Control Center: rectangle (points) and corner radius.
const GLASS: [([f32; 4], f32); 12] = [
    ([12.0, 12.0, 164.0, 72.0], 30.0),
    ([12.0, 82.0, 164.0, 142.0], 30.0),
    ([12.0, 152.0, 164.0, 212.0], 30.0),
    ([174.0, 12.0, 326.0, 142.0], 28.0),
    ([176.0, 152.0, 236.0, 212.0], 30.0),
    ([264.0, 152.0, 324.0, 212.0], 30.0),
    ([12.0, 222.0, 72.0, 282.0], 30.0),
    ([82.0, 222.0, 142.0, 282.0], 30.0),
    ([152.0, 222.0, 326.0, 282.0], 30.0),
    ([12.0, 292.0, 326.0, 352.0], 26.0),
    ([12.0, 362.0, 326.0, 422.0], 26.0),
    ([108.0, 432.0, 230.0, 462.0], 15.0),
];

fn backdrop() -> Image {
    Image::from_fn(W, H, |x, y| {
        // a dark application window with lines of text, over a bluish wallpaper on the right edge
        let wall = [18 + (x / 8) as u8, 26 + (y / 14) as u8, 44 + (x / 6) as u8];
        let in_window = x < 330;
        if !in_window {
            return wall;
        }
        let (line, row) = (y / 17, y % 17);
        let word = x / 9;
        let inked = (4..12).contains(&row) && (24..320).contains(&x) && (line * 7 + word * 13) % 5 != 0;
        if inked { [150, 150, 158] } else { [30, 30, 33] }
    })
}

fn scene(round: bool, dark: bool) -> Scene {
    let mut scene = Scene::new([W as f32, H as f32], 1.0, Look { dark, ..Look::default() });
    for (b, radius) in GLASS {
        let center = [LEFT + (b[0] + b[2]) / 2.0, TOP + (b[1] + b[3]) / 2.0];
        let half = [(b[2] - b[0]) / 2.0, (b[3] - b[1]) / 2.0];
        let _ = round;
        scene = scene.with(Shape::rounded(center, half, radius).frost(0.22).adapt(0.35));
    }
    scene
}

fn save(image: &Image, path: &std::path::Path) {
    image::save_buffer(path, &image.rgba, image.width, image.height, image::ColorType::Rgba8).unwrap();
}

#[test]
fn control_center_pictures() {
    let Ok(dir) = std::env::var("MACIFY_PREVIEW_DIR") else { return };
    let dir = std::path::PathBuf::from(dir);
    let r = Offscreen::new().expect("WARP");
    let back = backdrop();
    save(&back, &dir.join("backdrop.png"));
    for (name, round, dark) in [("round-dark", true, true), ("round-light", true, false)] {
        let image = r.render(&back, &scene(round, dark)).unwrap();
        save(&image, &dir.join(format!("{name}.png")));
    }
}
