//! Render a glass scene into memory. Used for the golden frames, the Glass Lab contact sheets and
//! to look at the shader without a screen: the live glass windows are excluded from screen
//! capture, so this is how the result is inspected.
//!
//! It runs on the WARP software rasteriser, so the frames are the same on every machine.

use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_WARP,
            Direct3D11::{
                D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_RESOURCE_MISC_GENERATE_MIPS, D3D11_SDK_VERSION,
                D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
                ID3D11Texture2D,
            },
            Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
        },
    },
    core::Result,
};

use crate::{
    engine::{Scene, Uniforms},
    pipeline::Pipeline,
};

/// An 8-bit RGBA picture. Backdrops are opaque; renders come back composited over their backdrop.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    pub fn solid(width: u32, height: u32, rgb: [u8; 3]) -> Self {
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..width * height {
            rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
        Self { width, height, rgba }
    }

    pub fn from_fn(width: u32, height: u32, mut pixel: impl FnMut(u32, u32) -> [u8; 3]) -> Self {
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let c = pixel(x, y);
                rgba.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        Self { width, height, rgba }
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2], self.rgba[i + 3]]
    }
}

pub struct Offscreen {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    pipeline: Pipeline,
}

fn mip_levels(width: u32, height: u32) -> u32 {
    (width.min(height).max(1).ilog2() + 1).min(6)
}

impl Offscreen {
    pub fn new() -> Result<Self> {
        unsafe {
            let (mut device, mut context) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.unwrap();
            let pipeline = Pipeline::new(&device)?;
            Ok(Self { device, context: context.unwrap(), pipeline })
        }
    }

    /// A pipeline for another shader on this device, see [`Pipeline::from_source`].
    pub fn pipeline_from_source(&self, source: &str, constants_bytes: usize) -> Result<Pipeline> {
        Pipeline::from_source(&self.device, source, constants_bytes)
    }

    /// Draw `scene` over `backdrop` and return the composited result. `scene.size` must match the
    /// backdrop.
    pub fn render(&self, backdrop: &Image, scene: &Scene) -> Result<Image> {
        assert_eq!(
            [backdrop.width as f32, backdrop.height as f32],
            scene.size,
            "the scene is laid out for a backdrop of exactly its size"
        );
        let uniforms = scene.uniforms();
        unsafe { self.render_raw(&self.pipeline, backdrop, &uniforms as *const Uniforms as *const _) }
    }

    /// # Safety
    /// `constants` must point to the constant buffer layout `pipeline` was created for.
    pub unsafe fn render_raw(&self, pipeline: &Pipeline, backdrop: &Image, constants: *const std::ffi::c_void) -> Result<Image> {
        let (width, height) = (backdrop.width, backdrop.height);
        unsafe {
            // Backdrop with mips, uploaded as BGRA.
            let mut bgra = backdrop.rgba.clone();
            for px in bgra.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
            let mut texture = None;
            self.device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: width,
                    Height: height,
                    MipLevels: mip_levels(width, height),
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                    MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut texture),
            )?;
            let texture = texture.unwrap();
            self.context.UpdateSubresource(&texture, 0, None, bgra.as_ptr() as _, width * 4, 0);
            let mut view = None;
            self.device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
            let view = view.unwrap();
            self.context.GenerateMips(&view);

            // Target and staging copy.
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                ..Default::default()
            };
            let mut target = None;
            self.device.CreateTexture2D(&desc, None, Some(&mut target))?;
            let target = target.unwrap();
            let mut rtv = None;
            self.device.CreateRenderTargetView(&target, None, Some(&mut rtv))?;
            let rtv = rtv.unwrap();
            self.context.ClearRenderTargetView(&rtv, &[0.0; 4]);
            pipeline.draw_raw(&self.context, &view, &rtv, (width, height), constants);

            let mut staging = None;
            self.device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    ..desc
                },
                None,
                Some(&mut staging),
            )?;
            let staging: ID3D11Texture2D = staging.unwrap();
            self.context.CopyResource(&staging, &target);

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let mut out = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height as usize {
                let row = std::slice::from_raw_parts((mapped.pData as *const u8).add(y * mapped.RowPitch as usize), width as usize * 4);
                for (x, px) in row.as_chunks::<4>().0.iter().enumerate() {
                    // BGRA premultiplied glass -> RGBA composited over the opaque backdrop.
                    let below = backdrop.pixel(x as u32, y as u32);
                    let keep = 255 - px[3] as u32;
                    let mix = |glass: u8, behind: u8| (glass as u32 + (behind as u32 * keep + 127) / 255).min(255) as u8;
                    out.extend_from_slice(&[mix(px[2], below[0]), mix(px[1], below[1]), mix(px[0], below[2]), 255]);
                }
            }
            self.context.Unmap(&staging, 0);
            Ok(Image { width, height, rgba: out })
        }
    }
}
