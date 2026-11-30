//! Positions and sizes in DIP (points at 100 % scale).

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub w: f32,
    pub h: f32,
}

impl Size {
    pub const fn new(w: f32, h: f32) -> Self {
        Self { w, h }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn center(&self) -> Point {
        Point::new(self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn size(&self) -> Size {
        Size::new(self.w, self.h)
    }

    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }

    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }

    pub fn inset(&self, by: Insets) -> Rect {
        Rect::new(self.x + by.left, self.y + by.top, (self.w - by.left - by.right).max(0.0), (self.h - by.top - by.bottom).max(0.0))
    }

    pub fn shrink(&self, by: f32) -> Rect {
        self.inset(Insets::all(by))
    }

    pub fn offset(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.w, self.h)
    }

    /// The common part; empty (zero size) when there is none.
    pub fn intersect(&self, other: Rect) -> Rect {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let w = (self.right().min(other.right()) - x).max(0.0);
        let h = (self.bottom().min(other.bottom()) - y).max(0.0);
        Rect::new(x, y, w, h)
    }

    /// Edges moved to whole physical pixels at `scale`, so lines and fills are not blurred.
    pub fn snap(&self, scale: f32) -> Rect {
        let x = snap(self.x, scale);
        let y = snap(self.y, scale);
        Rect::new(x, y, snap(self.right(), scale) - x, snap(self.bottom(), scale) - y)
    }
}

pub fn snap(value: f32, scale: f32) -> f32 {
    if scale > 0.0 { (value * scale).round() / scale } else { value }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Insets {
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self { left, top, right, bottom }
    }

    pub const fn all(v: f32) -> Self {
        Self::new(v, v, v, v)
    }

    pub const fn xy(x: f32, y: f32) -> Self {
        Self::new(x, y, x, y)
    }

    pub fn horizontal(&self) -> f32 {
        self.left + self.right
    }

    pub fn vertical(&self) -> f32 {
        self.top + self.bottom
    }
}

impl From<f32> for Insets {
    fn from(v: f32) -> Self {
        Insets::all(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangles_clip_and_snap() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        assert_eq!(a.intersect(Rect::new(5.0, 5.0, 10.0, 10.0)), Rect::new(5.0, 5.0, 5.0, 5.0));
        assert!(a.intersect(Rect::new(20.0, 0.0, 5.0, 5.0)).is_empty());
        assert!(a.contains(Point::new(0.0, 9.99)) && !a.contains(Point::new(10.0, 0.0)));
        let snapped = Rect::new(0.4, 0.6, 10.0, 1.0).snap(1.5);
        for edge in [snapped.x, snapped.y, snapped.right(), snapped.bottom()] {
            assert!(((edge * 1.5) - (edge * 1.5).round()).abs() < 1e-4, "{edge}");
        }
        assert_eq!(a.inset(Insets::xy(6.0, 1.0)), Rect::new(6.0, 1.0, 0.0, 8.0));
    }
}
