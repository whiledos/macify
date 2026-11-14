//! The graphics layer: one D3D11 / Direct2D device, the desktop capture that feeds the glass
//! shader, the screenshot-mode coordination and the interface font choice.

pub mod capture_mode;
pub mod gfx;
pub mod typography;
