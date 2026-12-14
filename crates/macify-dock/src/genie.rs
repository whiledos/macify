use std::{
    collections::HashMap,
    sync::atomic::{AtomicI64, AtomicIsize, Ordering},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::{
            Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            Direct3D11::{
                D3D11_BIND_CONSTANT_BUFFER, D3D11_BUFFER_DESC, D3D11_CULL_NONE, D3D11_FILL_SOLID,
                D3D11_RASTERIZER_DESC, D3D11_VIEWPORT, ID3D11Buffer, ID3D11PixelShader,
                ID3D11RasterizerState, ID3D11ShaderResourceView, ID3D11VertexShader,
            },
            Dwm::{
                DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION,
                DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE, DWMWA_EXTENDED_FRAME_BOUNDS, DwmFlush,
                DwmGetWindowAttribute, DwmQueryThumbnailSourceSize, DwmRegisterThumbnail,
                DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
            },
            Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow},
        },
        System::{
            LibraryLoader::GetModuleHandleW,
            Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
        },
        UI::{
            Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
            WindowsAndMessaging::*,
        },
    },
    core::{Result, w},
};

use crate::dock::Dock;
use macify_core::{
    rollback::{self, Undo},
    settings,
};
use macify_glass::{
    capture_mode,
    gfx::{Canvas, Capture, Gfx},
    monitors,
};
use macify_winshell::apps;

pub const WM_FLIGHT: u32 = WM_APP + 30;
const CELLS: u32 = 24 * 72 * 6;
const KEPT: usize = 4;
const TRACKED: usize = 64;
const PATIENCE: Duration = Duration::from_millis(250);

static OVERLAY: AtomicIsize = AtomicIsize::new(0);
/// The last window that began to minimize and when (the `clock` of the moment it happened), from the event hook.
static MINIMIZED: AtomicIsize = AtomicIsize::new(0);
static MINIMIZED_AT: AtomicI64 = AtomicI64::new(0);
/// A captured frame this much older than a minimize surely still shows the window (100 ns units: 20 ms).
const BEFORE: i64 = 200_000;

enum Stage {
    Sampling,
    Covering(u32),
    Flying,
    Settling(u32),
}

struct Flight {
    window: HWND,
    source: RECT,
    target: RECT,
    thumbnail: Option<isize>,
    image: Option<ID3D11ShaderResourceView>,
    armed: i64,
    began: Instant,
    stage: Stage,
    opening: bool,
    hide: bool,
    radius: f32,
}

pub struct Genie {
    pub hwnd: HWND,
    screen: RECT,
    canvas: Canvas,
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    constants: ID3D11Buffer,
    solid: ID3D11RasterizerState,
    flight: Option<Flight>,
    kept: Vec<(isize, ID3D11ShaderResourceView, RECT, f32)>,
    rects: HashMap<isize, RECT>,
    hook: HWINEVENTHOOK,
    /// Windows' own animation setting as it was before Macify, and whether it is switched off now.
    animation: ANIMATIONINFO,
    still: bool,
}

unsafe extern "system" fn relay(_: HWINEVENTHOOK, event: u32, hwnd: HWND, object: i32, child: i32, _: u32, time: u32) {
    let wanted = matches!(
        event,
        EVENT_SYSTEM_FOREGROUND | EVENT_SYSTEM_MOVESIZEEND | EVENT_SYSTEM_MINIMIZESTART | EVENT_SYSTEM_MINIMIZEEND
    );
    if wanted && object == OBJID_WINDOW.0 && child == 0 {
        if event == EVENT_SYSTEM_MINIMIZESTART {
            // when it happened, in the capture's clock: how long ago the event was raised, taken off now
            let ago = unsafe { windows::Win32::System::SystemInformation::GetTickCount() }.wrapping_sub(time).min(2_000) as i64;
            MINIMIZED.store(hwnd.0 as isize, Ordering::Relaxed);
            MINIMIZED_AT.store(clock() - ago * 10_000, Ordering::Relaxed);
        }
        let overlay = HWND(OVERLAY.load(Ordering::Relaxed) as _);
        let _ = unsafe { PostMessageW(Some(overlay), WM_FLIGHT, WPARAM(hwnd.0 as usize), LPARAM(event as isize)) };
    }
}

