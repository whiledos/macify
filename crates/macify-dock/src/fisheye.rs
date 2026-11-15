//! The Dock's magnification, as macOS 27.2.1 (26B131) computes it. Recovered statically from the Dock binary
//! (`sources/macos27-reverse/reports/DOCK-AND-GLASS.md`, decompilation `evidence/ghidra-dock-fisheye`, assembly
//! `evidence/dock-fisheye-scale.asm`):
//!
//! - `0x1000118d4` sets the fish up: `fishSize = fSize * tileSize` and, when magnification is on and
//!   `largeSize > tileSize`, `realScale = ((largeSize - tileSize) / 2) / sin((tileSize / 2 * pi) / (2 * fishSize))
//!   * fishAnimationValue`; otherwise `realScale = 0`. The centre is the pointer, clamped to the bar.
//! - `0x100011b68` moves every tile EDGE (not every tile centre) with
//!   `F(x) = x - A` left of the fish, `x + A` right of it, `x + A sin(pi (x - c) / r / 2)` inside; a tile's
//!   magnified width is the distance between its two moved edges.
//!
//! The constant `realScale` makes a tile centred under the pointer exactly `largeSize` wide. `pi` is the
//! float pi in both places (the double constant at `0x1002581c0` is float pi widened, not double pi).
//! `fSize` itself (how many tiles the fish spans) is a preference read at run time; Macify keeps it in the
//! "Hover range" setting.

/// float pi, as the Dock's `0x1002581d8` holds it (`db 0f 49 40`).
const PI32: f32 = std::f32::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fish {
    /// `fishCenter`: where the pointer is along the bar.
    pub center: f32,
    /// `fishSize`: half the width of the zone where tiles grow.
    pub size: f32,
    /// `realScale`: how far the edges outside the zone are pushed away.
    pub scale: f32,
}

impl Fish {
    /// `0x1000118d4`. `tile` and `large` are the resting and the fully magnified tile size, `size` the
    /// fish size (`fSize * tileSize`), `animation` the 0..1 progress of the magnification (`fish`).
    pub fn new(center: f32, tile: f32, large: f32, size: f32, animation: f32) -> Self {
        if !(large > tile) || size <= 0.0 {
            return Self { center, size: size.max(1e-3), scale: 0.0 };
        }
        // the Dock does this part in double, with pi widened from float
        let reach = (tile as f64 * 0.5 * PI32 as f64 / (size as f64 * 2.0)).sin();
        let scale = ((large - tile) as f64 * 0.5 / reach * animation as f64) as f32;
        Self { center, size, scale }
    }

    /// `0x100011b68`: where an edge at resting coordinate `x` goes.
    pub fn map(&self, x: f32) -> f32 {
        let d = x - self.center;
        if d <= -self.size {
            x - self.scale
        } else if self.size <= d {
            x + self.scale
        } else {
            x + ((d * PI32 / self.size) * 0.5).sin() * self.scale
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_under_the_pointer_grows_to_exactly_the_large_size() {
        for (tile, large, size) in [(68.0, 115.6, 170.0), (48.0, 128.0, 96.0), (36.0, 64.0, 90.0)] {
            let fish = Fish::new(500.0, tile, large, size, 1.0);
            let width = fish.map(500.0 + tile / 2.0) - fish.map(500.0 - tile / 2.0);
            assert!((width - large).abs() < 1e-3, "{tile} -> {width}, wanted {large}");
        }
    }

    #[test]
    fn far_tiles_keep_their_size_and_are_pushed_apart() {
        let fish = Fish::new(500.0, 68.0, 115.6, 170.0, 1.0);
        let (left, right) = (fish.map(100.0), fish.map(900.0));
        assert!((fish.map(168.0) - left - 68.0).abs() < 1e-3);
        assert!((fish.map(968.0) - right - 68.0).abs() < 1e-3);
        assert!((left - (100.0 - fish.scale)).abs() < 1e-4 && (right - (900.0 + fish.scale)).abs() < 1e-4);
    }

    #[test]
    fn the_curve_is_continuous_and_never_folds_back() {
        let fish = Fish::new(300.0, 68.0, 150.0, 170.0, 1.0);
        let mut last = fish.map(-0.1);
        for step in 0..=6000 {
            let x = step as f32 * 0.1;
            let now = fish.map(x);
            assert!(now > last, "edges keep their order at {x}");
            assert!(now - last < 1.0, "no jump at {x}");
            last = now;
        }
    }

    #[test]
    fn the_animation_scales_the_push_and_off_means_none() {
        let full = Fish::new(0.0, 68.0, 115.6, 170.0, 1.0);
        let half = Fish::new(0.0, 68.0, 115.6, 170.0, 0.5);
        assert!((half.scale - full.scale * 0.5).abs() < 1e-4);
        assert_eq!(Fish::new(0.0, 68.0, 115.6, 170.0, 0.0).map(40.0), 40.0);
        assert_eq!(Fish::new(0.0, 68.0, 60.0, 170.0, 1.0).scale, 0.0, "largeSize <= tileSize: no magnification");
    }

    #[test]
    fn the_point_under_the_pointer_stays_put() {
        let fish = Fish::new(321.0, 68.0, 115.6, 170.0, 1.0);
        assert_eq!(fish.map(321.0), 321.0);
    }
}
