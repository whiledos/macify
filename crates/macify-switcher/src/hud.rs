//! The switcher's HUD: a glass panel centred on the screen with one tile per app, the selected
//! tile highlighted and its name underneath. When the selected app has two or more windows, a second
//! glass strip under it shows them as live pictures with their titles; ` or Up/Down picks one.
//! A window on the compositor thread, like a menu.

use std::time::{Duration, Instant};

use macify_glass::{
    engine::{Scene, Shape},
    gfx::{Canvas, Capture, Gfx, Lens, TEXT_FONT, color, rect, sift},
    look,
};
use macify_winshell::shell::Reply;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, RECT},
        Graphics::Direct2D::{D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_ROUNDED_RECT, ID2D1Bitmap1},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE,
            Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent},
            WindowsAndMessaging::*,
        },
    },
    core::{Result, w},
};
use windows_numerics::Vector2;

use crate::cards::{self, Card, Cards};

const FADE: Duration = Duration::from_millis(110);

pub struct HudEntry {
    pub icon: Option<ID2D1Bitmap1>,
    pub name: String,
    /// The app's windows, last used first. Two or more are shown as cards under the row of apps.
    pub windows: Vec<isize>,
}

/// Geometry of the tile grid, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub cols: usize,
    pub rows: usize,
    pub tile: f32,
    pub icon: f32,
    pub pad: f32,
    pub label: f32,
    pub panel_w: f32,
    pub panel_h: f32,
}

/// `scale` is DPI scale times the icon-size setting. The panel never grows past 90% of the screen
/// width: more apps than fit wrap into more rows.
pub fn layout(count: usize, screen_w: f32, scale: f32) -> Layout {
    let icon = 72.0 * scale;
    let tile = icon + 36.0 * scale;
    let pad = 26.0 * scale;
    let label = 32.0 * scale;
    let max_cols = (((screen_w * 0.9 - 2.0 * pad) / tile).floor() as usize).max(1);
    let cols = count.clamp(1, max_cols);
    let rows = count.div_ceil(cols).max(1);
    Layout { cols, rows, tile, icon, pad, label, panel_w: cols as f32 * tile + 2.0 * pad, panel_h: rows as f32 * tile + 2.0 * pad + label }
}

impl Layout {
    /// Top-left of tile `index` inside the panel.
    pub fn tile_origin(&self, index: usize) -> (f32, f32) {
        (self.pad + (index % self.cols) as f32 * self.tile, self.pad + (index / self.cols) as f32 * self.tile)
    }

    /// The tile under a point inside the panel, if any.
    pub fn tile_at(&self, count: usize, x: f32, y: f32) -> Option<usize> {
        let (cx, cy) = (x - self.pad, y - self.pad);
        if cx < 0.0 || cy < 0.0 {
            return None;
        }
        let (col, row) = ((cx / self.tile) as usize, (cy / self.tile) as usize);
        (col < self.cols && row < self.rows).then_some(row * self.cols + col).filter(|&index| index < count)
    }
}

/// How many window cards the HUD must make room for: the most windows any app with two or more has (0 when none
/// has, or when the cards are switched off).
pub fn most_windows(entries: &[usize], show: bool) -> usize {
    if !show {
        return 0;
    }
    entries.iter().copied().filter(|&count| count >= 2).max().unwrap_or(0)
}

/// Fit the icons and the tallest possible preview together, keeping the HUD
/// still when changing the selected application on a short or high-DPI display.
fn fit(count: usize, most: usize, screen: RECT, mut dpi: f32, icon_scale: f32) -> (Layout, f32, RECT) {
    let w = (screen.right - screen.left) as f32;
    let h = (screen.bottom - screen.top) as f32;
    loop {
        let layout = layout(count, w, dpi * icon_scale);
        let (strip_w, strip_h) = if most > 0 {
            let strip = cards::strip(most, w * 0.9, dpi);
            (strip.width, strip.height + 14.0 * dpi)
        } else {
            (0.0, 0.0)
        };
        let width = (layout.panel_w.max(strip_w) + 96.0 * dpi).ceil();
        let height = (layout.panel_h + strip_h + 96.0 * dpi).ceil();
        if (width <= w && height <= h) || dpi <= 0.1 {
            let left = screen.left + ((w - width) / 2.0).round() as i32;
            let top = screen.top + (h * 0.46 - height / 2.0).round().max(0.0) as i32;
            return (layout, dpi, RECT { left, top, right: left + width as i32, bottom: top + height as i32 });
        }
        dpi *= 0.9;
    }
}