fn clock() -> i64 {
    let (mut ticks, mut rate) = (0, 0);
    unsafe {
        let _ = QueryPerformanceCounter(&mut ticks);
        let _ = QueryPerformanceFrequency(&mut rate);
    }
    (ticks as i128 * 10_000_000 / rate.max(1) as i128) as i64
}

/// Say in the log why a minimize had no animation (at most once a minute per reason), so a missing animation
/// can be traced.
fn skipped(reason: &'static str) {
    thread_local!(static SAID: std::cell::RefCell<HashMap<&'static str, Instant>> = std::cell::RefCell::new(HashMap::new()));
    SAID.with_borrow_mut(|said| {
        if said.get(reason).is_none_or(|when| when.elapsed() > Duration::from_secs(60)) {
            said.insert(reason, Instant::now());
            macify_core::log::info(format!("minimize animation skipped: {reason}"));
        }
    });
}

fn enabled() -> bool {
    let preferences = settings::dock();
    preferences.window_effects && !preferences.reduced_motion && !capture_mode::is_active()
}

fn bounds(window: HWND) -> Option<RECT> {
    let mut frame = RECT::default();
    unsafe {
        DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, &mut frame as *mut _ as _, size_of::<RECT>() as u32).ok()?;
    }
    (frame.right > frame.left && frame.bottom > frame.top).then_some(frame)
}

unsafe fn resting(window: HWND) -> Result<RECT> {
    unsafe {
        let mut placement = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        GetWindowPlacement(window, &mut placement)?;
        let mut monitor = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut monitor);
        let (work, whole) = (monitor.rcWork, monitor.rcMonitor);
        if placement.flags.contains(WPF_RESTORETOMAXIMIZED) {
            return Ok(work);
        }
        let normal = placement.rcNormalPosition;
        let (dx, dy) = (work.left - whole.left, work.top - whole.top);
        Ok(RECT { left: normal.left + dx, top: normal.top + dy, right: normal.right + dx, bottom: normal.bottom + dy })
    }
}

/// Captures use virtual desktop coordinates. DWM thumbnails and the shader use overlay-local pixels.
fn local(area: RECT, screen: RECT) -> RECT {
    RECT {
        left: area.left - screen.left,
        right: area.right - screen.left,
        top: area.top - screen.top,
        bottom: area.bottom - screen.top,
    }
}

fn on_screen(visible: RECT, screen: RECT) -> Option<RECT> {
    // The overlay stops one pixel short of fullscreen so it never trips shell fullscreen detection.
    let source = RECT {
        left: visible.left.max(screen.left),
        top: visible.top.max(screen.top),
        right: visible.right.min(screen.right),
        bottom: visible.bottom.min(screen.bottom - 1),
    };
    (source.right - source.left >= 16 && source.bottom - source.top >= 16).then_some(source)
}

/// Only use an overlay for windows on the Dock's display. For minimized windows Windows
/// reports the display they occupied before minimizing.
fn on_dock_display(window: HWND, dock: &Dock) -> bool {
    let screen = dock.screen();
    let point = POINT { x: screen.left, y: screen.top };
    unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) == MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) }
}

fn window_radius(source: RECT) -> f32 {
    let monitor = monitors::at(POINT { x: source.left, y: source.top });
    if source.left <= monitor.work.left && source.right >= monitor.work.right { 0.0 } else { 8.0 * monitor.scale() }
}

