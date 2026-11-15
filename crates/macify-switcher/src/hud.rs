//! The switcher's HUD: a glass panel centred on the screen with one tile per app, the selected
//! tile highlighted and its name underneath. A window on the compositor thread, like a menu.

use std::time::Duration;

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

const FADE: Duration = Duration::from_millis(110);

pub struct HudEntry {
    pub icon: Option<ID2D1Bitmap1>,
    pub name: String,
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

pub struct Hud {
    pub hwnd: HWND,
    pub area: RECT,
    canvas: Canvas,
    lens: Lens,
    entries: Vec<HudEntry>,
    selected: usize,
    layout: Layout,
    margin: f32,
    dpi: f32,
    bleed: f32,
    dark: bool,
    stale: bool,
    shown: f32,
    fading: bool,
    reduced_motion: bool,
    tracking: bool,
    hover: Option<usize>,
    picked: Option<usize>,
}

impl Hud {
    /// `icon_scale` is the Settings icon size (1.0 = default); `bleed` is the margin baked into the
    /// dock's icon bitmaps (`macify_dock::tile::BLEED`).
    pub fn new(gfx: &Gfx, entries: Vec<HudEntry>, selected: usize, icon_scale: f32, bleed: f32, reduced_motion: bool) -> Result<Self> {
        unsafe {
            let dpi = macify_winshell::shell::scale();
            let (screen_w, screen_h) = (GetSystemMetrics(SM_CXSCREEN) as f32, GetSystemMetrics(SM_CYSCREEN) as f32);
            let layout = layout(entries.len(), screen_w, dpi * icon_scale);
            let margin = 48.0 * dpi;
            let (width, height) = ((layout.panel_w + 2.0 * margin).ceil(), (layout.panel_h + 2.0 * margin).ceil());
            let left = ((screen_w - width) / 2.0).round() as i32;
            let top = (screen_h * 0.46 - height / 2.0).round() as i32;
            let area = RECT { left, top, right: left + width as i32, bottom: top + height as i32 };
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
            let canvas = gfx.canvas(hwnd, width as u32, height as u32)?;
            let lens = Lens::new(gfx, &canvas)?;
            let origin = Vector2::new(width / 2.0, height / 2.0);
            canvas.set_presentation(gfx, 0.95, Vector2::new(0.0, 0.0), origin, if reduced_motion { 1.0 } else { 0.0 })?;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(Self {
                hwnd,
                area,
                canvas,
                lens,
                selected: selected.min(entries.len().saturating_sub(1)),
                entries,
                layout,
                margin,
                dpi,
                bleed,
                dark: look::current().dark,
                stale: true,
                shown: if reduced_motion { 1.0 } else { 0.0 },
                fading: !reduced_motion,
                reduced_motion,
                tracking: false,
                hover: None,
                picked: None,
            })
        }
    }

    pub fn count(&self) -> usize {
        self.entries.len()
    }

