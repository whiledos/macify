use std::{
    cell::{Cell, RefCell},
    sync::atomic::{AtomicBool, Ordering},
};
use windows::{
    Foundation::TypedEventHandler,
    Graphics::{
        Capture::{
            Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
            GraphicsCaptureSession,
        },
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    },
    Win32::{
        Foundation::{HMODULE, HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::{
            Direct2D::{
                Common::{
                    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
                    D2D1_PIXEL_FORMAT,
                },
                D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET,
                D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
                D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateDevice, ID2D1Bitmap1,
                ID2D1DeviceContext, ID2D1SolidColorBrush,
            },
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::{
                D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
                D3D11_BOX, D3D11_CPU_ACCESS_READ,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
                D3D11_MAP_FLAG_DO_NOT_WAIT,
                D3D11_MAPPED_SUBRESOURCE, D3D11_RESOURCE_MISC_GENERATE_MIPS, 
                D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_STAGING, D3D11CreateDevice,
                ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader, ID3D11RenderTargetView,
                ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D,
                ID3D11VertexShader,
            },
            DirectComposition::{
                DCompositionCreateDevice, IDCompositionDevice, IDCompositionEffect, IDCompositionEffectGroup,
                IDCompositionTarget, IDCompositionVisual,
            },
            DirectWrite::{
                DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_WEIGHT, DWRITE_TEXT_METRICS, DWriteCreateFactory, IDWriteFactory,
                IDWriteTextLayout,
            },
            Dxgi::{
                Common::{
                    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
                },
                DXGI_ERROR_WAS_STILL_DRAWING, DXGI_PRESENT, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice1, IDXGIFactory2, IDXGISurface,
                IDXGISwapChain1,
            },
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
        UI::WindowsAndMessaging::PostMessageW,
    },
    core::{HSTRING, Interface, Result, factory, s, w},
};
use windows_numerics::{Matrix3x2, Vector2};

use crate::{
    monitors::Monitor,
    engine::Scene,
    pipeline::{Pipeline, bytes, compile},
};

pub const TEXT_FONT: &str = "Segoe UI Variable Text";
pub const ICON_FONT: &str = "Segoe Fluent Icons";
/// The mip level compared to tell a real change behind the glass from our own redraw: half resolution. At an
/// eighth (it was 3) a blinking caret, a ticking clock or a line of new text averaged away and was missed.
const PROBE: u32 = 1;

pub struct Gfx {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub dc: ID2D1DeviceContext,
    ink: ID2D1SolidColorBrush,
    dwrite: IDWriteFactory,
    factory: IDXGIFactory2,
    composition: IDCompositionDevice,
    pipeline: Pipeline,
}

pub struct Canvas {
    pub width: u32,
    pub height: u32,
    swapchain: IDXGISwapChain1,
    view: ID3D11RenderTargetView,
    bitmap: ID2D1Bitmap1,
    visual: IDCompositionVisual,
    opacity: RefCell<Option<IDCompositionEffectGroup>>,
    effect_attached: Cell<bool>,
    composition: IDCompositionDevice,
    /// The swap chain is the visual's content (since the first present).
    attached: Cell<bool>,
    _target: IDCompositionTarget,
    capture_guard: crate::capture_mode::SurfaceGuard,
}


/// All visible outputs, sharing one notification queue and one graphics device.
/// A lens only copies the portions of those outputs that intersect its window.
pub struct Capture {
    feeds: Vec<Feed>,
}

struct Feed {
    source: Source,
    /// Top-left corner of the captured monitor in virtual-screen coordinates.
    origin: POINT,
    screen: RECT,
    revision: Cell<u64>,
    ready: std::sync::Arc<AtomicBool>,
}

/// Where the picture of the desktop comes from.
enum Source {
    /// The monitor as Windows composes it. Macify's surfaces are excluded from every capture meanwhile.
    Monitor {
        pool: Direct3D11CaptureFramePool,
        session: GraphicsCaptureSession,
        held: RefCell<Option<Direct3D11CaptureFrame>>,
    },
    /// Recording Mode: the other programs' windows, put together (see `compose`).
    Windows(crate::compose::Composer),
    #[cfg(test)]
    Still(ID3D11Texture2D),
}

/// A frame arrived (or a window moved): say so once, until the loop has heard it.
fn arrived(window: isize, message: u32) -> Result<()> {
    ARRIVED.fetch_add(1, Ordering::Relaxed);
    FRAME_READY.store(true, Ordering::Release);
    if !FRAME_POSTED.swap(true, Ordering::AcqRel)
        && let Err(error) = unsafe { PostMessageW(Some(HWND(window as _)), message, WPARAM(0), LPARAM(0)) }
    {
        FRAME_POSTED.store(false, Ordering::Release);
        return Err(error);
    }
    Ok(())
}

pub struct Lens {
    backdrop: ID3D11Texture2D,
    backdrop_view: ID3D11ShaderResourceView,
    probe: ID3D11Texture2D,
    probe_size: (u32, u32),
    probe_pending: Cell<Option<(u32, u32)>>,
    /// Last frame revision and screen rectangle copied into the backdrop. NOT the frame object: a surface that kept
    /// one would pin a buffer of the capture's small pool, and with several surfaces the capture ran dry and
    /// stopped delivering frames, so the glass showed a stale picture.
    loaded: RefCell<Option<(u64, RECT)>>,
    last: RefCell<Vec<u8>>,
}

static PRESENTED: AtomicBool = AtomicBool::new(false);
static FRAME_POSTED: AtomicBool = AtomicBool::new(false);
static FRAME_READY: AtomicBool = AtomicBool::new(false);

/// Health of the desktop capture, for the log: frames the system delivered, frames taken by `poll`, glass
/// draws that found no frame to refract (the glass is then left transparent).
static ARRIVED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static TAKEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static BLANK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn capture_stats() -> (u64, u64, u64) {
    (ARRIVED.load(Ordering::Relaxed), TAKEN.load(Ordering::Relaxed), BLANK.load(Ordering::Relaxed))
}

pub fn frame_woke() {
    FRAME_POSTED.store(false, Ordering::Release);
}

pub fn frame_ready() -> bool {
    FRAME_READY.swap(false, Ordering::AcqRel)
}

pub fn presented() -> bool {
    PRESENTED.swap(false, Ordering::Relaxed)
}

pub fn color(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

pub fn rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F { left, top, right, bottom }
}

/// The echo of a surface's own present reaches the capture within a frame or two. A change inside the surface's
/// area that comes later than this after its last draw is something behind the glass (a video, scrolling text):
/// redraw at once instead of waiting for the pixel comparison, so the glass follows the desktop live.
pub const ECHO_WINDOW: std::time::Duration = std::time::Duration::from_millis(50);

/// Whether a capture change counts as real for a surface that last drew at `drawn`: anything outside its own
/// area, or a change inside it that arrived later than [`ECHO_WINDOW`] after that draw.
pub fn live_change(foreign: bool, echo: bool, drawn: std::time::Instant) -> bool {
    foreign || (echo && drawn.elapsed() > ECHO_WINDOW)
}

/// The part of `area` (frame coordinates) that lies on a frame of `frame` size, as a source box, and where it
/// goes in a backdrop of `room` size whose top-left is the area's. `None` when nothing of it is on the frame.
fn visible_part(area: RECT, frame: (u32, u32), room: (u32, u32)) -> Option<(D3D11_BOX, (u32, u32))> {
    let left = area.left.max(0);
    let top = area.top.max(0);
    let right = area.right.min(frame.0 as i32).min(area.left + room.0 as i32);
    let bottom = area.bottom.min(frame.1 as i32).min(area.top + room.1 as i32);
    if right <= left || bottom <= top {
        return None;
    }
    let source = D3D11_BOX { left: left as u32, top: top as u32, front: 0, right: right as u32, bottom: bottom as u32, back: 1 };
    Some((source, ((left - area.left) as u32, (top - area.top) as u32)))
}

pub fn sift(dirty: &[RECT], own: &[RECT], focus: RECT) -> (bool, bool) {
    let (mut foreign, mut echo) = (false, false);
    for area in dirty {
        if area.left >= focus.right || area.right <= focus.left || area.top >= focus.bottom || area.bottom <= focus.top {
            continue;
        }
        // A change only inside a glass surface's own area may be just the capture reporting our own drawing;
        // the callers settle that by comparing the actual pixels behind (see `Lens::changed`), at once.
        let ours = own.iter().any(|own| {
            area.left >= own.left && area.right <= own.right && area.top >= own.top && area.bottom <= own.bottom
        });
        if ours {
            echo = true;
        } else {
            foreign = true;
        }
    }
    (foreign, echo)
}

impl Gfx {
    pub fn new() -> Result<Self> {
        unsafe {
            let mut device = None;
            let mut context = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.unwrap();
            let dxgi: IDXGIDevice1 = device.cast()?;
            dxgi.SetMaximumFrameLatency(1)?;
            let dc = D2D1CreateDevice(&dxgi, None)?
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            let pipeline = Pipeline::new(&device)?;

            Ok(Self {
                factory: dxgi.GetAdapter()?.GetParent()?,
                composition: DCompositionCreateDevice(&dxgi)?,
                dwrite: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                context: context.unwrap(),
                ink: dc.CreateSolidColorBrush(&color(1.0, 1.0, 1.0, 1.0), None)?,
                pipeline,
                device,
                dc,
            })
        }
    }

    fn buffers(&self, width: u32, height: u32) -> Result<(IDXGISwapChain1, ID3D11RenderTargetView, ID2D1Bitmap1)> {
        unsafe {
            let swapchain = self.factory.CreateSwapChainForComposition(
                &self.device,
                &DXGI_SWAP_CHAIN_DESC1 {
                    Width: width,
                    Height: height,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                    AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                    ..Default::default()
                },
                None,
            )?;
            let buffer: ID3D11Texture2D = swapchain.GetBuffer(0)?;
            let mut view = None;
            self.device.CreateRenderTargetView(&buffer, None, Some(&mut view))?;
            let bitmap = self.dc.CreateBitmapFromDxgiSurface(
                &buffer.cast::<IDXGISurface>()?,
                Some(&D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    ..Default::default()
                }),
            )?;
            Ok((swapchain, view.unwrap(), bitmap))
        }
    }

    pub fn canvas(&self, hwnd: HWND, width: u32, height: u32) -> Result<Canvas> {
        let (swapchain, view, bitmap) = self.buffers(width, height)?;
        unsafe {
            let target = self.composition.CreateTargetForHwnd(hwnd, true)?;
            let visual = self.composition.CreateVisual()?;
            // Attach the swap chain only on first present, so an empty buffer never flashes on screen.
            target.SetRoot(&visual)?;
            self.composition.Commit()?;
            Ok(Canvas {
                width, height, swapchain, view, bitmap,
                visual, opacity: RefCell::new(None), effect_attached: Cell::new(false),
                composition: self.composition.clone(), attached: Cell::new(false),
                _target: target,
                capture_guard: crate::capture_mode::SurfaceGuard::register(hwnd)?,
            })
        }
    }

    pub fn shaders(&self, source: &str) -> Result<(ID3D11VertexShader, ID3D11PixelShader)> {
        unsafe {
            let (mut vertex, mut pixel) = (None, None);
            self.device.CreateVertexShader(bytes(&compile(source, s!("vs"), s!("vs_5_0"))?), None, Some(&mut vertex))?;
            self.device.CreatePixelShader(bytes(&compile(source, s!("ps"), s!("ps_5_0"))?), None, Some(&mut pixel))?;
            Ok((vertex.unwrap(), pixel.unwrap()))
        }
    }

    pub fn sampler(&self) -> &ID3D11SamplerState {
        self.pipeline.sampler()
    }

    pub fn ink(&self, fill: D2D1_COLOR_F) -> &ID2D1SolidColorBrush {
        unsafe { self.ink.SetColor(&fill) };
        &self.ink
    }

    pub fn layout(
        &self,
        text: &str,
        font: &str,
        weight: i32,
        size: f32,
    ) -> Result<(IDWriteTextLayout, Vector2)> {
        unsafe {
            let format = self.dwrite.CreateTextFormat(
                &HSTRING::from(crate::typography::resolve(font)),
                None,
                DWRITE_FONT_WEIGHT(weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!(""),
            )?;
            let wide: Vec<u16> = text.encode_utf16().collect();
            let layout = self.dwrite.CreateTextLayout(&wide, &format, 4096.0, 4096.0)?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            Ok((layout, Vector2::new(metrics.widthIncludingTrailingWhitespace, metrics.height)))
        }
    }

    /// End a layout's text with "…" where it overflows its box (the last line that fits).
    pub fn ellipsis(&self, layout: &windows::Win32::Graphics::DirectWrite::IDWriteTextLayout) -> Result<()> {
        use windows::Win32::Graphics::DirectWrite::{DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER};
        unsafe {
            let sign = self.dwrite.CreateEllipsisTrimmingSign(layout)?;
            layout.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &sign)
        }
    }

    pub fn bitmap(&self, width: u32, height: u32, pixels: &[u8]) -> Result<ID2D1Bitmap1> {
        unsafe {
            self.dc.CreateBitmap(
                D2D_SIZE_U { width, height },
                Some(pixels.as_ptr() as _),
                width * 4,
                &D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    ..Default::default()
                },
            )
        }
    }
}

