//! Tahoe's own system controls. This window never opens Explorer's tray or
//! Quick Settings; tiles that open the Settings app say so explicitly.

use windows::{
    Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation},
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::{
            Direct2D::{D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_ROUNDED_RECT},
            DirectWrite::IDWriteTextLayout,
        },
        Media::Audio::Endpoints::IAudioEndpointVolume,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE,
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
    core::{Result, w},
};
use windows_numerics::Vector2;

use macify_glass::{
    engine::{Scene, Shape},
    gfx::{Canvas, Capture, Gfx, ICON_FONT, Lens, TEXT_FONT, color, rect, sift},
    look,
};
use macify_winshell::shell::{self, Action, Reply};

const WIDTH: f32 = 328.0;
const HEIGHT: f32 = 396.0;
const SOUND_HEIGHT: f32 = 135.0;
const SOUND_SHIFT: f32 = -158.0;
const MARGIN: f32 = 32.0;
const STATUS_TIMER: usize = 5;
const BACKDROP_TIMER: usize = 6;
const ACCENT: [f32; 3] = [0.04, 0.48, 1.0];
const VOLUME_START: f32 = 65.0;
const VOLUME_SPAN: f32 = 226.0;
type Text = (IDWriteTextLayout, Vector2);

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Network,
    Bluetooth,
    Display,
    Dock,
    Mute,
    Volume,
    Previous,
    PlayPause,
    Next,
    Capture,
    Settings,
    Close,
}

impl Hit {
    const ORDER: [Self; 12] = [
        Self::Network, Self::Bluetooth, Self::Display, Self::Dock,
        Self::Mute, Self::Volume, Self::Previous, Self::PlayPause,
        Self::Next, Self::Capture, Self::Settings, Self::Close,
    ];

    fn bounds(self) -> [f32; 4] {
        match self {
            Self::Network => [14.0, 48.0, 159.0, 126.0],
            Self::Bluetooth => [169.0, 48.0, 314.0, 126.0],
            Self::Display => [14.0, 136.0, 159.0, 192.0],
            Self::Dock => [169.0, 136.0, 314.0, 192.0],
            Self::Mute => [22.0, 235.0, 52.0, 269.0],
            Self::Volume => [52.0, 233.0, 304.0, 271.0],
            Self::Previous => [177.0, 296.0, 213.0, 334.0],
            Self::PlayPause => [218.0, 296.0, 254.0, 334.0],
            Self::Next => [259.0, 296.0, 295.0, 334.0],
            Self::Capture => [14.0, 356.0, 158.0, 382.0],
            Self::Settings => [168.0, 356.0, 314.0, 382.0],
            Self::Close => [286.0, 9.0, 316.0, 39.0],
        }
    }
}

struct Label {
    text: Text,
    x: f32,
    y: f32,
    alpha: f32,
}

// Analytic spring integration matches the menu's motion at every frame rate.
// These are our own animation parameters, not Apple's proprietary values.
struct Spring {
    value: f32,
    velocity: f32,
    target: f32,
}

impl Spring {
    fn new() -> Self {
        Self { value: 0.0, velocity: 0.0, target: 1.0 }
    }

    fn settle(&mut self) {
        self.value = self.target;
        self.velocity = 0.0;
    }

    fn moving(&self) -> bool {
        (self.value - self.target).abs() > 0.001 || self.velocity.abs() > 0.02
    }

    fn advance(&mut self, dt: f32) -> bool {
        if !self.moving() {
            self.settle();
            return false;
        }
        let dt = dt.clamp(0.0, 0.25);
        let (omega, damping): (f32, f32) = if self.target > 0.5 { (27.0, 0.76) } else { (34.0, 0.90) };
        let frequency = omega * (1.0 - damping * damping).sqrt();
        let decay = (-damping * omega * dt).exp();
        let (sine, cosine) = (frequency * dt).sin_cos();
        let offset = self.value - self.target;
        let velocity = self.velocity;
        self.value = self.target + decay *
            (offset * cosine + (velocity + damping * omega * offset) / frequency * sine);
        self.velocity = decay *
            (velocity * cosine - (damping * omega * velocity + omega * omega * offset) / frequency * sine);
        if !self.moving() {
            self.settle();
        }
        self.moving()
    }
}

