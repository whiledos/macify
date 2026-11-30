//! Text laid out by DirectWrite: measuring, hit testing and the layouts the painter draws. Layouts are kept while
//! the text stays on screen.

use std::{collections::HashMap, ops::Range};

use macify_glass::typography;
use windows::{
    Win32::Graphics::DirectWrite::*,
    core::{BOOL, HSTRING, Result, w},
};

use crate::{
    edit::{from_utf16, to_utf16},
    geometry::{Point, Rect, Size},
    node::{Align, TextStyle},
    text::Measure,
};

/// Wide enough that unwrapped text is never cut.
const UNBOUNDED: f32 = 100_000.0;
/// Layouts kept before the cache is emptied.
const KEPT: usize = 1500;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    text: String,
    size: u32,
    weight: u16,
    wrap: bool,
    lines: u16,
    align: u8,
    face: u8,
    width: u32,
}

#[derive(Clone)]
pub struct Laid {
    pub layout: IDWriteTextLayout,
    pub size: Size,
}

pub struct TextSystem {
    factory: IDWriteFactory,
    cache: HashMap<Key, Laid>,
    mono: &'static str,
}

impl TextSystem {
    pub fn new() -> Result<Self> {
        let factory: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let mono = if installed(&factory, "Cascadia Mono") { "Cascadia Mono" } else { "Consolas" };
        Ok(Self { factory, cache: HashMap::new(), mono })
    }

    pub fn clear(&mut self) {
        self.cache.clear();
    }

    /// The layout of `text` in at most `width` DIP.
    pub fn layout(&mut self, text: &str, style: &TextStyle, width: f32) -> Option<Laid> {
        let width = if width.is_finite() { width.max(0.0) } else { UNBOUNDED };
        // unwrapped, left-aligned text looks the same in any width that holds it
        let key = Key {
            text: text.to_owned(),
            size: style.size.to_bits(),
            weight: style.weight,
            wrap: style.wrap,
            lines: style.lines,
            align: match style.align {
                Align::Center => 1,
                Align::End => 2,
                _ => 0,
            },
            face: u8::from(style.display) | u8::from(style.mono) << 1,
            width: width.to_bits(),
        };
        if let Some(found) = self.cache.get(&key) {
            return Some(found.clone());
        }
        let laid = self.create(text, style, width).map_err(|error| macify_core::log::warn(format!("text layout: {error}"))).ok()?;
        if self.cache.len() >= KEPT {
            self.cache.clear();
        }
        self.cache.insert(key, laid.clone());
        Some(laid)
    }

    fn create(&self, text: &str, style: &TextStyle, width: f32) -> Result<Laid> {
        let family = if style.mono {
            self.mono
        } else if style.display {
            typography::resolve("Segoe UI Variable Display")
        } else {
            typography::resolve("Segoe UI Variable Text")
        };
        unsafe {
            let format = self.factory.CreateTextFormat(
                &HSTRING::from(family),
                None,
                DWRITE_FONT_WEIGHT(i32::from(style.weight)),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                style.size.max(1.0),
                w!(""),
            )?;
            let wide: Vec<u16> = text.encode_utf16().collect();
            let layout = self.factory.CreateTextLayout(&wide, &format, width, UNBOUNDED)?;
            layout.SetWordWrapping(if style.wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP })?;
            let mut line = [DWRITE_LINE_METRICS::default(); 1];
            let mut count = 0;
            let _ = layout.GetLineMetrics(Some(&mut line), &mut count);
            let line_height = if line[0].height > 0.0 { line[0].height } else { style.size * 1.33 };
            if style.lines > 0 && width < UNBOUNDED {
                layout.SetMaxHeight(line_height * f32::from(style.lines) + 0.5)?;
                let sign = self.factory.CreateEllipsisTrimmingSign(&layout)?;
                layout.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &sign)?;
            }
            if width < UNBOUNDED {
                match style.align {
                    Align::Center => layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?,
                    Align::End => layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)?,
                    _ => {}
                }
            }
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            let mut height = metrics.height;
            if style.lines > 0 {
                height = height.min(line_height * f32::from(style.lines));
            }
            // rounded up: laid out again in exactly this width, it must not wrap or be cut
            let size = Size::new((metrics.widthIncludingTrailingWhitespace.min(width)).ceil(), height.ceil());
            Ok(Laid { layout, size })
        }
    }
}