    pub fn set_selected(&mut self, index: usize) {
        if index != self.selected && index < self.entries.len() {
            self.selected = index;
            self.stale = true;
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

    pub fn tick(&mut self, gfx: &Gfx, capture: &Capture, dt: f32) -> Result<bool> {
        let mut moving = false;
        if self.fading {
            self.shown = (self.shown + dt / FADE.as_secs_f32()).min(1.0);
            self.fading = self.shown < 1.0;
            let origin = Vector2::new(self.area.right as f32 - self.area.left as f32, self.area.bottom as f32 - self.area.top as f32);
            let ease = self.shown * self.shown * (3.0 - 2.0 * self.shown);
            self.canvas.set_presentation(gfx, 0.95 + 0.05 * ease, Vector2::new(0.0, 0.0), Vector2::new(origin.X / 2.0, origin.Y / 2.0), ease)?;
            moving = self.fading;
        }
        if self.stale {
            self.stale = false;
            self.draw(gfx, capture)?;
        }
        Ok(moving)
    }

    fn draw(&mut self, gfx: &Gfx, capture: &Capture) -> Result<()> {
        let look = look::current();
        self.dark = look.dark;
        let (dpi, margin, l) = (self.dpi, self.margin, self.layout);
        let size = [self.canvas.width as f32, self.canvas.height as f32];
        // The panel carries text, so its glass follows the appearance instead of the backdrop.
        let scene = Scene::new(size, dpi, look).with(
            Shape::rounded([size[0] / 2.0, size[1] / 2.0], [l.panel_w / 2.0, l.panel_h / 2.0], 38.0 * dpi).frost(0.5).adapt(0.0),
        );
        self.lens.draw(gfx, capture, &self.canvas, self.area, &scene)?;
        let tone = if self.dark { 1.0 } else { 0.0 };
        let name = self.entries.get(self.selected).map(|entry| entry.name.clone()).unwrap_or_default();
        let caption = gfx.layout(&name, TEXT_FONT, 600, 15.0 * dpi)?;
        self.canvas.paint(gfx, |dc| unsafe {
            for (index, entry) in self.entries.iter().enumerate() {
                let (tx, ty) = l.tile_origin(index);
                let (left, top) = (margin + tx, margin + ty);
                if index == self.selected {
                    // The selected app sits on a lighter glass plate with a thin rim, as in Tahoe.
                    let plate = D2D1_ROUNDED_RECT {
                        rect: rect(left + 3.0 * dpi, top + 3.0 * dpi, left + l.tile - 3.0 * dpi, top + l.tile - 3.0 * dpi),
                        radiusX: 24.0 * dpi,
                        radiusY: 24.0 * dpi,
                    };
                    dc.FillRoundedRectangle(&plate, gfx.ink(color(tone, tone, tone, if self.dark { 0.20 } else { 0.11 })));
                    dc.DrawRoundedRectangle(&plate, gfx.ink(color(tone, tone, tone, if self.dark { 0.30 } else { 0.16 })), 1.0 * dpi, None);
                }
                let side = l.icon;
                let (ix, iy) = (left + (l.tile - side) / 2.0, top + (l.tile - side) / 2.0);
                match &entry.icon {
                    Some(icon) => {
                        let bleed = side * self.bleed;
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
            }
            let (text, extent) = &caption;
            // The name hangs under the selected icon (not the middle of the panel), kept inside the panel.
            let (sx, _) = l.tile_origin(self.selected);
            let reach = extent.X / 2.0 + l.pad * 0.5;
            let center = (margin + sx + l.tile / 2.0).clamp(margin + reach.min(l.panel_w / 2.0), margin + l.panel_w - reach.min(l.panel_w / 2.0));
            let y = margin + l.pad + l.rows as f32 * l.tile + (l.label - extent.Y) / 2.0 - 4.0 * dpi;
            dc.DrawTextLayout(Vector2::new(center - extent.X / 2.0, y), text, gfx.ink(color(tone, tone, tone, 0.95)), D2D1_DRAW_TEXT_OPTIONS_NONE);
            Ok(())
        })?;
        self.canvas.present(0)
    }

    /// Mouse input (the HUD never takes focus): hovering selects, a click picks.
    pub fn message(&mut self, msg: u32, lparam: LPARAM) -> Reply {
        let x = (lparam.0 & 0xFFFF) as i16 as f32 - self.margin;
        let y = (lparam.0 >> 16 & 0xFFFF) as i16 as f32 - self.margin;
        let over = self.layout.tile_at(self.entries.len(), x, y);
        match msg {
            WM_MOUSEACTIVATE => Reply::Done(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                if !self.tracking {
                    self.tracking = true;
                    let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                    let _ = unsafe { TrackMouseEvent(&mut track) };
                }
                self.hover = over.filter(|&index| index != self.selected);
                Reply::Done(0)
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                Reply::Done(0)
            }
            WM_LBUTTONUP => {
                self.picked = over;
                Reply::Done(0)
            }
            _ => Reply::Pass,
        }
    }
}

impl Drop for Hud {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
        let _ = self.reduced_motion;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
