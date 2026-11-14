//! The timing of a banner, as pure functions so it can be tested.

/// How long a banner stays, from the moment it has arrived.
pub const STAY: f32 = 5.5;
pub const SLIDE_IN: f32 = 0.42;
pub const SLIDE_OUT: f32 = 0.26;

/// Ease out with a little overshoot (the card settles into place like a spring).
pub fn out_back(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    const C1: f32 = 1.2;
    const C3: f32 = C1 + 1.0;
    1.0 + C3 * (t - 1.0).powi(3) + C1 * (t - 1.0).powi(2)
}

pub fn in_cubic(t: f32) -> f32 {
    t.clamp(0.0, 1.0).powi(3)
}

/// Horizontal travel (fraction of the distance still to cover: 1 = off screen, 0 = in place) and opacity.
pub fn frame(phase: Phase, t: f32) -> (f32, f32) {
    match phase {
        Phase::In => (1.0 - out_back(t / SLIDE_IN), (t / (SLIDE_IN * 0.6)).clamp(0.0, 1.0)),
        Phase::Shown => (0.0, 1.0),
        Phase::Out => (in_cubic(t / SLIDE_OUT), 1.0 - (t / SLIDE_OUT).clamp(0.0, 1.0)),
        Phase::Gone => (1.0, 0.0),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    In,
    Shown,
    Out,
    Gone,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_banner_arrives_from_the_side_overshoots_a_little_and_settles() {
        assert_eq!(frame(Phase::In, 0.0), (1.0, 0.0));
        let (end, opacity) = frame(Phase::In, SLIDE_IN);
        assert!(end.abs() < 1e-4 && opacity == 1.0);
        // somewhere in the middle it is past its place (negative travel) before it settles
        let overshoot = (1..40).map(|i| frame(Phase::In, SLIDE_IN * i as f32 / 40.0).0).fold(f32::MAX, f32::min);
        assert!(overshoot < 0.0, "{overshoot}");
    }

    #[test]
    fn leaving_goes_out_and_fades() {
        assert_eq!(frame(Phase::Out, 0.0), (0.0, 1.0));
        assert_eq!(frame(Phase::Out, SLIDE_OUT), (1.0, 0.0));
        assert_eq!(frame(Phase::Shown, 3.0), (0.0, 1.0));
    }
}
