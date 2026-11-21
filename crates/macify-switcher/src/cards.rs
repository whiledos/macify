//! Window cards: the windows of one app as live pictures with their titles under them. The Dock shows them in a
//! glass frame over an icon the pointer rests on (`picker`), the App Switcher under its row of apps (`hud`).
//!
//! The pictures are DWM thumbnails: DWM draws them live on top of the surface that asked for them, so nothing is
//! captured or copied. A minimized window has no picture; its card shows the app's icon instead.

use macify_glass::gfx::{Gfx, TEXT_FONT, color, rect};
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::{
            Direct2D::{D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_ROUNDED_RECT, ID2D1Bitmap1, ID2D1DeviceContext},
            DirectWrite::IDWriteTextLayout,
            Dwm::{
                DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
                DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
            },
        },
        UI::WindowsAndMessaging::IsIconic,
    },
    core::Result,
};
use windows_numerics::Vector2;

/// One window of an app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub window: isize,
    pub title: String,
}

impl Card {
    pub fn of(window: isize) -> Self {
        Self { window, title: macify_winshell::apps::title(HWND(window as _)) }
    }
}

/// Where the cards go, in physical pixels from the top-left of the strip (its padding included).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strip {
    pub count: usize,
    pub cols: usize,
    pub rows: usize,
    /// The box a picture is fitted into.
    pub box_w: f32,
    pub box_h: f32,
    /// The line of the title under the box.
    pub title_h: f32,
    pub gap: f32,
    pub pad: f32,
    pub width: f32,
    pub height: f32,
}

/// `count` cards in a strip at most `max_width` wide. `scale` is the DPI scale (times a size setting). The cards
/// shrink (to about half) before they wrap into more rows.
pub fn strip(count: usize, max_width: f32, scale: f32) -> Strip {
    let (mut box_w, mut box_h) = (208.0 * scale, 130.0 * scale);
    let (gap, pad, title_h) = (12.0 * scale, 14.0 * scale, 28.0 * scale);
    let count = count.max(1);
    let room = (max_width - 2.0 * pad).max(box_w * 0.5);
    let needed = count as f32 * box_w + (count - 1) as f32 * gap;
    if needed > room {
        // `count` boxes and the gaps between them fill the room exactly
        let shrink = ((room - (count - 1) as f32 * gap) / (count as f32 * box_w)).clamp(0.55, 1.0);
        box_w *= shrink;
        box_h *= shrink;
    }
    let cols = (((room + gap) / (box_w + gap) + 1e-3).floor() as usize).clamp(1, count);
    let rows = count.div_ceil(cols);
    let width = cols as f32 * box_w + (cols - 1) as f32 * gap + 2.0 * pad;
    let height = rows as f32 * (box_h + title_h) + (rows - 1) as f32 * gap + 2.0 * pad;
    Strip { count, cols, rows, box_w, box_h, title_h, gap, pad, width, height }
}

impl Strip {
    /// Top-left of card `index`'s box.
    pub fn origin(&self, index: usize) -> (f32, f32) {
        let (col, row) = (index % self.cols, index / self.cols);
        // a last row with fewer cards is centred
        let in_row = if row + 1 == self.rows { self.count - row * self.cols } else { self.cols };
        let indent = (self.cols - in_row) as f32 * (self.box_w + self.gap) / 2.0;
        (self.pad + indent + col as f32 * (self.box_w + self.gap), self.pad + row as f32 * (self.box_h + self.title_h + self.gap))
    }

    /// The card (box and title) under a point of the strip.
    pub fn at(&self, x: f32, y: f32) -> Option<usize> {
        (0..self.count).find(|&index| {
            let (left, top) = self.origin(index);
            x >= left && x < left + self.box_w && y >= top && y < top + self.box_h + self.title_h
        })
    }
}

/// A picture of `source` size fitted into a box, centred, never enlarged: (left, top, width, height) in the box.
pub fn fit(source: (f32, f32), box_size: (f32, f32)) -> (f32, f32, f32, f32) {
    let (sw, sh) = (source.0.max(1.0), source.1.max(1.0));
    let scale = (box_size.0 / sw).min(box_size.1 / sh).min(1.0);
    let (w, h) = (sw * scale, sh * scale);
    ((box_size.0 - w) / 2.0, (box_size.1 - h) / 2.0, w, h)
}