fn installed(factory: &IDWriteFactory, family: &str) -> bool {
    let mut collection = None;
    if unsafe { factory.GetSystemFontCollection(&mut collection, false) }.is_err() {
        return false;
    }
    let Some(collection) = collection else { return false };
    let mut index = 0;
    let mut exists = BOOL::from(false);
    unsafe { collection.FindFamilyName(&HSTRING::from(family), &mut index, &mut exists) }.is_ok() && exists.as_bool()
}

impl Measure for TextSystem {
    fn size(&mut self, text: &str, style: &TextStyle, width: f32) -> Size {
        self.layout(text, style, width).map_or_else(Size::default, |laid| {
            // an empty text still has a line's height
            let height = if laid.size.h > 0.0 { laid.size.h } else { (style.size * 1.33).ceil() };
            Size::new(laid.size.w, height)
        })
    }

    fn hit(&mut self, text: &str, style: &TextStyle, width: f32, at: Point) -> usize {
        let Some(laid) = self.layout(text, style, width) else { return 0 };
        let (mut trailing, mut inside) = (BOOL::from(false), BOOL::from(false));
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        if unsafe { laid.layout.HitTestPoint(at.x, at.y, &mut trailing, &mut inside, &mut metrics) }.is_err() {
            return 0;
        }
        let units = metrics.textPosition + if trailing.as_bool() { metrics.length } else { 0 };
        from_utf16(text, units)
    }

    fn caret(&mut self, text: &str, style: &TextStyle, width: f32, at: usize) -> Rect {
        let Some(laid) = self.layout(text, style, width) else { return Rect::default() };
        let (mut x, mut y) = (0.0, 0.0);
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        if unsafe { laid.layout.HitTestTextPosition(to_utf16(text, at), false, &mut x, &mut y, &mut metrics) }.is_err() {
            return Rect::new(0.0, 0.0, 0.0, style.size * 1.33);
        }
        Rect::new(x, y, 0.0, metrics.height)
    }

    fn ranges(&mut self, text: &str, style: &TextStyle, width: f32, range: Range<usize>) -> Vec<Rect> {
        if range.is_empty() {
            return Vec::new();
        }
        let Some(laid) = self.layout(text, style, width) else { return Vec::new() };
        let start = to_utf16(text, range.start);
        let length = to_utf16(text, range.end) - start;
        let mut count = 0;
        // the first call only counts
        let _ = unsafe { laid.layout.HitTestTextRange(start, length, 0.0, 0.0, None, &mut count) };
        let mut metrics = vec![DWRITE_HIT_TEST_METRICS::default(); count as usize];
        if count == 0 || unsafe { laid.layout.HitTestTextRange(start, length, 0.0, 0.0, Some(&mut metrics), &mut count) }.is_err() {
            return Vec::new();
        }
        metrics.truncate(count as usize);
        metrics.iter().map(|m| Rect::new(m.left, m.top, m.width, m.height)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directwrite_measures_wraps_and_finds_carets() {
        let mut text = TextSystem::new().unwrap();
        let body = TextStyle::body();
        let one = text.size("Hello, world", &body, f32::INFINITY);
        assert!(one.w > 40.0 && one.w < 120.0 && one.h >= 15.0 && one.h < 24.0, "{one:?}");
        let wrapped = text.size("Hello, world and everyone in it", &body.wrapping(), 60.0);
        assert!(wrapped.h >= one.h * 2.0 && wrapped.w <= 60.0, "{wrapped:?}");
        let cut = text.size("Hello, world and everyone in it", &body, 60.0);
        assert!((cut.h - one.h).abs() < 1.0 && cut.w <= 60.0, "one line, ended with an ellipsis: {cut:?}");
        let two = text.size("a b c d e f g h i j k l m n o p q r s t", &body.lines(2), 40.0);
        assert!(two.h <= one.h * 2.0 + 1.0, "at most two lines: {two:?}");
        let phrase = "ab 😀 cd";
        let middle = phrase.find('c').unwrap();
        let caret = text.caret(phrase, &body, f32::INFINITY, middle);
        assert_eq!(text.hit(phrase, &body, f32::INFINITY, Point::new(caret.x + 0.5, caret.h / 2.0)), middle);
        assert!(!text.ranges(phrase, &body, f32::INFINITY, 0..middle).is_empty());
        assert!(text.size("", &body, 100.0).h > 10.0);
    }
}
