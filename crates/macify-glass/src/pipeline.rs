//! The glass draw call, independent of any window: compile `glass.hlsl`, bind a backdrop, draw one
//! full-screen triangle into a render target. The live compositor (`Lens`) and the offscreen
//! renderer (golden frames, Glass Lab) both go through this, so what the tests see is what the
//! screen shows.

use windows::{
    Win32::Graphics::{
        Direct3D::{D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, Fxc::D3DCompile, ID3DBlob},
        Direct3D11::{
            D3D11_BIND_CONSTANT_BUFFER, D3D11_BUFFER_DESC, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_SAMPLER_DESC,
            D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_VIEWPORT, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext,
            ID3D11PixelShader, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
            ID3D11VertexShader,
        },
    },
    core::{Error, PCSTR, Result, s},
};

use crate::engine::Uniforms;

pub(crate) const GLASS_SOURCE: &str = include_str!("glass.hlsl");

pub(crate) unsafe fn compile(source: &str, entry: PCSTR, profile: PCSTR) -> Result<ID3DBlob> {
    let mut code = None;
    let mut errors = None;
    let compiled = unsafe {
        D3DCompile(source.as_ptr() as _, source.len(), None, None, None, entry, profile, 0, 0, &mut code, Some(&mut errors))
    };
    if let (Err(error), Some(log)) = (&compiled, errors) {
        let text = unsafe { std::slice::from_raw_parts(log.GetBufferPointer() as *const u8, log.GetBufferSize()) };
        return Err(Error::new(error.code(), String::from_utf8_lossy(text).as_ref()));
    }
    compiled?;
    Ok(code.unwrap())
}

pub(crate) unsafe fn bytes(blob: &ID3DBlob) -> &[u8] {
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize()) }
}

pub struct Pipeline {
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    constants: ID3D11Buffer,
}

impl Pipeline {
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        Self::from_source(device, GLASS_SOURCE, size_of::<Uniforms>())
    }

    /// Any full-screen pixel shader (entry points `vs` / `ps`, one constant buffer at b0, the
    /// backdrop at t0, a linear clamp sampler at s0). The tests run the original liquid-glass
    /// prototype shader this way, as the reference for the look.
    pub fn from_source(device: &ID3D11Device, source: &str, constants_bytes: usize) -> Result<Self> {
        unsafe {
            let (mut vertex, mut pixel) = (None, None);
            device.CreateVertexShader(bytes(&compile(source, s!("vs"), s!("vs_5_0"))?), None, Some(&mut vertex))?;
            device.CreatePixelShader(bytes(&compile(source, s!("ps"), s!("ps_5_0"))?), None, Some(&mut pixel))?;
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
            let mut constants = None;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: constants_bytes as u32,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut constants),
            )?;
            Ok(Self {
                vertex: vertex.unwrap(),
                pixel: pixel.unwrap(),
                sampler: sampler.unwrap(),
                constants: constants.unwrap(),
            })
        }
    }

    /// The linear clamp sampler the glass uses; other full-screen effects (Genie) share it.
    pub fn sampler(&self) -> &ID3D11SamplerState {
        &self.sampler
    }

    /// Draw the scene over the whole `target`. `backdrop` must be `size` pixels (the shader maps
    /// pixels to texture coordinates 1:1) and carry mip levels.
    pub fn draw(
        &self,
        context: &ID3D11DeviceContext,
        backdrop: &ID3D11ShaderResourceView,
        target: &ID3D11RenderTargetView,
        size: (u32, u32),
        uniforms: &Uniforms,
    ) {
        unsafe { self.draw_raw(context, backdrop, target, size, uniforms as *const Uniforms as *const _) }
    }

    /// # Safety
    /// `constants` must point to at least as many bytes as the pipeline was created with.
    pub unsafe fn draw_raw(
        &self,
        context: &ID3D11DeviceContext,
        backdrop: &ID3D11ShaderResourceView,
        target: &ID3D11RenderTargetView,
        size: (u32, u32),
        constants: *const std::ffi::c_void,
    ) {
        unsafe {
            let c = context;
            c.UpdateSubresource(&self.constants, 0, None, constants, 0, 0);
            c.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            c.OMSetBlendState(None, None, u32::MAX);
            c.RSSetState(None);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: size.0 as f32,
                Height: size.1 as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
            c.IASetInputLayout(None);
            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.vertex, None);
            c.PSSetShader(&self.pixel, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            c.PSSetShaderResources(0, Some(&[Some(backdrop.clone())]));
            c.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            c.Draw(3, 0);
            c.OMSetRenderTargets(None, None);
        }
    }
}
