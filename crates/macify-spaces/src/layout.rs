//! Mission Control's layout: every window shown as large as the screen allows, in a grid, never
//! upscaled past its real size. Pure.

use crate::geometry::Rect;

/// One rectangle per window size in `sizes`, inside `area`, `gap` apart, in reading order.
/// Windows keep their aspect ratio and are centred in their cell; an incomplete last row is
/// centred as a whole. The row count is the one that shows the windows largest.
pub fn grid(sizes: &[(i32, i32)], area: Rect, gap: i32) -> Vec<Rect> {
    let n = sizes.len();
    if n == 0 || area.width() <= 0 || area.height() <= 0 {
        return Vec::new();
    }
    let fit = |w: i32, h: i32, cell_w: f64, cell_h: f64| -> (f64, f64) {
        let (w, h) = (w.max(1) as f64, h.max(1) as f64);
        let scale = (cell_w / w).min(cell_h / h).min(1.0);
        (w * scale, h * scale)
    };
    let mut best: Option<(usize, f64)> = None;
    for rows in 1..=n {
        let cols = n.div_ceil(rows);
        let cell_w = (area.width() - gap * (cols as i32 + 1)) as f64 / cols as f64;
        let cell_h = (area.height() - gap * (rows as i32 + 1)) as f64 / rows as f64;
        if cell_w < 1.0 || cell_h < 1.0 {
            continue;
        }
        let total: f64 = sizes.iter().map(|&(w, h)| { let (fw, fh) = fit(w, h, cell_w, cell_h); fw * fh }).sum();
        if best.is_none_or(|(_, area_sum)| total > area_sum * 1.0001) {
            best = Some((rows, total));
        }
    }
    let rows = best.map_or(n, |(rows, _)| rows);
    let cols = n.div_ceil(rows);
    let cell_w = ((area.width() - gap * (cols as i32 + 1)) as f64 / cols as f64).max(1.0);
    let cell_h = ((area.height() - gap * (rows as i32 + 1)) as f64 / rows as f64).max(1.0);
    let mut out = Vec::with_capacity(n);
    for (index, &(w, h)) in sizes.iter().enumerate() {
        let (row, col) = (index / cols, index % cols);
        let in_row = if row == rows - 1 { n - row * cols } else { cols };
        // The row is centred as a whole.
        let row_width = in_row as f64 * cell_w + (in_row as f64 - 1.0) * gap as f64;
        let row_left = area.left as f64 + (area.width() as f64 - row_width) / 2.0;
        let cell_left = row_left + col as f64 * (cell_w + gap as f64);
        let cell_top = area.top as f64 + gap as f64 + row as f64 * (cell_h + gap as f64);
        let (fw, fh) = fit(w, h, cell_w, cell_h);
        let left = (cell_left + (cell_w - fw) / 2.0).round() as i32;
        let top = (cell_top + (cell_h - fh) / 2.0).round() as i32;
        out.push(Rect::new(left, top, left + fw.round() as i32, top + fh.round() as i32));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { left: 0, top: 80, right: 1920, bottom: 1000 };

    fn assert_fits_and_separate(rects: &[Rect], area: Rect) {
        for (i, a) in rects.iter().enumerate() {
            assert!(a.left >= area.left && a.right <= area.right && a.top >= area.top && a.bottom <= area.bottom, "{a:?} outside {area:?}");
            for b in &rects[i + 1..] {
                assert!(!a.overlaps(b), "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn nothing_gives_nothing() {
        assert!(grid(&[], AREA, 20).is_empty());
        assert!(grid(&[(100, 100)], Rect::new(0, 0, 0, 0), 20).is_empty());
    }

    #[test]
    fn one_window_is_centred_and_never_upscaled() {
        let r = grid(&[(800, 600)], AREA, 20)[0];
        assert_eq!((r.width(), r.height()), (800, 600));
        assert_eq!((r.left + r.right) / 2, 960);
        assert_eq!((r.top + r.bottom) / 2, 540);
    }

    #[test]
    fn a_big_window_shrinks_to_fit_keeping_its_aspect_ratio() {
        let r = grid(&[(3840, 2160)], AREA, 20)[0];
        assert!(r.height() <= AREA.height() - 40);
        let ratio = r.width() as f64 / r.height() as f64;
        assert!((ratio - 16.0 / 9.0).abs() < 0.01, "{ratio}");
    }

    #[test]
    fn four_windows_make_two_by_two() {
        let rects = grid(&[(1600, 900); 4], AREA, 24);
        assert_fits_and_separate(&rects, AREA);
        assert_eq!(rects[0].top, rects[1].top, "first row");
        assert!(rects[2].top > rects[0].bottom, "second row below");
        assert_eq!(rects[0].left, rects[2].left, "two columns");
    }

    #[test]
    fn many_windows_always_fit_and_stay_apart() {
        for n in [2, 3, 5, 7, 12, 25, 40] {
            let sizes: Vec<(i32, i32)> = (0..n).map(|i| (800 + (i as i32 * 97) % 900, 500 + (i as i32 * 61) % 500)).collect();
            let rects = grid(&sizes, AREA, 16);
            assert_eq!(rects.len(), n);
            assert_fits_and_separate(&rects, AREA);
        }
    }

    #[test]
    fn the_last_row_is_centred() {
        let rects = grid(&[(500, 300); 5], AREA, 20);
        // 5 windows: 3 + 2 -> the two on the last row sit symmetrically about the centre
        let (a, b) = (rects[3], rects[4]);
        assert_eq!(a.left + b.right, AREA.left + AREA.right, "{a:?} {b:?}");
    }
}
