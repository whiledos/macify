//! The Liquid Glass recipe recovered from macOS 27.2.1 (26B131), and the formulas that turn it into
//! pixels. `glass.hlsl` reads these numbers from its constant buffer and implements the same formulas;
//! the pure Rust versions here exist so the formulas can be tested without a GPU.
//!
//! Where the numbers come from (`sources/macos27-reverse`, a local static reverse; nothing was run on a Mac):
//! - `MenuBarAgent`, built-in settings initializer `0x1003c60c4` (evaluated straight-line, see
//!   `evidence/menubar-built-in-defaults.json` and `menubar-defaults-unicorn-verification.json`): the
//!   `campo.glass.backdrop.*` fields of `DisplayItemFilter.Mode.GlassBackground`, `campo.glass.specular.*`
//!   (key/fill highlight), `campo.glassShadowOpacity` and `campo.glass.shadow.effectOffset`.
//! - RenderBox `glassForeground_v1` (`evidence/renderbox-bitcode/default-103.ll`, report
//!   `LIQUID-GLASS-SHADERS.md`): the refraction profile `1 - sqrt(q (2 - q))`, the 7-tap chromatic
//!   sampling with its per-channel weights, the coverage from `fwidth` and the final distance fade.
//!
//! What the reverse does NOT give, and what is therefore our choice (kept as small as possible):
//! - which uniform slot each field lands in. The refraction fields belong to the GlassBackground filter,
//!   whose shader (`glassBackground_v1`) is recovered but not yet labelled. We give both refraction pairs
//!   the quarter-circle profile of the foreground shader and add them along the edge normal (inner -60 over
//!   16.7 pt pulls the rim inward, outer +44.8 over 28 pt pushes the inside outward: a lens), and read
//!   `refractionDistance0/1` as the edge fade (`1 - mix(..., saturate((d - D0) / (D1 - D0)))`). Reading
//!   the outer pair as the foreground's chromatic vector instead was tried: 45 pt of dispersion, a rainbow;
//! - the dispersion amount of the 7-tap chromatic sampling ([`DISPERSION`] of the displacement);
//! - the direction that highlight angle 0 points to (we keep the key light up and slightly left, as the
//!   prototype had it);
//! - the shadow's blur radius (only opacity and offset were recovered);
//! - on screen the recipe's 2 pt blur with no body left the glass invisible, so regular glass keeps the
//!   prototype's scattering and body veil on top of it (`glass.hlsl`). The later reverse
//!   (`GLASS-CPU-PARAMETERS.md`) agrees that `campo` is unusually clear: CA's own fallback blur radius is 30;
//! - later reverse (`GLASS-BACKGROUND-PARAMETERS.md`, `GLASS-CPU-PARAMETERS.md`): inner/outer refraction are
//!   GlassBackground fields F2..F5 (heights packed as 1/height), and the chromatic pair belongs to the separate
//!   foreground filter (`inputAberrationAmount/Height`, CA fallback -15 / 20 pt, with an edge fade -4.5..-3).
//!   Those fallbacks were tried in place of [`DISPERSION`] and gave a rainbow rim, so the guess stays until the
//!   Dock's own foreground values are known;
//! - the numbers of the Dock's own `GlassMaterialProvider.Configuration.dock` (the selection chain is known,
//!   its constants live in DesignLibrary and were not evaluated). The `campo` glass of the menu bar agent is
//!   the one complete set of numbers, so every surface uses it.
//!
//! Distances are points (UI units); the shader multiplies them by the display scale.

/// `DisplayItemFilter.Mode.GlassBackground` and the key/fill highlight, as initialised by MenuBarAgent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Recipe {
    pub refraction_opacity: f32,
    pub refraction_distance: [f32; 2],
    pub inner_refraction_amount: f32,
    pub inner_refraction_height: f32,
    pub outer_refraction_amount: f32,
    pub outer_refraction_height: f32,
    pub blur_radius: f32,
    /// `blurOpacity0..4` at `blurDistance0..4`: how much of the blurred backdrop shows, by signed distance
    /// to the edge (negative inside).
    pub blur_opacity: [f32; 5],
    pub blur_distance: [f32; 5],
    pub face_opacity: f32,
    pub face_white: f32,
    pub face_black: f32,
    pub face_saturation: f32,
    pub key: Highlight,
    pub fill: Highlight,
    pub specular_curvature: f32,
    pub specular_gain: f32,
    /// Vertical offset of the highlight layer, points (negative = up).
    pub specular_offset: f32,
    pub shadow_opacity: f32,
    /// Vertical offset of the shadow, points (down).
    pub shadow_offset: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Highlight {
    /// Rim thickness, points.
    pub height: f32,
    /// Direction of the light, radians (0 = the key light).
    pub angle: f32,
    /// Extra angular width of the lobe, radians (0 = a plain cosine lobe).
    pub spread: f32,
    pub amount: f32,
}

