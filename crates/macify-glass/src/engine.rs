//! The Liquid Glass scene description: what to draw (shapes), how it should look (variant,
//! clarity, appearance, accessibility) and the constant-buffer layout the shader reads.
//!
//! Positions and sizes are physical pixels of the canvas; `scale` converts the shader's UI-unit
//! constants (bezel width, shadow reach, ...) to pixels, so one element looks the same at any
//! DPI and dock size.

use crate::{
    material::{MACIFY, Material},
    recipe::{MACOS_27, Recipe},
};

pub const MAX_SHAPES: usize = 32;

/// The outline of one piece of glass. The numbers are the ones `glass.hlsl` switches on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeKind {
    Capsule = 0,
    Circle = 1,
    /// Rounded rectangle with the prototype's superellipse corners (the reference tests compare it to the
    /// prototype); uses `Shape::radius`.
    RoundRect = 2,
    Squircle = 3,
    Star = 4,
    Heart = 5,
    Hexagon = 6,
    Blob = 7,
    Ring = 8,
    /// Rounded rectangle with plain circular corners (a capsule or a circle at the full radius): the outline
    /// of every control, panel and window, so glass and anything drawn to match it (CSS border-radius,
    /// Direct2D rounded rectangles) share one edge. `Shape::rounded` makes this one.
    Round = 9,
}

/// Apple's two glass variants. `Regular` blurs and adapts its luminosity to what is behind it;
/// `Clear` is more transparent, barely blurs, and dims bright content instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Regular = 0,
    Clear = 1,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub kind: ShapeKind,
    /// Centre, canvas pixels.
    pub center: [f32; 2],
    /// Half width and half height, pixels.
    pub half: [f32; 2],
    /// Corner radius in pixels for `RoundRect`; 0 picks a default from the size.
    pub radius: f32,
    /// Fades the whole element (its shadow included); the dock caption uses it.
    pub opacity: f32,
    pub variant: Variant,
    /// Scattering, 0 (almost none) .. 1 (heavy). `None` is the liquid-glass prototype's own rule
    /// (clear glass barely blurs, regular glass blurs more the thicker it is). The Tinted end of
    /// the slider adds to either.
    pub frost: Option<f32>,
    /// Extra scattering on top of the rule, in mip levels (the dock's "Glass frost" setting).
    pub scatter_bias: f32,
    /// How far regular glass follows the backdrop's brightness rather than the system
    /// appearance, 0 .. 1. 1 is the prototype. Surfaces that carry text keep this at 0 so the
    /// text stays readable.
    pub adapt: f32,
    /// The Dock's own fill from the Tahoe design files (a grey in luminosity mode under the icons). Only
    /// for shapes without an explicit frost.
    pub dock_body: bool,
    /// A piece set into the glass around it (the Dock's Clear icons): it is part of the surface where it leaves
    /// it, and inside it bends the backdrop once more with a lens and a rim of its own.
    pub inlay: bool,
}

impl Shape {
    pub fn new(kind: ShapeKind, center: [f32; 2], half: [f32; 2]) -> Self {
        Self { kind, center, half, radius: 0.0, opacity: 1.0, variant: Variant::Regular, frost: None, scatter_bias: 0.0, adapt: 1.0, dock_body: false, inlay: false }
    }

    pub fn dock_body(mut self) -> Self {
        self.dock_body = true;
        self
    }

    pub fn inlay(mut self) -> Self {
        self.inlay = true;
        self
    }

    pub fn rounded(center: [f32; 2], half: [f32; 2], radius: f32) -> Self {
        Self { radius, ..Self::new(ShapeKind::Round, center, half) }
    }

    pub fn variant(mut self, variant: Variant) -> Self {
        self.variant = variant;
        self
    }

    pub fn frost(mut self, frost: f32) -> Self {
        self.frost = Some(frost);
        self
    }

    pub fn scatter_bias(mut self, levels: f32) -> Self {
        self.scatter_bias = levels;
        self
    }