pub struct Hud {
    pub hwnd: HWND,
    pub area: RECT,
    screen_w: f32,
    canvas: Canvas,
    lens: Lens,
    entries: Vec<HudEntry>,
    selected: usize,
    layout: Layout,
    /// Top-left of the app panel in the window.
    panel: (f32, f32),
    margin: f32,
    dpi: f32,
    bleed: f32,
    dark: bool,
    stale: bool,
    /// Its first picture has been presented (it stays invisible until then).
    revealed: bool,
    shown: f32,
    fading: bool,
    reduced_motion: bool,
    tracking: bool,
    hover: Option<usize>,
    picked: Option<usize>,
    /// The window cards of the selected app, and which one is picked.
    show_windows: bool,
    cards: Option<Cards>,
    /// The cards wait a moment after an app is selected (as the Dock's picker does), then appear one by one.
    windows_delay: Duration,
    cards_due: Option<Instant>,
    cards_since: Option<Instant>,
    window: usize,
    hover_window: Option<usize>,
    picked_window: Option<usize>,
}

impl Hud {
    /// `icon_scale` is the Settings icon size (1.0 = default); `bleed` is the margin baked into the
    /// dock's icon bitmaps (`macify_dock::tile::BLEED`).
    pub fn new(gfx: &Gfx, entries: Vec<HudEntry>, selected: usize, icon_scale: f32, bleed: f32, reduced_motion: bool, show_windows: bool, windows_delay: Duration) -> Result<Self> {
        unsafe {
            let monitor = macify_glass::monitors::active();
            let mut screen = monitor.rect;
            screen.top = (screen.top + macify_winshell::shell::taken_top_on(screen)).max(monitor.work.top);
            let screen_w = monitor.width() as f32;
            let counts: Vec<usize> = entries.iter().map(|entry| entry.windows.len()).collect();
            let most = most_windows(&counts, show_windows);
            let (layout, dpi, area) = fit(entries.len(), most, screen, monitor.scale(), icon_scale);
            let (width, height) = ((area.right - area.left) as f32, (area.bottom - area.top) as f32);
            let margin = 48.0 * dpi;
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                macify_winshell::msg::CLASS,
                w!("Tahoe App Switcher"),
                WS_POPUP,
                area.left,
                area.top,
                width as i32,
                height as i32,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            macify_core::zorder::set_layer(hwnd, macify_core::zorder::Layer::Switcher);
            let canvas = gfx.canvas(hwnd, width as u32, height as u32)?;
            let lens = Lens::new(gfx, &canvas)?;
            let origin = Vector2::new(width / 2.0, height / 2.0);
            // invisible until its first picture is presented (see `tick`)
            canvas.set_presentation(gfx, 0.95, Vector2::new(0.0, 0.0), origin, 0.0)?;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let mut hud = Self {
                hwnd,
                area,
                screen_w,
                canvas,
                lens,
                selected: selected.min(entries.len().saturating_sub(1)),
                entries,
                layout,
                panel: (((width - layout.panel_w) / 2.0).round(), margin),
                margin,
                dpi,
                bleed,
                dark: look::current().dark,
                stale: true,
                revealed: false,
                shown: if reduced_motion { 1.0 } else { 0.0 },
                fading: !reduced_motion,
                reduced_motion,
                tracking: false,
                hover: None,
                picked: None,
                show_windows,
                cards: None,
                windows_delay,
                cards_due: None,
                cards_since: None,
                window: 0,
                hover_window: None,
                picked_window: None,
            };
            hud.schedule_cards();
            Ok(hud)
        }
    }

    pub fn count(&self) -> usize {
        self.entries.len()
    }

    /// Take the cards of the previous app away and let the ones of the selected app come after the delay.
    fn schedule_cards(&mut self) {
        self.cards = None;
        self.cards_since = None;
        self.hover_window = None;
        let wanted = self.show_windows && self.entries.get(self.selected).is_some_and(|entry| entry.windows.len() >= 2);
        self.cards_due = wanted.then(|| Instant::now() + self.windows_delay);
    }

    /// The cards of the selected app (or none), placed under the app panel; they start appearing now.
    fn load_cards(&mut self) {
        self.cards = None;
        self.cards_due = None;
        self.cards_since = Some(Instant::now());
        self.hover_window = None;
        let Some(entry) = self.entries.get(self.selected) else { return };
        if !self.show_windows || entry.windows.len() < 2 {
            return;
        }
        let screen_w = self.screen_w;
        let list: Vec<Card> = entry.windows.iter().map(|&window| Card::of(window)).collect();
        let cards = Cards::new(self.hwnd, list, screen_w * 0.9, self.dpi, self.dpi, entry.icon.clone(), self.bleed);
        self.cards = Some(cards);
        self.place_cards();
    }

