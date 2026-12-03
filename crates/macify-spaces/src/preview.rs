//! The glass shown over the zone a dragged window would snap to.

use std::time::Duration;

use macify_glass::{
    engine::{Scene, Shape},
    gfx::{Canvas, Capture, Gfx, Lens, sift},
    look,
};
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::{Result, w},
};
use windows_numerics::Vector2;

use crate::geometry::Rect;

const FADE: Duration = Duration::from_millis(110);

pub struct Preview {
    pub hwnd: HWND,
    pub area: RECT,
    pub zone: Rect,
    canvas: Canvas,
    lens: Lens,
    dpi: f32,
    stale: bool,
    shown: f32,
}

impl Preview {
    pub fn new(gfx: &Gfx, zone: Rect, dpi: f32) -> Result<Self> {
        let area = RECT { left: zone.left, top: zone.top, right: zone.right, bottom: zone.bottom };
        let (width, height) = (zone.width().max(1), zone.height().max(1));
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
                macify_winshell::msg::CLASS,
                w!("Tahoe Tile Preview"),
                WS_POPUP,
                zone.left,
                zone.top,
                width,
                height,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            macify_core::zorder::set_unordered(hwnd);
            SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA)?;
            let canvas = gfx.canvas(hwnd, width as u32, height as u32)?;
            let lens = Lens::new(gfx, &canvas)?;
            canvas.set_presentation(gfx, 1.0, Vector2::new(0.0, 0.0), Vector2::new(0.0, 0.0), 0.0)?;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(Self { hwnd, area, zone, canvas, lens, dpi, stale: true, shown: 0.0 })
        }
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

    pub fn tick(&mut self, gfx: &Gfx, capture: &Capture, dt: f32) -> Result<bool> {
        let mut moving = false;
        if self.shown < 1.0 {
            self.shown = (self.shown + dt / FADE.as_secs_f32()).min(1.0);
            self.canvas.set_presentation(gfx, 1.0, Vector2::new(0.0, 0.0), Vector2::new(0.0, 0.0), self.shown)?;
            moving = self.shown < 1.0;
        }
        if self.stale {
            self.stale = false;
            let size = [self.canvas.width as f32, self.canvas.height as f32];
            let inset = 2.0 * self.dpi;
            let scene = Scene::new(size, self.dpi, look::current()).with(Shape::rounded(
                [size[0] / 2.0, size[1] / 2.0],
                [size[0] / 2.0 - inset, size[1] / 2.0 - inset],
                14.0 * self.dpi,
            ));
            self.lens.draw(gfx, capture, &self.canvas, self.area, &scene)?;
            self.canvas.present(0)?;
        }
        Ok(moving)
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}