impl Genie {
    pub fn new(gfx: &Gfx) -> Result<Self> {
        unsafe {
            let monitor = monitors::at(POINT::default());
            let (width, height) = (monitor.width(), monitor.height());
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
                macify_winshell::msg::CLASS,
                w!("Tahoe Window Effects"),
                WS_POPUP,
                monitor.rect.left,
                monitor.rect.top,
                width,
                height - 1,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            // it keeps itself right under the Dock
            macify_core::zorder::set_unordered(hwnd);
            SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA)?;
            OVERLAY.store(hwnd.0 as isize, Ordering::Relaxed);
            let canvas = gfx.canvas(hwnd, width as u32, height as u32 - 1)?;
            let (vertex, pixel) = gfx.shaders(include_str!("genie.hlsl"))?;

            let mut constants = None;
            gfx.device.CreateBuffer(
                &D3D11_BUFFER_DESC { ByteWidth: 64, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() },
                None,
                Some(&mut constants),
            )?;
            let mut solid = None;
            gfx.device.CreateRasterizerState(
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                Some(&mut solid),
            )?;

            let mut animation = ANIMATIONINFO { cbSize: size_of::<ANIMATIONINFO>() as u32, iMinAnimate: 0 };
            let _ = SystemParametersInfoW(SPI_GETANIMATION, animation.cbSize, Some(&mut animation as *mut _ as _), Default::default());
            rollback::record(Undo::MinAnimate { value: animation.iMinAnimate });

            let hook = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_MINIMIZEEND,
                None,
                Some(relay),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
            let mut genie = Self {
                hwnd,
                screen: monitor.rect,
                canvas,
                vertex,
                pixel,
                constants: constants.unwrap(),
                solid: solid.unwrap(),
                flight: None,
                kept: Vec::new(),
                rects: HashMap::new(),
                hook,
                animation,
                still: false,
            };
            genie.sync_system_animation();
            Ok(genie)
        }
    }

    pub fn flying(&self) -> bool {
        self.flight.is_some()
    }

    /// The event hook and the user's saved animation setting live across Dock moves.
    /// Resize the hidden overlay only when the new display actually needs an animation.
    fn follow(&mut self, gfx: &Gfx, dock: &Dock) -> Result<()> {
        let screen = dock.screen();
        if self.screen != screen {
            let (width, height) = (screen.right - screen.left, screen.bottom - screen.top - 1);
            self.canvas.resize(gfx, width as u32, height as u32)?;
            unsafe {
                SetWindowPos(self.hwnd, None, screen.left, screen.top, width, height, SWP_NOACTIVATE | SWP_NOZORDER)?;
            }
            self.screen = screen;
            self.kept.clear();
        }
        Ok(())
    }

    /// Windows' own minimize and restore animation is switched off only while the Genie replaces it: with window
    /// effects off (or reduced motion) Windows animates again, instead of nothing animating at all.
    pub fn sync_system_animation(&mut self) {
        let preferences = settings::dock();
        let still = preferences.window_effects && !preferences.reduced_motion;
        if still == self.still {
            return;
        }
        self.still = still;
        let mut wanted = ANIMATIONINFO { cbSize: self.animation.cbSize, iMinAnimate: if still { 0 } else { self.animation.iMinAnimate } };
        unsafe {
            let _ = SystemParametersInfoW(SPI_SETANIMATION, wanted.cbSize, Some(&mut wanted as *mut _ as _), Default::default());
        }
    }

    pub fn note(&mut self, window: HWND) {
        if unsafe { IsIconic(window) }.as_bool() {
            return;
        }
        if let Some(frame) = bounds(window) {
            if self.rects.len() >= TRACKED {
                self.rects.retain(|&known, _| unsafe { IsWindow(Some(HWND(known as _))) }.as_bool());
            }
            self.rects.insert(window.0 as isize, frame);
        }
    }

    pub fn event(&mut self, gfx: &Gfx, capture: Option<&Capture>, dock: &Dock, window: HWND, event: u32) -> Result<()> {
        match event {
            EVENT_SYSTEM_MINIMIZESTART => {
                self.begin(gfx, capture, dock, window, false)?;
            }
            EVENT_SYSTEM_MINIMIZEEND => {
                self.kept.retain(|(kept, ..)| *kept != window.0 as isize);
                self.note(window);
            }
            _ => self.note(window),
        }
        Ok(())
    }

    /// A window that was just minimized (title bar button, Win+Down...): fly it from the last desktop picture taken
    /// before it went, when there is one. False when there is none (the caller falls back to the live thumbnail).
    fn begin_from_frame(&mut self, gfx: &Gfx, capture: &Capture, dock: &Dock, window: HWND, target: RECT) -> Result<bool> {
        if MINIMIZED.load(Ordering::Relaxed) != window.0 as isize {
            return Ok(false);
        }
        let happened = MINIMIZED_AT.load(Ordering::Relaxed);
        if !capture.stamp_for(self.screen).is_some_and(|stamp| stamp < happened - BEFORE) {
            return Ok(false);
        }
        // where the window was: its last seen frame when that matches where it rests, else where it rests
        let Ok(resting) = (unsafe { resting(window) }) else { return Ok(false) };
        let close = |a: &RECT| (a.left - resting.left).abs() <= 48 && (a.top - resting.top).abs() <= 48
            && (a.right - resting.right).abs() <= 48 && (a.bottom - resting.bottom).abs() <= 48;
        let visible = self.rects.get(&(window.0 as isize)).copied().filter(close).unwrap_or(resting);
        let Some(source) = on_screen(visible, self.screen) else { return Ok(false) };
        let Some(image) = capture.crop(gfx, source)? else { return Ok(false) };
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(dock.hwnd), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        self.flight = Some(Flight {
            window,
            source,
            target,
            thumbnail: None,
            image: Some(image),
            armed: 0,
            began: Instant::now(),
            stage: Stage::Flying,
            opening: false,
            hide: false,
            radius: window_radius(source),
        });
        Ok(true)
    }

    pub fn minimize(&mut self, gfx: &Gfx, dock: &Dock, window: HWND) -> Result<bool> {
        self.begin(gfx, None, dock, window, true)
    }

    fn begin(&mut self, gfx: &Gfx, capture: Option<&Capture>, dock: &Dock, window: HWND, hide: bool) -> Result<bool> {
        let Some(target) = dock.window_target(window) else {
            skipped("the window has no icon in the Dock");
            return Ok(false);
        };
        if self.flying() {
            skipped("another window is still flying");
            return Ok(false);
        }
        if !enabled() {
            skipped(if capture_mode::is_active() { "a screenshot or recording mode is on" } else { "window effects are off in Settings" });
            return Ok(false);
        }
        if dock.is_hidden() || !on_dock_display(window, dock) {
            skipped("the Dock is hidden or on another display");
            return Ok(false);
        }
        self.follow(gfx, dock)?;
        // Some apps stop drawing as soon as they minimize. Prefer their last desktop image
        // when Windows has already started the minimize and a previous frame is available.
        if let Some(capture) = capture && self.begin_from_frame(gfx, capture, dock, window, target)? {
            return Ok(true);
        }
        unsafe {
            let Ok(thumbnail) = DwmRegisterThumbnail(self.hwnd, window) else { return Ok(false) };
            let placed = (|| -> Result<RECT> {
                let size = DwmQueryThumbnailSourceSize(thumbnail)?;
                let fits = |frame: &RECT| {
                    (size.cx - (frame.right - frame.left)).abs() <= 48 && (size.cy - (frame.bottom - frame.top)).abs() <= 48
                        && on_screen(*frame, self.screen).is_some()
                };
                let visible = if IsIconic(window).as_bool() {
                    match self.rects.get(&(window.0 as isize)).copied().filter(fits) {
                        Some(frame) => frame,
                        None => resting(window)?,
                    }
                } else {
                    bounds(window).map_or_else(|| resting(window), Ok)?
                };
                let left = visible.left - (size.cx - (visible.right - visible.left)).max(0) / 2;
                DwmUpdateThumbnailProperties(
                    thumbnail,
                    &DWM_THUMBNAIL_PROPERTIES {
                        dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                        rcDestination: local(RECT { left, top: visible.top, right: left + size.cx, bottom: visible.top + size.cy }, self.screen),
                        opacity: 255,
                        fVisible: true.into(),
                        fSourceClientAreaOnly: false.into(),
                        ..Default::default()
                    },
                )?;
                Ok(visible)
            })();
            let Some(source) = placed.ok().and_then(|visible| on_screen(visible, self.screen)) else {
                let _ = DwmUnregisterThumbnail(thumbnail);
                return Ok(false);
            };
            let _ = SetWindowPos(self.hwnd, Some(dock.hwnd), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let _ = DwmFlush();
            self.flight = Some(Flight {
                window,
                source,
                target,
                thumbnail: Some(thumbnail),
                image: None,
                armed: clock(),
                began: Instant::now(),
                stage: Stage::Sampling,
                opening: false,
                hide,
                radius: window_radius(source),
            });
        }
        Ok(true)
    }

    pub fn open(&mut self, dock: &Dock, window: HWND) -> bool {
        if self.flying() || !enabled() || dock.is_hidden() || self.screen != dock.screen() || !on_dock_display(window, dock) {
            return false;
        }
        let (Some(index), Some(target)) =
            (self.kept.iter().position(|(kept, ..)| *kept == window.0 as isize), dock.window_target(window))
        else {
            return false;
        };
        let (_, image, source, radius) = self.kept.remove(index);
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(dock.hwnd), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        self.flight = Some(Flight {
            window,
            source,
            target,
            thumbnail: None,
            image: Some(image),
            armed: 0,
            began: Instant::now(),
            stage: Stage::Flying,
            opening: true,
            hide: false,
            radius,
        });
        true
    }

    pub fn frame(&mut self, gfx: &Gfx, capture: &Capture) -> Result<()> {
        if let Some(flight) = &mut self.flight
            && matches!(flight.stage, Stage::Sampling)
            && capture.stamp_for(flight.source).is_some_and(|stamp| stamp > flight.armed)
        {
            flight.image = capture.crop(gfx, flight.source)?;
            if flight.image.is_some() {
                flight.stage = Stage::Covering(0);
            }
        }
        Ok(())
    }

    fn draw(&self, gfx: &Gfx, flight: &Flight, progress: f32) -> Result<()> {
        let Some(image) = flight.image.clone() else { return Ok(()) };
        let edges = |area: RECT| [area.left as f32, area.top as f32, area.right as f32, area.bottom as f32];
        let (source, target) = (edges(local(flight.source, self.screen)), edges(local(flight.target, self.screen)));
        let uniforms: [f32; 16] = [
            self.canvas.width as f32,
            self.canvas.height as f32,
            progress,
            1.0 - ((progress - 0.9) / 0.1).clamp(0.0, 1.0),
            source[0],
            source[1],
            source[2],
            source[3],
            target[0],
            target[1],
            target[2],
            target[3],
            flight.radius,
            if settings::dock().minimize_effect == settings::MinimizeEffect::Scale { 1.0 } else { 0.0 },
            0.0,
            0.0,
        ];
        unsafe {
            let c = &gfx.context;
            c.UpdateSubresource(&self.constants, 0, None, uniforms.as_ptr() as _, 0, 0);
            self.canvas.clear(gfx);
            c.OMSetRenderTargets(Some(&[Some(self.canvas.view().clone())]), None);
            c.OMSetBlendState(None, None, u32::MAX);
            c.RSSetState(&self.solid);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: self.canvas.width as f32,
                Height: self.canvas.height as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
            c.IASetInputLayout(None);
            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.vertex, None);
            c.VSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            c.PSSetShader(&self.pixel, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            c.PSSetShaderResources(0, Some(&[Some(image)]));
            c.PSSetSamplers(0, Some(&[Some(gfx.sampler().clone())]));
            c.Draw(CELLS, 0);
            c.OMSetRenderTargets(None, None);
            c.PSSetShaderResources(0, Some(&[None]));
            c.RSSetState(None);
        }
        self.canvas.present(0)
    }

    fn land(&mut self, gfx: &Gfx, flight: Flight) -> Result<()> {
        unsafe {
            if let Some(thumbnail) = flight.thumbnail {
                let _ = DwmUnregisterThumbnail(thumbnail);
            }
            if flight.hide && !matches!(flight.stage, Stage::Flying) {
                let _ = ShowWindowAsync(flight.window, SW_MINIMIZE);
            }
        }
        if let (false, Stage::Flying, Some(image)) = (flight.opening, &flight.stage, flight.image) {
            self.kept.retain(|(kept, ..)| unsafe { IsWindow(Some(HWND(*kept as _))) }.as_bool());
            self.kept.push((flight.window.0 as isize, image, flight.source, flight.radius));
            if self.kept.len() > KEPT {
                self.kept.remove(0);
            }
        }
        self.canvas.clear(gfx);
        self.canvas.present(0)?;
        let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        Ok(())
    }

    pub fn tick(&mut self, gfx: &Gfx) -> Result<bool> {
        let Some(mut flight) = self.flight.take() else { return Ok(false) };
        match flight.stage {
            Stage::Sampling => {
                if flight.began.elapsed() > PATIENCE {
                    skipped("no picture of the desktop arrived in time");
                    return self.land(gfx, flight).map(|_| true);
                }
                self.canvas.clear(gfx);
                self.canvas.present(0)?;
            }
            Stage::Covering(shown) => {
                self.draw(gfx, &flight, 0.0)?;
                if shown < 2 {
                    flight.stage = Stage::Covering(shown + 1);
                } else {
                    unsafe {
                        if let Some(thumbnail) = flight.thumbnail.take() {
                            let _ = DwmUnregisterThumbnail(thumbnail);
                        }
                        if flight.hide {
                            let _ = ShowWindowAsync(flight.window, SW_MINIMIZE);
                        }
                    }
                    flight.began = Instant::now();
                    flight.stage = Stage::Flying;
                }
            }
            Stage::Flying => {
                let span = settings::dock().window_effect_ms / 1000.0;
                let passed = (flight.began.elapsed().as_secs_f32() / span).min(1.0);
                self.draw(gfx, &flight, if flight.opening { 1.0 - passed } else { passed })?;
                if passed >= 1.0 {
                    if !flight.opening {
                        return self.land(gfx, flight).map(|_| true);
                    }
                    apps::activate(flight.window);
                    flight.began = Instant::now();
                    flight.stage = Stage::Settling(0);
                }
            }
            Stage::Settling(shown) => {
                self.draw(gfx, &flight, 0.0)?;
                let restored = !unsafe { IsIconic(flight.window) }.as_bool();
                if shown >= 3 || flight.began.elapsed() > Duration::from_millis(600) {
                    return self.land(gfx, flight).map(|_| true);
                }
                flight.stage = Stage::Settling(shown + restored as u32);
            }
        }
        self.flight = Some(flight);
        Ok(true)
    }
}

