//! Glass Regions: native glass under a see-through window (the shell's panels).
//!
//! Such a window cannot see the pixels behind it, so it cannot make real glass itself. Instead the
//! page keeps its glass areas transparent and reports their shapes (`Region`s); this module draws
//! the glass in a native window that lies directly *below* that window, covers its client
//! area, and ignores the mouse. It is the same glass as the dock's and the menus', drawn by the
//! same pipeline.
//!
//! That window itself is excluded from desktop capture while it is backed: otherwise the
//! glass would blur the page's own content, which is drawn on top of it. It belongs to another
//! process, which is asked to exclude it (`capture_mode::on_foreign_window`).
//!
//! Everything here runs on the compositor thread. That window is only ever *read*, with
//! calls that send it no messages (`GetClientRect`, `ClientToScreen`, `IsWindowVisible`,
//! `GetWindow`) - asking it for its title or text would block this thread whenever its own thread
//! is busy.

use windows::{
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Gdi::ClientToScreen,
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::{Result, w},
};

use crate::{
    capture_mode::SurfaceGuard,
    engine::{Scene, Shape, Variant},
    gfx::{Canvas, Capture, Gfx, Lens, sift},
    look,
};

/// One piece of glass the page asked for. Coordinates are physical pixels in the client area of
/// that window (CSS pixels times the window's scale factor).
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    /// `[x, y, width, height]`
    pub rect: [f32; 4],
    /// Corner radius in physical pixels.
    pub radius: f32,
    pub variant: Variant,
    /// `None`: the liquid-glass prototype's scattering.
    pub frost: Option<f32>,
    pub adapt: f32,
    pub opacity: f32,
}

impl Region {
    pub fn new(rect: [f32; 4], radius: f32) -> Self {
        Self { rect, radius, variant: Variant::Regular, frost: None, adapt: 1.0, opacity: 1.0 }
    }

    fn shape(&self) -> Shape {
        let [x, y, width, height] = self.rect;
        let mut shape = Shape::rounded([x + width / 2.0, y + height / 2.0], [width / 2.0, height / 2.0], self.radius)
            .variant(self.variant)
            .adapt(self.adapt)
            .opacity(self.opacity);
        shape.frost = self.frost;
        shape
    }
}

/// What the backing found out about its target on the last `follow`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Following {
    /// That window is gone; drop the backing.
    Gone,
    /// Hidden, minimised or empty: nothing to draw.
    Hidden,
    Visible,
}

pub struct GlassBacking {
    pub hwnd: HWND,
    target: HWND,
    canvas: Option<Canvas>,
    lens: Option<Lens>,
    /// Client area of the target in virtual-screen coordinates; the backing covers exactly this.
    pub area: RECT,
    regions: Vec<Region>,
    scale: f32,
    stale: bool,
    /// When this backing last drew: capture changes that arrive right after are its own echo.
    drawn_at: std::time::Instant,
    /// A change inside our own area was reported: compare the pixels behind to see if it is real.
    echo_pending: bool,
    shown: bool,
    /// The window is back on screen; the glass is shown after its next drawing (see `follow`).
    reveal: bool,
    _guard: SurfaceGuard,
}

fn client_area(target: HWND) -> Option<RECT> {
    unsafe {
        let mut size = RECT::default();
        GetClientRect(target, &mut size).ok()?;
        let mut origin = POINT { x: 0, y: 0 };
        if !ClientToScreen(target, &mut origin).as_bool() {
            return None;
        }
        Some(RECT { left: origin.x, top: origin.y, right: origin.x + size.right, bottom: origin.y + size.bottom })
    }
}

fn dimensions(area: RECT) -> (u32, u32) {
    ((area.right - area.left).max(1) as u32, (area.bottom - area.top).max(1) as u32)
}