pub struct ControlCenter {
    pub sound: bool,
    pub hwnd: HWND,
    pub area: RECT,
    pub front: HWND,
    canvas: Canvas,
    lens: Lens,
    panel: Vector2,
    origin: Vector2,
    dpi: f32,
    dark: bool,
    labels: Vec<Label>,
    glyphs: Vec<Text>,
    endpoint: Option<IAudioEndpointVolume>,
    volume: f32,
    muted: bool,
    volume_text: Text,
    network_name: String,
    network_text: Text,
    connected: bool,
    wireless: bool,
    capture_active: bool,
    poll_dirty: bool,
    network_dirty: bool,
    state_dirty: bool,
    stale: bool,
    backdrop_probe: bool,
    backdrop_ready: bool,
    motion: Spring,
    reduced_motion: bool,
    presentation_dirty: bool,
    closing: bool,
    hot: Option<Hit>,
    keyboard_focus: bool,
    pressed: Option<Hit>,
    pointer_down: bool,
    dragging: bool,
    tracking: bool,
    /// Panel height in points and how far the sound card moves up in the compact Sound panel.
    tall: f32,
    dy: f32,
    /// How strongly each control is lit (0 idle, 0.5 under the pointer, 1 pressed), eased frame by frame.
    glow: [f32; 12],
    /// The volume as drawn: it follows the real volume smoothly, so keyboard volume keys move the thumb too.
    shown: f32,
}

fn network_state() -> (String, bool, bool) {
    match NetworkInformation::GetInternetConnectionProfile() {
        Ok(profile) => {
            let connected = profile.GetNetworkConnectivityLevel()
                .is_ok_and(|level| level != NetworkConnectivityLevel::None);
            let name = profile.ProfileName().map(|name| name.to_string())
                .unwrap_or_else(|_| if connected { "Connected" } else { "Not connected" }.into());
            (name, connected, profile.IsWlanConnectionProfile().unwrap_or(false))
        }
        Err(_) => ("Not connected".into(), false, true),
    }
}

fn fitted_text(gfx: &Gfx, text: &str, width: f32, size: f32) -> Result<Text> {
    let mut chars: Vec<char> = text.chars().collect();
    let full = gfx.layout(text, TEXT_FONT, 400, size)?;
    if full.1.X <= width {
        return Ok(full);
    }
    while !chars.is_empty() {
        chars.pop();
        let label = gfx.layout(&format!("{}…", chars.iter().collect::<String>()), TEXT_FONT, 400, size)?;
        if label.1.X <= width {
            return Ok(label);
        }
    }
    gfx.layout("…", TEXT_FONT, 400, size)
}

