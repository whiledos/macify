//! Renders the main glass surfaces (Dock, a menu-bar pill, a menu, an alert, Control Center tiles) over a
//! busy wallpaper with text, light and dark, to PNG files - to look at the macOS 27 recipe without touching
//! a desktop. Not a check: it only writes pictures when `MACIFY_PREVIEW_DIR` is set (a folder).

use macify_glass::{
    engine::{Look, Scene, Shape},
    lab::Backdrop,
    offscreen::{Image, Offscreen},
};

const S: f32 = 2.0;
const W: u32 = 1000;
const H: u32 = 640;

fn backdrop(dark: bool) -> Image {
    let wall = Backdrop::Wallpaper.image(W, H);
    Image::from_fn(W, H, |x, y| {
        // a window with lines of text on the left half, the wallpaper elsewhere
        if x < 470 && y > 40 && y < 600 {
            let (row, line) = (y % 24, y / 24);
            let inked = (8..18).contains(&row) && (30..440).contains(&x) && ((x / 11) * 7 + line * 5) % 6 != 0;
            let (paper, ink) = if dark { ([30, 30, 33], [200, 200, 205]) } else { ([250, 250, 250], [40, 40, 44]) };
            return if inked { ink } else { paper };
        }
        let p = wall.pixel(x, y);
        [p[0], p[1], p[2]]
    })
}

fn scene(dark: bool) -> Scene {
    let pt = |v: f32| v * S;
    let mut scene = Scene::new([W as f32, H as f32], S, Look { dark, ..Look::default() });
    // the Dock: 55 pt tall, radius 15, over text and wallpaper
    scene.shapes.push(Shape::rounded([pt(250.0), pt(290.0)], [pt(200.0), pt(27.5)], pt(15.0)).scatter_bias(0.0).dock_body());
    // a menu-bar item pill, 25 pt
    scene.shapes.push(Shape::rounded([pt(60.0), pt(20.0)], [pt(40.0), pt(12.5)], pt(12.5)));
    // a menu: 244 x 160, radius 12, frost 0.6 (popup.rs)
    scene.shapes.push(Shape::rounded([pt(160.0), pt(130.0)], [pt(122.0), pt(70.0)], pt(12.0)).frost(0.6).adapt(0.0));
    // an alert: 260 x 216, radius 34 (dialog.rs)
    scene.shapes.push(Shape::rounded([pt(390.0), pt(140.0)], [pt(100.0), pt(108.0)], pt(34.0)).frost(0.8).adapt(0.0));
    // Control Center round button and a tile
    scene.shapes.push(Shape::rounded([pt(70.0), pt(230.0)], [pt(30.0), pt(30.0)], pt(30.0)).frost(0.22).adapt(0.35));
    scene
}

fn save(image: &Image, path: &std::path::Path) {
    image::save_buffer(path, &image.rgba, image.width, image.height, image::ColorType::Rgba8).unwrap();
}

#[test]
fn surfaces_pictures() {
    let Ok(dir) = std::env::var("MACIFY_PREVIEW_DIR") else { return };
    let dir = std::path::PathBuf::from(dir);
    let r = Offscreen::new().expect("WARP");
    for dark in [false, true] {
        let back = backdrop(dark);
        let image = r.render(&back, &scene(dark)).unwrap();
        save(&image, &dir.join(format!("surfaces-{}.png", if dark { "dark" } else { "light" })));
    }
}
