//! The menu bar, its popup menus, Control Center, and the vector status icons.

pub mod bar;
pub mod control;
pub mod popup;
pub mod symbols;
pub mod sys;

use windows::Win32::Foundation::{POINT, RECT};

/// Both the panel and its shadow window stay on the display that owns the anchor.
/// Return the panel origin and the clipped window, both in virtual desktop pixels.
fn panel_bounds(screen: RECT, at: POINT, width: i32, height: i32, margin: i32) -> (POINT, RECT) {
    let x = at.x.clamp(screen.left + 4, (screen.right - width - 4).max(screen.left + 4));
    let y = at.y.clamp(screen.top + 4, (screen.bottom - height - 4).max(screen.top + 4));
    let area = RECT {
        left: (x - margin).max(screen.left),
        top: (y - margin).max(screen.top),
        right: (x + width + margin).min(screen.right),
        bottom: (y + height + margin).min(screen.bottom),
    };
    (POINT { x, y }, area)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menus_and_shadows_stay_on_the_anchor_display() {
        for (left, top) in [(-1920, -200), (100, -1080), (3440, 360), (0, 0)] {
            let screen = RECT { left, top, right: left + 1920, bottom: top + 1080 };
            let (panel, window) = panel_bounds(screen, POINT { x: left + 1918, y: top + 62 }, 606, 651, 48);
            assert_eq!((panel.x, panel.y), (left + 1310, top + 62));
            assert_eq!(window, RECT { left: left + 1262, top: top + 14, right: screen.right, bottom: top + 761 });
            let (panel, window) = panel_bounds(screen, POINT { x: left - 250, y: top - 30 }, 500, 1000, 48);
            assert_eq!((panel.x, panel.y), (left + 4, top + 4));
            assert_eq!((window.left, window.top), (left, top));
        }
    }
}