impl Drop for Genie {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWinEvent(self.hook);
            if let Some(flight) = self.flight.take() {
                if let Some(thumbnail) = flight.thumbnail {
                    let _ = DwmUnregisterThumbnail(thumbnail);
                }
                if flight.hide && !matches!(flight.stage, Stage::Flying) {
                    let _ = ShowWindowAsync(flight.window, SW_MINIMIZE);
                }
            }
            let _ = SystemParametersInfoW(
                SPI_SETANIMATION,
                self.animation.cbSize,
                Some(&mut self.animation as *mut _ as _),
                Default::default(),
            );
            rollback::forget_min_animate();
            OVERLAY.store(0, Ordering::Relaxed);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{RECT, local, on_screen};

    #[test]
    fn capture_uses_global_pixels_and_rendering_uses_overlay_pixels() {
        let screen = RECT { left: -1920, top: -1080, right: 0, bottom: 0 };
        let window = RECT { left: -1800, top: -1060, right: 50, bottom: 100 };
        let source = on_screen(window, screen).unwrap();
        assert_eq!(source, RECT { right: 0, bottom: -1, ..window });
        assert_eq!(local(source, screen), RECT { left: 120, top: 20, right: 1920, bottom: 1079 });
        let target = RECT { left: -988, top: -92, right: -932, bottom: -36 };
        assert_eq!(local(target, screen), RECT { left: 932, top: 988, right: 988, bottom: 1044 });
    }

    #[test]
    fn a_window_on_a_different_display_is_not_sampled() {
        let screen = RECT { left: 1920, top: 0, right: 4480, bottom: 1440 };
        let window = RECT { left: 30, top: 50, right: 1920, bottom: 1080 };
        assert!(on_screen(window, screen).is_none());
        assert!(on_screen(RECT { right: 1928, ..window }, screen).is_none(), "invisible resize border");
    }
}