    fn place_cards(&mut self) {
        let ease = self.shown * self.shown * (3.0 - 2.0 * self.shown);
        let (width, top) = (self.canvas.width as f32, self.margin + self.layout.panel_h + 14.0 * self.dpi);
        if let Some(cards) = &mut self.cards {
            let left = ((width - cards.strip.width) / 2.0).round();
            cards.place((left, top), ease);
        }
    }

    pub fn set_selected(&mut self, index: usize) {
        if index != self.selected && index < self.entries.len() {
            self.selected = index;
            self.window = 0;
            self.schedule_cards();
            self.stale = true;
        }
    }

    /// The picked window of the selected app (an index into its windows).
    pub fn set_window(&mut self, index: usize) {
        if index != self.window {
            self.window = index;
            self.stale = true;
        }
        // a window key was pressed: no need to wait for the cards
        if index != 0 && self.cards_due.is_some() {
            self.load_cards();
        }
    }

    pub fn invalidate(&mut self) {
        self.stale = true;
    }

    /// A capture frame arrived: anything that changed behind the glass needs a redraw.
    pub fn frame(&mut self, dirty: &[RECT], own: &[RECT]) {
        // short-lived surfaces: any change behind them, even one wholly inside their own area, is redrawn at
        // once (comparing pixels is not worth it for a few seconds), so the glass follows the desktop live
        if let (true, _) | (_, true) = sift(dirty, own, self.area) {
            self.stale = true;
        }
    }

    /// The tile the pointer is on (once per move), for the switcher to select.
    pub fn take_hover(&mut self) -> Option<usize> {
        self.hover.take()
    }

    /// The tile the pointer clicked.
    pub fn take_pick(&mut self) -> Option<usize> {
        self.picked.take()
    }

    /// The window card the pointer is on (once per move).
    pub fn take_window_hover(&mut self) -> Option<usize> {
        self.hover_window.take()
    }

    /// The window card the pointer clicked.
    pub fn take_window_pick(&mut self) -> Option<usize> {
        self.picked_window.take()
    }

    pub fn tick(&mut self, gfx: &Gfx, capture: &Capture, dt: f32) -> Result<bool> {
        let mut moving = false;
        // the panel's presentation changes only after its picture is presented: changed first, the very first frame
        // showed an empty (black) panel
        let mut present = None;
        if self.fading {
            self.shown = (self.shown + dt / FADE.as_secs_f32()).min(1.0);
            self.fading = self.shown < 1.0;
            let ease = self.shown * self.shown * (3.0 - 2.0 * self.shown);
            present = Some(ease);
            self.place_cards();
            moving = self.fading;
        } else if !self.revealed {
            present = Some(1.0); // reduced motion: there at once, but not before it is drawn
        }
        if self.cards_due.is_some_and(|due| Instant::now() >= due) {
            self.load_cards();
            self.stale = true;
        }
        moving |= self.cards_due.is_some();
        if let Some(since) = self.cards_since {
            let t = if self.reduced_motion { 60.0 } else { since.elapsed().as_secs_f32() };
            let still = self.cards.as_mut().is_some_and(|cards| cards.animate(t));
            if !still {
                self.cards_since = None;
            }
            self.place_cards();
            self.stale = true;
            moving |= still;
        }
        if self.stale {
            self.stale = false;
            self.draw(gfx, capture)?;
            self.revealed = true;
        }
        if let Some(ease) = present.filter(|_| self.revealed) {
            let origin = Vector2::new(self.area.right as f32 - self.area.left as f32, self.area.bottom as f32 - self.area.top as f32);
            self.canvas.set_presentation(gfx, 0.95 + 0.05 * ease, Vector2::new(0.0, 0.0), Vector2::new(origin.X / 2.0, origin.Y / 2.0), ease)?;
        }
        Ok(moving)
    }

    /// How far the strip of cards has appeared (its glass leads the cards).
    fn strip_shown(&self) -> f32 {
        match self.cards_since {
            Some(since) if !self.reduced_motion => cards::appearing(since.elapsed().as_secs_f32() + cards::STAGGER, 0),
            _ => 1.0,
        }
    }