impl GlassBacking {
    pub fn new(gfx: &Gfx, target: HWND) -> Result<Self> {
        let area = client_area(target).unwrap_or_default();
        let (width, height) = dimensions(area);
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
                macify_winshell::msg::CLASS,
                w!("Tahoe Glass Regions"),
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
            macify_core::zorder::set_under(hwnd, target);
            SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA)?;
            let canvas = gfx.canvas(hwnd, width, height)?;
            let lens = Lens::new(gfx, &canvas)?;
            // The page above is excluded from capture for as long as it is backed.
            let guard = SurfaceGuard::register(target)?;
            guard.exclude_from_backdrop()?;
            Ok(Self {
                hwnd,
                target,
                canvas: Some(canvas),
                lens: Some(lens),
                area,
                regions: Vec::new(),
                scale: 1.0,
                stale: true,
                drawn_at: std::time::Instant::now(),
                echo_pending: false,
                shown: false,
                reveal: false,
                _guard: guard,
            })
        }
    }

    pub fn target(&self) -> HWND {
        self.target
    }

    /// Keep the panel's request across display changes even when its layout is unchanged.
    pub fn regions(&self) -> (f32, &[Region]) {
        (self.scale, &self.regions)
    }

    /// Replace the regions. `scale` is the display scale of that window (it sizes the
    /// bezel, the shadow and the blur, like the dock's DPI).
    pub fn set_regions(&mut self, regions: Vec<Region>, scale: f32) {
        if self.regions != regions || self.scale != scale {
            self.regions = regions;
            self.scale = scale.max(0.25);
            self.stale = true;
        }
    }

    pub fn invalidate(&mut self) {
        self.stale = true;
    }

    pub fn show(&mut self, visible: bool) {
        if visible != self.shown {
            self.shown = visible;
            let _ = unsafe { ShowWindow(self.hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE }) };
            self.stale |= visible;
        }
    }

    /// Keep the backing glued to its window: same place, same size, directly below it.
    pub fn follow(&mut self, gfx: &Gfx) -> Result<Following> {
        unsafe {
            if !IsWindow(Some(self.target)).as_bool() {
                return Ok(Following::Gone);
            }
            if !IsWindowVisible(self.target).as_bool() || IsIconic(self.target).as_bool() {
                self.conceal(gfx);
                return Ok(Following::Hidden);
            }
            let Some(area) = client_area(self.target).filter(|area| area.right > area.left && area.bottom > area.top) else {
                self.conceal(gfx);
                return Ok(Following::Hidden);
            };
            let moved = area != self.area;
            let resized = dimensions(area) != dimensions(self.area);
            if resized {
                // One swap chain per window: let go of the old one before making the new one.
                self.lens = None;
                self.canvas = None;
            }
            let below = GetWindow(self.target, GW_HWNDNEXT).ok() == Some(self.hwnd);
            if moved || resized || !below {
                // `hWndInsertAfter = target` puts the backing right behind that window.
                let (width, height) = dimensions(area);
                SetWindowPos(self.hwnd, Some(self.target), area.left, area.top, width as i32, height as i32, SWP_NOACTIVATE)?;
            }
            if resized {
                let (width, height) = dimensions(area);
                let canvas = gfx.canvas(self.hwnd, width, height)?;
                self.lens = Some(Lens::new(gfx, &canvas)?);
                self.canvas = Some(canvas);
            }
            if moved || resized {
                self.area = area;
                self.stale = true;
                if let Some(lens) = &self.lens {
                    // The captured frame is the same, but it is now another part of it.
                    lens.reload();
                }
            }
            if !self.shown {
                // back on screen: shown by `tick` once a fresh frame is drawn, never with the last one
                self.reveal = true;
                self.stale = true;
            }
        }
        Ok(Following::Visible)
    }

    /// The window went away (hidden, minimized): the glass goes with it and leaves nothing drawn behind, so the
    /// last picture (often from the middle of a fade) does not flash up when the window comes back.
    fn conceal(&mut self, gfx: &Gfx) {
        self.reveal = false;
        if self.shown {
            if let Some(canvas) = &self.canvas {
                canvas.clear(gfx);
                let _ = canvas.present(0);
            }
            self.stale = true;
        }
        self.show(false);
    }

    /// A capture frame arrived: anything that changed behind the glass needs a redraw.
    pub fn frame(&mut self, dirty: &[RECT], own: &[RECT]) {
        let (foreign, echo) = sift(dirty, own, self.area);
        // A change inside our own area is normally the echo of our own drawing. But what lies behind
        // the window can change there too (a video, a clock), and it must show in the glass: so a change
        // that arrives a while after our last frame counts as real. Static scenes stay at rest; a moving
        // one is followed at about 14 frames a second.
        if crate::gfx::live_change(foreign, echo, self.drawn_at) {
            self.stale = true;
        }
        self.echo_pending |= echo;
    }

    pub fn scene(&self) -> Option<Scene> {
        let canvas = self.canvas.as_ref()?;
        let mut scene = Scene::new([canvas.width as f32, canvas.height as f32], self.scale, look::current());
        scene.shapes = self.regions.iter().map(Region::shape).collect();
        Some(scene)
    }

    /// Redraw if something changed. Returns whether it drew.
    pub fn tick(&mut self, gfx: &Gfx, capture: &Capture) -> Result<bool> {
        if self.echo_pending && !self.stale && self.shown
            && let (Some(canvas), Some(lens)) = (self.canvas.as_ref(), self.lens.as_ref())
        {
            // what is really behind the glass, compared with what it was drawn from: a video or a window that
            // changed under the glass shows at once, and our own echo does not cause a redraw
            let whole = RECT { left: 0, top: 0, right: canvas.width as i32, bottom: canvas.height as i32 };
            match lens.changed(gfx, capture, self.area, whole)? {
                Some(differs) => {
                    self.echo_pending = false;
                    self.stale |= differs;
                }
                None => {}
            }
        }
        if !self.stale || !(self.shown || self.reveal) {
            return Ok(false);
        }
        let (Some(canvas), Some(lens), Some(scene)) = (self.canvas.as_ref(), self.lens.as_ref(), self.scene()) else {
            return Ok(false);
        };
        self.stale = false;
        self.drawn_at = std::time::Instant::now();
        lens.draw(gfx, capture, canvas, self.area, &scene)?;
        canvas.present(0)?;
        if std::mem::take(&mut self.reveal) {
            self.show(true);
        }
        Ok(true)
    }
}


impl Drop for GlassBacking {
    fn drop(&mut self) {
        self.lens = None;
        self.canvas = None;
        // the guard, dropped after this, gives the page back to screen capture
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
