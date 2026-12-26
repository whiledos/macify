//! Renders the glass offscreen (WARP) and checks what it does: properties of the material that
//! must hold at any tuning, plus a few golden frames (`MACIFY_UPDATE_GOLDEN=1` rewrites them).

use macify_glass::{
    engine::{Look, Scene, Shape, ShapeKind, Variant},
    lab::{self, Backdrop, CELL},
    offscreen::{Image, Offscreen},
};

fn renderer() -> Offscreen {
    Offscreen::new().expect("the WARP software device is always available on Windows")
}

fn solid() -> (u32, u32) {
    CELL
}

fn size() -> [f32; 2] {
    [CELL.0 as f32, CELL.1 as f32]
}

/// One medium-sized panel in the middle of the cell.
fn panel(variant: Variant, look: Look) -> Scene {
    Scene::new(size(), 1.0, look).with(Shape::rounded([160.0, 95.0], [110.0, 52.0], 24.0).variant(variant).frost(0.3).adapt(0.0))
}

fn centre(image: &Image) -> [u8; 4] {
    image.pixel(160, 95)
}

fn luminance(p: [u8; 4]) -> f32 {
    0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32
}

fn mean_abs_difference(a: &Image, b: &Image) -> f32 {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let total: u64 = a.rgba.iter().zip(&b.rgba).map(|(x, y)| x.abs_diff(*y) as u64).sum();
    total as f32 / a.rgba.len() as f32
}

#[test]
fn far_from_every_shape_the_backdrop_is_untouched() {
    let backdrop = Backdrop::Daylight.image(solid().0, solid().1);
    let image = renderer().render(&backdrop, &panel(Variant::Regular, Look::default())).unwrap();
    for (x, y) in [(2, 2), (CELL.0 - 3, 2), (2, CELL.1 - 3), (CELL.0 - 3, CELL.1 - 3)] {
        assert_eq!(image.pixel(x, y), backdrop.pixel(x, y), "pixel ({x}, {y}) is outside the shadow's reach");
    }
}

#[test]
fn a_shape_with_zero_opacity_draws_nothing() {
    let backdrop = Backdrop::Wallpaper.image(solid().0, solid().1);
    let scene = Scene::new(size(), 1.0, Look::default()).with(Shape::new(ShapeKind::Capsule, [160.0, 95.0], [100.0, 40.0]).opacity(0.0));
    assert_eq!(renderer().render(&backdrop, &scene).unwrap(), backdrop);
}

#[test]
fn clear_glass_shows_the_scene_and_matte_glass_does_not() {
    let r = renderer();
    let black = Image::solid(solid().0, solid().1, [0, 0, 0]);
    let white = Image::solid(solid().0, solid().1, [255, 255, 255]);
    let look = Look { clarity: 0.0, ..Look::default() };
    let clear = |bg: &Image| luminance(centre(&r.render(bg, &panel(Variant::Clear, look)).unwrap()));
    let see_through = clear(&white) - clear(&black);
    assert!(see_through > 120.0, "clear glass over white vs black differs by {see_through}");

    let matte = Look { reduce_transparency: true, ..look };
    let hidden = |bg: &Image| luminance(centre(&r.render(bg, &panel(Variant::Clear, matte)).unwrap()));
    let leak = (hidden(&white) - hidden(&black)).abs();
    assert!(leak < 25.0, "Reduce Transparency still shows {leak} of the backdrop");
}

#[test]
fn clear_glass_dims_bright_content_by_about_a_third() {
    let white = Image::solid(solid().0, solid().1, [255, 255, 255]);
    let look = Look { clarity: 0.0, ..Look::default() };
    let shown = luminance(centre(&renderer().render(&white, &panel(Variant::Clear, look)).unwrap()));
    assert!((150.0..=185.0).contains(&shown), "35% dimming of white should land near 166, got {shown}");
}

#[test]
fn the_appearance_flips_regular_glass_over_neutral_content() {
    let r = renderer();
    let grey = Image::solid(solid().0, solid().1, [128, 128, 128]);
    let at = |dark: bool| luminance(centre(&r.render(&grey, &panel(Variant::Regular, Look { dark, ..Look::default() })).unwrap()));
    assert!(at(false) > at(true) + 12.0, "light {} vs dark {}", at(false), at(true));
}

#[test]
fn regular_glass_follows_the_backdrop_when_it_adapts() {
    let r = renderer();
    let adaptive = |bg: [u8; 3], mode_dark: bool| {
        let backdrop = Image::solid(solid().0, solid().1, bg);
        let scene = Scene::new(size(), 1.0, Look { dark: mode_dark, clarity: 0.5, ..Look::default() })
            .with(Shape::rounded([160.0, 95.0], [110.0, 52.0], 24.0).frost(0.3).adapt(1.0));
        luminance(centre(&r.render(&backdrop, &scene).unwrap()))
    };
    // A light-mode glass over a dark scene turns dark; a dark-mode glass over a bright one turns light.
    assert!(adaptive([20, 20, 24], false) < 90.0, "light mode over dark content: {}", adaptive([20, 20, 24], false));
    assert!(adaptive([240, 240, 240], true) > 150.0, "dark mode over bright content: {}", adaptive([240, 240, 240], true));
}

#[test]
fn increase_contrast_draws_an_outline_the_backdrop_cannot_hide() {
    let r = renderer();
    let white = Image::solid(solid().0, solid().1, [255, 255, 255]);
    let look = Look { clarity: 0.0, ..Look::default() };
    let edge = |contrast: bool| {
        let scene = panel(Variant::Clear, Look { increase_contrast: contrast, ..look });
        // just inside the left edge (x = 160 - 110 = 50), halfway up
        luminance(r.render(&white, &scene).unwrap().pixel(51, 95))
    };
    assert!(edge(true) < edge(false) - 50.0, "outline: {} vs plain {}", edge(true), edge(false));
}

