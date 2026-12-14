//! Hot Corners: a pointer that rests in a screen corner for long enough fires once, and fires
//! again only after it has left the corner. Pure; the host feeds it the pointer and the clock.

use crate::geometry::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

pub struct HotCorners {
    /// Side of the square at each corner that counts as "in the corner", pixels.
    pub size: i32,
    pub dwell_ms: u64,
    armed: Option<(Corner, Rect, u64)>,
    fired: bool,
}

impl HotCorners {
    pub fn new(size: i32, dwell_ms: u64) -> Self {
        Self { size, dwell_ms, armed: None, fired: false }
    }

    fn corner_at(&self, (x, y): (i32, i32), screen: Rect) -> Option<Corner> {
        if !screen.contains(x, y) {
            return None;
        }
        let (left, right) = (x < screen.left + self.size, x >= screen.right - self.size);
        let (top, bottom) = (y < screen.top + self.size, y >= screen.bottom - self.size);
        match (left, right, top, bottom) {
            (true, _, true, _) => Some(Corner::TopLeft),
            (_, true, true, _) => Some(Corner::TopRight),
            (true, _, _, true) => Some(Corner::BottomLeft),
            (_, true, _, true) => Some(Corner::BottomRight),
            _ => None,
        }
    }

    /// Feed the pointer. `modifier_held` is whether the required key (if any) is down. Returns the
    /// corner that just fired.
    pub fn update(&mut self, cursor: (i32, i32), screen: Rect, now_ms: u64, modifier_held: bool) -> Option<Corner> {
        let corner = if modifier_held { self.corner_at(cursor, screen) } else { None };
        let Some(corner) = corner else {
            self.armed = None;
            self.fired = false;
            return None;
        };
        match self.armed {
            Some((armed, origin, since)) if armed == corner && origin == screen => {
                if !self.fired && now_ms.saturating_sub(since) >= self.dwell_ms {
                    self.fired = true;
                    return Some(corner);
                }
                None
            }
            _ => {
                self.armed = Some((corner, screen, now_ms));
                self.fired = false;
                // A zero delay fires on arrival.
                if self.dwell_ms == 0 {
                    self.fired = true;
                    return Some(corner);
                }
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect { left: 0, top: 0, right: 1920, bottom: 1080 };

    #[test]
    fn dwell_does_not_transfer_to_the_same_corner_on_another_screen() {
        let mut h = HotCorners::new(4, 200);
        let left = Rect::new(-1440, -50, 0, 850);
        h.update((1, 1), SCREEN, 0, true);
        assert_eq!(h.update((-1439, -50), left, 220, true), None);
        assert_eq!(h.update((-1439, -50), left, 420, true), Some(Corner::TopLeft));
    }

    #[test]
    fn resting_in_a_corner_fires_once_after_the_delay() {
        let mut h = HotCorners::new(4, 200);
        assert_eq!(h.update((1, 1), SCREEN, 0, true), None);
        assert_eq!(h.update((0, 0), SCREEN, 150, true), None, "not long enough");
        assert_eq!(h.update((0, 2), SCREEN, 250, true), Some(Corner::TopLeft));
        assert_eq!(h.update((0, 0), SCREEN, 900, true), None, "it fires once per visit");
    }

    #[test]
    fn leaving_and_coming_back_fires_again() {
        let mut h = HotCorners::new(4, 100);
        h.update((1919, 1079), SCREEN, 0, true);
        assert_eq!(h.update((1919, 1079), SCREEN, 100, true), Some(Corner::BottomRight));
        assert_eq!(h.update((900, 500), SCREEN, 200, true), None);
        h.update((1918, 1078), SCREEN, 300, true);
        assert_eq!(h.update((1918, 1078), SCREEN, 450, true), Some(Corner::BottomRight));
    }

    #[test]
    fn sliding_into_another_corner_restarts_the_delay() {
        let mut h = HotCorners::new(4, 100);
        h.update((0, 0), SCREEN, 0, true);
        assert_eq!(h.update((1919, 0), SCREEN, 50, true), None);
        assert_eq!(h.update((1919, 0), SCREEN, 120, true), None, "the clock restarted at the new corner");
        assert_eq!(h.update((1919, 0), SCREEN, 160, true), Some(Corner::TopRight));
    }

    #[test]
    fn without_the_required_key_nothing_fires() {
        let mut h = HotCorners::new(4, 0);
        assert_eq!(h.update((0, 0), SCREEN, 0, false), None);
        assert_eq!(h.update((0, 0), SCREEN, 1000, false), None);
        assert_eq!(h.update((0, 0), SCREEN, 1100, true), Some(Corner::TopLeft), "holding it later does");
    }

    #[test]
    fn a_zero_delay_fires_on_arrival_and_the_middle_never_does() {
        let mut h = HotCorners::new(4, 0);
        assert_eq!(h.update((0, 1079), SCREEN, 0, true), Some(Corner::BottomLeft));
        assert_eq!(h.update((960, 540), SCREEN, 10, true), None);
        assert_eq!(h.update((5000, 5000), SCREEN, 20, true), None, "off this screen");
    }
}