impl Canvas {
    /// Keep the same HWND and DirectComposition target across displays. The old buffers stay
    /// on the visual until the first drawing at the new size is ready.
    pub fn resize(&mut self, gfx: &Gfx, width: u32, height: u32) -> Result<()> {
        if (self.width, self.height) != (width, height) {
            (self.swapchain, self.view, self.bitmap) = gfx.buffers(width, height)?;
            (self.width, self.height) = (width, height);
            self.attached.set(false);
        }
        Ok(())
    }

    /// Animate the complete composed surface, including its glass and text.
    /// The popup uses the same transform to invert pointer hit testing.
    pub fn set_presentation(
        &self,
        gfx: &Gfx,
        scale: f32,
        offset: Vector2,
        origin: Vector2,
        opacity: f32,
    ) -> Result<()> {
        let scale = scale.clamp(0.01, 2.0);
        let matrix = Matrix3x2 {
            M11: scale, M12: 0.0,
            M21: 0.0, M22: scale,
            M31: origin.X * (1.0 - scale) + offset.X,
            M32: origin.Y * (1.0 - scale) + offset.Y,
        };
        unsafe {
            self.visual.SetTransform2(&matrix)?;
            let opacity = opacity.clamp(0.0, 1.0);
            if opacity < 1.0 {
                let mut group = self.opacity.borrow_mut();
                if group.is_none() {
                    *group = Some(gfx.composition.CreateEffectGroup()?);
                }
                let group = group.as_ref().unwrap();
                group.SetOpacity2(opacity)?;
                if !self.effect_attached.get() {
                    self.visual.SetEffect(group)?;
                    self.effect_attached.set(true);
                }
            } else if self.effect_attached.get() {
                // Settled glass uses the original direct swapchain composition
                // path. Only a popup/panel's fade needs an opacity effect.
                self.visual.SetEffect(None::<&IDCompositionEffect>)?;
                self.effect_attached.set(false);
            }
            gfx.composition.Commit()
        }
    }

