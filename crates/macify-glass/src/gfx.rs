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
            Direct3D::{
                D3D_DRIVER_TYPE_HARDWARE, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
                Fxc::D3DCompile, ID3DBlob,
            },
            Direct3D11::{
                D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
                D3D11_BOX, D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_READ,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_MAP_READ,
                D3D11_MAP_FLAG_DO_NOT_WAIT,
                D3D11_MAPPED_SUBRESOURCE, D3D11_RESOURCE_MISC_GENERATE_MIPS, D3D11_SAMPLER_DESC,
                D3D11_SDK_VERSION, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_STAGING, D3D11_VIEWPORT, D3D11CreateDevice, ID3D11Buffer,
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
            Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint},
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
        UI::WindowsAndMessaging::PostMessageW,
    },
    core::{Error, HSTRING, Interface, PCSTR, Result, factory, s, w},
};
use windows_numerics::{Matrix3x2, Vector2};

pub const TEXT_FONT: &str = "Segoe UI Variable Text";
pub const ICON_FONT: &str = "Segoe Fluent Icons";
const PROBE: u32 = 3;

pub struct Gfx {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub dc: ID2D1DeviceContext,
    ink: ID2D1SolidColorBrush,
    dwrite: IDWriteFactory,
    factory: IDXGIFactory2,
    composition: IDCompositionDevice,
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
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
    _target: IDCompositionTarget,
    capture_guard: crate::capture_mode::SurfaceGuard,
}

#[repr(C)]
#[derive(Default)]
pub struct Uniforms {
    pub size: [f32; 2],
    pub scale: f32,
    pub dark: f32,
    pub pill: [f32; 4],
    pub tag: [f32; 4],
    pub pill_radius: f32,
    pub tag_radius: f32,
    pub tag_alpha: f32,
    pub frost: f32,
}

pub struct Capture {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    held: RefCell<Option<Direct3D11CaptureFrame>>,
}

pub struct Lens {
    constants: ID3D11Buffer,
    backdrop: ID3D11Texture2D,
    backdrop_view: ID3D11ShaderResourceView,
    probe: ID3D11Texture2D,
    probe_size: (u32, u32),
    probe_pending: Cell<Option<(u32, u32)>>,
    loaded: RefCell<Option<Direct3D11CaptureFrame>>,
    last: RefCell<Vec<u8>>,
}

static PRESENTED: AtomicBool = AtomicBool::new(false);
static FRAME_POSTED: AtomicBool = AtomicBool::new(false);
static FRAME_READY: AtomicBool = AtomicBool::new(false);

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

