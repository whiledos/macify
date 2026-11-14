//! Screen geometry for tiling, free of Windows: which zone a pointer at a screen edge selects, and
//! the rectangle that zone gives a window.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self { left, top, right, bottom }
    }

    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    pub fn inset(&self, by: i32) -> Rect {
        Rect::new(self.left + by, self.top + by, self.right - by, self.bottom - by)
    }

    pub fn overlaps(&self, other: &Rect) -> bool {
        self.left < other.right && other.left < self.right && self.top < other.bottom && other.top < self.bottom
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Left,
    Right,
    /// The whole screen (top edge).
    Fill,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// The zone a pointer selects while a window is dragged. `edge` is how close to the screen border
/// the pointer must be, `corner` how far along the border a corner zone reaches. The middle of the
/// bottom edge selects nothing.
pub fn zone_at(cursor: (i32, i32), screen: Rect, edge: i32, corner: i32) -> Option<Zone> {
    let (x, y) = cursor;
    if !screen.contains(x, y) {
        return None;
    }
    let left = x < screen.left + edge;
    let right = x >= screen.right - edge;
    let top = y < screen.top + edge;
    let bottom = y >= screen.bottom - edge;
    let near_left = x < screen.left + corner;
    let near_right = x >= screen.right - corner;
    let near_top = y < screen.top + corner;
    let near_bottom = y >= screen.bottom - corner;
    if (top && near_left) || (left && near_top) {
        return Some(Zone::TopLeft);
    }
    if (top && near_right) || (right && near_top) {
        return Some(Zone::TopRight);
    }
    if (bottom && near_left) || (left && near_bottom) {
        return Some(Zone::BottomLeft);
    }
    if (bottom && near_right) || (right && near_bottom) {
        return Some(Zone::BottomRight);
    }
    if top {
        return Some(Zone::Fill);
    }
    if left {
        return Some(Zone::Left);
    }
    if right {
        return Some(Zone::Right);
    }
    None
}

/// The rectangle a zone gives a window inside `work` (the screen without the bar and dock). Tiles
/// keep `padding` from the work area and from each other.
pub fn zone_rect(zone: Zone, work: Rect, padding: i32) -> Rect {
    let outer = work.inset(padding);
    let (width, height) = (outer.width(), outer.height());
    let half_w = (width - padding) / 2;
    let half_h = (height - padding) / 2;
    let (l, r) = (outer.left, outer.right);
    let (t, b) = (outer.top, outer.bottom);
    match zone {
        Zone::Fill => outer,
        Zone::Left => Rect::new(l, t, l + half_w, b),
        Zone::Right => Rect::new(r - half_w, t, r, b),
        Zone::TopLeft => Rect::new(l, t, l + half_w, t + half_h),
        Zone::TopRight => Rect::new(r - half_w, t, r, t + half_h),
        Zone::BottomLeft => Rect::new(l, b - half_h, l + half_w, b),
        Zone::BottomRight => Rect::new(r - half_w, b - half_h, r, b),
    }
}

/// Windows 10/11 give a window an invisible resize border, so its outer rectangle is larger than what
/// the eye sees. To put the *visible* frame on `target`, grow the target by that border.
pub fn compensate_frame(target: Rect, outer: Rect, visible: Rect) -> Rect {
    Rect::new(
        target.left - (visible.left - outer.left),
        target.top - (visible.top - outer.top),
        target.right + (outer.right - visible.right),
        target.bottom + (outer.bottom - visible.bottom),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_invisible_border_is_added_around_the_target() {
        let outer = Rect::new(100, 100, 914, 707);
        let visible = Rect::new(107, 100, 907, 700);
        let target = Rect::new(0, 28, 960, 1000);
        assert_eq!(compensate_frame(target, outer, visible), Rect::new(-7, 28, 967, 1007));
        assert_eq!(compensate_frame(target, outer, outer), target, "no border, no change");
    }

    const SCREEN: Rect = Rect { left: 0, top: 0, right: 1920, bottom: 1080 };

    #[test]
    fn the_borders_select_halves_the_top_fills_and_corners_select_quarters() {
        let at = |x, y| zone_at((x, y), SCREEN, 6, 120);
        assert_eq!(at(2, 500), Some(Zone::Left));
        assert_eq!(at(1917, 500), Some(Zone::Right));
        assert_eq!(at(900, 2), Some(Zone::Fill));
        assert_eq!(at(3, 3), Some(Zone::TopLeft));
        assert_eq!(at(1916, 5), Some(Zone::TopRight));
        assert_eq!(at(4, 1075), Some(Zone::BottomLeft));
        assert_eq!(at(1919, 1079), Some(Zone::BottomRight));
        assert_eq!(at(2, 60), Some(Zone::TopLeft), "a corner reaches down the left edge too");
        assert_eq!(at(960, 540), None, "the middle of the screen selects nothing");
        assert_eq!(at(960, 1077), None, "so does the middle of the bottom edge");
        assert_eq!(at(-5, 500), None, "outside this screen");
    }

    #[test]
    fn halves_and_quarters_tile_the_work_area_without_overlap() {
        let work = Rect::new(0, 28, 1920, 1000);
        let pad = 8;
        let zones = [Zone::TopLeft, Zone::TopRight, Zone::BottomLeft, Zone::BottomRight];
        let quarters: Vec<Rect> = zones.iter().map(|z| zone_rect(*z, work, pad)).collect();
        for (i, a) in quarters.iter().enumerate() {
            for b in &quarters[i + 1..] {
                assert!(!a.overlaps(b), "{a:?} overlaps {b:?}");
            }
        }
        let (left, right) = (zone_rect(Zone::Left, work, pad), zone_rect(Zone::Right, work, pad));
        assert!(!left.overlaps(&right));
        assert_eq!(right.left - left.right, pad, "the gap between tiles is the padding");
        assert_eq!(left.left, work.left + pad);
        assert_eq!(right.right, work.right - pad);
        assert_eq!(zone_rect(Zone::Fill, work, pad), work.inset(pad));
        for rect in quarters.iter().chain([&left, &right]) {
            assert!(rect.left >= work.left && rect.right <= work.right && rect.top >= work.top && rect.bottom <= work.bottom);
        }
    }

    #[test]
    fn zero_padding_halves_meet_exactly() {
        let left = zone_rect(Zone::Left, SCREEN, 0);
        let right = zone_rect(Zone::Right, SCREEN, 0);
        assert_eq!((left.right, right.left), (960, 960));
    }
}
