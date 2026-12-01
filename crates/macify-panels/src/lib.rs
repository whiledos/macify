//! The shell's panels, drawn by Macify's UI engine in the shell's own process, so they open at once: Spotlight and
//! the Apps view, the Sound panel, the Notification Center and the Glass Lab. Each is an [`macify_ui::App`] that asks
//! its program for what takes time through a small `Backend` trait, so all of it is tested without a desktop.

pub mod center;
pub mod lab;
pub mod sound;
pub mod spotlight;
