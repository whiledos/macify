//! Renders the Dock's glass with Clear icons (inlays: a lens per icon) over lines of text to PNG files, to look at
//! the icons' refraction without touching a desktop. Not a check: it only writes pictures when `MACIFY_PREVIEW_DIR`
//! is set (a folder), and passes otherwise; it does check that the shader compiles and draws the inlays.

use macify_glass::{
    engine::{Look, Scene, Shape, ShapeKind},
    offscreen::{Image, Offscreen},
};

const W: u32 = 620;
const H: u32 = 190;

fn backdrop() -> Image {
    Image::from_fn(W, H, |x, y| {
        // a dark window with lines of light text
        let (line, row) = (y / 19, y % 19);
        let word = x / 8;
        let inked = (5..13).contains(&row) && (line * 7 + word * 11) % 6 != 0 && (x / 3 + y) % 4 != 0;
        if inked { [205, 205, 210] } else { [28, 28, 30] }
    })
}

fn scene(dark: bool, inlays: bool) -> Scene {
    let mut scene = Scene::new([W as f32, H as f32], 1.0, Look { dark, ..Look::default() });
    scene.shapes.push(Shape::rounded([310.0, 140.0], [290.0, 41.0], 30.0).dock_body());
    if inlays {
        for index in 0..7 {
            let x = 50.0 + index as f32 * 68.0 + 50.0;
            scene.shapes.push(Shape::new(ShapeKind::Squircle, [x, 136.0], [27.0, 27.0]).dock_body().inlay());
        }
        // a magnified one, rising above the bar
        scene.shapes.push(Shape::new(ShapeKind::Squircle, [576.0, 112.0], [24.0, 24.0]).dock_body().inlay());
    }
    scene
}

/// Bright green wallpaper with dark text, the hardest case for the white symbols.
fn bright() -> Image {
    Image::from_fn(W, H, |x, y| {
        let (line, row) = (y / 22, y % 22);
        let inked = (6..16).contains(&row) && ((line * 5 + x / 9 * 7) % 6 != 0) && (x / 3 + y) % 3 != 0;
        if inked { [30, 30, 30] } else { [120 + (x / 12) as u8, 190, 40] }
    })
}

fn save(image: &Image, path: &std::path::Path) {
    image::save_buffer(path, &image.rgba, image.width, image.height, image::ColorType::Rgba8).unwrap();
}

#[test]
fn dock_with_clear_icons() {
    let r = Offscreen::new().expect("WARP");
    let back = backdrop();
    let plain = r.render(&back, &scene(true, false)).unwrap();
    let lensed = r.render(&back, &scene(true, true)).unwrap();
    // the inlays bend what is behind them: inside an icon the picture differs from the plain Dock's
    let at = |image: &Image, x: u32, y: u32| image.rgba[((y * W + x) * 4) as usize..((y * W + x) * 4 + 3) as usize].to_vec();
    let differs = (110..140).any(|x| (112..160).any(|y| at(&plain, x, y) != at(&lensed, x, y)));
    assert!(differs, "the Clear icons change nothing");
    let Ok(dir) = std::env::var("MACIFY_PREVIEW_DIR") else { return };
    let dir = std::path::PathBuf::from(dir);
    save(&back, &dir.join("dock-backdrop.png"));
    save(&plain, &dir.join("dock-plain.png"));
    save(&lensed, &dir.join("dock-clear-dark.png"));
    save(&r.render(&back, &scene(false, true)).unwrap(), &dir.join("dock-clear-light.png"));
    save(&r.render(&bright(), &scene(true, true)).unwrap(), &dir.join("dock-clear-green.png"));
}