impl ControlCenter {
    pub fn new(gfx: &Gfx, at: POINT, front: HWND, endpoint: Option<IAudioEndpointVolume>, sound: bool) -> Result<Self> {
        let dpi = shell::scale();
        let (width, height) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        // Fit the entire panel even on a compact display with high text scaling.
        // The Sound icon opens a compact panel with just the volume; the Control Center icon opens everything.
        let (tall_pts, dy) = if sound { (SOUND_HEIGHT, SOUND_SHIFT) } else { (HEIGHT, 0.0) };
        let s = dpi.min((width as f32 - 16.0) / WIDTH)
            .min(((height - at.y - 8).max(1) as f32) / tall_pts).max(0.5);
        let wide = (WIDTH * s).ceil() as i32;
        let tall = (tall_pts * s).ceil() as i32;
        let left = (at.x - wide).clamp(4, (width - wide - 4).max(4));
        let top = at.y.clamp(4, (height - tall - 4).max(4));
        let margin = (MARGIN * s).ceil() as i32;
        let area = RECT {
            left: (left - margin).max(0),
            top: (top - margin).max(0),
            right: (left + wide + margin).min(width),
            bottom: (top + tall + margin).min(height),
        };
        let panel = Vector2::new((left - area.left) as f32, (top - area.top) as f32);
        let origin = Vector2::new(
            ((at.x - area.left) as f32).clamp(panel.X, panel.X + wide as f32), panel.Y,
        );
        let mut labels = Vec::new();
        let sources: Vec<(&str, f32, f32, f32, i32, f32)> = if sound {
            vec![("Sound", 19.0, 14.0, 14.0, 600, 0.98), ("Output volume", 27.0, 215.0 + dy, 12.0, 600, 0.96)]
        } else { vec![
            ("Control Center", 19.0, 14.0, 14.0, 600, 0.98),
            ("Network", 62.0, 63.0, 12.0, 600, 0.98),
            ("Bluetooth", 217.0, 63.0, 12.0, 600, 0.98),
            ("Device settings", 183.0, 101.0, 10.5, 400, 0.80),
            ("Display", 62.0, 147.0, 12.0, 600, 0.98),
            ("Settings", 62.0, 166.0, 10.0, 400, 0.80),
            ("Dock", 217.0, 147.0, 12.0, 600, 0.98),
            ("Size & effects", 217.0, 166.0, 10.0, 400, 0.80),
            ("Sound", 27.0, 215.0, 12.0, 600, 0.96),
            ("Media", 27.0, 300.0, 12.0, 600, 0.96),
            ("Playback", 27.0, 320.0, 10.0, 400, 0.80),
            ("Capture mode", 43.0, 362.0, 10.5, 500, 0.92),
            ("System Settings", 199.0, 362.0, 10.5, 500, 0.92),
        ] };
        for (text, x, y, size, weight, alpha) in sources {
            labels.push(Label { text: gfx.layout(text, TEXT_FONT, weight, size * s)?, x, y, alpha });
        }
        // Network, Ethernet, Bluetooth, display, dock, speaker, mute, previous,
        // play/pause, next, capture, settings, close. These are real system glyphs.
        let mut glyphs = Vec::new();
        for code in [0xE701, 0xE839, 0xE702, 0xE7F4, 0xECA5, 0xE767, 0xE74F, 0xE892, 0xE768, 0xE893, 0xE722, 0xE713, 0xE711, 0xE992, 0xE993, 0xE994, 0xE995] {
            let text = char::from_u32(code).unwrap().to_string();
            glyphs.push(gfx.layout(&text, ICON_FONT, 400, 14.0 * s)?);
        }
        let (network_name, connected, wireless) = network_state();
        let network_text = fitted_text(gfx, &network_name, 117.0 * s, 10.5 * s)?;
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                macify_winshell::msg::CLASS, w!("Tahoe Control Center"), WS_POPUP,
                area.left, area.top, area.right - area.left, area.bottom - area.top,
                None, None, Some(GetModuleHandleW(None)?.into()), None,
            )?
        };
        unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)? };
        let canvas = gfx.canvas(hwnd, (area.right - area.left) as u32, (area.bottom - area.top) as u32)?;
        let lens = Lens::new(gfx, &canvas)?;
        canvas.set_presentation(gfx, 0.92, Vector2::new(0.0, 0.0), origin, 0.0)?;
        let mut center = Self {
            sound, hwnd, area, front, canvas, lens, panel, origin, dpi: s,
            dark: look::current().dark, labels, glyphs, endpoint,
            volume: -1.0, muted: false,
            volume_text: gfx.layout("", TEXT_FONT, 400, 11.0 * s)?,
            network_name, network_text, connected, wireless,
            capture_active: macify_glass::capture_mode::manual_active(),
            poll_dirty: false, network_dirty: false, state_dirty: true, stale: true,
            backdrop_probe: false, backdrop_ready: false,
            motion: Spring::new(), reduced_motion: false, presentation_dirty: true,
            closing: false, hot: None, keyboard_focus: false, pressed: None, pointer_down: false,
            dragging: false, tracking: false,
            tall: tall_pts, dy, glow: [0.0; 12], shown: 0.0,
        };
        center.refresh_state(gfx, false)?;
        center.shown = if center.muted { 0.0 } else { center.volume.max(0.0) };
        unsafe {
            // A static desktop otherwise lets the main loop sleep indefinitely.
            // Poll audio/capture state several times a second only while this is open, so a volume
            // changed with the keyboard (or in another app) moves the slider here at once.
            SetTimer(Some(hwnd), STATUS_TIMER, 120, None);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
        Ok(center)
    }

    pub fn frame(&mut self, dirty: &[RECT], own: &[RECT]) {
        let (foreign, echo) = sift(dirty, own, self.area);
        self.stale |= foreign;
        if echo && !self.backdrop_probe && !self.closing {
            // A real app update can be wholly contained inside our screen
            // bounds. Compare its captured pixels after a short settle, but
            // don't keep pushing the deadline back with every capture echo.
            self.backdrop_probe = unsafe { SetTimer(Some(self.hwnd), BACKDROP_TIMER, 150, None) } != 0;
        }
    }

    pub fn invalidate(&mut self) {
        self.stale = true;
    }

    pub fn status_changed(&mut self) {
        self.state_dirty = true;
        self.network_dirty = true;
    }

    pub fn set_reduced_motion(&mut self, reduced_motion: bool) {
        self.reduced_motion = reduced_motion;
        if reduced_motion {
            self.motion.settle();
        }
        self.presentation_dirty = true;
    }

    pub fn dismiss(&mut self, reduced_motion: bool) {
        self.closing = true;
        self.pointer_down = false;
        self.dragging = false;
        self.pressed = None;
        self.backdrop_probe = false;
        self.backdrop_ready = false;
        self.motion.target = 0.0;
        self.set_reduced_motion(reduced_motion);
        unsafe {
            let _ = KillTimer(Some(self.hwnd), STATUS_TIMER);
            let _ = KillTimer(Some(self.hwnd), BACKDROP_TIMER);
            if GetCapture() == self.hwnd {
                let _ = ReleaseCapture();
            }
            let _ = EnableWindow(self.hwnd, false);
        }
    }

    pub fn is_closing(&self) -> bool {
        self.closing
    }

    pub fn finished(&self) -> bool {
        self.closing && !self.motion.moving()
    }

    fn refresh_state(&mut self, gfx: &Gfx, network: bool) -> Result<()> {
        let state = self.endpoint.as_ref().and_then(|endpoint| unsafe {
            endpoint.GetMasterVolumeLevelScalar()
                .and_then(|level| endpoint.GetMute().map(|muted| (level, muted.as_bool())))
                .ok()
        });
        if state.is_none() && self.endpoint.take().is_some() {
            // Device removal can invalidate reads before the next interaction.
            // Force the caption to update even if the previous volume was 0%.
            self.state_dirty = true;
        }
        let (level, muted) = state.unwrap_or((0.0, false));
        let caption = if self.endpoint.is_none() {
            "Unavailable".into()
        } else if muted {
            "Muted".into()
        } else {
            format!("{}%", (level * 100.0).round() as u32)
        };
        if (level - self.volume).abs() >= 0.001 || muted != self.muted || self.state_dirty {
            self.volume = level.clamp(0.0, 1.0);
            self.muted = muted;
            self.volume_text = gfx.layout(&caption, TEXT_FONT, 400, 11.0 * self.dpi)?;
            self.stale = true;
        }
        let capture_active = macify_glass::capture_mode::manual_active();
        self.stale |= capture_active != self.capture_active;
        self.capture_active = capture_active;
        if network {
            let (name, connected, wireless) = network_state();
            if name != self.network_name || connected != self.connected || wireless != self.wireless {
                self.network_text = fitted_text(gfx, &name, 117.0 * self.dpi, 10.5 * self.dpi)?;
                self.network_name = name;
                self.connected = connected;
                self.wireless = wireless;
                self.stale = true;
            }
        }
        self.state_dirty = false;
        Ok(())
    }

    fn presentation(&self) -> (f32, Vector2, f32) {
        let progress = self.motion.value;
        ((0.92 + 0.08 * progress).max(0.01), Vector2::new(0.0, (progress - 1.0) * 5.0 * self.dpi), (progress / 0.75).clamp(0.0, 1.0))
    }

    fn local_point(&self, x: f32, y: f32) -> (f32, f32) {
        let (scale, offset, _) = self.presentation();
        (
            (self.origin.X + (x - self.origin.X - offset.X) / scale - self.panel.X) / self.dpi,
            (self.origin.Y + (y - self.origin.Y - offset.Y) / scale - self.panel.Y) / self.dpi,
        )
    }

    fn inside(&self, x: f32, y: f32) -> bool {
        (0.0..WIDTH).contains(&x) && (0.0..self.tall).contains(&y)
    }

    /// The compact Sound panel only has the mute button and the volume slider.
    fn available(&self, hit: Hit) -> bool {
        !self.sound || matches!(hit, Hit::Mute | Hit::Volume)
    }

    fn enabled(&self, hit: Hit) -> bool {
        self.available(hit) && (!matches!(hit, Hit::Mute | Hit::Volume) || self.endpoint.is_some())
    }

    fn bounds(&self, hit: Hit) -> [f32; 4] {
        let mut bounds = hit.bounds();
        if self.sound && matches!(hit, Hit::Mute | Hit::Volume) {
            bounds[1] += self.dy;
            bounds[3] += self.dy;
        }
        bounds
    }

    /// Hover glows and the volume thumb ease toward where they belong, so nothing jumps.
    /// True while anything is still on its way.
    fn ease(&mut self, dt: f32) -> bool {
        let k = if self.reduced_motion { 1.0 } else { 1.0 - (-dt.clamp(0.0, 0.1) * 22.0).exp() };
        let mut moving = false;
        for (index, hit) in Hit::ORDER.into_iter().enumerate() {
            let target = if self.hot == Some(hit) { if self.pressed == Some(hit) { 1.0 } else { 0.5 } } else { 0.0 };
            let diff = target - self.glow[index];
            if diff.abs() > 0.004 {
                self.glow[index] += diff * k;
                moving = true;
            } else if diff != 0.0 {
                self.glow[index] = target;
                moving = true;
            }
        }
        let want = if self.muted { 0.0 } else { self.volume.max(0.0) };
        let diff = want - self.shown;
        if self.dragging || self.reduced_motion || diff.abs() <= 0.002 {
            if diff != 0.0 {
                self.shown = want;
                moving = true;
            }
        } else {
            self.shown += diff * k;
            moving = true;
        }
        moving
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        Hit::ORDER.into_iter().find(|&hit| {
            let [left, top, right, bottom] = self.bounds(hit);
            self.enabled(hit) && x >= left && x < right && y >= top && y < bottom
        })
    }

    pub fn tick(&mut self, gfx: &Gfx, capture: &Capture, dt: f32) -> Result<bool> {
        if self.backdrop_ready && !self.closing {
            self.backdrop_ready = false;
            let focus = RECT {
                left: self.panel.X as i32,
                top: self.panel.Y as i32,
                right: (self.panel.X + WIDTH * self.dpi).ceil() as i32,
                bottom: (self.panel.Y + self.tall * self.dpi).ceil() as i32,
            };
            match self.lens.changed(gfx, capture, self.area, focus)? {
                Some(changed) => {
                    self.backdrop_probe = false;
                    self.stale |= changed;
                }
                None => {
                    self.backdrop_probe = unsafe { SetTimer(Some(self.hwnd), BACKDROP_TIMER, 16, None) } != 0;
                }
            }
        }
        let was_moving = self.motion.moving();
        let moving = if self.reduced_motion { self.motion.settle(); false } else { self.motion.advance(dt) };
        if was_moving || self.presentation_dirty {
            let (scale, offset, opacity) = self.presentation();
            self.canvas.set_presentation(gfx, scale, offset, self.origin, opacity)?;
            self.presentation_dirty = false;
        }
        if self.state_dirty || self.poll_dirty {
            let network = self.poll_dirty && self.network_dirty;
            self.refresh_state(gfx, network)?;
            if network {
                self.network_dirty = false;
            }
            self.poll_dirty = false;
        }
        let animating = self.ease(dt);
        if animating {
            self.stale = true;
        }
        if !self.stale {
            return Ok(moving);
        }
        self.stale = false;
        let s = self.dpi;
        let (left, top) = (self.panel.X, self.panel.Y);
        let look = look::current();
        self.dark = look.dark;
        // A control panel needs diffuse separation from busy app content; it carries text, so it
        // does not adapt to the backdrop either.
        let scene = Scene::new([self.canvas.width as f32, self.canvas.height as f32], s, look).with(
            Shape::rounded(
                [left + WIDTH * s / 2.0, top + self.tall * s / 2.0],
                [WIDTH * s / 2.0, self.tall * s / 2.0],
                24.0 * s,
            )
            .frost(0.88)
            .adapt(0.0),
        );
        self.lens.draw(gfx, capture, &self.canvas, self.area, &scene)?;
        let tone = if self.dark { 1.0 } else { 0.06 };
        let point = |x: f32, y: f32| Vector2::new(left + x * s, top + y * s);
        let rounded = |bounds: [f32; 4], radius: f32| D2D1_ROUNDED_RECT {
            rect: rect(left + bounds[0] * s, top + bounds[1] * s, left + bounds[2] * s, top + bounds[3] * s),
            radiusX: radius * s, radiusY: radius * s,
        };
        let (sound, dy) = (self.sound, self.dy);
        self.canvas.paint(gfx, |dc| unsafe {
            // Keep the rim's refraction while limiting scene contrast beneath
            // text. The old 10%-frost pane showed underlying labels through
            // the controls, making both layers difficult to read.
            let tint = if self.dark { color(0.085, 0.090, 0.105, 0.66) }
                else { color(0.97, 0.975, 0.985, 0.62) };
            dc.FillRoundedRectangle(&rounded([1.0, 1.0, WIDTH - 1.0, self.tall - 1.0], 23.0), gfx.ink(tint));
            let cards: Vec<[f32; 4]> = if sound {
                vec![[14.0, 202.0 + dy, 314.0, 279.0 + dy]]
            } else {
                vec![
                    Hit::Network.bounds(), Hit::Bluetooth.bounds(), Hit::Display.bounds(), Hit::Dock.bounds(),
                    [14.0, 202.0, 314.0, 279.0], [14.0, 289.0, 314.0, 344.0],
                ]
            };
            for bounds in cards {
                let shape = rounded(bounds, 16.0);
                dc.FillRoundedRectangle(&shape, gfx.ink(color(1.0, 1.0, 1.0, if self.dark { 0.095 } else { 0.42 })));
                dc.DrawRoundedRectangle(&shape, gfx.ink(color(1.0, 1.0, 1.0, if self.dark { 0.075 } else { 0.38 })), 0.7 * s, None);
            }
            if !sound {
                for hit in [Hit::Capture, Hit::Settings] {
                    dc.FillRoundedRectangle(&rounded(hit.bounds(), 14.0), gfx.ink(color(tone, tone, tone, 0.055)));
                }
                if self.capture_active {
                    dc.FillRoundedRectangle(&rounded(Hit::Capture.bounds(), 14.0), gfx.ink(color(ACCENT[0], ACCENT[1], ACCENT[2], 0.22)));
                }
            }
            // Each control lights up and fades out smoothly (see `ease`).
            for (index, hit) in Hit::ORDER.into_iter().enumerate() {
                if self.glow[index] < 0.003 || !self.available(hit) {
                    continue;
                }
                let radius = if matches!(hit, Hit::Network | Hit::Bluetooth | Hit::Display | Hit::Dock) { 16.0 } else { 13.0 };
                dc.FillRoundedRectangle(&rounded(self.bounds(hit), radius), gfx.ink(color(tone, tone, tone, 0.10 * self.glow[index])));
            }
            if let (Some(hit), true) = (self.hot, self.keyboard_focus) {
                let radius = if matches!(hit, Hit::Network | Hit::Bluetooth | Hit::Display | Hit::Dock) { 16.0 } else { 13.0 };
                dc.DrawRoundedRectangle(&rounded(self.bounds(hit), radius), gfx.ink(color(ACCENT[0], ACCENT[1], ACCENT[2], 0.80)), 1.5 * s, None);
            }
            for label in &self.labels {
                dc.DrawTextLayout(point(label.x, label.y), &label.text.0,
                    gfx.ink(color(tone, tone, tone, label.alpha)), D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
            if !sound {
                dc.DrawTextLayout(point(28.0, 101.0), &self.network_text.0,
                    gfx.ink(color(tone, tone, tone, 0.80)), D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
            dc.DrawTextLayout(point(300.0 - self.volume_text.1.X / s, 216.0 + dy), &self.volume_text.0,
                gfx.ink(color(tone, tone, tone, 0.80)), D2D1_DRAW_TEXT_OPTIONS_NONE);

            // Small circular status badges sit on the clear tiles. Bluetooth
            // remains neutral because this tile opens settings, not a fake toggle.
            if !sound {
                for (x, y, colored) in [(40.0, 73.0, self.connected), (195.0, 73.0, false), (40.0, 164.0, false), (195.0, 164.0, false)] {
                    let badge = D2D1_ELLIPSE { point: point(x, y), radiusX: 13.0 * s, radiusY: 13.0 * s };
                    let fill = if colored { color(ACCENT[0], ACCENT[1], ACCENT[2], 0.95) } else { color(tone, tone, tone, 0.10) };
                    dc.FillEllipse(&badge, gfx.ink(fill));
                }
            }
            let volume_opacity = if self.endpoint.is_some() { 1.0 } else { 0.35 };
            dc.FillRoundedRectangle(&rounded([55.0, 242.0 + dy, 301.0, 262.0 + dy], 10.0), gfx.ink(color(tone, tone, tone, 0.13 * volume_opacity)));
            let filled = self.shown.clamp(0.0, 1.0);
            let thumb = VOLUME_START + VOLUME_SPAN * filled;
            if filled > 0.0 {
                dc.FillRoundedRectangle(&rounded([55.0, 242.0 + dy, thumb + 10.0, 262.0 + dy], 10.0),
                    gfx.ink(color(1.0, 1.0, 1.0, 0.88 * volume_opacity)));
            }
            // the thumb swells a little while it is held
            let grip = if self.dragging { 10.5 } else { 9.0 };
            let thumb_shape = D2D1_ELLIPSE { point: point(thumb, 252.0 + dy), radiusX: grip * s, radiusY: grip * s };
            dc.FillEllipse(&thumb_shape,
                gfx.ink(color(1.0, 1.0, 1.0, 0.96 * volume_opacity)));
            dc.DrawEllipse(&thumb_shape, gfx.ink(color(0.0, 0.0, 0.0, 0.10 * volume_opacity)), 0.65 * s, None);
            // the speaker shows how loud it is: off, low, medium, high
            let speaker = if self.muted { 6 } else if filled < 0.01 { 13 } else if filled < 0.34 { 14 } else if filled < 0.67 { 15 } else { 16 };
            let mut icons: Vec<(usize, f32, f32, f32, f32)> = vec![(speaker, 37.0, 252.0 + dy, tone, volume_opacity)];
            if !sound {
                icons.extend([
                    (if self.wireless { 0 } else { 1 }, 40.0, 73.0, if self.connected { 1.0 } else { tone }, 0.98),
                    (2, 195.0, 73.0, tone, 0.92), (3, 40.0, 164.0, tone, 0.92), (4, 195.0, 164.0, tone, 0.92),
                    (7, 195.0, 315.0, tone, 0.94), (8, 236.0, 315.0, tone, 0.98), (9, 277.0, 315.0, tone, 0.94),
                    (10, 29.0, 369.0, tone, 0.86), (11, 184.0, 369.0, tone, 0.86), (12, 301.0, 24.0, tone, 0.64),
                ]);
            }
            for (index, x, y, shade, alpha) in icons {
                let glyph = &self.glyphs[index];
                let middle = point(x, y);
                dc.DrawTextLayout(Vector2::new(middle.X - glyph.1.X / 2.0, middle.Y - glyph.1.Y / 2.0),
                    &glyph.0, gfx.ink(color(shade, shade, shade, alpha)), D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
            Ok(())
        })?;
        self.canvas.present(0)?;
        Ok(moving || animating)
    }

    fn set_volume(&mut self, value: f32) {
        let value = value.clamp(0.0, 1.0);
        if let Some(endpoint) = &self.endpoint {
            let result = unsafe {
                endpoint.SetMasterVolumeLevelScalar(value, std::ptr::null())
                    .and_then(|_| endpoint.SetMute(false, std::ptr::null()))
            };
            if result.is_ok() {
                self.volume = value;
                self.muted = false;
            } else {
                // A device can disappear while the panel is open. Disable its
                // controls without terminating the dock or inventing a value.
                self.endpoint = None;
            }
            self.state_dirty = true;
            self.stale = true;
        }
    }

    fn activate(&mut self, hit: Hit) -> Reply {
        match hit {
            Hit::Network => Reply::Act(Action::Open(if self.wireless { "ms-settings:network-wifi" } else { "ms-settings:network-status" })),
            Hit::Bluetooth => Reply::Act(Action::Open("ms-settings:bluetooth")),
            Hit::Display => Reply::Act(Action::Open("ms-settings:display")),
            Hit::Dock => Reply::Act(Action::Settings("dock")),
            Hit::Capture => Reply::Act(Action::ScreenshotMode),
            Hit::Settings => Reply::Act(Action::Open("ms-settings:")),
            Hit::Close => Reply::Dismiss(true),
            Hit::Mute => {
                if let Some(endpoint) = &self.endpoint {
                    let result = unsafe { endpoint.GetMute().and_then(|muted| endpoint.SetMute(!muted.as_bool(), std::ptr::null())) };
                    if result.is_err() {
                        self.endpoint = None;
                    }
                    self.state_dirty = true;
                    self.stale = true;
                }
                Reply::Done(0)
            }
            Hit::Previous | Hit::PlayPause | Hit::Next => {
                match hit {
                    Hit::Previous => shell::press(&[VK_MEDIA_PREV_TRACK]),
                    Hit::Next => shell::press(&[VK_MEDIA_NEXT_TRACK]),
                    _ => shell::press(&[VK_MEDIA_PLAY_PAUSE]),
                }
                Reply::Done(0)
            }
            Hit::Volume => Reply::Done(0),
        }
    }

    fn step(&mut self, forward: bool) {
        let order = Hit::ORDER;
        let mut index = self.hot.and_then(|hit| order.iter().position(|&item| item == hit))
            .unwrap_or(if forward { order.len() - 1 } else { 0 });
        for _ in 0..order.len() {
            index = if forward { (index + 1) % order.len() } else { (index + order.len() - 1) % order.len() };
            if self.enabled(order[index]) {
                self.hot = Some(order[index]);
                self.keyboard_focus = true;
                self.stale = true;
                return;
            }
        }
    }

    pub fn message(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Result<Reply> {
        if self.closing {
            return Ok(match msg {
                WM_NCHITTEST => Reply::Done(HTTRANSPARENT as isize),
                WM_ACTIVATE | WM_CLOSE | WM_CANCELMODE | WM_MOUSEMOVE | WM_MOUSELEAVE | WM_MOUSEWHEEL |
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP | WM_KEYDOWN | WM_CAPTURECHANGED => Reply::Done(0),
                _ => Reply::Pass,
            });
        }
        let mut raw_x = (lparam.0 & 0xFFFF) as i16 as f32;
        let mut raw_y = (lparam.0 >> 16 & 0xFFFF) as i16 as f32;
        if matches!(msg, WM_NCHITTEST | WM_MOUSEWHEEL) {
            raw_x -= self.area.left as f32;
            raw_y -= self.area.top as f32;
        }
        let (x, y) = self.local_point(raw_x, raw_y);
        Ok(match msg {
            WM_NCHITTEST => Reply::Done(if self.inside(x, y) { HTCLIENT as isize } else { HTTRANSPARENT as isize }),
            WM_TIMER if wparam.0 == STATUS_TIMER => {
                self.poll_dirty = true;
                Reply::Done(0)
            }
            WM_TIMER if wparam.0 == BACKDROP_TIMER => {
                let _ = unsafe { KillTimer(Some(self.hwnd), BACKDROP_TIMER) };
                self.backdrop_ready = true;
                Reply::Done(0)
            }
            WM_ACTIVATE if wparam.0 & 0xFFFF == WA_INACTIVE as usize => Reply::Dismiss(false),
            WM_CANCELMODE | WM_CLOSE => Reply::Dismiss(true),
            WM_MOUSEMOVE => {
                self.stale |= self.keyboard_focus;
                self.keyboard_focus = false;
                if !self.tracking {
                    self.tracking = true;
                    let mut tracking = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd, dwHoverTime: 0,
                    };
                    unsafe { TrackMouseEvent(&mut tracking)? };
                }
                if self.dragging {
                    self.set_volume((x - VOLUME_START) / VOLUME_SPAN);
                }
                let hot = if self.dragging { Some(Hit::Volume) } else { self.hit(x, y) };
                self.stale |= hot != self.hot;
                self.hot = hot;
                Reply::Done(0)
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                if !self.dragging {
                    self.stale |= self.hot.is_some();
                    self.hot = None;
                }
                Reply::Done(0)
            }
            WM_LBUTTONDOWN => {
                self.keyboard_focus = false;
                if !self.inside(x, y) {
                    return Ok(Reply::Dismiss(true));
                }
                self.pointer_down = true;
                self.pressed = self.hit(x, y);
                self.hot = self.pressed;
                self.dragging = self.pressed == Some(Hit::Volume);
                self.stale = true;
                unsafe { SetCapture(self.hwnd) };
                if self.dragging {
                    self.set_volume((x - VOLUME_START) / VOLUME_SPAN);
                }
                Reply::Done(0)
            }
            WM_LBUTTONUP => {
                // Ignore the release of the click that opened Control Center.
                if !self.pointer_down {
                    return Ok(Reply::Done(0));
                }
                let pressed = self.pressed.take();
                let dragging = self.dragging;
                self.pointer_down = false;
                self.dragging = false;
                self.stale = true;
                unsafe {
                    if GetCapture() == self.hwnd {
                        let _ = ReleaseCapture();
                    }
                }
                if dragging {
                    self.set_volume((x - VOLUME_START) / VOLUME_SPAN);
                    Reply::Done(0)
                } else if let Some(hit) = pressed.filter(|&hit| self.hit(x, y) == Some(hit)) {
                    self.activate(hit)
                } else {
                    Reply::Done(0)
                }
            }
            WM_RBUTTONDOWN | WM_RBUTTONUP => Reply::Done(0),
            WM_CAPTURECHANGED => {
                self.pointer_down = false;
                self.dragging = false;
                self.pressed = None;
                self.stale = true;
                Reply::Done(0)
            }
            WM_MOUSEWHEEL => {
                if self.endpoint.is_some() && (14.0..314.0).contains(&x) && (202.0 + self.dy..279.0 + self.dy).contains(&y) {
                    let delta = (wparam.0 >> 16) as i16 as f32 / 120.0;
                    self.set_volume(self.volume + delta * 0.03);
                }
                Reply::Done(0)
            }
            WM_KEYDOWN => match VIRTUAL_KEY(wparam.0 as u16) {
                VK_ESCAPE => Reply::Dismiss(true),
                VK_RETURN | VK_SPACE => self.hot.map_or(Reply::Done(0), |hit| self.activate(hit)),
                VK_TAB => {
                    self.step(unsafe { GetKeyState(VK_SHIFT.0 as i32) } >= 0);
                    Reply::Done(0)
                }
                key @ (VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) if self.hot == Some(Hit::Volume) => {
                    self.set_volume(self.volume + if matches!(key, VK_RIGHT | VK_UP) { 0.03 } else { -0.03 });
                    Reply::Done(0)
                }
                key @ (VK_HOME | VK_END) if self.hot == Some(Hit::Volume) => {
                    self.set_volume(if key == VK_HOME { 0.0 } else { 1.0 });
                    Reply::Done(0)
                }
                key @ (VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) => {
                    self.step(matches!(key, VK_RIGHT | VK_DOWN));
                    Reply::Done(0)
                }
                _ => Reply::Done(0),
            },
            _ => Reply::Pass,
        })
    }
}

impl Drop for ControlCenter {
    fn drop(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), STATUS_TIMER);
            let _ = KillTimer(Some(self.hwnd), BACKDROP_TIMER);
            if GetCapture() == self.hwnd {
                let _ = ReleaseCapture();
            }
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