    pub fn clear(&self, gfx: &Gfx) {
        unsafe { gfx.context.ClearRenderTargetView(&self.view, &[0.0; 4]) }
    }

    pub fn paint(&self, gfx: &Gfx, draw: impl FnOnce(&ID2D1DeviceContext) -> Result<()>) -> Result<()> {
        unsafe {
            gfx.dc.SetTarget(&self.bitmap);
            gfx.dc.BeginDraw();
            let drawn = draw(&gfx.dc);
            gfx.dc.EndDraw(None, None)?;
            gfx.dc.SetTarget(None);
            drawn
        }
    }

    pub fn present(&self, sync: u32) -> Result<()> {
        PRESENTED.store(true, Ordering::Relaxed);
        unsafe {
            self.swapchain.Present(sync, DXGI_PRESENT(0)).ok()?;
            if !self.attached.replace(true) {
                self.visual.SetContent(&self.swapchain)?;
                self.composition.Commit()?;
            }
        }
        Ok(())
    }

    pub fn view(&self) -> &ID3D11RenderTargetView {
        &self.view
    }
}

// Dirty regions from both capture modes are local, sometimes larger than the display
// (a spanning window, or i32::MAX for a full refresh). Clip before translating.
fn on_desktop(area: RECT, screen: RECT) -> Option<RECT> {
    let r = RECT {
        left: screen.left + area.left.clamp(0, screen.right - screen.left),
        top: screen.top + area.top.clamp(0, screen.bottom - screen.top),
        right: screen.left + area.right.clamp(0, screen.right - screen.left),
        bottom: screen.top + area.bottom.clamp(0, screen.bottom - screen.top),
    };
    (r.right > r.left && r.bottom > r.top).then_some(r)
}

