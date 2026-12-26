//! What the glass is made of, on top of the recipe: how strongly it bends, whether its face is a lens, how it is lit.
//! [`PLAIN`] changes nothing about the recipe, [`MACIFY`] is what Macify draws: the prototype's glass, from before the
//! recipe. The Glass Studio (`tools/glass-studio`) shows them and others.

use crate::recipe::DISPERSION;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    /// The liquid-glass prototype's own glass instead of the recipe; the numbers below do not change it.
    pub prototype: bool,
    /// The whole face as a lens: above 0 it bulges out and enlarges, below 0 it is hollow and shrinks.
    pub magnify: f32,
    /// Shade along the edge: above 0 on the side away from the light (raised), below 0 towards it (pressed in).
    pub volume: f32,
    /// Times the recipe's refraction; negative bends the other way.
    pub lens: f32,
    /// Times the width of the refracting edge.
    pub lens_width: f32,
    /// The colours of a thin film, 0 .. 1.
    pub iridescence: f32,
    /// Share of the displacement by which red and blue spread.
    pub dispersion: f32,
    /// Extra blur in mip levels; negative is clearer.
    pub frost: f32,
    /// Times the body (tint) of the glass.
    pub body: f32,
    /// Times the recipe's saturation.
    pub saturation: f32,
    /// Times the brightness of the rim light.
    pub rim: f32,
    /// Times the thickness of the rim light.
    pub rim_width: f32,
    /// Times the shadow.
    pub shadow: f32,
}

/// The macOS 27 recipe as it is: Macify's glass from 1.0 to 2.1.1.
pub const PLAIN: Material = Material {
    prototype: false,
    magnify: 0.0,
    volume: 0.0,
    lens: 1.0,
    lens_width: 1.0,
    iridescence: 0.0,
    dispersion: DISPERSION,
    frost: 0.0,
    body: 1.0,
    saturation: 1.0,
    rim: 1.0,
    rim_width: 1.0,
    shadow: 1.0,
};

/// The glass Macify draws: the prototype's, as before the macOS 27 reverse (the user's choice, 2026-12-26).
pub const MACIFY: Material = Material { prototype: true, ..PLAIN };

impl Default for Material {
    fn default() -> Self {
        MACIFY
    }
}

impl Material {
    /// The `uM*` registers of `glass.hlsl`.
    pub fn constants(&self) -> [[f32; 4]; 3] {
        [
            [self.magnify, self.volume, self.lens, self.lens_width.max(0.05)],
            [self.iridescence, self.dispersion, self.frost, self.body.max(0.0)],
            [self.saturation.max(0.0), self.rim.max(0.0), self.rim_width.max(0.05), self.shadow.max(0.0)],
        ]
    }
}
