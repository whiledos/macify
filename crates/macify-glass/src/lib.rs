//! The graphics layer: one D3D11 / Direct2D device, the desktop capture that feeds the glass,
//! the Liquid Glass engine (scene description, shader, pipeline), the offscreen renderer used to
//! inspect it, the screenshot-mode coordination and the interface font choice.

pub mod backing;
pub mod capture_mode;
mod compose;
pub mod engine;
pub mod gfx;
pub mod lab;
pub mod look;
pub mod material;
pub mod monitors;
pub mod offscreen;
pub mod pipeline;
pub mod recipe;
pub mod typography;