impl Feed {
    fn new(gfx: &Gfx, display: Monitor, notify: HWND, message: u32) -> Result<Self> {
        let monitor = display.handle;
        let screen = display.rect;
        let origin = POINT { x: screen.left, y: screen.top };
        let revision = Cell::new(0);
        let window = notify.0 as isize;
        let ready = std::sync::Arc::new(AtomicBool::new(false));
        let flag = ready.clone();
        let wake = move || {
            flag.store(true, Ordering::Release);
            let _ = arrived(window, message);
        };
        if crate::capture_mode::recording() {
            let composer = crate::compose::Composer::new(gfx, screen, std::sync::Arc::new(wake))?;
            return Ok(Self { source: Source::Windows(composer), origin, screen, revision, ready });
        }
        unsafe {
            let item: GraphicsCaptureItem =
                factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForMonitor(monitor)?;
            let device: IDirect3DDevice =
                CreateDirect3D11DeviceFromDXGIDevice(&gfx.device.cast::<IDXGIDevice1>()?)?.cast()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                4,
                item.Size()?,
            )?;
            pool.FrameArrived(&TypedEventHandler::new(move |_, _| { wake(); Ok(()) }))?;
            let session = pool.CreateCaptureSession(&item)?;
            session.SetIsCursorCaptureEnabled(false)?;
            session.SetIsBorderRequired(false)?;
            session.StartCapture()?;
            Ok(Self { source: Source::Monitor { pool, session, held: RefCell::new(None) }, origin, screen, revision, ready })
        }
    }

    pub fn poll(&self) -> Result<Option<Vec<RECT>>> {
        let (pool, held) = match &self.source {
            #[cfg(test)]
            Source::Still(_) => return Ok(None),
            Source::Monitor { pool, held, .. } => (pool, held),
            Source::Windows(composer) => {
                let dirty = composer.poll()?;
                if dirty.is_some() {
                    TAKEN.fetch_add(1, Ordering::Relaxed);
                }
                return Ok(dirty);
            }
        };
        if crate::capture_mode::is_active() {
            // Keep the last clean frame available to Lens while throwing away
            // frames that may now contain the dock itself. A fresh capture
            // session is created after display-affinity restoration settles.
            // But a capture with no frame at all (one started while screenshot mode was on: at launch, or after a
            // fullscreen program) would leave every piece of glass transparent for as long as the mode lasts.
            // Taking whatever frame came first put the Dock's own picture into its glass (a ghost Dock inside the
            // Dock): instead the surfaces hide from the capture for a moment and a frame from after that is taken.
            let wanted = held.borrow().is_none() && crate::capture_mode::clean_frame_ready();
            let mut last = None;
            while let Ok(frame) = pool.TryGetNextFrame() {
                if let Some(previous) = last.replace(frame) {
                    let _ = previous.Close();
                }
            }
            match last {
                Some(frame) if wanted => {
                    TAKEN.fetch_add(1, Ordering::Relaxed);
                    held.replace(Some(frame));
                    return Ok(Some(vec![RECT { left: 0, top: 0, right: i32::MAX, bottom: i32::MAX }]));
                }
                Some(frame) => {
                    let _ = frame.Close();
                }
                None => {}
            }
            return Ok(None);
        }
        let mut dirty = None;
        while let Ok(frame) = pool.TryGetNextFrame() {
            // A screenshot hook can run while a COM call pumps messages.
            if crate::capture_mode::is_active() {
                let _ = frame.Close();
                continue;
            }
            TAKEN.fetch_add(1, Ordering::Relaxed);
            let areas = dirty.get_or_insert_with(Vec::new);
            match frame.DirtyRegions() {
                Ok(regions) if held.borrow().is_some() => {
                    areas.extend(regions.into_iter().map(|area| RECT {
                        left: area.X,
                        top: area.Y,
                        right: area.X + area.Width,
                        bottom: area.Y + area.Height,
                    }));
                }
                _ => areas.push(RECT { left: 0, top: 0, right: i32::MAX, bottom: i32::MAX }),
            }
            if let Some(previous) = held.replace(Some(frame)) {
                previous.Close()?;
            }
        }
        Ok(dirty)
    }
    fn intersects(&self, area: RECT) -> bool {
        area.left < self.screen.right && area.right > self.screen.left && area.top < self.screen.bottom && area.bottom > self.screen.top
    }

    /// A virtual-screen rectangle in the coordinates of this capture's frames.
    fn local(&self, area: RECT) -> RECT {
        RECT {
            left: area.left - self.origin.x,
            top: area.top - self.origin.y,
            right: area.right - self.origin.x,
            bottom: area.bottom - self.origin.y,
        }
    }

    /// The latest picture of the desktop and its time (-1 when it has none).
    fn picture(&self) -> Result<Option<(ID3D11Texture2D, i64)>> {
        match &self.source {
            Source::Monitor { held, .. } => {
                let held = held.borrow();
                let Some(frame) = held.as_ref() else { return Ok(None) };
                let desktop: ID3D11Texture2D =
                    unsafe { frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()? };
                Ok(Some((desktop, frame.SystemRelativeTime().map_or(-1, |time| time.Duration))))
            }
            Source::Windows(composer) => Ok(composer.frame()),
            #[cfg(test)]
            Source::Still(texture) => Ok(Some((texture.clone(), 0))),
        }
    }
}