/// The values MenuBarAgent starts with (`campo.*`, before user overrides).
pub const MACOS_27: Recipe = Recipe {
    refraction_opacity: 1.0,
    refraction_distance: [-2.0, -1.33333],
    inner_refraction_amount: -60.0,
    inner_refraction_height: 16.66665,
    outer_refraction_amount: 44.8,
    outer_refraction_height: 28.0,
    blur_radius: 2.0,
    blur_opacity: [1.0, 0.0, 0.75, 1.0, 1.0],
    blur_distance: [-224.0, -1.0, 0.0, 0.0, 896.0],
    face_opacity: 1.0,
    face_white: 1.0,
    face_black: 0.0,
    face_saturation: 1.2,
    key: Highlight { height: 1.0, angle: 0.0, spread: 0.0, amount: 0.5 },
    fill: Highlight { height: 1.0, angle: std::f32::consts::PI, spread: 2.094_395_1, amount: 0.5 },
    specular_curvature: 0.7,
    specular_gain: 1.2,
    specular_offset: -1.0,
    shadow_opacity: 0.25,
    shadow_offset: 8.0,
};

impl Recipe {
    /// The recipe as the nine `float4`s of the shader's `Recipe` block, in the order `glass.hlsl` reads them.
    pub fn constants(&self) -> [[f32; 4]; 9] {
        [
            [self.inner_refraction_amount, self.inner_refraction_height, self.outer_refraction_amount, self.outer_refraction_height],
            [self.refraction_distance[0], self.refraction_distance[1], self.refraction_opacity, self.blur_radius],
            [self.blur_opacity[0], self.blur_opacity[1], self.blur_opacity[2], self.blur_opacity[3]],
            [self.blur_distance[0], self.blur_distance[1], self.blur_distance[2], self.blur_distance[3]],
            [self.blur_opacity[4], self.blur_distance[4], self.face_saturation, self.face_opacity],
            [self.key.amount, self.key.angle, self.key.spread, self.key.height],
            [self.fill.amount, self.fill.angle, self.fill.spread, self.fill.height],
            [self.specular_curvature, self.specular_gain, self.specular_offset, 0.0],
            [self.shadow_opacity, self.shadow_offset, self.face_white, self.face_black],
        ]
    }
}

/// Share of the displacement by which the red and blue taps spread (`DISPERSION` in `glass.hlsl`).
/// Not in the reverse.
pub const DISPERSION: f32 = 0.06;

/// The total displacement along the edge normal, points, at `depth` points inside an element whose
/// half-size is `half` points: the inner and the outer refraction added. Negative = sampled further in.
pub fn displacement(recipe: &Recipe, depth: f32, half: f32) -> f32 {
    let small = half.clamp(1.0, 200.0);
    refraction(recipe.inner_refraction_amount, recipe.inner_refraction_height.min(small), depth)
        + refraction(recipe.outer_refraction_amount, recipe.outer_refraction_height.min(small), depth)
}

/// The displacement profile of `glassForeground_v1`: `amount * (1 - saturate(sqrt(q (2 - q))))` with
/// `q = saturate(depth / height)`. Full amount at the edge, zero `height` points inside, along a quarter circle.
pub fn refraction(amount: f32, height: f32, depth: f32) -> f32 {
    let q = (depth / height.max(1e-4)).clamp(0.0, 1.0);
    amount * (1.0 - (q * (2.0 - q)).sqrt().clamp(0.0, 1.0))
}

/// How much of the refracted layer is kept at signed distance `d` (negative inside): it fades out over the
/// outermost points between `refractionDistance0` and `refractionDistance1`.
pub fn refraction_fade(recipe: &Recipe, d: f32) -> f32 {
    let [d0, d1] = recipe.refraction_distance;
    let t = ((d - d0) / (d1 - d0)).clamp(0.0, 1.0);
    recipe.refraction_opacity * (1.0 - t)
}

