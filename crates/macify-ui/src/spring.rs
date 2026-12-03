//! Springs in real time (PLAN.md section 6): the same motion at 60 and 240 Hz, interruptible (a new target keeps
//! the current position and speed), and a late frame continues at the right time instead of playing what was missed.

/// How a spring moves: `response` is roughly the time of one swing in seconds, `damping` 1 is critical (no overshoot).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    pub response: f32,
    pub damping: f32,
}

/// The motions used everywhere. Values are chosen by hand (`[подобрано]`) until frames of 27.2.x are measured.
pub mod motions {
    use super::Motion;

    pub const PRESS: Motion = Motion { response: 0.22, damping: 1.0 };
    pub const TOGGLE: Motion = Motion { response: 0.3, damping: 0.78 };
    pub const SELECTION: Motion = Motion { response: 0.32, damping: 0.82 };
    pub const POPUP: Motion = Motion { response: 0.24, damping: 0.86 };
    pub const PAGE: Motion = Motion { response: 0.34, damping: 1.0 };
    pub const SCROLL: Motion = Motion { response: 0.26, damping: 1.0 };
    pub const PANEL: Motion = Motion { response: 0.3, damping: 0.9 };
    /// A panel closing: quicker than it came, and without overshoot.
    pub const LEAVE: Motion = Motion { response: 0.2, damping: 1.0 };
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    motion: Motion,
}

/// Integration step: small enough to stay stable for the stiffest motion at any frame rate.
const STEP: f32 = 1.0 / 480.0;

impl Spring {
    pub fn new(value: f32, motion: Motion) -> Self {
        Self { value, velocity: 0.0, target: value, motion }
    }

    pub fn to(&mut self, target: f32) {
        self.target = target;
    }

    /// Jump there (Reduce Motion, or a first appearance).
    pub fn snap(&mut self, target: f32) {
        (self.value, self.target, self.velocity) = (target, target, 0.0);
    }

    /// Move `seconds` forward. Returns whether it is still moving.
    pub fn advance(&mut self, seconds: f32) -> bool {
        if self.settled() {
            self.snap(self.target);
            return false;
        }
        // a very late frame (a stalled machine) does not need more than a second of motion
        let mut left = seconds.clamp(0.0, 1.0);
        let omega = std::f32::consts::TAU / self.motion.response.max(0.05);
        while left > 0.0 {
            let step = left.min(STEP);
            let force = -omega * omega * (self.value - self.target) - 2.0 * self.motion.damping * omega * self.velocity;
            self.velocity += force * step;
            self.value += self.velocity * step;
            left -= step;
        }
        if self.settled() {
            self.snap(self.target);
            return false;
        }
        true
    }

    pub fn settled(&self) -> bool {
        let reach = (self.target.abs() * 1e-4).max(1e-3);
        (self.value - self.target).abs() < reach && self.velocity.abs() < reach * 20.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(mut spring: Spring, step: f32, seconds: f32) -> Spring {
        let mut at = 0.0;
        while at + 1e-6 < seconds {
            spring.advance(step.min(seconds - at));
            at += step;
        }
        spring
    }

    #[test]
    fn the_motion_does_not_depend_on_the_frame_rate() {
        let mut spring = Spring::new(0.0, motions::TOGGLE);
        spring.to(1.0);
        let slow = run(spring, 1.0 / 60.0, 0.15);
        let fast = run(spring, 1.0 / 240.0, 0.15);
        assert!((slow.value - fast.value).abs() < 0.01, "{} {}", slow.value, fast.value);
        assert!(slow.value > 0.3 && slow.value < 1.2);
    }

    #[test]
    fn it_settles_on_the_target_and_stops() {
        let mut spring = Spring::new(0.0, motions::SELECTION);
        spring.to(100.0);
        let done = run(spring, 1.0 / 60.0, 1.5);
        assert_eq!((done.value, done.velocity), (100.0, 0.0));
        let mut done = done;
        assert!(!done.advance(1.0 / 60.0), "nothing more to draw");
    }

    #[test]
    fn a_new_target_keeps_position_and_speed() {
        let mut spring = Spring::new(0.0, motions::PAGE);
        spring.to(1.0);
        spring = run(spring, 1.0 / 60.0, 0.1);
        let (value, velocity) = (spring.value, spring.velocity);
        assert!(velocity > 0.0);
        spring.to(0.0);
        assert_eq!((spring.value, spring.velocity), (value, velocity), "no jump");
        spring.advance(1.0 / 240.0);
        assert!(spring.value > value, "it carries on for a moment before turning back");
    }

    #[test]
    fn a_late_frame_stays_stable() {
        let mut spring = Spring::new(0.0, Motion { response: 0.05, damping: 0.3 });
        spring.to(1.0);
        spring.advance(30.0);
        assert!(spring.value.is_finite() && (spring.value - 1.0).abs() < 0.01);
    }
}
