//! Where a new app window (Finder, Settings, the Glass Lab) opens: centred in the work area, between the menu bar
//! and the Dock, and never larger than it. `.center()` centred on the whole monitor, so on a 1024 x 768 (4:3)
//! screen the 1060 pt Finder hung off both sides and under the bar and the Dock.

/// The room kept around a window that has to shrink, in points.
const MARGIN: f64 = 12.0;

/// A window that wants `size` (points) in a work area `(left, top, width, height)` (points): its size and its
/// top-left corner.
pub fn fit(size: (f64, f64), area: (f64, f64, f64, f64)) -> (f64, f64, f64, f64) {
    let (left, top, width, height) = area;
    let w = size.0.min(width - 2.0 * MARGIN).max(1.0);
    let h = size.1.min(height - 2.0 * MARGIN).max(1.0);
    (w, h, (left + (width - w) / 2.0).round(), (top + (height - h) / 2.0).round())
}

/// The same for the primary monitor's work area as it is now (the window builders take points).
pub fn in_work_area(width: f64, height: f64) -> (f64, f64, f64, f64) {
    let area = macify_winshell::shell::work_area();
    let scale = macify_winshell::shell::scale().max(0.5) as f64;
    if area.right <= area.left || area.bottom <= area.top {
        return (width, height, 0.0, 0.0);
    }
    fit(
        (width, height),
        (
            area.left as f64 / scale,
            area.top as f64 / scale,
            (area.right - area.left) as f64 / scale,
            (area.bottom - area.top) as f64 / scale,
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn a_window_that_fits_is_centred_between_the_bar_and_the_dock() {
        // 1920 x 1080 with a 37 pt bar and a 98 pt dock
        let (w, h, x, y) = fit((1060.0, 680.0), (0.0, 37.0, 1920.0, 945.0));
        assert_eq!((w, h), (1060.0, 680.0));
        assert_eq!((x, y), (430.0, 170.0));
    }

    #[test]
    fn a_window_too_big_for_a_4_3_screen_shrinks_into_the_work_area() {
        let (w, h, x, y) = fit((1060.0, 680.0), (0.0, 37.0, 1024.0, 633.0));
        assert_eq!((w, h), (1000.0, 609.0));
        assert_eq!((x, y), (12.0, 49.0), "below the bar, clear of both sides");
        assert!(y + h <= 37.0 + 633.0, "clear of the dock");
    }
}