/// A title cut to fit `max` pixels: `measure` gives the width of a text.
pub fn shorten(title: &str, max: f32, measure: impl Fn(&str) -> f32) -> String {
    if measure(title) <= max {
        return title.to_owned();
    }
    let chars: Vec<char> = title.chars().collect();
    let (mut low, mut high) = (0, chars.len());
    while low < high {
        let middle = (low + high).div_ceil(2);
        let candidate: String = chars[..middle].iter().collect::<String>().trim_end().to_owned() + "…";
        if measure(&candidate) <= max { low = middle } else { high = middle - 1 }
    }
    chars[..low].iter().collect::<String>().trim_end().to_owned() + "…"
}

/// When cards appear, each one rises and fades in a moment after the one before it.
pub const STAGGER: f32 = 0.05;
/// How long one card takes to appear.
pub const CARD_FADE: f32 = 0.24;

/// How far card `index` has appeared `t` seconds after the cards began to show: 0..1, eased.
pub fn appearing(t: f32, index: usize) -> f32 {
    let p = ((t - index as f32 * STAGGER) / CARD_FADE).clamp(0.0, 1.0);
    // ease out (cubic): quick at first, settling softly
    1.0 - (1.0 - p).powi(3)
}

/// Whether all `count` cards have fully appeared `t` seconds in.
pub fn appeared(t: f32, count: usize) -> bool {
    t >= count.saturating_sub(1) as f32 * STAGGER + CARD_FADE
}

struct Thumb {
    /// None for a minimized window (it shows the app's icon).
    thumbnail: Option<isize>,
    source: (f32, f32),
}

/// The cards of one app on one surface: their live pictures, titles and the highlight of the chosen one.
pub struct Cards {
    pub strip: Strip,
    cards: Vec<Card>,
    thumbs: Vec<Thumb>,
    titles: Vec<Option<(IDWriteTextLayout, Vector2)>>,
    icon: Option<ID2D1Bitmap1>,
    bleed: f32,
    /// Where the strip's top-left is in the surface, and the pictures' opacity.
    origin: (f32, f32),
    opacity: f32,
    dpi: f32,
    /// Seconds since the cards began to appear, while they still are.
    reveal: Option<f32>,
}

impl Cards {
    /// Pictures of `cards` drawn onto the window `surface`. `icon` (and the margin baked into it, `bleed`) stands in
    /// for minimized windows.
    pub fn new(surface: HWND, cards: Vec<Card>, max_width: f32, scale: f32, dpi: f32, icon: Option<ID2D1Bitmap1>, bleed: f32) -> Self {
        let strip = strip(cards.len(), max_width, scale);
        let thumbs = cards
            .iter()
            .map(|card| {
                let window = HWND(card.window as _);
                let mut thumb = Thumb { thumbnail: None, source: (16.0, 10.0) };
                if unsafe { IsIconic(window) }.as_bool() {
                    return thumb;
                }
                if let Ok(thumbnail) = unsafe { DwmRegisterThumbnail(surface, window) } {
                    match unsafe { DwmQueryThumbnailSourceSize(thumbnail) } {
                        Ok(size) if size.cx > 0 && size.cy > 0 => {
                            thumb.thumbnail = Some(thumbnail);
                            thumb.source = (size.cx as f32, size.cy as f32);
                        }
                        _ => {
                            let _ = unsafe { DwmUnregisterThumbnail(thumbnail) };
                        }
                    }
                }
                thumb
            })
            .collect();
        let titles = cards.iter().map(|_| None).collect();
        Self { strip, cards, thumbs, titles, icon, bleed, origin: (0.0, 0.0), opacity: 0.0, dpi, reveal: None }
    }

    pub fn len(&self) -> usize {
        self.cards.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }

    pub fn window(&self, index: usize) -> Option<isize> {
        self.cards.get(index).map(|card| card.window)
    }

    /// The card under a point of the surface.
    pub fn at(&self, x: f32, y: f32) -> Option<usize> {
        self.strip.at(x - self.origin.0, y - self.origin.1)
    }

    /// Let the cards appear one after another: `t` seconds since they began. Returns whether they still move.
    pub fn animate(&mut self, t: f32) -> bool {
        if appeared(t, self.cards.len()) {
            self.reveal = None;
            false
        } else {
            self.reveal = Some(t.max(0.0));
            true
        }
    }

    /// Card `index` while it appears: (how far, 0..1; how far it still sits below its place).
    fn motion(&self, index: usize) -> (f32, f32) {
        let progress = self.reveal.map_or(1.0, |t| appearing(t, index));
        (progress, (1.0 - progress) * 14.0 * self.dpi)
    }