    fn draw(&mut self, gfx: &Gfx, capture: &Capture) -> Result<()> {
        let look = look::current();
        self.dark = look.dark;
        let (dpi, l) = (self.dpi, self.layout);
        let (px, py) = self.panel;
        let size = [self.canvas.width as f32, self.canvas.height as f32];
        // The panel carries text, so its glass follows the appearance instead of the backdrop.
        let mut scene = Scene::new(size, dpi, look).with(
            Shape::rounded([px + l.panel_w / 2.0, py + l.panel_h / 2.0], [l.panel_w / 2.0, l.panel_h / 2.0], 38.0 * dpi).frost(0.5).adapt(0.0),
        );
        if let Some(cards) = &self.cards {
            let strip = cards.strip;
            let top = self.margin + l.panel_h + 14.0 * dpi;
            // the strip grows out of the app panel above it
            let shown = self.strip_shown();
            let (half_w, half_h) = (strip.width / 2.0 * (0.92 + 0.08 * shown), strip.height / 2.0 * (0.85 + 0.15 * shown));
            let drop = (1.0 - shown) * 10.0 * dpi;
            scene = scene.with(
                Shape::rounded([size[0] / 2.0, top + strip.height / 2.0 - drop], [half_w, half_h], 26.0 * dpi).frost(0.5).adapt(0.0).opacity(shown),
            );
        }
        self.lens.draw(gfx, capture, &self.canvas, self.area, &scene)?;
        let tone = if self.dark { 1.0 } else { 0.0 };
        let name = self.entries.get(self.selected).map(|entry| entry.name.clone()).unwrap_or_default();
        let caption = gfx.layout(&name, TEXT_FONT, 600, 15.0 * dpi)?;
        let (dark, window, show_windows) = (self.dark, self.window, self.show_windows);
        let (entries, selected, bleed, cards) = (&self.entries, self.selected, self.bleed, &mut self.cards);
        self.canvas.paint(gfx, |dc| unsafe {
            for (index, entry) in entries.iter().enumerate() {
                let (tx, ty) = l.tile_origin(index);
                let (left, top) = (px + tx, py + ty);
                if index == selected {
                    // The selected app sits on a lighter glass plate with a thin rim, as in Tahoe.
                    let plate = D2D1_ROUNDED_RECT {
                        rect: rect(left + 3.0 * dpi, top + 3.0 * dpi, left + l.tile - 3.0 * dpi, top + l.tile - 3.0 * dpi),
                        radiusX: 24.0 * dpi,
                        radiusY: 24.0 * dpi,
                    };
                    dc.FillRoundedRectangle(&plate, gfx.ink(color(tone, tone, tone, if dark { 0.20 } else { 0.11 })));
                    dc.DrawRoundedRectangle(&plate, gfx.ink(color(tone, tone, tone, if dark { 0.30 } else { 0.16 })), 1.0 * dpi, None);
                }
                let side = l.icon;
                let (ix, iy) = (left + (l.tile - side) / 2.0, top + (l.tile - side) / 2.0);
                match &entry.icon {
                    Some(icon) => {
                        let bleed = side * bleed;
                        dc.DrawBitmap(
                            icon,
                            Some(&rect(ix - bleed, iy - bleed, ix + side + bleed, iy + side + bleed)),
                            1.0,
                            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                            None,
                            None,
                        );
                    }
                    None => dc.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT { rect: rect(ix, iy, ix + side, iy + side), radiusX: 14.0 * dpi, radiusY: 14.0 * dpi },
                        gfx.ink(color(tone, tone, tone, 0.2)),
                    ),
                }
                // a small badge with the number of windows, when there are cards to pick from
                if show_windows && entry.windows.len() >= 2 && index != selected {
                    let dot = 3.0 * dpi;
                    let count = entry.windows.len().min(3);
                    let start = left + l.tile / 2.0 - (count as f32 - 1.0) * dot * 1.4;
                    for n in 0..count {
                        let cx = start + n as f32 * dot * 2.8;
                        dc.FillEllipse(
                            &windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE { point: Vector2::new(cx, top + l.tile - 7.0 * dpi), radiusX: dot / 2.0, radiusY: dot / 2.0 },
                            gfx.ink(color(tone, tone, tone, 0.45)),
                        );
                    }
                }
            }
            let (text, extent) = &caption;
            // The name hangs under the selected icon (not the middle of the panel), kept inside the panel.
            let (sx, _) = l.tile_origin(selected);
            let reach = extent.X / 2.0 + l.pad * 0.5;
            let center = (px + sx + l.tile / 2.0).clamp(px + reach.min(l.panel_w / 2.0), px + l.panel_w - reach.min(l.panel_w / 2.0));
            let y = py + l.pad + l.rows as f32 * l.tile + (l.label - extent.Y) / 2.0 - 4.0 * dpi;
            dc.DrawTextLayout(Vector2::new(center - extent.X / 2.0, y), text, gfx.ink(color(tone, tone, tone, 0.95)), D2D1_DRAW_TEXT_OPTIONS_NONE);
            if let Some(cards) = cards {
                cards.paint(gfx, dc, Some(window), dark)?;
            }
            Ok(())
        })?;
        self.canvas.present(0)
    }

    /// Mouse input (the HUD never takes focus): hovering selects, a click picks.
    pub fn message(&mut self, msg: u32, lparam: LPARAM) -> Reply {
        let (wx, wy) = ((lparam.0 & 0xFFFF) as i16 as f32, (lparam.0 >> 16 & 0xFFFF) as i16 as f32);
        let over = self.layout.tile_at(self.entries.len(), wx - self.panel.0, wy - self.panel.1);
        let over_window = self.cards.as_ref().and_then(|cards| cards.at(wx, wy));
        match msg {
            WM_MOUSEACTIVATE => Reply::Done(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                if !self.tracking {
                    self.tracking = true;
                    let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                    let _ = unsafe { TrackMouseEvent(&mut track) };
                }
                self.hover = over.filter(|&index| index != self.selected);
                self.hover_window = over_window.filter(|&index| index != self.window);
                Reply::Done(0)
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                Reply::Done(0)
            }
            WM_LBUTTONUP => {
                self.picked = over;
                self.picked_window = over_window;
                Reply::Done(0)
            }
            _ => Reply::Pass,
        }
    }
}