impl Capture {
    pub fn desktop(gfx: &Gfx, screens: &[Monitor], notify: HWND, message: u32) -> Result<Self> {
        FRAME_POSTED.store(false, Ordering::Release);
        let mut capture = Self { feeds: Vec::new() };
        capture.sync(gfx, screens, notify, message)?;
        Ok(capture)
    }

    /// Leave unaffected sessions running when a game takes over one display.
    pub fn sync(&mut self, gfx: &Gfx, screens: &[Monitor], notify: HWND, message: u32) -> Result<()> {
        self.feeds.retain(|feed| screens.iter().any(|m| m.rect == feed.screen));
        for &screen in screens {
            if !self.feeds.iter().any(|feed| feed.screen == screen.rect) {
                self.feeds.push(Feed::new(gfx, screen, notify, message)?);
            }
        }
        Ok(())
    }

    pub fn poll(&self) -> Result<Option<Vec<RECT>>> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let mut dirty = Vec::new();
        // A video on one display should not re-enumerate the other display's windows.
        for feed in &self.feeds {
            if feed.ready.swap(false, Ordering::AcqRel) && let Some(changes) = feed.poll()? {
                feed.revision.set(NEXT.fetch_add(1, Ordering::Relaxed));
                dirty.extend(changes.into_iter().filter_map(|area| on_desktop(area, feed.screen)));
            }
        }
        if crate::capture_mode::is_active() && self.feeds.iter().all(|feed| feed.revision.get() != 0) {
            crate::capture_mode::clean_frame_taken();
        }
        Ok((!dirty.is_empty()).then_some(dirty))
    }

    pub fn stamp_for(&self, area: RECT) -> Option<i64> {
        self.feeds.iter().find(|feed| feed.intersects(area))?.picture().ok().flatten()
            .map(|(_, stamp)| stamp).filter(|&stamp| stamp >= 0)
    }

    fn revision(&self, area: RECT) -> Option<u64> {
        self.feeds.iter().filter(|feed| feed.intersects(area)).map(|feed| feed.revision.get()).max().filter(|&n| n != 0)
    }

    fn copy_into(&self, gfx: &Gfx, area: RECT, destination: &ID3D11Texture2D) -> Result<()> {
        let mut room = D3D11_TEXTURE2D_DESC::default();
        unsafe { destination.GetDesc(&mut room) };
        for feed in self.feeds.iter().filter(|feed| feed.intersects(area)) {
            let Some((desktop, _)) = feed.picture()? else { continue };
            unsafe {
                let mut size = D3D11_TEXTURE2D_DESC::default();
                desktop.GetDesc(&mut size);
                if let Some((source, at)) = visible_part(feed.local(area), (size.Width, size.Height), (room.Width, room.Height)) {
                    gfx.context.CopySubresourceRegion(destination, 0, at.0, at.1, 0, &desktop, 0, Some(&source));
                }
            }
        }
        Ok(())
    }

    pub fn crop(&self, gfx: &Gfx, area: RECT) -> Result<Option<ID3D11ShaderResourceView>> {
        if area.right <= area.left || area.bottom <= area.top || self.revision(area).is_none() {
            return Ok(None);
        }
        unsafe {
            let mut piece = None;
            gfx.device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: (area.right - area.left) as u32,
                    Height: (area.bottom - area.top) as u32,
                    MipLevels: 0,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                    MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut piece),
            )?;
            let piece = piece.unwrap();
            self.copy_into(gfx, area, &piece)?;
            let mut view = None;
            gfx.device.CreateShaderResourceView(&piece, None, Some(&mut view))?;
            let view = view.unwrap();
            gfx.context.GenerateMips(&view);
            Ok(Some(view))
        }
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        if let Source::Monitor { pool, session, .. } = &self.source {
            let _ = session.Close();
            let _ = pool.Close();
        }
    }
}

