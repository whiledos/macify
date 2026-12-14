//! The volume overlay of macOS 27: a wide glass capsule under the menu bar with a speaker on the left and a
//! slider of small segments, shown while the volume changes (keys, another app) and gone a moment later.
//! It runs on the compositor thread like a banner and never takes the focus or the pointer.

use macify_glass::{
    engine::{Scene, Shape},
    gfx::{Canvas, Capture, Gfx, ICON_FONT, Lens, color, rect, sift},
    look,
};
use macify_winshell::shell::Reply;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, RECT},
        Graphics::Direct2D::{D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ROUNDED_RECT},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::{Result, w},
};
use windows_numerics::Vector2;

/// Size of the capsule in points; the window is larger by `MARGIN` on every side for the glass's shadow.
const WIDTH: f32 = 340.0;
const HEIGHT: f32 = 62.0;
const MARGIN: f32 = 28.0;
/// The slider: this many segments, each `SEG_W` wide and `SEG_H` high, `SEG_GAP` apart.
const SEGMENTS: usize = 16;
const SEG_W: f32 = 10.0;
const SEG_H: f32 = 5.0;
const SEG_GAP: f32 = 4.6;
/// How long the overlay stays after the last change, in seconds.
pub const HOLD: f32 = 1.8;

pub struct VolumeHud {
    pub hwnd: HWND,
    pub area: RECT,
    canvas: Canvas,
    lens: Lens,
    glyphs: Vec<(windows::Win32::Graphics::DirectWrite::IDWriteTextLayout, Vector2)>,
    dpi: f32,
    /// The real volume, and what is drawn of it (eased, so the segments fill smoothly).
    level: f32,
    shown: f32,
    muted: bool,
    /// How visible it is (0..1, eased) and how long it has been since the last change.
    alpha: f32,
    quiet: f32,
    stale: bool,
}

impl VolumeHud {
    pub fn new(gfx: &Gfx, level: f32, muted: bool) -> Result<Self> {
        unsafe {
            let monitor = macify_glass::monitors::active();
            let dpi = monitor.scale();
            let screen_w = monitor.width() as f32;
            let margin = MARGIN * dpi;
            let (win_w, win_h) = (((WIDTH + 2.0 * MARGIN) * dpi).ceil() as i32, ((HEIGHT + 2.0 * MARGIN) * dpi).ceil() as i32);
            let x = monitor.rect.left + ((screen_w - win_w as f32) / 2.0).round() as i32;
            let y = monitor.rect.top + (44.0 * dpi - margin).round() as i32;
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                macify_winshell::msg::CLASS,
                w!("Tahoe Volume"),
                WS_POPUP,
                x,
                y,
                win_w,
                win_h,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            macify_core::zorder::set_layer(hwnd, macify_core::zorder::Layer::Notice);
            // its own pixels stay out of the capture the glass is made from
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            let canvas = gfx.canvas(hwnd, win_w as u32, win_h as u32)?;
            let lens = Lens::new(gfx, &canvas)?;
            // speaker: off, low, medium, high, muted
            let mut glyphs = Vec::new();
            for code in [0xE992u32, 0xE993, 0xE994, 0xE995, 0xE74F] {
                glyphs.push(gfx.layout(&char::from_u32(code).unwrap().to_string(), ICON_FONT, 400, 24.0 * dpi)?);
            }
            canvas.set_presentation(gfx, 0.9, Vector2::new(0.0, 0.0), Vector2::new(win_w as f32 / 2.0, margin), 0.0)?;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let level = level.clamp(0.0, 1.0);
            Ok(Self {
                hwnd,
                area: RECT { left: x, top: y, right: x + win_w, bottom: y + win_h },
                canvas,
                lens,
                glyphs,
                dpi,
                level,
                shown: level,
                muted,
                alpha: 0.0,
                quiet: 0.0,
                stale: true,
            })
        }
    }

    /// The volume changed: show the new value and keep the overlay up a little longer.
    pub fn update(&mut self, level: f32, muted: bool) {
        self.level = level.clamp(0.0, 1.0);
        self.muted = muted;
        self.quiet = 0.0;
        self.stale = true;
    }

    pub fn finished(&self) -> bool {
        self.quiet >= HOLD && self.alpha < 0.01
    }

    pub fn invalidate(&mut self) {
        self.stale = true;
    }

    pub fn frame(&mut self, dirty: &[RECT], own: &[RECT]) {
        // short-lived surfaces: any change behind them, even one wholly inside their own area, is redrawn at
        // once (comparing pixels is not worth it for a few seconds), so the glass follows the desktop live
        if let (true, _) | (_, true) = sift(dirty, own, self.area) {
            self.stale = true;
        }
    }

