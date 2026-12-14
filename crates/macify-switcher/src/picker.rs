//! The Dock's window picker: rest the pointer on an app with two or more windows and, after a moment, a glass
//! frame in the Dock's style rises over its icon with every window as a live picture and its title. Hovering a
//! card highlights it, a click brings that window forward. A window on the compositor thread, like a menu; the
//! compositor decides when it opens and closes (it knows where the pointer is in the Dock).

use std::time::Duration;

use macify_glass::{
    engine::{Scene, Shape},
    gfx::{Canvas, Capture, Gfx, Lens, sift},
    look, monitors,
};
use macify_winshell::shell::Reply;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT},
        Graphics::Direct2D::ID2D1Bitmap1,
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

use crate::cards::{Card, Cards, strip};

const FADE: Duration = Duration::from_millis(150);
/// The timer on the picker's window with which the compositor checks where the pointer is.
pub const PICKER_TIMER: usize = 7;

/// Keep every row on the icon's display, even with many windows on a short, high-DPI display.
/// Returns the effective scale, available strip width and window rectangle in desktop pixels.
fn layout(count: usize, bounds: RECT, anchor: POINT, dpi: f32) -> (f32, f32, RECT) {
    let width = bounds.right - bounds.left;
    let height = anchor.y - bounds.top;
    let mut scale = dpi;
    loop {
        let max_width = (width as f32 * 0.9 - 72.0 * scale).max(1.0);
        let cards = strip(count, max_width, scale);
        // 36 pt shadow on each side and above, 10 pt gap between the frame and the icon.
        let w = (cards.width + 72.0 * scale).ceil() as i32;
        let h = (cards.height + 46.0 * scale).ceil() as i32;
        if (w <= width && h <= height) || scale <= 0.1 {
            let left = (anchor.x - w / 2).clamp(bounds.left, (bounds.right - w).max(bounds.left));
            let top = (anchor.y - h).max(bounds.top);
            return (scale, max_width, RECT { left, top, right: left + w, bottom: top + h });
        }
        scale *= 0.9;
    }
}

pub struct Picker {
    pub hwnd: HWND,
    pub area: RECT,
    /// The Dock item (`apps::key`) the picker belongs to.
    pub app: String,
    canvas: Canvas,
    lens: Lens,
    cards: Cards,
    margin: f32,
    dpi: f32,
    stale: bool,
    shown: f32,
    closing: bool,
    reduced_motion: bool,
    tracking: bool,
    hover: Option<usize>,
    picked: Option<isize>,
}

impl Picker {
    /// A picker for `windows` of `app`, its bottom edge centred over `anchor` (screen pixels, the top of the icon).
    pub fn new(gfx: &Gfx, app: String, windows: &[isize], anchor: POINT, icon: Option<ID2D1Bitmap1>, bleed: f32, reduced_motion: bool) -> Result<Self> {
        unsafe {
            let monitor = monitors::at(anchor);
            let mut bounds = monitor.rect;
            bounds.top = (bounds.top + macify_winshell::shell::taken_top_on(bounds)).max(monitor.work.top);
            let (dpi, room, area) = layout(windows.len(), bounds, anchor, monitor.scale());
            let (width, height) = (area.right - area.left, area.bottom - area.top);
            let margin = 36.0 * dpi;
            let cards: Vec<Card> = windows.iter().map(|&window| Card::of(window)).collect();
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                macify_winshell::msg::CLASS,
                w!("Tahoe Window Picker"),
                WS_POPUP,
                area.left,
                area.top,
                width,
                height,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            macify_core::zorder::set_layer(hwnd, macify_core::zorder::Layer::Switcher);
            let cards = Cards::new(hwnd, cards, room, dpi, dpi, icon, bleed);
            let canvas = gfx.canvas(hwnd, width as u32, height as u32)?;
            let lens = Lens::new(gfx, &canvas)?;
            let mut picker = Self {
                hwnd,
                area,
                app,
                canvas,
                lens,
                cards,
                margin,
                dpi,
                stale: true,
                shown: if reduced_motion { 1.0 } else { 0.0 },
                closing: false,
                reduced_motion,
                tracking: false,
                hover: None,
                picked: None,
            };
            picker.present(gfx)?;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetTimer(Some(hwnd), PICKER_TIMER, 50, None);
            Ok(picker)
        }
    }

    /// The pointer is on the picker (screen pixels).
    pub fn contains(&self, at: POINT) -> bool {
        // the transparent margin does not count, except the strip under the frame: the way down to the icon
        let inset = (self.margin - 6.0 * self.dpi) as i32;
        at.x >= self.area.left + inset && at.x < self.area.right - inset && at.y >= self.area.top + inset && at.y < self.area.bottom
    }

    pub fn is_closing(&self) -> bool {
        self.closing
    }

    /// Fade out; `finished` says when it can be dropped.
    pub fn dismiss(&mut self) {
        if !self.closing {
            self.closing = true;
            let _ = unsafe { KillTimer(Some(self.hwnd), PICKER_TIMER) };
            if self.reduced_motion {
                self.shown = 0.0;
            }
        }
    }