    /// The box of card `index` in surface pixels, scaled about its centre while it appears.
    fn frame(&self, index: usize) -> (f32, f32, f32) {
        let (bx, by) = self.strip.origin(index);
        let (progress, drop) = self.motion(index);
        let scale = 0.9 + 0.1 * progress;
        let (w, h) = (self.strip.box_w, self.strip.box_h);
        (self.origin.0 + bx + w * (1.0 - scale) / 2.0, self.origin.1 + by + drop + h * (1.0 - scale) / 2.0, scale)
    }

    /// The picture of card `index` in surface pixels.
    fn picture(&self, index: usize) -> (f32, f32, f32, f32) {
        let (left, top, scale) = self.frame(index);
        let (x, y, w, h) = fit(self.thumbs[index].source, (self.strip.box_w, self.strip.box_h));
        (left + x * scale, top + y * scale, w * scale, h * scale)
    }

    /// Put the strip's top-left at `origin` of the surface with the pictures at `opacity` (0..1).
    pub fn place(&mut self, origin: (f32, f32), opacity: f32) {
        self.origin = origin;
        self.opacity = opacity.clamp(0.0, 1.0);
        for index in 0..self.thumbs.len() {
            let Some(thumbnail) = self.thumbs[index].thumbnail else { continue };
            let (x, y, w, h) = self.picture(index);
            let destination = RECT { left: x.round() as i32, top: y.round() as i32, right: (x + w).round() as i32, bottom: (y + h).round() as i32 };
            let _ = unsafe {
                DwmUpdateThumbnailProperties(
                    thumbnail,
                    &DWM_THUMBNAIL_PROPERTIES {
                        dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                        rcDestination: destination,
                        opacity: (self.opacity * self.motion(index).0 * 255.0).round() as u8,
                        fVisible: (self.opacity * self.motion(index).0 > 0.0).into(),
                        fSourceClientAreaOnly: false.into(),
                        ..Default::default()
                    },
                )
            };
        }
    }

