//! The Direct3D 11 and Direct2D device a window or a snapshot draws with, its caches (text, symbols, images), the
//! composition of the in-window glass, swap chains for windows and read-back for snapshots.

use std::collections::HashMap;

use macify_glass::{engine::Scene, pipeline::Pipeline};
use windows::{
    Win32::{
        Foundation::{HMODULE, HWND},
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
            Direct3D11::*,
            DirectComposition::{DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual},
            Dxgi::{
                Common::{DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC},
                DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_PRESENT, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
                DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice1, IDXGIDevice3,
                IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
            },
        },
    },
    core::{Error, Interface, Result},
};
use windows_numerics::Vector2;

use crate::{
    app::Pixels,
    dwrite::TextSystem,
    icons::{self, Part, Segment, Symbol},
    theme::Color,
};

pub fn d2d(color: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: color.r, g: color.g, b: color.b, a: color.a }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Driver {
    Hardware,
    /// The software rasteriser: no GPU, or snapshots that must look the same everywhere.
    Warp,
}

/// Whether an error means the device is gone and everything must be made again.
pub fn device_lost(error: &Error) -> bool {
    let code = error.code();
    code == DXGI_ERROR_DEVICE_REMOVED || code == DXGI_ERROR_DEVICE_RESET || code.0 as u32 == 0x8899_000C // D2DERR_RECREATE_TARGET
}

/// A texture Direct2D draws into.
pub struct Target {
    pub width: u32,
    pub height: u32,
    pub bitmap: ID2D1Bitmap1,
    texture: ID3D11Texture2D,
    view: ID3D11RenderTargetView,
}

/// The textures the in-window glass needs: what is under it, that with mip levels, and the glass.
pub struct GlassLayers {
    content: Target,
    mipped: ID3D11Texture2D,
    mipped_view: ID3D11ShaderResourceView,
    glass: Target,
}

pub struct Renderer {
    pub driver: Driver,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    pub dc: ID2D1DeviceContext,
    pub brush: ID2D1SolidColorBrush,
    pub round: ID2D1StrokeStyle,
    pub text: TextSystem,
    factory: IDXGIFactory2,
    composition: Option<IDCompositionDevice>,
    pipeline: Pipeline,
    paths: HashMap<(Symbol, usize), ID2D1PathGeometry>,
    images: HashMap<String, (ID2D1Bitmap1, u64)>,
    frame: u64,
}

fn create_device(driver: D3D_DRIVER_TYPE) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut device, mut context) = (None, None);
    unsafe {
        D3D11CreateDevice(
            None,
            driver,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
    }
    Ok((device.ok_or_else(Error::empty)?, context.ok_or_else(Error::empty)?))
}

fn mip_levels(width: u32, height: u32) -> u32 {
    (width.min(height).max(1).ilog2() + 1).min(6)
}