pub fn sift(dirty: &[RECT], own: &[RECT], focus: RECT) -> (bool, bool) {
    let (mut foreign, mut echo) = (false, false);
    for area in dirty {
        if area.left >= focus.right || area.right <= focus.left || area.top >= focus.bottom || area.bottom <= focus.top {
            continue;
        }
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

unsafe fn compile(source: &str, entry: PCSTR, profile: PCSTR) -> Result<ID3DBlob> {
    let mut code = None;
    let mut errors = None;
    let compiled = unsafe {
        D3DCompile(
            source.as_ptr() as _,
            source.len(),
            None,
            None,
            None,
            entry,
            profile,
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let (Err(error), Some(log)) = (&compiled, errors) {
        let text = unsafe {
            std::slice::from_raw_parts(log.GetBufferPointer() as *const u8, log.GetBufferSize())
        };
        return Err(Error::new(error.code(), String::from_utf8_lossy(text).as_ref()));
    }
    compiled?;
    Ok(code.unwrap())
}

unsafe fn bytes(blob: &ID3DBlob) -> &[u8] {
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize()) }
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

            let mut vertex = None;
            let mut pixel = None;
            let glass = include_str!("glass.hlsl");
            device.CreateVertexShader(bytes(&compile(glass, s!("vs"), s!("vs_5_0"))?), None, Some(&mut vertex))?;
            device.CreatePixelShader(bytes(&compile(glass, s!("ps"), s!("ps_5_0"))?), None, Some(&mut pixel))?;
            let mut sampler = None;
            device.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                    AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    MaxLOD: f32::MAX,
                    ..Default::default()
                },
                Some(&mut sampler),
            )?;

            Ok(Self {
                factory: dxgi.GetAdapter()?.GetParent()?,
                composition: DCompositionCreateDevice(&dxgi)?,
                dwrite: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                context: context.unwrap(),
                ink: dc.CreateSolidColorBrush(&color(1.0, 1.0, 1.0, 1.0), None)?,
                vertex: vertex.unwrap(),
                pixel: pixel.unwrap(),
                sampler: sampler.unwrap(),
                device,
                dc,
            })
        }
    }

    pub fn canvas(&self, hwnd: HWND, width: u32, height: u32) -> Result<Canvas> {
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
            let target = self.composition.CreateTargetForHwnd(hwnd, true)?;
            let visual = self.composition.CreateVisual()?;
            visual.SetContent(&swapchain)?;
            target.SetRoot(&visual)?;
            self.composition.Commit()?;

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
            Ok(Canvas {
                width, height, swapchain, view: view.unwrap(), bitmap,
                visual, opacity: RefCell::new(None), effect_attached: Cell::new(false),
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
        &self.sampler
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
        unsafe { self.swapchain.Present(sync, DXGI_PRESENT(0)).ok() }
    }

    pub fn view(&self) -> &ID3D11RenderTargetView {
        &self.view
    }
}

impl Capture {
    pub fn new(gfx: &Gfx, notify: HWND, message: u32) -> Result<Self> {
        unsafe {
            let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
            let item: GraphicsCaptureItem =
                factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForMonitor(monitor)?;
            let device: IDirect3DDevice =
                CreateDirect3D11DeviceFromDXGIDevice(&gfx.device.cast::<IDXGIDevice1>()?)?.cast()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                item.Size()?,
            )?;
            let window = notify.0 as isize;
            FRAME_POSTED.store(false, Ordering::Release);
            pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
                FRAME_READY.store(true, Ordering::Release);
                if !FRAME_POSTED.swap(true, Ordering::AcqRel)
                    && let Err(error) = PostMessageW(Some(HWND(window as _)), message, WPARAM(0), LPARAM(0))
                {
                    FRAME_POSTED.store(false, Ordering::Release);
                    return Err(error);
                }
                Ok(())
            }))?;
            let session = pool.CreateCaptureSession(&item)?;
            session.SetIsCursorCaptureEnabled(false)?;
            session.SetIsBorderRequired(false)?;
            session.StartCapture()?;
            Ok(Self { pool, session, held: RefCell::new(None) })
        }
    }

    pub fn poll(&self) -> Result<Option<Vec<RECT>>> {
        if crate::capture_mode::is_active() {
            // Keep the last clean frame available to Lens while throwing away
            // frames that may now contain the dock itself. A fresh capture
            // session is created after display-affinity restoration settles.
            while let Ok(frame) = self.pool.TryGetNextFrame() {
                let _ = frame.Close();
            }
            return Ok(None);
        }
        let mut dirty = None;
        while let Ok(frame) = self.pool.TryGetNextFrame() {
            // A screenshot hook can run while a COM call pumps messages.
            if crate::capture_mode::is_active() {
                let _ = frame.Close();
                continue;
            }
            let areas = dirty.get_or_insert_with(Vec::new);
            match frame.DirtyRegions() {
                Ok(regions) if self.held.borrow().is_some() => {
                    areas.extend(regions.into_iter().map(|area| RECT {
                        left: area.X,
                        top: area.Y,
                        right: area.X + area.Width,
                        bottom: area.Y + area.Height,
                    }));
                }
                _ => areas.push(RECT { left: 0, top: 0, right: i32::MAX, bottom: i32::MAX }),
            }
            if let Some(previous) = self.held.replace(Some(frame)) {
                previous.Close()?;
            }
        }
        Ok(dirty)
    }
}

impl Capture {
    pub fn stamp(&self) -> Option<i64> {
        self.held.borrow().as_ref().and_then(|frame| frame.SystemRelativeTime().ok()).map(|time| time.Duration)
    }