    /// Draw the plates, the stand-ins of minimized windows and the titles; `chosen` is highlighted.
    pub fn paint(&mut self, gfx: &Gfx, dc: &ID2D1DeviceContext, chosen: Option<usize>, dark: bool) -> Result<()> {
        let dpi = self.dpi;
        let s = self.strip;
        let tone = if dark { 1.0 } else { 0.0 };
        for index in 0..self.cards.len() {
            if self.titles[index].is_none() {
                let size = (12.5 * dpi * (s.box_w / (208.0 * dpi)).clamp(0.8, 1.2)).max(10.0 * dpi);
                let title = if self.cards[index].title.trim().is_empty() { "Untitled".to_owned() } else { self.cards[index].title.clone() };
                let short = shorten(&title, s.box_w - 8.0 * dpi, |text| gfx.layout(text, TEXT_FONT, 500, size).map_or(0.0, |(_, extent)| extent.X));
                self.titles[index] = Some(gfx.layout(&short, TEXT_FONT, 500, size)?);
            }
        }
        unsafe {
            for index in 0..self.cards.len() {
                let (left, top, scale) = self.frame(index);
                let fade = self.motion(index).0;
                if fade <= 0.0 {
                    continue;
                }
                let s = Strip { box_w: s.box_w * scale, box_h: s.box_h * scale, ..s };
                if chosen == Some(index) {
                    let grow = 6.0 * dpi;
                    let plate = D2D1_ROUNDED_RECT {
                        rect: rect(left - grow, top - grow, left + s.box_w + grow, top + s.box_h + s.title_h + grow * 0.5),
                        radiusX: 14.0 * dpi,
                        radiusY: 14.0 * dpi,
                    };
                    dc.FillRoundedRectangle(&plate, gfx.ink(color(tone, tone, tone, fade * if dark { 0.20 } else { 0.12 })));
                    dc.DrawRoundedRectangle(&plate, gfx.ink(color(tone, tone, tone, fade * if dark { 0.34 } else { 0.20 })), 1.0 * dpi, None);
                }
                let (px, py, pw, ph) = self.picture(index);
                if self.thumbs[index].thumbnail.is_none() {
                    // minimized: a dim plate with the app's icon
                    let plate = D2D1_ROUNDED_RECT { rect: rect(left, top, left + s.box_w, top + s.box_h), radiusX: 10.0 * dpi, radiusY: 10.0 * dpi };
                    dc.FillRoundedRectangle(&plate, gfx.ink(color(tone, tone, tone, 0.10 * fade)));
                    if let Some(icon) = &self.icon {
                        let side = s.box_h * 0.5;
                        let (ix, iy) = (left + (s.box_w - side) / 2.0, top + (s.box_h - side) / 2.0);
                        let bleed = side * self.bleed;
                        dc.DrawBitmap(icon, Some(&rect(ix - bleed, iy - bleed, ix + side + bleed, iy + side + bleed)), fade, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                    }
                } else {
                    // a faint frame the live picture sits in (DWM draws it on top)
                    dc.FillRectangle(&rect(px - 1.0, py - 1.0, px + pw + 1.0, py + ph + 1.0), gfx.ink(color(0.0, 0.0, 0.0, 0.18 * fade)));
                }
                if let Some((layout, extent)) = &self.titles[index] {
                    let x = left + (s.box_w - extent.X) / 2.0;
                    let y = top + s.box_h + (s.title_h - extent.Y) / 2.0 + 1.0 * dpi;
                    let alpha = fade * if chosen.is_none() || chosen == Some(index) { 0.95 } else { 0.72 };
                    dc.DrawTextLayout(Vector2::new(x, y), layout, gfx.ink(color(tone, tone, tone, alpha)), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                }
            }
        }
        Ok(())
    }
}

impl Drop for Cards {
    fn drop(&mut self) {
        for thumb in &self.thumbs {
            if let Some(thumbnail) = thumb.thumbnail {
                let _ = unsafe { DwmUnregisterThumbnail(thumbnail) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_few_windows_sit_in_one_row_at_full_size() {
        let s = strip(3, 1920.0, 1.0);
        assert_eq!((s.cols, s.rows), (3, 1));
        assert_eq!(s.box_w, 208.0);
        assert_eq!(s.width, 3.0 * 208.0 + 2.0 * 12.0 + 2.0 * 14.0);
    }

    #[test]
    fn many_windows_shrink_first_then_wrap_and_stay_inside() {
        let shrunk = strip(9, 1920.0, 1.0);
        assert!(shrunk.box_w < 208.0, "they shrink");
        assert_eq!(shrunk.rows, 1, "nine still fit in one row once shrunk");
        let wrapped = strip(30, 1920.0, 1.0);
        assert!(wrapped.rows > 1);
        assert!(wrapped.width <= 1920.0, "{}", wrapped.width);
        assert!(wrapped.cols * wrapped.rows >= 30);
    }

    #[test]
    fn points_map_to_cards_and_the_short_last_row_is_centred() {
        // so narrow that even the smallest cards fit three to a row
        let s = strip(5, 448.0, 1.0);
        assert_eq!((s.cols, s.rows), (3, 2));
        for index in 0..5 {
            let (x, y) = s.origin(index);
            assert_eq!(s.at(x + 5.0, y + s.box_h + 3.0), Some(index), "the title belongs to the card");
        }
        let (first, _) = s.origin(3);
        assert!(first > s.pad, "two cards in a row of three are centred");
        assert_eq!(s.at(1.0, 1.0), None, "the padding is no card");
    }

    #[test]
    fn pictures_keep_their_shape_and_are_never_enlarged() {
        assert_eq!(fit((1600.0, 900.0), (200.0, 130.0)), (0.0, (130.0 - 112.5) / 2.0, 200.0, 112.5));
        let (x, y, w, h) = fit((100.0, 400.0), (200.0, 130.0));
        assert_eq!((w, h), (32.5, 130.0));
        assert_eq!((x, y), ((200.0 - 32.5) / 2.0, 0.0));
        assert_eq!(fit((50.0, 40.0), (200.0, 130.0)), (75.0, 45.0, 50.0, 40.0));
    }

    #[test]
    fn cards_appear_one_after_another_and_settle() {
        assert_eq!(appearing(0.0, 0), 0.0);
        assert!(appearing(0.1, 0) > appearing(0.1, 1), "the first card leads");
        assert_eq!(appearing(0.04, 1), 0.0, "the second has not started yet");
        assert_eq!(appearing(CARD_FADE, 0), 1.0);
        assert!(!appeared(CARD_FADE, 3), "the third is still on its way");
        assert!(appeared(2.0 * STAGGER + CARD_FADE, 3));
        assert!(appeared(CARD_FADE, 1));
    }

    #[test]
    fn long_titles_are_cut_with_an_ellipsis() {
        let measure = |text: &str| text.chars().count() as f32 * 10.0;
        assert_eq!(shorten("Short", 100.0, measure), "Short");
        let cut = shorten("A very long window title indeed", 100.0, measure);
        assert!(cut.ends_with('…'));
        assert!(measure(&cut) <= 100.0, "{cut}");
        assert_eq!(cut, "A very lo…");
        assert_eq!(shorten("Anything", 5.0, measure), "…");
    }
}