    pub fn adapt(mut self, adapt: f32) -> Self {
        self.adapt = adapt;
        self
    }

    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }
}

/// How glass looks everywhere: the global choices from Settings, resolved to plain values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// The Liquid Glass slider: 0 = Clear .. 1 = Tinted.
    pub clarity: f32,
    pub dark: bool,
    /// Matte, almost opaque fill instead of see-through glass.
    pub reduce_transparency: bool,
    /// Outline and stronger tint.
    pub increase_contrast: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self { clarity: 0.0, dark: false, reduce_transparency: false, increase_contrast: false }
    }
}

/// The light that makes the highlights. The pointer drags it around the rim.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Light {
    /// Pointer position, canvas pixels (only used by `glow`).
    pub pointer: [f32; 2],
    /// Touch illumination 0 .. 1.
    pub glow: f32,
    /// Rotation of the key light, radians.
    pub rotation: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    /// Size of the canvas, which is also the size of the backdrop texture.
    pub size: [f32; 2],
    /// Physical pixels per UI unit.
    pub scale: f32,
    pub look: Look,
    pub light: Light,
    pub time: f32,
    /// Shapes closer than this (UI units) melt into one another. 0 keeps them separate.
    pub merge: f32,
    /// The material's optical constants: macOS 27's unless a lab overrides them.
    pub recipe: Recipe,
    /// What the glass is made of: Macify's unless the Glass Studio shows another.
    pub material: Material,
    pub shapes: Vec<Shape>,
}

impl Scene {
    pub fn new(size: [f32; 2], scale: f32, look: Look) -> Self {
        Self { size, scale, look, light: Light::default(), time: 0.0, merge: 0.0, recipe: MACOS_27, material: MACIFY, shapes: Vec::new() }
    }

    pub fn with(mut self, shape: Shape) -> Self {
        self.shapes.push(shape);
        self
    }

    pub fn uniforms(&self) -> Uniforms {
        let mut u = Uniforms::zeroed();
        let count = self.shapes.len().min(MAX_SHAPES);
        u.view = [self.size[0], self.size[1], self.scale, count as f32];
        u.look = [
            self.look.clarity.clamp(0.0, 1.0),
            self.look.dark as u8 as f32,
            self.look.increase_contrast as u8 as f32,
            self.look.reduce_transparency as u8 as f32,
        ];
        u.light = [self.light.pointer[0], self.light.pointer[1], self.light.glow, self.light.rotation];
        u.misc = [self.time, self.merge.max(0.0), self.material.prototype as u8 as f32, 0.0];
        u.recipe = self.recipe.constants();
        u.material = self.material.constants();
        for (index, shape) in self.shapes.iter().take(MAX_SHAPES).enumerate() {
            u.a[index] = [shape.center[0], shape.center[1], shape.half[0].max(0.0), shape.half[1].max(0.0)];
            // an inlay is its kind + 16 (glass.hlsl)
            u.b[index] = [(shape.kind as u32 + if shape.inlay { 16 } else { 0 }) as f32, shape.radius.max(0.0), shape.opacity.clamp(0.0, 1.0), shape.variant as u32 as f32];
            u.c[index] = [
                shape.frost.unwrap_or(0.0).clamp(0.0, 1.0),
                shape.adapt.clamp(0.0, 1.0),
                shape.scatter_bias.clamp(-4.0, 4.0),
                // 0 = explicit frost, 1 = the recipe's own scattering, 2 = that plus the Dock's body
                match (shape.frost.is_none(), shape.dock_body) {
                    (false, _) => 0.0,
                    (true, false) => 1.0,
                    (true, true) => 2.0,
                },
            ];
        }
        u
    }
}

/// The `Scene` constant buffer of `glass.hlsl`, field for field. Every member is a `float4`, so
/// there is no packing to get wrong; `size_of` is checked in the tests.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Uniforms {
    pub view: [f32; 4],
    pub look: [f32; 4],
    pub light: [f32; 4],
    pub misc: [f32; 4],
    /// `Recipe::constants`, read by the shader's `uR*` registers.
    pub recipe: [[f32; 4]; 9],
    /// `Material::constants`, the shader's `uM*` registers.
    pub material: [[f32; 4]; 3],
    pub a: [[f32; 4]; MAX_SHAPES],
    pub b: [[f32; 4]; MAX_SHAPES],
    pub c: [[f32; 4]; MAX_SHAPES],
}

