//! One banner window: a glass card (the same glass the dock and menus use) with the app's icon, a bold
//! title, a body of up to two lines and "now" at the top right. It runs on the compositor thread.

use std::time::Instant;

use macify_glass::{
    engine::{Scene, Shape},
    gfx::{Canvas, Capture, Gfx, Lens, TEXT_FONT, color, rect, sift},
    look,
};
use macify_winshell::{apps::Pixels, shell::Reply};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, RECT},
        Graphics::{
            Direct2D::{D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, ID2D1Bitmap1},
            DirectWrite::{DWRITE_TEXT_METRICS, IDWriteTextLayout},
        },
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

use crate::{
    Note,
    motion::{self, Phase},
};

/// Size of the card in points; the window is larger by `MARGIN` on every side for the glass's shadow.
/// Measurements are those of the "Notification" component of Apple's macOS 26 UI Kit: a 344 pt card with a
/// 20 pt corner radius, 12 pt above and below, 10 pt left and 14 pt right, a 32 pt icon in a 40 pt box and 8 pt
/// between the icon and the text; banners are 16 pt apart and 16 pt from the screen's edge.
const WIDTH: f32 = 344.0;
const PAD_LEFT: f32 = 10.0;
const PAD_RIGHT: f32 = 14.0;
const PAD_Y: f32 = 12.0;
const ICON: f32 = 32.0;
const ICON_BOX: f32 = 40.0;
const SPACING: f32 = 8.0;
const RADIUS: f32 = 20.0;
const MARGIN: f32 = 28.0;
pub const GAP: f32 = 16.0;

pub struct Banner {
    pub hwnd: HWND,
    pub area: RECT,
    pub screen: RECT,
    canvas: Canvas,
    lens: Lens,
    icon: Option<ID2D1Bitmap1>,
    title: IDWriteTextLayout,
    body: IDWriteTextLayout,
    stamp: (IDWriteTextLayout, Vector2),
    dpi: f32,
    /// Card size in physical pixels.
    pub card: (f32, f32),
    /// Where the card's top edge is now and where it is heading (window coordinates, pixels).
    y: f32,
    x: i32,
    phase: Phase,
    /// Seconds in the current phase.
    t: f32,
    hover: bool,
    tracking: bool,
    stale: bool,
    born: Instant,
}

fn wrapped(gfx: &Gfx, text: &str, weight: i32, size: f32, width: f32, max_lines: u32) -> Result<(IDWriteTextLayout, f32)> {
    let (layout, _) = gfx.layout(text, TEXT_FONT, weight, size)?;
    unsafe {
        layout.SetMaxWidth(width)?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        layout.GetMetrics(&mut metrics)?;
        let lines = metrics.lineCount.max(1);
        let line = metrics.height / lines as f32;
        let height = line * lines.min(max_lines) as f32;
        layout.SetMaxHeight(height)?;
        Ok((layout, height))
    }
}