    pub fn crop(&self, gfx: &Gfx, area: RECT) -> Result<Option<ID3D11ShaderResourceView>> {
        let held = self.held.borrow();
        let Some(frame) = held.as_ref() else { return Ok(None) };
        if area.right <= area.left || area.bottom <= area.top {
            return Ok(None);
        }
        unsafe {
            let desktop: ID3D11Texture2D =
                frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()?;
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
            gfx.context.CopySubresourceRegion(
                &piece,
                0,
                0,
                0,
                0,
                &desktop,
                0,
                Some(&D3D11_BOX {
                    left: area.left as u32,
                    top: area.top as u32,
                    front: 0,
                    right: area.right as u32,
                    bottom: area.bottom as u32,
                    back: 1,
                }),
            );
            let mut view = None;
            gfx.device.CreateShaderResourceView(&piece, None, Some(&mut view))?;
            let view = view.unwrap();
            gfx.context.GenerateMips(&view);
            Ok(Some(view))
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

impl Lens {
    pub fn new(gfx: &Gfx, canvas: &Canvas) -> Result<Self> {
        canvas.capture_guard.exclude_from_backdrop()?;
        unsafe {
            let mut constants = None;
            gfx.device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of::<Uniforms>() as u32,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut constants),
            )?;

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
                constants: constants.unwrap(),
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
        let held = capture.held.borrow();
        let Some(frame) = held.as_ref() else { return Ok(()) };
        if self.loaded.borrow().as_ref() == Some(frame) {
            return Ok(());
        }
        unsafe {
            let desktop: ID3D11Texture2D =
                frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()?;
            gfx.context.CopySubresourceRegion(
                &self.backdrop,
                0,
                0,
                0,
                0,
                &desktop,
                0,
                Some(&D3D11_BOX {
                    left: area.left as u32,
                    top: area.top as u32,
                    front: 0,
                    right: area.right as u32,
                    bottom: area.bottom as u32,
                    back: 1,
                }),
            );
            gfx.context.GenerateMips(&self.backdrop_view);
        }
        self.loaded.replace(Some(frame.clone()));
        Ok(())
    }

    /// None means the queued readback is still in flight. The caller retries
    /// from a timer; it never blocks the UI waiting for a GPU staging copy.
    pub fn changed(&self, gfx: &Gfx, capture: &Capture, area: RECT, focus: RECT) -> Result<Option<bool>> {
        if self.probe_pending.get().is_none() {
            self.load(gfx, capture, area)?;
            let cell = 1 << PROBE;
            let blocks = D3D11_BOX {
                left: (focus.left.max(0) as u32 / cell + 1).min(self.probe_size.0),
                top: (focus.top.max(0) as u32 / cell + 1).min(self.probe_size.1),
                front: 0,
                right: (focus.right.max(0) as u32 / cell).min(self.probe_size.0),
                bottom: (focus.bottom.max(0) as u32 / cell).min(self.probe_size.1),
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

    pub fn draw(&self, gfx: &Gfx, capture: &Capture, canvas: &Canvas, area: RECT, uniforms: &Uniforms) -> Result<()> {
        self.load(gfx, capture, area)?;
        unsafe {
            let c = &gfx.context;
            c.UpdateSubresource(&self.constants, 0, None, uniforms as *const _ as _, 0, 0);
            c.OMSetRenderTargets(Some(&[Some(canvas.view.clone())]), None);
            c.OMSetBlendState(None, None, u32::MAX);
            c.RSSetState(None);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: canvas.width as f32,
                Height: canvas.height as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
            c.IASetInputLayout(None);
            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&gfx.vertex, None);
            c.PSSetShader(&gfx.pixel, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            c.PSSetShaderResources(0, Some(&[Some(self.backdrop_view.clone())]));
            c.PSSetSamplers(0, Some(&[Some(gfx.sampler.clone())]));
            c.Draw(3, 0);
            c.OMSetRenderTargets(None, None);
        }
        Ok(())
    }
}