impl Renderer {
    /// A GPU device, or the software rasteriser when there is none (or when asked).
    pub fn new(driver: Driver) -> Result<Self> {
        let (driver, (device, context)) = match driver {
            Driver::Hardware => match create_device(D3D_DRIVER_TYPE_HARDWARE) {
                Ok(made) => (Driver::Hardware, made),
                Err(error) => {
                    macify_core::log::warn(format!("no graphics device ({error}); drawing with the software rasteriser"));
                    (Driver::Warp, create_device(D3D_DRIVER_TYPE_WARP)?)
                }
            },
            Driver::Warp => (Driver::Warp, create_device(D3D_DRIVER_TYPE_WARP)?),
        };
        unsafe {
            let dxgi: IDXGIDevice1 = device.cast()?;
            dxgi.SetMaximumFrameLatency(1)?;
            let dc = D2D1CreateDevice(&dxgi, None)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let round = dc.GetFactory()?.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    ..Default::default()
                },
                None,
            )?;
            Ok(Self {
                driver,
                brush: dc.CreateSolidColorBrush(&d2d(Color::white(1.0)), None)?,
                round,
                text: TextSystem::new()?,
                factory: dxgi.GetAdapter()?.GetParent()?,
                composition: None,
                pipeline: Pipeline::new(&device)?,
                paths: HashMap::new(),
                images: HashMap::new(),
                frame: 0,
                context,
                dc,
                device,
            })
        }
    }

    /// The brush, set to `color`.
    pub fn ink(&self, color: Color) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&d2d(color)) };
        &self.brush
    }

    fn bitmap_for(&self, texture: &ID3D11Texture2D, options: D2D1_BITMAP_OPTIONS) -> Result<ID2D1Bitmap1> {
        unsafe {
            self.dc.CreateBitmapFromDxgiSurface(
                &texture.cast::<IDXGISurface>()?,
                Some(&D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    bitmapOptions: options,
                    ..Default::default()
                }),
            )
        }
    }

    fn texture(&self, width: u32, height: u32, mips: u32) -> Result<ID3D11Texture2D> {
        let mut texture = None;
        unsafe {
            self.device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: width,
                    Height: height,
                    MipLevels: mips,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                    MiscFlags: if mips > 1 { D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32 } else { 0 },
                    ..Default::default()
                },
                None,
                Some(&mut texture),
            )?;
        }
        texture.ok_or_else(Error::empty)
    }

    fn view(&self, texture: &ID3D11Texture2D) -> Result<ID3D11RenderTargetView> {
        let mut view = None;
        unsafe { self.device.CreateRenderTargetView(texture, None, Some(&mut view))? };
        view.ok_or_else(Error::empty)
    }

    fn wrap(&self, texture: ID3D11Texture2D, width: u32, height: u32, options: D2D1_BITMAP_OPTIONS) -> Result<Target> {
        Ok(Target { width, height, bitmap: self.bitmap_for(&texture, options)?, view: self.view(&texture)?, texture })
    }

    /// An offscreen picture of `width` × `height` pixels.
    pub fn target(&self, width: u32, height: u32) -> Result<Target> {
        let (width, height) = (width.max(1), height.max(1));
        self.wrap(self.texture(width, height, 1)?, width, height, D2D1_BITMAP_OPTIONS_TARGET)
    }

    fn layers(&self, width: u32, height: u32) -> Result<GlassLayers> {
        let content = self.target(width, height)?;
        let mipped = self.texture(width, height, mip_levels(width, height))?;
        let mut mipped_view = None;
        unsafe { self.device.CreateShaderResourceView(&mipped, None, Some(&mut mipped_view))? };
        let glass = self.wrap(self.texture(width, height, 1)?, width, height, D2D1_BITMAP_OPTIONS_NONE)?;
        Ok(GlassLayers { content, mipped, mipped_view: mipped_view.ok_or_else(Error::empty)?, glass })
    }

    fn begin(&self, target: &ID2D1Bitmap1, clear: Option<Color>) {
        unsafe {
            self.dc.SetTarget(target);
            self.dc.BeginDraw();
            if let Some(color) = clear {
                self.dc.Clear(Some(&d2d(color)));
            }
        }
    }

    fn end(&self) -> Result<()> {
        unsafe {
            let result = self.dc.EndDraw(None, None);
            self.dc.SetTarget(None);
            result
        }
    }

    /// Draw a frame into `target`: `under` is what glass lies over, `over` what lies on it. With a glass `scene`
    /// (sized to the target in pixels) the glass bends what `under` drew.
    pub fn compose(
        &mut self,
        target: &Target,
        layers: &mut Option<GlassLayers>,
        clear: Color,
        scene: Option<Scene>,
        under: impl FnOnce(&mut Renderer) -> Result<()>,
        over: impl FnOnce(&mut Renderer) -> Result<()>,
    ) -> Result<()> {
        self.frame += 1;
        let Some(scene) = scene else {
            *layers = None;
            self.begin(&target.bitmap, Some(clear));
            let drawn = under(self).and_then(|()| over(self));
            self.end()?;
            return drawn;
        };
        if layers.as_ref().is_none_or(|l| l.content.width != target.width || l.content.height != target.height) {
            *layers = Some(self.layers(target.width, target.height)?);
        }
        let Some(layer) = layers.as_ref() else { return Err(Error::empty()) };
        self.begin(&layer.content.bitmap, Some(clear));
        let drawn = under(self);
        self.end()?;
        drawn?;
        unsafe {
            self.context.CopySubresourceRegion(&layer.mipped, 0, 0, 0, 0, &layer.content.texture, 0, None);
            self.context.GenerateMips(&layer.mipped_view);
            self.context.ClearRenderTargetView(&layer.glass.view, &[0.0; 4]);
        }
        let uniforms = scene.uniforms();
        self.pipeline.draw(&self.context, &layer.mipped_view, &layer.glass.view, (target.width, target.height), &uniforms);
        self.begin(&target.bitmap, Some(clear));
        let (content, glass) = (layer.content.bitmap.clone(), layer.glass.bitmap.clone());
        unsafe {
            for bitmap in [content, glass] {
                self.dc.DrawBitmap(&bitmap, None, 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
            }
        }
        let drawn = over(self);
        self.end()?;
        drawn
    }

    /// The pixels of a picture, RGBA.
    pub fn read(&self, target: &Target) -> Result<Vec<u8>> {
        unsafe {
            let mut staging = None;
            self.device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: target.width,
                    Height: target.height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_STAGING,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut staging),
            )?;
            let staging = staging.ok_or_else(Error::empty)?;
            self.context.CopyResource(&staging, &target.texture);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let width = target.width as usize;
            let mut out = Vec::with_capacity(width * target.height as usize * 4);
            for y in 0..target.height as usize {
                let row = std::slice::from_raw_parts((mapped.pData as *const u8).add(y * mapped.RowPitch as usize), width * 4);
                for pixel in row.as_chunks::<4>().0 {
                    out.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
                }
            }
            self.context.Unmap(&staging, 0);
            Ok(out)
        }
    }

    /// Whether an image is uploaded; one that is used stays.
    pub fn has_image(&mut self, key: &str) -> bool {
        let frame = self.frame;
        self.images.get_mut(key).map(|entry| entry.1 = frame).is_some()
    }

    pub fn put_image(&mut self, key: &str, pixels: &Pixels) -> Result<()> {
        if pixels.width == 0 || pixels.height == 0 || pixels.bgra.len() < (pixels.width * pixels.height * 4) as usize {
            return Ok(());
        }
        // images not drawn for a while give their memory back
        if self.images.len() >= 512 {
            let frame = self.frame;
            self.images.retain(|_, entry| frame.saturating_sub(entry.1) < 2);
        }
        let bitmap = unsafe {
            self.dc.CreateBitmap(
                D2D_SIZE_U { width: pixels.width, height: pixels.height },
                Some(pixels.bgra.as_ptr().cast()),
                pixels.width * 4,
                &D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    ..Default::default()
                },
            )?
        };
        self.images.insert(key.to_owned(), (bitmap, self.frame));
        Ok(())
    }

    pub fn image(&self, key: &str) -> Option<ID2D1Bitmap1> {
        self.images.get(key).map(|entry| entry.0.clone())
    }

    pub fn forget_image(&mut self, key: &str) {
        self.images.remove(key);
    }

    /// The geometry of one path part of a symbol, in the symbol's 24 × 24 grid.
    pub fn symbol_path(&mut self, symbol: Symbol, part: usize) -> Result<Option<ID2D1PathGeometry>> {
        if let Some(found) = self.paths.get(&(symbol, part)) {
            return Ok(Some(found.clone()));
        }
        let (data, filled) = match symbol.parts().get(part) {
            Some(Part::Stroke(data)) => (*data, false),
            Some(Part::Fill(data)) => (*data, true),
            _ => return Ok(None),
        };
        let Some(segments) = icons::parse(data) else { return Ok(None) };
        let geometry = unsafe {
            let geometry = self.dc.GetFactory()?.CreatePathGeometry()?;
            let sink = geometry.Open()?;
            let mut open = false;
            for segment in segments {
                match segment {
                    Segment::Move(x, y) => {
                        if open {
                            sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        }
                        sink.BeginFigure(Vector2::new(x, y), if filled { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW });
                        open = true;
                    }
                    Segment::Line(x, y) => sink.AddLine(Vector2::new(x, y)),
                    Segment::Cubic(x1, y1, x2, y2, x, y) => {
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: Vector2::new(x1, y1), point2: Vector2::new(x2, y2), point3: Vector2::new(x, y) })
                    }
                    Segment::Quad(x1, y1, x, y) => sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: Vector2::new(x1, y1), point2: Vector2::new(x, y) }),
                    Segment::Arc(rx, ry, rotation, large, sweep, x, y) => sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: Vector2::new(x, y),
                        size: D2D_SIZE_F { width: rx, height: ry },
                        rotationAngle: rotation,
                        sweepDirection: if sweep { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE },
                        arcSize: if large { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                    }),
                    Segment::Close => {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        open = false;
                    }
                }
            }
            if open {
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            sink.Close()?;
            geometry
        };
        self.paths.insert((symbol, part), geometry.clone());
        Ok(Some(geometry))
    }

    /// Give back memory a hidden window does not need.
    pub fn trim(&mut self) {
        self.images.clear();
        self.text.clear();
        unsafe {
            if let Ok(device) = self.device.cast::<IDXGIDevice3>() {
                self.dc.SetTarget(None);
                self.context.ClearState();
                device.Trim();
            }
        }
    }

    pub fn swap_chain(&mut self, hwnd: HWND, width: u32, height: u32) -> Result<SwapChain> {
        if self.composition.is_none() {
            self.composition = Some(unsafe { DCompositionCreateDevice(&self.device.cast::<IDXGIDevice1>()?)? });
        }
        let composition = self.composition.clone().ok_or_else(Error::empty)?;
        let (width, height) = (width.max(1), height.max(1));
        unsafe {
            let chain = self.factory.CreateSwapChainForComposition(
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
            let target = composition.CreateTargetForHwnd(hwnd, true)?;
            let visual = composition.CreateVisual()?;
            target.SetRoot(&visual)?;
            composition.Commit()?;
            let buffer = self.back_buffer(&chain, width, height)?;
            Ok(SwapChain { chain, buffer: Some(buffer), visual, composition, attached: false, _target: target })
        }
    }

    fn back_buffer(&self, chain: &IDXGISwapChain1, width: u32, height: u32) -> Result<Target> {
        let texture: ID3D11Texture2D = unsafe { chain.GetBuffer(0)? };
        // a swap chain's buffer is only drawn into, never drawn from
        self.wrap(texture, width, height, D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW)
    }

    pub fn resize(&mut self, swap: &mut SwapChain, width: u32, height: u32) -> Result<()> {
        let (width, height) = (width.max(1), height.max(1));
        if swap.buffer.as_ref().is_some_and(|b| b.width == width && b.height == height) {
            return Ok(());
        }
        // every reference to the old buffers goes before they can be resized
        swap.buffer = None;
        unsafe {
            self.dc.SetTarget(None);
            self.context.ClearState();
            swap.chain.ResizeBuffers(0, width, height, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
        }
        swap.buffer = Some(self.back_buffer(&swap.chain, width, height)?);
        Ok(())
    }
}

/// A window's picture on screen.
pub struct SwapChain {
    chain: IDXGISwapChain1,
    buffer: Option<Target>,
    visual: IDCompositionVisual,
    composition: IDCompositionDevice,
    /// The chain is the window's content from its first present, so no empty frame ever shows.
    attached: bool,
    _target: IDCompositionTarget,
}

impl SwapChain {
    pub fn buffer(&self) -> Option<&Target> {
        self.buffer.as_ref()
    }

    /// Show what was drawn; `sync` waits for the display's next refresh.
    pub fn present(&mut self, sync: bool) -> Result<()> {
        unsafe {
            self.chain.Present(u32::from(sync), DXGI_PRESENT(0)).ok()?;
            if !self.attached {
                self.visual.SetContent(&self.chain)?;
                self.composition.Commit()?;
                self.attached = true;
            }
        }
        Ok(())
    }
}