impl Banner {
    pub fn new(gfx: &Gfx, note: &Note, icon: Option<&Pixels>, top: f32, monitor: macify_glass::monitors::Monitor) -> Result<Self> {
        unsafe {
            let dpi = monitor.scale();
            let right = monitor.rect.right as f32;
            let margin = MARGIN * dpi;
            let width = WIDTH * dpi;
            let text_w = width - (PAD_LEFT + ICON_BOX + SPACING + PAD_RIGHT) * dpi;
            let (title, title_h) = wrapped(gfx, &note.title, 700, 13.0 * dpi, text_w - 36.0 * dpi, 1)?;
            let (body, body_h) = wrapped(gfx, &note.body, 400, 13.0 * dpi, text_w, 2)?;
            let stamp = gfx.layout("now", TEXT_FONT, 400, 11.0 * dpi)?;
            let text_h = title_h + if note.body.is_empty() { 0.0 } else { body_h };
            let height = (2.0 * PAD_Y * dpi + text_h).max(56.0 * dpi);

            let (win_w, win_h) = ((width + 2.0 * margin).ceil() as i32, (height + 2.0 * margin).ceil() as i32);
            let x = (right - width - 16.0 * dpi - margin).round() as i32;
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                macify_winshell::msg::CLASS,
                w!("Tahoe Notification"),
                WS_POPUP,
                x,
                top as i32,
                win_w,
                win_h,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            macify_core::zorder::set_layer(hwnd, macify_core::zorder::Layer::Notice);
            let canvas = gfx.canvas(hwnd, win_w as u32, win_h as u32)?;
            let lens = Lens::new(gfx, &canvas)?;
            let icon = match icon {
                Some(pixels) => Some(gfx.bitmap(pixels.width, pixels.height, &pixels.data)?),
                None => None,
            };
            // Start off to the right, invisible; `tick` brings it in.
            canvas.set_presentation(gfx, 1.0, Vector2::new(win_w as f32, 0.0), Vector2::new(0.0, 0.0), 0.0)?;
            let y = top - margin;
            let _ = SetWindowPos(hwnd, None, x, y.round() as i32, win_w, win_h, SWP_NOACTIVATE | SWP_NOZORDER);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(Self {
                hwnd,
                screen: monitor.rect,
                area: RECT { left: x, top: y as i32, right: x + win_w, bottom: y as i32 + win_h },
                canvas,
                lens,
                icon,
                title,
                body,
                stamp,
                dpi,
                card: (width, height),
                y,
                x,
                phase: Phase::In,
                t: 0.0,
                hover: false,
                tracking: false,
                stale: true,
                born: Instant::now(),
            })
        }
    }

    pub fn finished(&self) -> bool {
        self.phase == Phase::Gone
    }

    pub fn leaving(&self) -> bool {
        matches!(self.phase, Phase::Out | Phase::Gone)
    }

    /// Slide out now (the pointer clicked, or something asked for it).
    pub fn dismiss(&mut self) {
        if !self.leaving() {
            self.phase = Phase::Out;
            self.t = 0.0;
        }
    }

    pub fn invalidate(&mut self) {
        self.stale = true;
    }

    /// Height of the card plus the gap to the next one, in pixels.
    pub fn slot(&self) -> f32 {
        self.card.1 + GAP * self.dpi
    }

    pub fn frame(&mut self, dirty: &[RECT], own: &[RECT]) {
        // short-lived surfaces: any change behind them, even one wholly inside their own area, is redrawn at
        // once (comparing pixels is not worth it for a few seconds), so the glass follows the desktop live
        if let (true, _) | (_, true) = sift(dirty, own, self.area) {
            self.stale = true;
        }
    }

    /// Advance the animation by `dt` seconds; `top` is where the card's top edge belongs (screen pixels).
    /// Returns whether it is still moving.
    pub fn tick(&mut self, gfx: &Gfx, capture: &Capture, dt: f32, top: f32) -> Result<bool> {
        let margin = MARGIN * self.dpi;
        let mut moving = false;
        self.t += if self.hover && self.phase == Phase::Shown { 0.0 } else { dt };
        match self.phase {
            Phase::In if self.t >= motion::SLIDE_IN => {
                self.phase = Phase::Shown;
                self.t = 0.0;
            }
            Phase::Shown if self.t >= motion::STAY => {
                self.phase = Phase::Out;
                self.t = 0.0;
            }
            Phase::Out if self.t >= motion::SLIDE_OUT => {
                self.phase = Phase::Gone;
                return Ok(false);
            }
            _ => {}
        }
        // The stack closes up smoothly when a banner above leaves.
        let want = top - margin;
        if (want - self.y).abs() > 0.4 {
            self.y += (want - self.y) * (1.0 - (-dt * 14.0).exp());
            unsafe {
                let _ = SetWindowPos(self.hwnd, None, self.x, self.y.round() as i32, 0, 0, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE);
            }
            let size = (self.area.right - self.area.left, self.area.bottom - self.area.top);
            self.stale = true;
            self.area = RECT { left: self.x, top: self.y.round() as i32, right: self.x + size.0, bottom: self.y.round() as i32 + size.1 };
            moving = true;
        }
        let (travel, opacity) = motion::frame(self.phase, self.t);
        let distance = (self.area.right - self.area.left) as f32;
        self.canvas.set_presentation(gfx, 1.0, Vector2::new(travel * distance, 0.0), Vector2::new(0.0, 0.0), opacity)?;
        moving |= matches!(self.phase, Phase::In | Phase::Out);
        if self.stale && self.phase != Phase::Gone {
            self.stale = false;
            self.draw(gfx, capture)?;
        }
        Ok(moving || self.phase == Phase::Shown && !self.hover)
    }