    /// Advance by `dt` seconds. Returns whether it is still moving.
    pub fn tick(&mut self, gfx: &Gfx, capture: &Capture, dt: f32) -> Result<bool> {
        let dt = dt.clamp(0.0, 0.1);
        self.quiet += dt;
        let want = if self.quiet < HOLD { 1.0 } else { 0.0 };
        let rate = if want > self.alpha { 16.0 } else { 9.0 };
        self.alpha += (want - self.alpha) * (1.0 - (-dt * rate).exp());
        if (want - self.alpha).abs() < 0.004 {
            self.alpha = want;
        }
        let target = if self.muted { 0.0 } else { self.level };
        let diff = target - self.shown;
        if diff.abs() > 0.002 {
            self.shown += diff * (1.0 - (-dt * 20.0).exp());
            self.stale = true;
        } else if diff != 0.0 {
            self.shown = target;
            self.stale = true;
        }
        // it grows out of the bar a little and fades; leaving it sinks back
        let eased = 1.0 - (1.0 - self.alpha).powi(3);
        let margin = MARGIN * self.dpi;
        let centre = Vector2::new((self.area.right - self.area.left) as f32 / 2.0, margin);
        self.canvas.set_presentation(gfx, 0.92 + 0.08 * eased, Vector2::new(0.0, (eased - 1.0) * 8.0 * self.dpi), centre, self.alpha.min(1.0))?;
        if self.stale {
            self.stale = false;
            self.draw(gfx, capture)?;
        }
        Ok(self.quiet < HOLD || self.alpha > 0.0 || (target - self.shown).abs() > 0.0)
    }

    fn draw(&mut self, gfx: &Gfx, capture: &Capture) -> Result<()> {
        let look = look::current();
        let (dpi, margin) = (self.dpi, MARGIN * self.dpi);
        let size = [self.canvas.width as f32, self.canvas.height as f32];
        let (card_w, card_h) = (WIDTH * dpi, HEIGHT * dpi);
        let scene = Scene::new(size, dpi, look).with(
            Shape::rounded([size[0] / 2.0, size[1] / 2.0], [card_w / 2.0, card_h / 2.0], card_h / 2.0).frost(0.5).adapt(0.0),
        );
        self.lens.draw(gfx, capture, &self.canvas, self.area, &scene)?;
        let tone = if look.dark { 1.0 } else { 0.08 };
        let filled = self.shown.clamp(0.0, 1.0);
        let icon = if self.muted { 4 } else if filled < 0.01 { 0 } else if filled < 0.34 { 1 } else if filled < 0.67 { 2 } else { 3 };
        self.canvas.paint(gfx, |dc| unsafe {
            let glyph = &self.glyphs[icon];
            let cy = margin + card_h / 2.0;
            dc.DrawTextLayout(
                Vector2::new(margin + 30.0 * dpi - glyph.1.X / 2.0, cy - glyph.1.Y / 2.0),
                &glyph.0,
                gfx.ink(color(tone, tone, tone, 0.95)),
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
            let track = SEGMENTS as f32 * SEG_W + (SEGMENTS - 1) as f32 * SEG_GAP;
            let start = margin + card_w - 30.0 * dpi - track * dpi;
            for index in 0..SEGMENTS {
                let x = start + index as f32 * (SEG_W + SEG_GAP) * dpi;
                // each segment fills on its own, so the edge of the fill glides instead of stepping
                let part = (filled * SEGMENTS as f32 - index as f32).clamp(0.0, 1.0);
                let bar = D2D1_ROUNDED_RECT {
                    rect: rect(x, cy - SEG_H * dpi / 2.0, x + SEG_W * dpi, cy + SEG_H * dpi / 2.0),
                    radiusX: SEG_H * dpi / 2.0,
                    radiusY: SEG_H * dpi / 2.0,
                };
                dc.FillRoundedRectangle(&bar, gfx.ink(color(tone, tone, tone, 0.22)));
                if part > 0.0 {
                    dc.FillRoundedRectangle(&bar, gfx.ink(color(tone, tone, tone, 0.22 + 0.73 * part)));
                }
            }
            Ok(())
        })?;
        self.canvas.present(0)
    }

    /// A pure overlay: it never takes the pointer or the focus.
    pub fn message(&mut self, msg: u32, _lparam: LPARAM) -> Reply {
        match msg {
            WM_NCHITTEST => Reply::Done(HTTRANSPARENT as isize),
            WM_MOUSEACTIVATE => Reply::Done(MA_NOACTIVATE as isize),
            _ => Reply::Pass,
        }
    }
}

impl Drop for VolumeHud {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}
