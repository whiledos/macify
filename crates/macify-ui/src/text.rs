//! Measuring text. The engine only needs sizes and caret positions; DirectWrite answers them in a window
//! (`dwrite.rs`), a fixed-width stand-in in tests.

use std::ops::Range;

use crate::{
    geometry::{Point, Rect, Size},
    node::TextStyle,
};

pub trait Measure {
    /// The size of `text` laid out in at most `width` (wrapping only if the style wraps).
    fn size(&mut self, text: &str, style: &TextStyle, width: f32) -> Size;
    /// The byte offset nearest to the point.
    fn hit(&mut self, text: &str, style: &TextStyle, width: f32, at: Point) -> usize;
    /// The caret before byte offset `at`: a zero-width rectangle the height of its line.
    fn caret(&mut self, text: &str, style: &TextStyle, width: f32, at: usize) -> Rect;
    /// The rectangles a byte range covers.
    fn ranges(&mut self, text: &str, style: &TextStyle, width: f32, range: Range<usize>) -> Vec<Rect>;
}

/// Each character half the font size wide, lines 1.25 times the size high; wraps between characters.
#[derive(Default)]
pub struct Fixed;

impl Fixed {
    fn advance(style: &TextStyle) -> f32 {
        style.size * 0.5
    }

    pub fn line_height(style: &TextStyle) -> f32 {
        style.size * 1.25
    }

    /// (byte offset, line, column) of every position, the end included.
    fn positions(text: &str, style: &TextStyle, width: f32) -> Vec<(usize, usize, usize)> {
        let columns = if style.wrap && width.is_finite() { ((width / Self::advance(style)).floor() as usize).max(1) } else { usize::MAX };
        let (mut line, mut column) = (0, 0);
        let mut out = Vec::new();
        for (offset, c) in text.char_indices() {
            if column == columns {
                (line, column) = (line + 1, 0);
            }
            out.push((offset, line, column));
            if c == '\n' {
                (line, column) = (line + 1, 0);
            } else {
                column += 1;
            }
        }
        out.push((text.len(), line, column));
        out
    }
}

impl Measure for Fixed {
    fn size(&mut self, text: &str, style: &TextStyle, width: f32) -> Size {
        let positions = Self::positions(text, style, width);
        let lines = positions.last().map_or(0, |p| p.1) + 1;
        let lines = if style.lines > 0 { lines.min(style.lines as usize) } else { lines };
        let widest = positions.iter().map(|p| p.2).max().unwrap_or(0);
        Size::new((widest as f32 * Self::advance(style)).min(width), lines as f32 * Self::line_height(style))
    }

    fn hit(&mut self, text: &str, style: &TextStyle, width: f32, at: Point) -> usize {
        let line = (at.y / Self::line_height(style)).floor().max(0.0) as usize;
        let column = (at.x / Self::advance(style)).round().max(0.0) as usize;
        let positions = Self::positions(text, style, width);
        let last = positions.last().map_or(0, |p| p.1);
        let line = line.min(last);
        positions
            .iter()
            .filter(|p| p.1 == line)
            .min_by_key(|p| p.2.abs_diff(column))
            .map_or(text.len(), |p| p.0)
    }

    fn caret(&mut self, text: &str, style: &TextStyle, width: f32, at: usize) -> Rect {
        let positions = Self::positions(text, style, width);
        let found = positions.iter().find(|p| p.0 >= at).or(positions.last()).copied().unwrap_or((0, 0, 0));
        Rect::new(found.2 as f32 * Self::advance(style), found.1 as f32 * Self::line_height(style), 0.0, Self::line_height(style))
    }

    fn ranges(&mut self, text: &str, style: &TextStyle, width: f32, range: Range<usize>) -> Vec<Rect> {
        let height = Self::line_height(style);
        let advance = Self::advance(style);
        Self::positions(text, style, width)
            .into_iter()
            .filter(|p| p.0 >= range.start && p.0 < range.end)
            .map(|p| Rect::new(p.2 as f32 * advance, p.1 as f32 * height, advance, height))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stand_in_wraps_and_finds_positions() {
        let style = TextStyle::new(10.0, 400).wrapping();
        let mut measure = Fixed;
        assert_eq!(measure.size("abcdefgh", &style, 20.0), Size::new(20.0, 25.0));
        assert_eq!(measure.hit("abcdefgh", &style, 20.0, Point::new(11.0, 13.0)), 6);
        assert_eq!(measure.caret("abcdefgh", &style, 20.0, 5), Rect::new(5.0, 12.5, 0.0, 12.5));
        assert_eq!(measure.ranges("abc", &style, f32::INFINITY, 1..3).len(), 2);
    }
}