#[test]
fn the_tinted_end_of_the_slider_is_more_opaque_than_the_clear_end() {
    let r = renderer();
    let stripes = Backdrop::Stripes.image(solid().0, solid().1);
    let contrast_at = |clarity: f32| {
        let image = r.render(&stripes, &panel(Variant::Regular, Look { clarity, ..Look::default() })).unwrap();
        // spread of luminance across the middle of the panel
        let values: Vec<f32> = (100..220).map(|x| luminance(image.pixel(x, 95))).collect();
        let mean = values.iter().sum::<f32>() / values.len() as f32;
        (values.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / values.len() as f32).sqrt()
    };
    let (clear, middle, tinted) = (contrast_at(0.0), contrast_at(0.5), contrast_at(1.0));
    assert!(clear > middle && middle > tinted, "see-through detail must fall along the slider: {clear} > {middle} > {tinted}");
}

#[test]
fn glass_looks_the_same_at_any_display_scale() {
    let r = renderer();
    let look = Look { clarity: 0.3, ..Look::default() };
    let at = |scale: f32| {
        let (w, h) = (CELL.0 * scale as u32, CELL.1 * scale as u32);
        let backdrop = Backdrop::Daylight.image(w, h);
        let k = scale;
        let scene = Scene::new([w as f32, h as f32], k, look)
            .with(Shape::rounded([160.0 * k, 95.0 * k], [110.0 * k, 52.0 * k], 24.0 * k).frost(0.5).adapt(0.5));
        r.render(&backdrop, &scene).unwrap()
    };
    let (one, two) = (at(1.0), at(2.0));
    // average 2x2 blocks of the 2x render down to 1x
    let down = Image::from_fn(CELL.0, CELL.1, |x, y| {
        let mut sum = [0u32; 3];
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let p = two.pixel(x * 2 + dx, y * 2 + dy);
            for i in 0..3 {
                sum[i] += p[i] as u32;
            }
        }
        [(sum[0] / 4) as u8, (sum[1] / 4) as u8, (sum[2] / 4) as u8]
    });
    let difference = mean_abs_difference(&one, &down);
    assert!(difference < 4.0, "1x and 2x differ by {difference} levels on average");
}

/// Glass over a dark desktop used to be a darker patch on it: a fixed shade and a near-black body took up to a fifth
/// of what little light there is. Neither the Dock nor a menu may be darker than what is behind it, nor a grey veil.
#[test]
fn glass_over_a_dark_desktop_is_not_darker_than_the_desktop() {
    let r = renderer();
    for colour in [[24, 24, 40], [40, 38, 66], [70, 66, 110]] {
        let back = Image::solid(620, 190, colour);
        let behind = luminance([colour[0], colour[1], colour[2], 255]);
        let bar = Shape::rounded([310.0, 95.0], [280.0, 41.0], 30.0);
        for (name, shape) in [("dock", bar.dock_body()), ("menu", bar.frost(0.6).adapt(0.0))] {
            let scene = Scene::new([620.0, 190.0], 1.0, Look { dark: true, ..Look::default() }).with(shape);
            let image = r.render(&back, &scene).unwrap();
            for y in (60..=130).step_by(5) {
                let now = luminance(image.pixel(310, y));
                assert!(now >= behind - 1.0 && now < behind + 14.0, "{name} over {colour:?} at y {y}: {now:.1}, the desktop is {behind:.1} (of 255)");
            }
        }
    }
}

// ---- golden frames ---------------------------------------------------------------------------

fn golden(name: &str, image: &Image) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden").join(format!("{name}.png"));
    if std::env::var_os("MACIFY_UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image::save_buffer(&path, &image.rgba, image.width, image.height, image::ColorType::Rgba8).unwrap();
        return;
    }
    let expected = image::open(&path)
        .unwrap_or_else(|error| panic!("missing golden frame {} ({error}); run with MACIFY_UPDATE_GOLDEN=1", path.display()))
        .to_rgba8();
    assert_eq!((expected.width(), expected.height()), (image.width, image.height), "{name}: size changed");
    let (mut total, mut far) = (0u64, 0u64);
    for (a, b) in expected.as_raw().iter().zip(&image.rgba) {
        let d = a.abs_diff(*b) as u64;
        total += d;
        far += (d > 16) as u64;
    }
    let count = image.rgba.len() as f64;
    let (mean, share) = (total as f64 / count, far as f64 / count);
    assert!(mean < 1.5 && share < 0.005, "{name}: mean difference {mean:.2}, {:.2}% of values off by more than 16", share * 100.0);
}

#[test]
fn golden_frames() {
    let r = renderer();
    let (_, variants) = lab::variants_sheet();
    let (_, shapes) = lab::shapes_sheet();
    let (_, access) = lab::accessibility_sheet();
    let pick = |cells: &[lab::Cell], name: &str| -> Image {
        let cell = cells.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no cell {name}"));
        r.render(&cell.backdrop.image(CELL.0, CELL.1), &cell.scene).unwrap()
    };
    golden("daylight-light-regular-clear-end", &pick(&variants, "daylight-light-Regular-0"));
    golden("night-dark-regular-middle", &pick(&variants, "night-dark-Regular-0.5"));
    golden("stripes-light-clear-tinted-end", &pick(&variants, "stripes-light-Clear-1"));
    golden("shapes-merge", &pick(&shapes, "merge"));
    golden("caption-half-faded", &pick(&shapes, "caption-half-faded"));
    golden("accessibility-dark-both", &pick(&access, "dark-both"));
}