/// The blurred backdrop's opacity at signed distance `d`: piecewise linear through the five
/// (`blurDistance`, `blurOpacity`) stops; equal distances make a step.
pub fn blur_opacity(recipe: &Recipe, d: f32) -> f32 {
    let (o, x) = (recipe.blur_opacity, recipe.blur_distance);
    if d <= x[0] {
        return o[0];
    }
    for i in 0..4 {
        if d <= x[i + 1] {
            let span = x[i + 1] - x[i];
            if span <= 0.0 {
                return o[i + 1];
            }
            return o[i] + (o[i + 1] - o[i]) * (d - x[i]) / span;
        }
    }
    o[4]
}

/// The 7 taps of `glassForeground_v1` around the displaced point: offset along the chromatic vector (in
/// units of it; `glass.hlsl` makes it [`DISPERSION`] of the displacement, along the normal) and the weights each adds to R, G, B. The weighted sums are then scaled by (1/2, 1/3, 1/2).
pub const TAPS: [(f32, [f32; 3]); 7] = [
    (1.0, [1.0, 0.0, 0.0]),
    (2.0 / 3.0, [2.0 / 3.0, 1.0 / 3.0, 0.0]),
    (1.0 / 3.0, [1.0 / 3.0, 2.0 / 3.0, 0.0]),
    (0.0, [0.0, 1.0, 0.0]),
    (-1.0 / 3.0, [0.0, 2.0 / 3.0, 1.0 / 3.0]),
    (-2.0 / 3.0, [0.0, 1.0 / 3.0, 2.0 / 3.0]),
    (-1.0, [0.0, 0.0, 1.0]),
];
pub const TAP_SCALE: [f32; 3] = [0.5, 1.0 / 3.0, 0.5];

/// One highlight lobe: `saturate((cos(delta) - c) / (1 - c))` with `c = cos(pi/2 + spread/2)`; spread 0 is a
/// plain clamped cosine, wider spreads light more of the rim.
pub fn lobe(delta: f32, spread: f32) -> f32 {
    let c = (std::f32::consts::FRAC_PI_2 + spread * 0.5).cos();
    ((delta.cos() - c) / (1.0 - c)).clamp(0.0, 1.0)
}