impl Drop for Hud {
    fn drop(&mut self) {
        self.cards = None; // the pictures go before the window they are drawn on
        let _ = unsafe { DestroyWindow(self.hwnd) };
        let _ = self.reduced_motion;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_and_window_cards_fit_a_short_secondary_display() {
        let screen = RECT { left: -1280, top: -694, right: 0, bottom: 0 };
        let (layout, scale, area) = fit(20, 12, screen, 2.0, 1.25);
        assert!(scale < 2.0);
        assert!(area.left >= screen.left && area.right <= screen.right);
        assert!(area.top >= screen.top && area.bottom <= screen.bottom);
        let strip = cards::strip(12, 1280.0 * 0.9, scale);
        assert!(layout.panel_h + strip.height + 110.0 * scale <= (area.bottom - area.top) as f32);
    }

    #[test]
    fn a_few_apps_sit_in_one_row() {
        let l = layout(5, 3440.0, 1.0);
        assert_eq!((l.cols, l.rows), (5, 1));
        assert_eq!(l.panel_w, 5.0 * l.tile + 2.0 * l.pad);
    }

    #[test]
    fn many_apps_wrap_and_the_panel_stays_inside_the_screen() {
        let l = layout(40, 1920.0, 1.0);
        assert!(l.rows > 1);
        assert!(l.panel_w <= 1920.0 * 0.9, "{}", l.panel_w);
        assert!(l.cols * l.rows >= 40);
    }

    #[test]
    fn a_tiny_screen_still_gets_one_column() {
        assert_eq!(layout(3, 50.0, 1.0).cols, 1);
        assert_eq!(layout(0, 1920.0, 1.0).cols, 1);
    }

    #[test]
    fn points_map_to_tiles_and_back() {
        let l = layout(7, 1000.0, 1.0);
        for index in 0..7 {
            let (x, y) = l.tile_origin(index);
            assert_eq!(l.tile_at(7, x + l.tile / 2.0, y + l.tile / 2.0), Some(index));
        }
        assert_eq!(l.tile_at(7, 1.0, 1.0), None, "the padding is not a tile");
        let (x, y) = l.tile_origin(7);
        assert_eq!(l.tile_at(7, x + 5.0, y + 5.0), None, "an empty cell in the last row");
    }

    #[test]
    fn the_icon_size_setting_scales_the_tiles() {
        assert!(layout(4, 3000.0, 1.5).tile > layout(4, 3000.0, 1.0).tile);
    }

    #[test]
    fn room_is_made_for_the_app_with_the_most_windows_only_when_cards_are_on() {
        assert_eq!(most_windows(&[1, 3, 2, 1], true), 3);
        assert_eq!(most_windows(&[1, 1, 0], true), 0, "single windows need no cards");
        assert_eq!(most_windows(&[5, 4], false), 0, "switched off");
        assert_eq!(most_windows(&[], true), 0);
    }
}