    pub fn finished(&self) -> bool {
        self.closing && self.shown <= 0.0
    }

    /// The window the user clicked.
    pub fn take_pick(&mut self) -> Option<isize> {
        self.picked.take()
    }

    pub fn invalidate(&mut self) {
        self.stale = true;
    }

    /// A capture frame arrived: anything that changed behind the glass needs a redraw.
    pub fn frame(&mut self, dirty: &[RECT], own: &[RECT]) {
        if let (true, _) | (_, true) = sift(dirty, own, self.area) {
            self.stale = true;
        }
    }

    /// Opacity, a short rise, and the pictures following both.
    fn present(&mut self, gfx: &Gfx) -> Result<()> {
        let ease = self.shown * self.shown * (3.0 - 2.0 * self.shown);
        let rise = (1.0 - ease) * 6.0 * self.dpi;
        let size = Vector2::new(self.canvas.width as f32, self.canvas.height as f32);
        self.canvas.set_presentation(gfx, 1.0, Vector2::new(0.0, rise), Vector2::new(size.X / 2.0, size.Y), ease)?;
        self.cards.place((self.margin, self.margin + rise), ease);
        Ok(())
    }

    pub fn tick(&mut self, gfx: &Gfx, capture: &Capture, dt: f32) -> Result<bool> {
        let target = if self.closing { 0.0 } else { 1.0 };
        let mut moving = false;
        if self.shown != target {
            let step = dt / FADE.as_secs_f32();
            self.shown = if self.closing { (self.shown - step).max(0.0) } else { (self.shown + step).min(1.0) };
            self.present(gfx)?;
            moving = self.shown != target;
        }
        if self.stale && !self.finished() {
            self.stale = false;
            self.draw(gfx, capture)?;
        }
        Ok(moving)
    }

    fn draw(&mut self, gfx: &Gfx, capture: &Capture) -> Result<()> {
        let look = look::current();
        let dark = look.dark;
        let (dpi, margin) = (self.dpi, self.margin);
        let size = [self.canvas.width as f32, self.canvas.height as f32];
        let strip = self.cards.strip;
        // the Dock's own glass, with its corner radius
        let scene = Scene::new(size, dpi, look).with(
            Shape::rounded([size[0] / 2.0, margin + strip.height / 2.0], [strip.width / 2.0, strip.height / 2.0], 22.0 * dpi).frost(0.45).adapt(0.0),
        );
        self.lens.draw(gfx, capture, &self.canvas, self.area, &scene)?;
        let hover = self.hover;
        let cards = &mut self.cards;
        self.canvas.paint(gfx, |dc| cards.paint(gfx, dc, hover, dark))?;
        self.canvas.present(0)
    }

    /// Mouse input (it never takes the focus): hovering highlights a card, a click picks its window.
    pub fn message(&mut self, msg: u32, lparam: LPARAM) -> Reply {
        let (x, y) = ((lparam.0 & 0xFFFF) as i16 as f32, (lparam.0 >> 16 & 0xFFFF) as i16 as f32);
        match msg {
            WM_MOUSEACTIVATE => Reply::Done(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                if !self.tracking {
                    self.tracking = true;
                    let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                    let _ = unsafe { TrackMouseEvent(&mut track) };
                }
                let over = self.cards.at(x, y);
                if over != self.hover {
                    self.hover = over;
                    self.stale = true;
                }
                Reply::Done(0)
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                if self.hover.take().is_some() {
                    self.stale = true;
                }
                Reply::Done(0)
            }
            WM_LBUTTONUP => {
                self.picked = self.cards.at(x, y).and_then(|index| self.cards.window(index));
                Reply::Done(0)
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_RBUTTONUP => Reply::Done(0),
            _ => Reply::Pass,
        }
    }
}

impl Drop for Picker {
    fn drop(&mut self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), PICKER_TIMER) };
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

#[cfg(test)]
mod tests {
    use super::{POINT, RECT, layout};

    #[test]
    fn picker_is_clamped_to_the_icons_display_on_either_side() {
        let screen = RECT { left: -1920, top: -1040, right: 0, bottom: 0 };
        for x in [-1919, -960, -1] {
            let (scale, _, area) = layout(2, screen, POINT { x, y: -156 }, 1.5);
            assert_eq!(scale, 1.5);
            assert_eq!(area.bottom, -156);
            assert!(area.left >= screen.left && area.right <= screen.right);
            assert!(area.top >= screen.top);
        }
    }

    #[test]
    fn many_windows_fit_above_a_magnified_icon_on_a_short_display() {
        let screen = RECT { left: 1080, top: 52, right: 2360, bottom: 768 };
        let (scale, _, area) = layout(30, screen, POINT { x: 1720, y: 526 }, 2.0);
        assert!(scale < 2.0);
        assert_eq!(area.bottom, 526);
        assert!(area.top >= screen.top);
        assert!(area.left >= screen.left && area.right <= screen.right);
    }
}