impl Lens {
    pub fn new(gfx: &Gfx, canvas: &Canvas) -> Result<Self> {
        canvas.capture_guard.exclude_from_backdrop()?;
        unsafe {
            let mut backdrop = None;
            gfx.device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: canvas.width,
                    Height: canvas.height,
                    MipLevels: 6,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                    MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut backdrop),
            )?;
            let backdrop = backdrop.unwrap();
            let mut backdrop_view = None;
            gfx.device.CreateShaderResourceView(&backdrop, None, Some(&mut backdrop_view))?;

            let mut probe = None;
            gfx.device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: (canvas.width >> PROBE).max(1),
                    Height: (canvas.height >> PROBE).max(1),
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_STAGING,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut probe),
            )?;

            Ok(Self {
                backdrop,
                backdrop_view: backdrop_view.unwrap(),
                probe: probe.unwrap(),
                probe_size: ((canvas.width >> PROBE).max(1), (canvas.height >> PROBE).max(1)),
                probe_pending: Cell::new(None),
                loaded: RefCell::new(None),
                last: RefCell::new(Vec::new()),
            })
        }
    }

    fn load(&self, gfx: &Gfx, capture: &Capture, area: RECT) -> Result<()> {
        let Some(revision) = capture.revision(area) else { return Ok(()) };
        if *self.loaded.borrow() == Some((revision, area)) {
            return Ok(());
        }
        capture.copy_into(gfx, area, &self.backdrop)?;
        unsafe { gfx.context.GenerateMips(&self.backdrop_view) };
        self.loaded.replace(Some((revision, area)));
        Ok(())
    }

    /// None means the queued readback is still in flight. The caller retries
    /// from a timer; it never blocks the UI waiting for a GPU staging copy.
    pub fn changed(&self, gfx: &Gfx, capture: &Capture, area: RECT, focus: RECT) -> Result<Option<bool>> {
        if self.probe_pending.get().is_none() {
            self.load(gfx, capture, area)?;
            // Every block the glass touches, its edges included: the rim refracts what is right at the edge,
            // and a change there that the probe skipped left the glass showing an old picture.
            let cell = 1 << PROBE;
            let blocks = D3D11_BOX {
                left: (focus.left.max(0) as u32 / cell).min(self.probe_size.0),
                top: (focus.top.max(0) as u32 / cell).min(self.probe_size.1),
                front: 0,
                right: (focus.right.max(0) as u32).div_ceil(cell).min(self.probe_size.0),
                bottom: (focus.bottom.max(0) as u32).div_ceil(cell).min(self.probe_size.1),
                back: 1,
            };
            if blocks.right <= blocks.left || blocks.bottom <= blocks.top {
                return Ok(Some(true));
            }
            unsafe {
                gfx.context.CopySubresourceRegion(&self.probe, 0, 0, 0, 0, &self.backdrop, PROBE, Some(&blocks));
                // Flush submits the copy; unlike Map without DO_NOT_WAIT it
                // does not wait for the GPU to finish it.
                gfx.context.Flush();
            }
            self.probe_pending.set(Some((blocks.right - blocks.left, blocks.bottom - blocks.top)));
        }
        let (width, height) = self.probe_pending.get().unwrap();
        let row = width as usize * 4;
        let mut seen = Vec::with_capacity(row * height as usize);
        unsafe {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            if let Err(error) = gfx.context.Map(&self.probe, 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32, Some(&mut mapped)) {
                if error.code() == DXGI_ERROR_WAS_STILL_DRAWING {
                    return Ok(None);
                }
                self.probe_pending.set(None);
                return Err(error);
            }
            for y in 0..height as usize {
                let line = (mapped.pData as *const u8).add(y * mapped.RowPitch as usize);
                seen.extend_from_slice(std::slice::from_raw_parts(line, row));
            }
            gfx.context.Unmap(&self.probe, 0);
        }
        self.probe_pending.set(None);
        let differs = seen != *self.last.borrow();
        self.last.replace(seen);
        Ok(Some(differs))
    }

    /// Forget which capture frame is loaded, so the next draw copies the backdrop again. Needed when
    /// the surface moved: the frame is the same, but the part of it under the surface is not.
    pub fn reload(&self) {
        self.loaded.replace(None);
    }

    /// Draw `scene` into the canvas over the part of the desktop under `area`.
    pub fn draw(&self, gfx: &Gfx, capture: &Capture, canvas: &Canvas, area: RECT, scene: &Scene) -> Result<()> {
        self.load(gfx, capture, area)?;
        if self.loaded.borrow().is_none() {
            // No frame of the desktop has arrived yet (a fresh start, or a capture that was just restarted):
            // there is nothing to refract, and glass over an empty texture is a black slab. Leave the surface
            // clear; the first frame marks it stale and it is drawn again with the real backdrop.
            BLANK.fetch_add(1, Ordering::Relaxed);
            unsafe { gfx.context.ClearRenderTargetView(canvas.view(), &[0.0; 4]) };
            return Ok(());
        }
        gfx.pipeline.draw(&gfx.context, &self.backdrop_view, canvas.view(), (canvas.width, canvas.height), &scene.uniforms());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D11::D3D11_SUBRESOURCE_DATA;

    /// Exercise real D3D copies without depending on two physical displays or capturing the user's desktop.
    #[test]
    #[ignore = "needs a D3D11 device"]
    fn gpu_stitches_two_displays_with_different_origins() -> Result<()> {
        let gfx = Gfx::new()?;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 8, Height: 6, MipLevels: 1, ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        let make = |x, y, base: u8| -> Result<Feed> {
            let pixels = std::array::from_fn::<_, 48, _>(|i| [base, (i % 8) as u8, (i / 8) as u8, 255]);
            let data = D3D11_SUBRESOURCE_DATA { pSysMem: pixels.as_ptr().cast(), SysMemPitch: 32, ..Default::default() };
            let mut texture = None;
            unsafe { gfx.device.CreateTexture2D(&desc, Some(&data), Some(&mut texture))? };
            Ok(Feed {
                source: Source::Still(texture.unwrap()), origin: POINT { x, y },
                screen: r(x, y, x + 8, y + 6), revision: Cell::new(1), ready: Default::default(),
            })
        };
        let desktop = Capture { feeds: vec![make(-8, -2, 11)?, make(0, 0, 22)?] };
        let mut output = None;
        let staging = D3D11_TEXTURE2D_DESC {
            Width: 5, Height: 2, Usage: D3D11_USAGE_STAGING, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..desc
        };
        unsafe {
            gfx.device.CreateTexture2D(&staging, None, Some(&mut output))?;
            let texture = output.unwrap();
            desktop.copy_into(&gfx, r(-2, 1, 3, 3), &texture)?;
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            gfx.context.Map(&texture, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let pixel = |x: usize, y: usize| *mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize + x * 4).cast::<[u8; 4]>();
            let samples = [pixel(0, 0), pixel(1, 1), pixel(2, 1), pixel(4, 0)];
            gfx.context.Unmap(&texture, 0);
            assert_eq!(samples, [[11, 6, 3, 255], [11, 7, 4, 255], [22, 0, 2, 255], [22, 2, 1, 255]]);
        }
        Ok(())
    }

    #[test]
    fn dirty_regions_clip_before_translating_to_virtual_pixels() {
        for screen in [r(-1600, -300, 0, 600), r(3440, 350, 5360, 1430), r(0, -1200, 1920, 0)] {
            assert_eq!(on_desktop(r(0, 0, i32::MAX, i32::MAX), screen), Some(screen));
            let (x, y) = (screen.left, screen.top);
            assert_eq!(on_desktop(r(-500, 10, 120, 80), screen), Some(r(x, y + 10, x + 120, y + 80)));
            assert_eq!(on_desktop(r(-200, 0, 0, 80), screen), None);
        }
    }

    #[test]
    fn spanning_backdrop_joins_without_a_gap() {
        let room = (300, 250);
        let (left, a) = visible_part(r(1500, 100, 1800, 350), (1600, 900), room).unwrap();
        let (right, b) = visible_part(r(-100, 0, 200, 250), (1920, 1080), room).unwrap();
        assert_eq!(a, (0, 0));
        assert_eq!(b, (left.right - left.left, 0));
        assert_eq!(b.0 + right.right - right.left, room.0);
    }

    fn r(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    #[test]
    fn an_area_on_the_monitor_is_copied_whole() {
        let (b, at) = visible_part(r(100, 50, 300, 150), (1920, 1080), (200, 100)).unwrap();
        assert_eq!((b.left, b.top, b.right, b.bottom, at), (100, 50, 300, 150, (0, 0)));
    }

    #[test]
    fn an_area_hanging_off_the_monitor_keeps_its_visible_part_in_place() {
        // a window dragged past the left and bottom edges
        let (b, at) = visible_part(r(-40, 1000, 160, 1200), (1920, 1080), (200, 200)).unwrap();
        assert_eq!((b.left, b.top, b.right, b.bottom), (0, 1000, 160, 1080));
        assert_eq!(at, (40, 0), "the visible part lands where it is in the surface");
        // and past the right edge
        let (b, at) = visible_part(r(1800, 0, 2000, 100), (1920, 1080), (200, 100)).unwrap();
        assert_eq!((b.left, b.right, at), (1800, 1920, (0, 0)));
    }

    #[test]
    fn an_area_wholly_off_the_monitor_copies_nothing() {
        assert!(visible_part(r(-300, 0, -100, 100), (1920, 1080), (200, 100)).is_none());
        assert!(visible_part(r(0, 2000, 100, 2100), (1920, 1080), (100, 100)).is_none());
    }

    #[test]
    fn the_copy_never_overflows_the_backdrop() {
        let (b, _) = visible_part(r(0, 0, 500, 500), (1920, 1080), (300, 200)).unwrap();
        assert_eq!((b.right, b.bottom), (300, 200));
    }
}

#[cfg(test)]
mod live_tests {
    use super::{ECHO_WINDOW, live_change};
    use std::time::{Duration, Instant};

    #[test]
    fn our_own_echo_waits_for_the_pixel_check_but_a_later_change_redraws_at_once() {
        let just_drawn = Instant::now();
        assert!(!live_change(false, true, just_drawn), "the echo of the draw a moment ago");
        let a_while_ago = Instant::now() - ECHO_WINDOW - Duration::from_millis(5);
        assert!(live_change(false, true, a_while_ago), "something behind the glass changed");
        assert!(live_change(true, false, just_drawn), "a change outside our area is always real");
        assert!(!live_change(false, false, a_while_ago));
    }
}
