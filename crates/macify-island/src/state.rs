//! Shared application state, handed to every worker thread and to the command handlers.

use std::sync::atomic::{AtomicBool, AtomicI64};
use std::sync::{Arc, Mutex};

/// Hit rectangle of the island in CSS pixels, relative to the (full width) window.
#[derive(Clone, Copy, Default, Debug)]
pub struct HitRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub struct Shared {
    pub hit: Mutex<HitRect>,
    /// The UI is dragging something (scrub bar): keep the window interactive.
    pub capture: AtomicBool,
    /// The UI wants "level" events (waveform) from the output meter.
    pub meter: AtomicBool,
    /// The frontend finished booting and called `ready`.
    pub ready: AtomicBool,
    /// Foreground window covers the whole monitor.
    pub fullscreen: AtomicBool,
    /// Unix ms until which the Windows volume flyout must be kept hidden.
    pub hide_popup_until: AtomicI64,
}

pub type State = Arc<Shared>;

impl Shared {
    pub fn new() -> State {
        Arc::new(Shared {
            hit: Mutex::new(HitRect::default()),
            capture: AtomicBool::new(false),
            meter: AtomicBool::new(false),
            ready: AtomicBool::new(false),
            fullscreen: AtomicBool::new(false),
            hide_popup_until: AtomicI64::new(0),
        })
    }
}

pub fn now_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