    fn draw(&mut self, gfx: &Gfx, capture: &Capture) -> Result<()> {
        let look = look::current();
        let (dpi, margin) = (self.dpi, MARGIN * self.dpi);
        let size = [self.canvas.width as f32, self.canvas.height as f32];
        let (card_w, card_h) = self.card;
        let scene = Scene::new(size, dpi, look).with(
            Shape::rounded([size[0] / 2.0, size[1] / 2.0], [card_w / 2.0, card_h / 2.0], RADIUS * dpi).frost(0.55).adapt(0.0),
        );
        self.lens.draw(gfx, capture, &self.canvas, self.area, &scene)?;
        let tone = if look.dark { 1.0 } else { 0.1 };
        let icon_side = ICON * dpi;
        // the icon sits in a 40 pt box, centred vertically; the text starts 8 pt after the box
        let text_x = margin + (PAD_LEFT + ICON_BOX + SPACING) * dpi;
        self.canvas.paint(gfx, |dc| unsafe {
            let top = margin + PAD_Y * dpi;
            if let Some(icon) = &self.icon {
                let (left, up) = (margin + (PAD_LEFT + (ICON_BOX - ICON) / 2.0) * dpi, margin + (card_h - icon_side) / 2.0);
                dc.DrawBitmap(icon, Some(&rect(left, up, left + icon_side, up + icon_side)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            }
            let mut metrics = DWRITE_TEXT_METRICS::default();
            self.title.GetMetrics(&mut metrics)?;
            dc.DrawTextLayout(Vector2::new(text_x, top), &self.title, gfx.ink(color(tone, tone, tone, 0.95)), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            dc.DrawTextLayout(Vector2::new(text_x, top + metrics.height), &self.body, gfx.ink(color(tone, tone, tone, 0.88)), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            let (stamp, extent) = &self.stamp;
            dc.DrawTextLayout(
                Vector2::new(margin + card_w - PAD_RIGHT * dpi - extent.X, top + 1.0 * dpi),
                stamp,
                gfx.ink(color(tone, tone, tone, 0.42)),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
            Ok(())
        })?;
        self.canvas.present(0)
    }

    /// Mouse input (a banner never takes focus): hovering holds it on screen, a click dismisses it.
    pub fn message(&mut self, msg: u32, _lparam: LPARAM) -> Reply {
        match msg {
            WM_MOUSEACTIVATE => Reply::Done(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                if !self.tracking {
                    self.tracking = true;
                    let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                    let _ = unsafe { TrackMouseEvent(&mut track) };
                }
                self.hover = true;
                Reply::Done(0)
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                self.hover = false;
                Reply::Done(0)
            }
            WM_LBUTTONUP => {
                self.dismiss();
                Reply::Done(0)
            }
            _ => Reply::Pass,
        }
    }

    /// How long this banner has existed (for stacking order and tests of the queue).
    pub fn age(&self) -> f32 {
        self.born.elapsed().as_secs_f32()
    }
}

impl Drop for Banner {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}