/// The face colour matrix: saturation around Rec. 709 luma, then black/white points.
pub fn face(recipe: &Recipe, rgb: [f32; 3]) -> [f32; 3] {
    let l = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    rgb.map(|c| {
        let saturated = l + (c - l) * recipe.face_saturation;
        (recipe.face_black + saturated * (recipe.face_white - recipe.face_black)).clamp(0.0, 1.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_numbers_are_the_ones_menubaragent_initialises() {
        // evidence/menubar-built-in-defaults.json, fields campo.glass.* (raw doubles rounded to f32)
        let r = MACOS_27;
        assert_eq!((r.refraction_opacity, r.refraction_distance), (1.0, [-2.0, -1.33333]));
        assert_eq!((r.inner_refraction_amount, r.inner_refraction_height), (-60.0, 16.66665));
        assert_eq!((r.outer_refraction_amount, r.outer_refraction_height), (44.8, 28.0));
        assert_eq!(r.blur_radius, 2.0);
        assert_eq!(r.blur_opacity, [1.0, 0.0, 0.75, 1.0, 1.0]);
        assert_eq!(r.blur_distance, [-224.0, -1.0, 0.0, 0.0, 896.0]);
        assert_eq!((r.face_opacity, r.face_white, r.face_black, r.face_saturation), (1.0, 1.0, 0.0, 1.2));
        assert_eq!((r.key.height, r.key.angle, r.key.spread, r.key.amount), (1.0, 0.0, 0.0, 0.5));
        assert_eq!((r.fill.height, r.fill.amount), (1.0, 0.5));
        assert!((r.fill.angle - std::f32::consts::PI).abs() < 1e-6);
        assert!((r.fill.spread - 2.0 * std::f32::consts::PI / 3.0).abs() < 1e-6);
        assert_eq!((r.specular_curvature, r.specular_gain, r.specular_offset), (0.7, 1.2, -1.0));
        assert_eq!((r.shadow_opacity, r.shadow_offset), (0.25, 8.0));
    }

    #[test]
    fn refraction_is_full_at_the_edge_and_gone_one_height_inside() {
        assert_eq!(refraction(-60.0, 16.66665, 0.0), -60.0);
        assert_eq!(refraction(-60.0, 16.66665, 16.66665), 0.0);
        assert_eq!(refraction(-60.0, 16.66665, 40.0), 0.0);
        // a quarter circle: halfway in, 1 - sqrt(3)/2 of the amount is left
        let half = refraction(1.0, 10.0, 5.0);
        assert!((half - (1.0 - 0.75f32.sqrt())).abs() < 1e-6);
        // and it only ever shrinks going inward
        let mut last = f32::MAX;
        for step in 0..=40 {
            let now = refraction(44.8, 28.0, step as f32);
            assert!(now <= last);
            last = now;
        }
    }

    #[test]
    fn the_two_refractions_make_a_lens() {
        // the rim pulls the picture in, deeper inside it is pushed back out, and the middle is untouched
        let r = MACOS_27;
        assert!(displacement(&r, 0.0, 40.0) < -10.0);
        assert!(include_str!("glass.hlsl").contains(&format!("#define DISPERSION {DISPERSION}")), "shader and recipe agree");
        assert!(displacement(&r, 8.0, 40.0) > 2.0);
        assert_eq!(displacement(&r, 28.0, 40.0), 0.0);
        // a small element (a 25 pt pill) bends its light over its own half height only
        assert_eq!(displacement(&r, 12.5, 12.5), 0.0);
    }

    #[test]
    fn the_refracted_layer_fades_out_over_the_outermost_points() {
        let r = MACOS_27;
        assert_eq!(refraction_fade(&r, -10.0), 1.0);
        assert_eq!(refraction_fade(&r, -2.0), 1.0);
        assert_eq!(refraction_fade(&r, -1.33333), 0.0);
        assert!((refraction_fade(&r, -1.666665) - 0.5).abs() < 1e-4);
    }

    #[test]
    fn blur_opacity_follows_the_five_stops() {
        let r = MACOS_27;
        assert_eq!(blur_opacity(&r, -500.0), 1.0);
        assert_eq!(blur_opacity(&r, -224.0), 1.0);
        assert_eq!(blur_opacity(&r, -1.0), 0.0);
        assert!((blur_opacity(&r, -112.5) - 0.5).abs() < 1e-4);
        assert_eq!(blur_opacity(&r, -0.5), 0.375);
        assert_eq!(blur_opacity(&r, 0.0), 0.75);
        assert_eq!(blur_opacity(&r, 10.0), 1.0);
    }

    #[test]
    fn the_seven_taps_average_to_the_plain_colour() {
        // over a flat colour the chromatic sampling must give that colour back
        let mut sum = [0.0f32; 3];
        for (_, w) in TAPS {
            for c in 0..3 {
                sum[c] += w[c];
            }
        }
        for c in 0..3 {
            assert!((sum[c] * TAP_SCALE[c] - 1.0).abs() < 1e-6, "channel {c}");
        }
        // red leans to +B, blue to -B
        let centroid = |c: usize| TAPS.iter().map(|(t, w)| t * w[c]).sum::<f32>() * TAP_SCALE[c];
        assert!(centroid(0) > 0.5 && centroid(2) < -0.5 && centroid(1).abs() < 1e-6);
    }

    #[test]
    fn lobes_spread_as_asked() {
        assert_eq!(lobe(0.0, 0.0), 1.0);
        assert!((lobe(std::f32::consts::FRAC_PI_2, 0.0)).abs() < 1e-6);
        // the fill light's 120 degree spread still lights the rim side-on
        let fill = MACOS_27.fill.spread;
        assert!(lobe(std::f32::consts::FRAC_PI_2, fill) > 0.4);
        assert_eq!(lobe(std::f32::consts::PI, fill), 0.0);
    }

    #[test]
    fn the_face_only_adds_saturation() {
        let r = MACOS_27;
        let grey = face(&r, [0.4, 0.4, 0.4]);
        assert!(grey.iter().all(|c| (c - 0.4).abs() < 1e-6));
        let tint = face(&r, [0.6, 0.4, 0.4]);
        assert!(tint[0] > 0.6 && tint[1] < 0.4);
    }

    #[test]
    fn constants_keep_the_shader_order() {
        let c = MACOS_27.constants();
        assert_eq!(c[0], [-60.0, 16.66665, 44.8, 28.0]);
        assert_eq!(c[4][2], 1.2);
        assert_eq!(c[8][..2], [0.25, 8.0]);
    }
}