impl Uniforms {
    pub fn zeroed() -> Self {
        Self {
            view: [0.0; 4],
            look: [0.0; 4],
            light: [0.0; 4],
            misc: [0.0; 4],
            recipe: [[0.0; 4]; 9],
            material: [[0.0; 4]; 3],
            a: [[0.0; 4]; MAX_SHAPES],
            b: [[0.0; 4]; MAX_SHAPES],
            c: [[0.0; 4]; MAX_SHAPES],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_constant_buffer_layout_matches_the_shader() {
        // 4 header float4 + the recipe's 9 + the material's 3 + 3 arrays of MAX_SHAPES float4, 16 bytes each.
        assert_eq!(size_of::<Uniforms>(), (4 + 9 + 3 + 3 * MAX_SHAPES) * 16);
        assert_eq!(size_of::<Uniforms>() % 16, 0, "constant buffers are sized in float4s");
    }

    #[test]
    fn a_scene_fills_the_uniforms_in_the_order_the_shader_reads_them() {
        let mut scene = Scene::new([800.0, 200.0], 1.5, Look { clarity: 0.4, dark: true, ..Look::default() });
        scene.light = Light { pointer: [10.0, 20.0], glow: 0.5, rotation: 1.0 };
        scene.merge = 12.0;
        let scene = scene
            .with(Shape::rounded([100.0, 50.0], [60.0, 30.0], 18.0).variant(Variant::Clear).frost(0.1).adapt(0.0))
            .with(Shape::new(ShapeKind::Circle, [300.0, 80.0], [20.0, 20.0]).opacity(0.5));
        let u = scene.uniforms();
        assert_eq!(u.view, [800.0, 200.0, 1.5, 2.0]);
        assert_eq!(u.look, [0.4, 1.0, 0.0, 0.0]);
        assert_eq!(u.light, [10.0, 20.0, 0.5, 1.0]);
        assert_eq!(u.misc, [0.0, 12.0, 1.0, 0.0], "merge radius, the prototype's glass");
        assert_eq!(u.recipe, MACOS_27.constants());
        assert_eq!(u.material, MACIFY.constants());
        assert_eq!(u.a[0], [100.0, 50.0, 60.0, 30.0]);
        assert_eq!(u.b[0], [9.0, 18.0, 1.0, 1.0], "rounded rect (circular corners), radius 18, opaque, clear");
        assert_eq!(u.c[0], [0.1, 0.0, 0.0, 0.0], "explicit frost 0.1, no adaptation, not the prototype rule");
        assert_eq!(u.b[1], [1.0, 0.0, 0.5, 0.0], "circle at half opacity, regular");
        assert_eq!(u.c[1], [0.0, 1.0, 0.0, 1.0], "a plain shape scatters like the prototype and adapts fully");
        assert_eq!(u.a[2], [0.0; 4], "unused slots stay zero");
    }

    #[test]
    fn out_of_range_values_are_clamped_and_extra_shapes_dropped() {
        let mut scene = Scene::new([10.0, 10.0], 1.0, Look { clarity: 9.0, ..Look::default() });
        for _ in 0..MAX_SHAPES + 5 {
            scene = scene.with(Shape::new(ShapeKind::Capsule, [0.0, 0.0], [-5.0, 5.0]).frost(7.0).opacity(-1.0));
        }
        let u = scene.uniforms();
        assert_eq!(u.view[3], MAX_SHAPES as f32);
        assert_eq!(u.look[0], 1.0);
        assert_eq!((u.a[0][2], u.c[0][0], u.b[0][2]), (0.0, 1.0, 0.0));
        assert_eq!(u.c[0][3], 0.0, "an explicit frost is not the prototype rule");
    }
}
