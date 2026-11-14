//! The glass must look like the one in the standalone `liquid-glass` prototype - the look it was
//! built to keep. This renders the ORIGINAL prototype shader (`tests/reference/liquid-glass.hlsl`,
//! unchanged) and the engine's shader through the same pipeline, on the same backdrops and shapes,
//! and compares them pixel by pixel. At default settings (slider at Clear, no accessibility mode)
//! and 100% scale the two must agree.

use macify_glass::{
    engine::{Light, Look, Scene, Shape, ShapeKind, Variant},
    lab::{Backdrop, CELL},
    offscreen::{Image, Offscreen},
};

const PROTOTYPE: &str = include_str!("reference/liquid-glass.hlsl");
/// `float4 uRes, uOpt, uMouse; float4 uA[16], uB[16];`
const PROTOTYPE_FLOAT4S: usize = 3 + 16 + 16;
/// The prototype always runs with a merge radius of 30 px (its smooth-min divides by it, so 0 is not valid).
const MERGE: f32 = 30.0;

struct Case {
    name: String,
    scene: Scene,
    clear: bool,
    merge: f32,
}

fn prototype_constants(case: &Case) -> Vec<[f32; 4]> {
    let scene = &case.scene;
    let mut c = vec![[0.0f32; 4]; PROTOTYPE_FLOAT4S];
    c[0] = [scene.size[0], scene.size[1], scene.time, scene.shapes.len() as f32];
    c[1] = [0.0, case.clear as u32 as f32, 0.0, case.merge];
    c[2] = [scene.light.pointer[0], scene.light.pointer[1], scene.light.glow, scene.light.rotation];
    for (i, shape) in scene.shapes.iter().enumerate() {
        c[3 + i] = [shape.center[0], shape.center[1], shape.half[0], shape.half[1]];
        c[3 + 16 + i] = [shape.kind as u32 as f32, 0.0, 0.0, 0.0];
    }
    c
}

fn size() -> [f32; 2] {
    [CELL.0 as f32, CELL.1 as f32]
}

fn cases() -> Vec<Case> {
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
    let mut cases = Vec::new();
    for clear in [false, true] {
        let variant = if clear { Variant::Clear } else { Variant::Regular };
        for kind in kinds {
            let half = if kind == ShapeKind::Capsule || kind == ShapeKind::RoundRect { [120.0, 46.0] } else { [64.0, 64.0] };
            let mut scene = Scene::new(size(), 1.0, Look::default()).with(Shape::new(kind, [160.0, 95.0], half).variant(variant));
            scene.time = 2.5; // only the blob uses it
            scene.merge = MERGE;
            cases.push(Case { name: format!("{kind:?}-{}", if clear { "clear" } else { "regular" }), scene, clear, merge: MERGE });
        }
        // three sizes at once, melting into each other
        let mut scene = Scene::new(size(), 1.0, Look::default())
            .with(Shape::new(ShapeKind::Circle, [110.0, 90.0], [44.0, 44.0]).variant(variant))
            .with(Shape::new(ShapeKind::Circle, [190.0, 90.0], [44.0, 44.0]).variant(variant))
            .with(Shape::new(ShapeKind::Capsule, [160.0, 150.0], [70.0, 22.0]).variant(variant));
        scene.merge = MERGE;
        cases.push(Case { name: format!("merge-{}", if clear { "clear" } else { "regular" }), scene, clear, merge: MERGE });
        // the key light dragged around by the pointer, with the touch glow on
        let mut scene = Scene::new(size(), 1.0, Look::default())
            .with(Shape::new(ShapeKind::Squircle, [160.0, 95.0], [70.0, 70.0]).variant(variant));
        scene.light = Light { pointer: [120.0, 70.0], glow: 0.6, rotation: 0.7 };
        scene.merge = MERGE;
        cases.push(Case { name: format!("pointer-light-{}", if clear { "clear" } else { "regular" }), scene, clear, merge: MERGE });
    }
    cases
}

fn compare(a: &Image, b: &Image) -> (f64, f64, u8) {
    let (mut total, mut far, mut worst) = (0u64, 0u64, 0u8);
    for (x, y) in a.rgba.iter().zip(&b.rgba) {
        let d = x.abs_diff(*y);
        total += d as u64;
        far += (d > 12) as u64;
        worst = worst.max(d);
    }
    let n = a.rgba.len() as f64;
    (total as f64 / n, far as f64 / n, worst)
}

#[test]
fn the_engine_looks_like_the_liquid_glass_prototype_at_default_settings() {
    let off = Offscreen::new().expect("WARP");
    let reference = off.pipeline_from_source(PROTOTYPE, PROTOTYPE_FLOAT4S * 16).expect("the prototype shader compiles");
    let mut report = Vec::new();
    let mut failures = Vec::new();
    for backdrop in [Backdrop::Daylight, Backdrop::Night, Backdrop::Stripes, Backdrop::Document, Backdrop::Wallpaper] {
        let image = backdrop.image(CELL.0, CELL.1);
        for case in cases() {
            let mine = off.render(&image, &case.scene).unwrap();
            let constants = prototype_constants(&case);
            let theirs = unsafe { off.render_raw(&reference, &image, constants.as_ptr() as *const _) }.unwrap();
            let (mean, far, worst) = compare(&mine, &theirs);
            report.push(format!("{:>9} {:<24} mean {:5.2}  >12: {:6.3}%  worst {:3}", backdrop.name(), case.name, mean, far * 100.0, worst));
            if mean > 0.15 || far > 0.0005 {
                failures.push(format!("{} / {}: mean {mean:.2}, {:.3}% of values off by more than 12, worst {worst}", backdrop.name(), case.name, far * 100.0));
            }
        }
    }
    eprintln!("{}", report.join("\n"));
    assert!(failures.is_empty(), "the glass drifted from the prototype:\n{}", failures.join("\n"));
}

#[test]
fn the_reference_shader_is_really_the_unchanged_prototype() {
    // A guard against "fixing" the reference to make a failing comparison pass.
    assert!(PROTOTYPE.contains("// Liquid Glass, following Apple's description of the material's layers:"));
    assert!(PROTOTYPE.contains("float4 uA[16];  // cx, cy, half-width, half-height"));
    assert!(PROTOTYPE.contains("col *= 1.0 - 0.35 * smoothstep(0.45, 0.85, amb);"));
    assert!(PROTOTYPE.contains("col = lerp(col, body, lerp(0.20, 0.13, thick));"));
}
