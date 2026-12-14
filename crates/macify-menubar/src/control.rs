//! Control Center in the style of macOS Tahoe: separate pieces of Liquid Glass (a Wi-Fi pill, a Bluetooth
//! pill, a Now Playing tile, round buttons, a Display and a Sound slider) floating over the desktop, each
//! one real glass. The Volume icon of the menu bar opens only the Sound piece. This window never opens
//! Explorer's tray or Quick Settings; what needs Windows' own settings opens them, and says so.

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
    gfx::{Canvas, Capture, Gfx, ICON_FONT, Lens, TEXT_FONT, color, rect, live_change, sift},
    look,
};
use macify_winshell::shell::{self, Action, Reply};

use crate::sys;

const WIDTH: f32 = 404.0;
// (the Edit Controls button was removed: the panel ends 12 pt below the Sound piece)
const HEIGHT: f32 = 434.0;
/// Where the Sound piece is, and how tall the compact panel is that holds only it.
const SOUND_TOP: f32 = 362.0;
const SOUND_PANEL: f32 = 84.0;
const MARGIN: f32 = 32.0;
const STATUS_TIMER: usize = 5;
const BACKDROP_TIMER: usize = 6;
const ACCENT: [f32; 3] = [0.04, 0.48, 1.0];
/// The slider tracks: left end, and right end of the Display and of the Sound slider.
const TRACK_LEFT: f32 = 46.0;
const DISPLAY_RIGHT: f32 = 358.0;
const SOUND_RIGHT: f32 = 332.0;
/// The entrance: each row of pieces takes `APPEAR` seconds, the next one starts `ROW_DELAY` later.
const APPEAR: f32 = 0.32;
const ROW_DELAY: f32 = 0.035;
type Text = (IDWriteTextLayout, Vector2);

/// 0 .. 1 with a small overshoot past 1 near the end.
fn ease_out_back(t: f32) -> f32 {
    let (c1, c3) = (1.2f32, 2.2f32);
    1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    WifiToggle,
    BluetoothToggle,
    Previous,
    PlayPause,
    Next,
    Mute,
    Volume,
    Output,
    Brightness,
   Mission,
    Capture,
    Appearance,
    DockButton,
    Focus,
    Wifi,
    Bluetooth,
    Nearby,
}

impl Hit {
    /// In the order they are tried: the small things sitting on a piece come before the piece.
    const ALL: [Self; 17] = [
        Self::WifiToggle, Self::BluetoothToggle, Self::Previous, Self::PlayPause, Self::Next, Self::Mute,
        Self::Volume, Self::Output, Self::Brightness, Self::Mission, Self::Capture,
        Self::Appearance, Self::DockButton, Self::Focus, Self::Wifi, Self::Bluetooth, Self::Nearby,
    ];

    fn index(self) -> usize {
        Self::ALL.iter().position(|&hit| hit == self).unwrap_or(0)
    }

    fn bounds(self) -> [f32; 4] {
        match self {
            Self::WifiToggle => [22.0, 22.0, 62.0, 62.0],
            Self::BluetoothToggle => [22.0, 92.0, 62.0, 132.0],
            Self::Previous => [230.0, 102.0, 266.0, 140.0],
            Self::PlayPause => [276.0, 102.0, 320.0, 140.0],
            Self::Next => [330.0, 102.0, 366.0, 140.0],
            Self::Mute => [14.0, 384.0, 46.0, 424.0],
            Self::Volume => [TRACK_LEFT - 4.0, 392.0, SOUND_RIGHT + 4.0, 416.0],
            Self::Output => [350.0, 386.0, 386.0, 420.0],
            Self::Brightness => [TRACK_LEFT - 4.0, 322.0, DISPLAY_RIGHT + 4.0, 346.0],
           Self::Mission => [204.0, 152.0, 264.0, 212.0],
            Self::Capture => [332.0, 152.0, 392.0, 212.0],
            Self::Appearance => [12.0, 222.0, 72.0, 282.0],
            Self::DockButton => [82.0, 222.0, 142.0, 282.0],
            Self::Focus => [152.0, 222.0, 392.0, 282.0],
            Self::Wifi => [12.0, 12.0, 194.0, 72.0],
            Self::Bluetooth => [12.0, 82.0, 194.0, 142.0],
            Self::Nearby => [12.0, 152.0, 194.0, 212.0],
        }
    }

    /// The corner radius of the piece a press lights up.
    fn radius(self) -> f32 {
        match self {
            Self::Wifi | Self::Bluetooth | Self::Nearby | Self::Focus | Self::Mission | Self::Capture | Self::Appearance | Self::DockButton => 30.0,
           Self::WifiToggle | Self::BluetoothToggle => 20.0,
            Self::Output => 17.0,
            Self::Mute => 14.0,
            _ => 18.0,
        }
    }
}

/// The glass pieces: rectangle, corner radius, and whether the Sound-only panel shows it.
const GLASS: [([f32; 4], f32, bool); 11] = [
    ([12.0, 12.0, 194.0, 72.0], 30.0, false),
    ([12.0, 82.0, 194.0, 142.0], 30.0, false),
    ([12.0, 152.0, 194.0, 212.0], 30.0, false),
    ([204.0, 12.0, 392.0, 142.0], 28.0, false),
    ([204.0, 152.0, 264.0, 212.0], 30.0, false),
    ([332.0, 152.0, 392.0, 212.0], 30.0, false),
    ([12.0, 222.0, 72.0, 282.0], 30.0, false),
    ([82.0, 222.0, 142.0, 282.0], 30.0, false),
    ([152.0, 222.0, 392.0, 282.0], 30.0, false),
    ([12.0, 292.0, 392.0, 352.0], 22.0, false),
    ([12.0, SOUND_TOP, 392.0, SOUND_TOP + 60.0], 22.0, true),
];

/// Glyphs of the system icon font, in the order of `ControlCenter::glyphs`.
#[derive(Clone, Copy)]
enum Gl {
    Wifi,
    Ethernet,
    Bluetooth,
    Share,
    Mission,
    Camera,
    Appearance,
    Display,
    Moon,
    SunSmall,
    SunBig,
    Headphones,
    Mute,
    Speaker,
    Previous,
    Next,
    Play,
    Pause,
    Music,
}

const GLYPHS: [(u32, f32); 19] = [
    (0xE701, 17.0), (0xE839, 17.0), (0xE702, 17.0), (0xE72D, 17.0), (0xE7C4, 19.0), (0xE722, 19.0), (0xE771, 19.0),
    (0xE7F4, 19.0), (0xE708, 19.0), (0xE706, 11.0), (0xE706, 17.0), (0xE7F6, 15.0), (0xE74F, 15.0), (0xE767, 15.0),
    (0xE892, 15.0), (0xE893, 15.0), (0xE768, 19.0), (0xE769, 19.0), (0xE8D6, 20.0),
];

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
    /// The display whose brightness slider was opened.
    monitor: isize,
    canvas: Canvas,
    lens: Lens,
    panel: Vector2,
    origin: Vector2,
    dpi: f32,
    dark: bool,
    glyphs: Vec<Text>,
    titles: Vec<Text>,
    endpoint: Option<IAudioEndpointVolume>,
    volume: f32,
    muted: bool,
    network_name: String,
    connected: bool,
    wireless: bool,
    capture_active: bool,
    /// The system as the worker thread last saw it, and the texts made from it.
    snap: sys::Snapshot,
    net_text: Text,
    bluetooth_text: Text,
    media_title: Text,
    media_artist: Text,
    poll_dirty: bool,
    network_dirty: bool,
    state_dirty: bool,
    stale: bool,
    /// When this surface last drew its glass (see `live_change`).
    drawn_at: std::time::Instant,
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
    drag: Option<Hit>,
    tracking: bool,
    /// Panel height in points and how far the Sound piece moves up in the compact Sound panel.
    tall: f32,
    dy: f32,
    /// How strongly each control is lit (0 idle, 0.5 under the pointer, 1 pressed), eased frame by frame.
    glow: [f32; 17],
    /// The sliders as drawn: they follow the real values smoothly.
    shown: f32,
    bright_shown: f32,
    /// Pending slider value and when it was requested. DDC/CI can lag behind gestures.
    bright_want: Option<(f32, std::time::Instant)>,
    /// Seconds since the panel opened (the pieces come in row by row).
    age: f32,
    /// Wi-Fi, Bluetooth and screenshot mode as drawn: their blue fades in and out instead of switching.
    lit: [f32; 3],
    /// The slider knobs as drawn (Display, Sound): they grow while held.
    grips: [f32; 2],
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

fn fitted_text(gfx: &Gfx, text: &str, width: f32, size: f32, weight: i32) -> Result<Text> {
    let mut chars: Vec<char> = text.chars().collect();
    let full = gfx.layout(text, TEXT_FONT, weight, size)?;
    if full.1.X <= width {
        return Ok(full);
    }
    while !chars.is_empty() {
        chars.pop();
        let label = gfx.layout(&format!("{}…", chars.iter().collect::<String>()), TEXT_FONT, weight, size)?;
        if label.1.X <= width {
            return Ok(label);
        }
    }
    gfx.layout("…", TEXT_FONT, weight, size)
}

fn panel_scale(screen: RECT, top: i32, dpi: f32, tall_pts: f32) -> f32 {
    dpi.min((screen.right - screen.left - 16) as f32 / WIDTH)
        .min((screen.bottom - top - 8) as f32 / tall_pts)
        .max(0.5)
}

impl ControlCenter {
    pub fn new(gfx: &Gfx, at: POINT, front: HWND, endpoint: Option<IAudioEndpointVolume>, sound: bool) -> Result<Self> {
        let display = macify_glass::monitors::at(at);
        let monitor = display.handle.0 as isize;
        // The Volume icon opens just the Sound piece; the Control Center icon opens everything.
        let (tall_pts, dy) = if sound { (SOUND_PANEL, 12.0 - SOUND_TOP) } else { (HEIGHT, 0.0) };
        // Fit the entire panel even on a compact display with high text scaling.
        let s = panel_scale(display.rect, at.y, display.scale(), tall_pts);
        let wide = (WIDTH * s).ceil() as i32;
        let tall = (tall_pts * s).ceil() as i32;
        let (pos, area) = crate::panel_bounds(
            display.rect, POINT { x: at.x - wide, y: at.y }, wide, tall, (MARGIN * s).ceil() as i32,
        );
        let panel = Vector2::new((pos.x - area.left) as f32, (pos.y - area.top) as f32);
        let origin = Vector2::new(
            ((at.x - area.left) as f32).clamp(panel.X, panel.X + wide as f32), panel.Y,
        );
        let mut glyphs = Vec::new();
        for (code, size) in GLYPHS {
            let text = char::from_u32(code).unwrap().to_string();
            glyphs.push(gfx.layout(&text, ICON_FONT, 400, size * s)?);
        }
        let mut titles = Vec::new();
        for (text, size, weight) in [
            ("Wi-Fi", 13.0, 650), ("Bluetooth", 13.0, 650), ("Nearby Sharing", 12.5, 650), ("Settings", 11.0, 400),
            ("Focus", 13.0, 650), ("Display", 12.5, 650), ("Sound", 12.5, 650), ("Edit Controls", 12.5, 600),
            ("Not Playing", 13.0, 650),
        ] {
            titles.push(gfx.layout(text, TEXT_FONT, weight, size * s)?);
        }
        let (network_name, connected, wireless) = network_state();
        let net_text = fitted_text(gfx, &network_name, 104.0 * s, 11.0 * s, 400)?;
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                macify_winshell::msg::CLASS, w!("Tahoe Control Center"), WS_POPUP,
                area.left, area.top, area.right - area.left, area.bottom - area.top,
                None, None, Some(GetModuleHandleW(None)?.into()), None,
            )?
        };
        macify_core::zorder::set_layer(hwnd, macify_core::zorder::Layer::Menu);
        unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)? };
        let canvas = gfx.canvas(hwnd, (area.right - area.left) as u32, (area.bottom - area.top) as u32)?;
        let lens = Lens::new(gfx, &canvas)?;
        canvas.set_presentation(gfx, 0.92, Vector2::new(0.0, 0.0), origin, 0.0)?;
        let mut center = Self {
            sound, hwnd, area, front, monitor, canvas, lens, panel, origin, dpi: s,
            dark: look::current().dark, glyphs, titles, endpoint,
            volume: -1.0, muted: false,
            network_name, connected, wireless,
            capture_active: macify_glass::capture_mode::recording(),
            snap: sys::snapshot(monitor),
            net_text,
            bluetooth_text: gfx.layout("", TEXT_FONT, 400, 11.0 * s)?,
            media_title: gfx.layout("", TEXT_FONT, 650, 13.0 * s)?,
            media_artist: gfx.layout("", TEXT_FONT, 400, 11.0 * s)?,
            poll_dirty: false, network_dirty: false, state_dirty: true, stale: true, drawn_at: std::time::Instant::now(),
            backdrop_probe: false, backdrop_ready: false,
            motion: Spring::new(), reduced_motion: false, presentation_dirty: true,
            closing: false, hot: None, keyboard_focus: false, pressed: None, pointer_down: false,
            drag: None, tracking: false,
            tall: tall_pts, dy, glow: [0.0; 17], shown: 0.0, bright_shown: 0.5, bright_want: None, age: 0.0, lit: [0.0; 3], grips: [9.6; 2],
        };
        center.refresh_state(gfx, false)?;
        center.shown = if center.muted { 0.0 } else { center.volume.max(0.0) };
        center.bright_shown = center.snap.brightness.unwrap_or(0.5);
        unsafe {
            // A static desktop otherwise lets the main loop sleep indefinitely.
            // Poll the system several times a second only while this is open, so a volume changed with
            // the keyboard (or in another app) moves the slider here at once.
            SetTimer(Some(hwnd), STATUS_TIMER, 120, None);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
        Ok(center)
    }

    pub fn frame(&mut self, dirty: &[RECT], own: &[RECT]) {
        let (foreign, echo) = sift(dirty, own, self.area);
        self.stale |= live_change(foreign, echo, self.drawn_at);
        if echo && !self.backdrop_probe && !self.closing {
            // A real app update can be wholly contained inside our screen
            // bounds. Compare its captured pixels after a short settle, but
            // don't keep pushing the deadline back with every capture echo.
            self.backdrop_probe = unsafe { SetTimer(Some(self.hwnd), BACKDROP_TIMER, 16, None) } != 0;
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
        self.drag = None;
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
            self.state_dirty = true;
        }
        let (level, muted) = state.unwrap_or((0.0, false));
        if (level - self.volume).abs() >= 0.001 || muted != self.muted || self.state_dirty {
            self.volume = level.clamp(0.0, 1.0);
            self.muted = muted;
            self.stale = true;
        }
        let capture_active = macify_glass::capture_mode::recording();
        self.stale |= capture_active != self.capture_active;
        self.capture_active = capture_active;
        if network {
            let (name, connected, wireless) = network_state();
            if name != self.network_name || connected != self.connected || wireless != self.wireless {
                self.net_text = fitted_text(gfx, &name, 104.0 * self.dpi, 11.0 * self.dpi, 400)?;
                self.network_name = name;
                self.connected = connected;
                self.wireless = wireless;
                self.stale = true;
            }
        }
        // the radios, the music and the brightness, as the worker thread last read them
        let snap = sys::snapshot(self.monitor);
        if let Some((want, sent)) = self.bright_want
            && self.drag != Some(Hit::Brightness)
            && (snap.brightness.is_none_or(|level| (level - want).abs() <= 0.005)
                || sent.elapsed() >= std::time::Duration::from_secs(2))
        {
            // A wheel or keyboard adjustment has no mouse-up to clear it.
            self.bright_want = None;
        }
        if snap != self.snap || self.state_dirty {
            let s = self.dpi;
            if snap.bluetooth != self.snap.bluetooth || self.state_dirty {
                let text = match snap.bluetooth {
                    Some(true) => "On",
                    Some(false) => "Off",
                    None => "Settings",
                };
                self.bluetooth_text = gfx.layout(text, TEXT_FONT, 400, 11.0 * s)?;
            }
            if snap.media != self.snap.media || self.state_dirty {
                let (title, artist) = snap.media.as_ref().map_or((String::new(), String::new()), |m| (m.title.clone(), m.artist.clone()));
                self.media_title = fitted_text(gfx, &title, 164.0 * s, 13.0 * s, 650)?;
                self.media_artist = fitted_text(gfx, &artist, 164.0 * s, 11.0 * s, 400)?;
            }
            if snap.brightness != self.snap.brightness && self.bright_want.is_none() {
                self.bright_shown = snap.brightness.unwrap_or(self.bright_shown);
            }
            self.snap = snap;
            self.stale = true;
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

    /// The compact Sound panel only has the Sound piece's controls.
    fn available(&self, hit: Hit) -> bool {
        !self.sound || matches!(hit, Hit::Mute | Hit::Volume | Hit::Output)
    }

    fn enabled(&self, hit: Hit) -> bool {
        self.available(hit)
            && match hit {
                Hit::Mute | Hit::Volume => self.endpoint.is_some(),
                Hit::Brightness => self.snap.brightness.is_some(),
                Hit::Previous | Hit::PlayPause | Hit::Next => true,
                Hit::WifiToggle => self.snap.wifi.is_some(),
                Hit::BluetoothToggle => self.snap.bluetooth.is_some(),
                _ => true,
            }
    }

    fn bounds(&self, hit: Hit) -> [f32; 4] {
        let mut bounds = hit.bounds();
        if self.sound {
            bounds[1] += self.dy;
            bounds[3] += self.dy;
        }
        bounds
    }

    fn shifted(&self, bounds: [f32; 4]) -> [f32; 4] {
        if self.sound { [bounds[0], bounds[1] + self.dy, bounds[2], bounds[3] + self.dy] } else { bounds }
    }

    /// Hover glows and the sliders ease toward where they belong, so nothing jumps.
    /// True while anything is still on its way.
    fn ease(&mut self, dt: f32) -> bool {
        let k = if self.reduced_motion { 1.0 } else { 1.0 - (-dt.clamp(0.0, 0.1) * 22.0).exp() };
        let mut moving = false;
        for hit in Hit::ALL {
            let index = hit.index();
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
        // toggles cross-fade to their new colour, slider knobs swell while held
        let lit = [
            self.snap.wifi.unwrap_or(self.connected),
            self.snap.bluetooth == Some(true),
            self.capture_active,
        ];
        let soft = if self.reduced_motion { 1.0 } else { 1.0 - (-dt.clamp(0.0, 0.1) * 14.0).exp() };
        for (value, on) in self.lit.iter_mut().zip(lit) {
            let target = if on { 1.0 } else { 0.0 };
            let diff = target - *value;
            if diff != 0.0 {
                *value = if diff.abs() < 0.004 { target } else { *value + diff * soft };
                moving = true;
            }
        }
        for (value, held) in self.grips.iter_mut().zip([self.drag == Some(Hit::Brightness), self.drag == Some(Hit::Volume)]) {
            let target = if held { 11.5 } else { 9.6 };
            let diff = target - *value;
            if diff != 0.0 {
                *value = if diff.abs() < 0.02 { target } else { *value + diff * k };
                moving = true;
            }
        }
        let want = if self.muted { 0.0 } else { self.volume.max(0.0) };
        let diff = want - self.shown;
        if self.drag == Some(Hit::Volume) || self.reduced_motion || diff.abs() <= 0.002 {
            if diff != 0.0 {
                self.shown = want;
                moving = true;
            }
        } else {
            self.shown += diff * k;
            moving = true;
        }
        let want = self.bright_want.map(|(value, _)| value).or(self.snap.brightness).unwrap_or(self.bright_shown);
        let diff = want - self.bright_shown;
        if self.drag == Some(Hit::Brightness) || self.reduced_motion || diff.abs() <= 0.002 {
            if diff != 0.0 {
                self.bright_shown = want;
                moving = true;
            }
        } else {
            self.bright_shown += diff * k;
            moving = true;
        }
        moving
    }

    /// How far the piece whose top is at `top` (points) has come in: 0 .. 1 with a slight overshoot. Rows
    /// arrive 35 ms apart, each in 320 ms; with Reduce Motion everything is there at once.
    fn appear(&self, top: f32) -> f32 {
        if self.reduced_motion {
            return 1.0;
        }
        let row = if self.sound { 0.0 } else { ((top - 12.0) / 70.0).floor().clamp(0.0, 6.0) };
        ease_out_back(((self.age - row * ROW_DELAY) / APPEAR).clamp(0.0, 1.0))
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        Hit::ALL.into_iter().find(|&hit| {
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
        self.age += dt.clamp(0.0, 0.1);
        let entering = !self.reduced_motion && self.age < APPEAR + 6.0 * ROW_DELAY + 0.05;
        let animating = self.ease(dt) || entering;
        if animating {
            self.stale = true;
        }
        if !self.stale {
            return Ok(moving);
        }
        self.stale = false;
        self.draw(gfx, capture)?;
        Ok(moving || animating)
    }

    fn draw(&mut self, gfx: &Gfx, capture: &Capture) -> Result<()> {
        let s = self.dpi;
        let (left, top) = (self.panel.X, self.panel.Y);
        let look = look::current();
        self.dark = look.dark;
        // Every piece is its own glass: real, see-through, with a bright rim. A thin tint over it keeps
        // the text readable on any wallpaper.
        let mut scene = Scene::new([self.canvas.width as f32, self.canvas.height as f32], s, look);
        for (bounds, radius, only_sound) in GLASS {
            if self.sound && !only_sound {
                continue;
            }
            let b = self.shifted(bounds);
            // each piece grows in with its row, a little after the one above (see `appear`), and a pressed
            // piece gives way a little under the pointer
            let grow = self.appear(bounds[1]);
            let pressed = Hit::ALL.into_iter().find(|hit| self.bounds(*hit) == b).map_or(0.0, |hit| (self.glow[hit.index()] - 0.5).max(0.0) * 2.0);
            let size = (0.86 + 0.14 * grow) * (1.0 - 0.03 * pressed);
            // circular corners: the pills are true capsules and the round buttons true circles, and the
            // highlights drawn on top (same rounded rectangles) follow the glass exactly. Text sits on these
            // pieces, so they are frosted glass whose tint follows the appearance (the clear glass let the window
            // behind read through the labels).
            scene = scene.with(
                Shape::rounded(
                    [left + (b[0] + b[2]) * s / 2.0, top + (b[1] + b[3]) * s / 2.0],
                    [(b[2] - b[0]) * s / 2.0 * size, (b[3] - b[1]) * s / 2.0 * size],
                    radius * s * size,
                )
                .frost(0.8)
                .adapt(0.0)
                .opacity(grow.min(1.0)),
            );
        }
        self.lens.draw(gfx, capture, &self.canvas, self.area, &scene)?;
        self.drawn_at = std::time::Instant::now();
        let tone = if self.dark { 1.0 } else { 0.06 };
        let point = |x: f32, y: f32| Vector2::new(left + x * s, top + y * s);
        let rounded = |b: [f32; 4], radius: f32| D2D1_ROUNDED_RECT {
            rect: rect(left + b[0] * s, top + b[1] * s, left + b[2] * s, top + b[3] * s),
            radiusX: radius * s, radiusY: radius * s,
        };
        let sound = self.sound;
        self.canvas.paint(gfx, |dc| unsafe {
            // everything on a piece fades in with that piece's row
            let fade = |y: f32| self.appear(y - 14.0).clamp(0.0, 1.0);
            let draw_text = |text: &Text, x: f32, y: f32, alpha: f32| {
                dc.DrawTextLayout(point(x, y), &text.0, gfx.ink(color(tone, tone, tone, alpha * fade(y))), D2D1_DRAW_TEXT_OPTIONS_NONE);
            };
            // a glyph centred on (x, y), in the given shade
            let draw_glyph = |glyph: Gl, x: f32, y: f32, shade: f32, alpha: f32| {
                let g = &self.glyphs[glyph as usize];
                let c = point(x, y);
                dc.DrawTextLayout(Vector2::new(c.X - g.1.X / 2.0, c.Y - g.1.Y / 2.0), &g.0, gfx.ink(color(shade, shade, shade, alpha * fade(y))), D2D1_DRAW_TEXT_OPTIONS_NONE);
            };
            let accent = |alpha: f32| color(ACCENT[0], ACCENT[1], ACCENT[2], alpha);

            // (no flat fill over the glass: the glass carries its own tint, and a second outline made the corners look off)
            // each control lights up and fades out smoothly (see `ease`)
            for hit in Hit::ALL {
                let glow = self.glow[hit.index()];
                if glow < 0.003 || !self.available(hit) || matches!(hit, Hit::Volume | Hit::Brightness) {
                    continue;
                }
                dc.FillRoundedRectangle(&rounded(self.bounds(hit), hit.radius()), gfx.ink(color(1.0, 1.0, 1.0, 0.16 * glow)));
            }
            if let (Some(hit), true) = (self.hot, self.keyboard_focus) {
                dc.DrawRoundedRectangle(&rounded(self.bounds(hit), hit.radius()), gfx.ink(accent(0.85)), 1.6 * s, None);
            }

            if !sound {
                // ---- Wi-Fi, Bluetooth, Nearby Sharing --------------------------------------------------------------
                let wifi_on = self.snap.wifi.unwrap_or(self.connected);
                // a toggle's blue fades in and out (`lit`, eased in `ease`)
                let toggle = |hit: Hit, lit: f32| {
                    let b = self.bounds(hit);
                    let middle = (b[1] + b[3]) / 2.0;
                    let circle = D2D1_ELLIPSE { point: point((b[0] + b[2]) / 2.0, middle), radiusX: 20.0 * s, radiusY: 20.0 * s };
                    dc.FillEllipse(&circle, gfx.ink(color(tone, tone, tone, 0.16 * (1.0 - lit) * fade(middle))));
                    dc.FillEllipse(&circle, gfx.ink(accent(0.95 * lit * fade(middle))));
                };
                let lit_shade = |lit: f32| tone + (1.0 - tone) * lit;
                let _ = wifi_on;
                toggle(Hit::WifiToggle, self.lit[0]);
                draw_glyph(if self.wireless { Gl::Wifi } else { Gl::Ethernet }, 42.0, 42.0, lit_shade(self.lit[0]), 0.98);
                draw_text(&self.titles[0], 76.0, 22.0, 0.98);
                draw_text(&self.net_text, 76.0, 40.0, 0.72);

                toggle(Hit::BluetoothToggle, self.lit[1]);
                draw_glyph(Gl::Bluetooth, 42.0, 112.0, lit_shade(self.lit[1]), 0.98);
                draw_text(&self.titles[1], 76.0, 92.0, 0.98);
                draw_text(&self.bluetooth_text, 76.0, 110.0, 0.72);

                dc.FillEllipse(&D2D1_ELLIPSE { point: point(42.0, 182.0), radiusX: 20.0 * s, radiusY: 20.0 * s }, gfx.ink(color(tone, tone, tone, 0.16 * fade(182.0))));
                draw_glyph(Gl::Share, 42.0, 182.0, tone, 0.98);
                draw_text(&self.titles[2], 76.0, 172.0, 0.98);
                draw_text(&self.titles[3], 76.0, 190.0, 0.72);

                // ---- Now Playing -------------------------------------------------------------------------------------
                let playing = self.snap.media.as_ref();
                dc.FillRoundedRectangle(&rounded([216.0, 24.0, 260.0, 68.0], 11.0), gfx.ink(color(tone, tone, tone, 0.14 * fade(46.0))));
                draw_glyph(Gl::Music, 238.0, 46.0, tone, 0.62);
                if playing.is_some() {
                    draw_text(&self.media_title, 216.0, 74.0, 0.98);
                    draw_text(&self.media_artist, 216.0, 92.0, 0.7);
                } else {
                    draw_text(&self.titles[8], 216.0, 78.0, 0.98);
                }
                let dim = if playing.is_some() { 0.95 } else { 0.4 };
                draw_glyph(Gl::Previous, 248.0, 121.0, tone, dim);
                draw_glyph(if playing.is_some_and(|m| m.playing) { Gl::Pause } else { Gl::Play }, 298.0, 121.0, tone, dim.max(0.7));
                draw_glyph(Gl::Next, 348.0, 121.0, tone, dim);

                // ---- round buttons ------------------------------------------------------------------------------------
                let round = |hit: Hit, glyph: Gl, lit: f32| {
                    let b = self.bounds(hit);
                    let (cx, cy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
                    if lit > 0.002 {
                        dc.FillEllipse(&D2D1_ELLIPSE { point: point(cx, cy), radiusX: 24.0 * s, radiusY: 24.0 * s }, gfx.ink(accent(0.95 * lit * fade(cy))));
                    }
                    draw_glyph(glyph, cx, cy, lit_shade(lit), 0.96);
                };
                round(Hit::Mission, Gl::Mission, 0.0);
                round(Hit::Capture, Gl::Camera, self.lit[2]);
                round(Hit::Appearance, Gl::Appearance, 0.0);
                round(Hit::DockButton, Gl::Display, 0.0);

                // ---- Focus ------------------------------------------------------------------------------------------------
                dc.FillEllipse(&D2D1_ELLIPSE { point: point(180.0, 252.0), radiusX: 20.0 * s, radiusY: 20.0 * s }, gfx.ink(color(tone, tone, tone, 0.2 * fade(252.0))));
                draw_glyph(Gl::Moon, 180.0, 252.0, tone, 0.98);
                draw_text(&self.titles[4], 210.0, 243.0, 0.98);

                // ---- Display -----------------------------------------------------------------------------------------------
                let dimmed = if self.snap.brightness.is_some() { 1.0 } else { 0.4 };
                // clear of the rounded corner: the title sat in it and looked cut off
                draw_text(&self.titles[5], 32.0, 300.0, 0.98);
                draw_glyph(Gl::SunSmall, 27.0, 333.0, tone, 0.9 * dimmed);
                draw_glyph(Gl::SunBig, 376.0, 333.0, tone, 0.9 * dimmed);
                let track = |y: f32, right: f32, value: f32, alpha: f32, grip: f32| {
                    let alpha = alpha * fade(y);
                    dc.FillRoundedRectangle(&rounded([TRACK_LEFT, y - 9.0, right, y + 9.0], 9.0), gfx.ink(color(tone, tone, tone, 0.2 * alpha)));
                    let end = TRACK_LEFT + 9.0 + (right - TRACK_LEFT - 18.0) * value.clamp(0.0, 1.0);
                    if value > 0.0 {
                        dc.FillRoundedRectangle(&rounded([TRACK_LEFT, y - 9.0, end + 9.0, y + 9.0], 9.0), gfx.ink(color(1.0, 1.0, 1.0, 0.92 * alpha)));
                    }
                    let knob = D2D1_ELLIPSE { point: point(end, y), radiusX: grip * s, radiusY: grip * s };
                    dc.FillEllipse(&knob, gfx.ink(color(1.0, 1.0, 1.0, alpha)));
                    dc.DrawEllipse(&knob, gfx.ink(color(0.0, 0.0, 0.0, 0.12 * alpha)), 0.7 * s, None);
                };
                track(333.0, DISPLAY_RIGHT, self.bright_shown, dimmed, self.grips[0]);

            }

            // ---- Sound (the compact panel shows only this) --------------------------------------------------------------
            let dy = self.dy;
            let (volume_on, volume_alpha) = (self.endpoint.is_some(), (if self.endpoint.is_some() { 1.0 } else { 0.4 }) * fade(SOUND_TOP + 30.0));
            draw_text(&self.titles[6], 32.0, SOUND_TOP + 8.0 + dy, 0.98);
            let filled = self.shown.clamp(0.0, 1.0);
            let level = if self.muted { Gl::Mute } else { Gl::Headphones };
            draw_glyph(level, 29.0, 403.0 + dy, tone, 0.95 * volume_alpha);
            let y = 403.0 + dy;
            dc.FillRoundedRectangle(&rounded([TRACK_LEFT, y - 9.0, SOUND_RIGHT, y + 9.0], 9.0), gfx.ink(color(tone, tone, tone, 0.2 * volume_alpha)));
            let end = TRACK_LEFT + 9.0 + (SOUND_RIGHT - TRACK_LEFT - 18.0) * filled;
            if filled > 0.0 {
                dc.FillRoundedRectangle(&rounded([TRACK_LEFT, y - 9.0, end + 9.0, y + 9.0], 9.0), gfx.ink(color(1.0, 1.0, 1.0, 0.92 * volume_alpha)));
            }
            let grip = self.grips[1];
            let knob = D2D1_ELLIPSE { point: point(end, y), radiusX: grip * s, radiusY: grip * s };
            dc.FillEllipse(&knob, gfx.ink(color(1.0, 1.0, 1.0, volume_alpha)));
            dc.DrawEllipse(&knob, gfx.ink(color(0.0, 0.0, 0.0, 0.12 * volume_alpha)), 0.7 * s, None);
            // the output device button
            dc.FillEllipse(&D2D1_ELLIPSE { point: point(368.0, 403.0 + dy), radiusX: 16.0 * s, radiusY: 16.0 * s }, gfx.ink(accent(0.9 * volume_alpha.min(1.0))));
            draw_glyph(Gl::Speaker, 368.0, 403.0 + dy, 1.0, 0.98);
            let _ = volume_on;
            Ok(())
        })?;
        self.canvas.present(0)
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

    fn set_brightness(&mut self, value: f32) {
        let value = value.clamp(0.0, 1.0);
        self.bright_want = Some((value, std::time::Instant::now()));
        sys::command(sys::Command::Brightness(self.monitor, value));
        self.stale = true;
    }

    /// What a drag along a slider means at panel coordinate `x`.
    fn slider_value(hit: Hit, x: f32) -> f32 {
        let right = if hit == Hit::Brightness { DISPLAY_RIGHT } else { SOUND_RIGHT };
        ((x - TRACK_LEFT - 9.0) / (right - TRACK_LEFT - 18.0)).clamp(0.0, 1.0)
    }

    fn drag_to(&mut self, hit: Hit, x: f32) {
        let value = Self::slider_value(hit, x);
        if hit == Hit::Brightness { self.set_brightness(value) } else { self.set_volume(value) }
    }

    fn activate(&mut self, hit: Hit) -> Reply {
        match hit {
            Hit::WifiToggle => {
                let on = self.snap.wifi.unwrap_or(self.connected);
                sys::command(sys::Command::Wifi(!on));
                self.snap.wifi = Some(!on);
                self.state_dirty = true;
                Reply::Done(0)
            }
            Hit::BluetoothToggle => {
                let on = self.snap.bluetooth == Some(true);
                sys::command(sys::Command::Bluetooth(!on));
                self.snap.bluetooth = Some(!on);
                self.state_dirty = true;
                Reply::Done(0)
            }
            Hit::Wifi => Reply::Act(Action::Open(if self.wireless { "ms-settings:network-wifi" } else { "ms-settings:network-status" })),
            Hit::Bluetooth => Reply::Act(Action::Open("ms-settings:bluetooth")),
            Hit::Nearby => Reply::Act(Action::Open("ms-settings:crossdevice")),
            Hit::Focus => Reply::Act(Action::Open("ms-settings:quiethours")),
            // the Sound panel: outputs, microphones and the level of every app
            Hit::Output => Reply::Act(Action::Sound),
            Hit::Mission => Reply::Act(Action::MissionControl),
            Hit::Capture => Reply::Act(Action::ScreenshotMode),
            Hit::DockButton => Reply::Act(Action::Settings("dock")),
            Hit::Appearance => {
                // light <-> dark, for every Macify window and the glass
                let dark = self.dark;
                macify_core::settings::update(|settings| {
                    settings.appearance.mode = if dark { macify_core::settings::AppearanceMode::Light } else { macify_core::settings::AppearanceMode::Dark };
                });
                Reply::Done(0)
            }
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
            Hit::Volume | Hit::Brightness => Reply::Done(0),
        }
    }

    fn step(&mut self, forward: bool) {
        let order = Hit::ALL;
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
                if let Some(hit) = self.drag {
                    self.drag_to(hit, x);
                }
                let hot = if self.drag.is_some() { self.drag } else { self.hit(x, y) };
                self.stale |= hot != self.hot;
                self.hot = hot;
                Reply::Done(0)
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                if self.drag.is_none() {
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
                self.drag = self.pressed.filter(|hit| matches!(hit, Hit::Volume | Hit::Brightness));
                self.stale = true;
                unsafe { SetCapture(self.hwnd) };
                if let Some(hit) = self.drag {
                    self.drag_to(hit, x);
                }
                Reply::Done(0)
            }
            WM_LBUTTONUP => {
                // Ignore the release of the click that opened Control Center.
                if !self.pointer_down {
                    return Ok(Reply::Done(0));
                }
                let pressed = self.pressed.take();
                let dragging = self.drag.take();
                self.pointer_down = false;
                self.stale = true;
                unsafe {
                    if GetCapture() == self.hwnd {
                        let _ = ReleaseCapture();
                    }
                }
                if let Some(hit) = dragging {
                    self.drag_to(hit, x);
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
                self.drag = None;
                self.pressed = None;
                self.stale = true;
                Reply::Done(0)
            }
            WM_MOUSEWHEEL => {
                let delta = (wparam.0 >> 16) as i16 as f32 / 120.0;
                let sound_piece = self.shifted([12.0, SOUND_TOP, 392.0, SOUND_TOP + 60.0]);
                let display_piece = [12.0, 292.0, 392.0, 352.0];
                if self.endpoint.is_some() && (sound_piece[0]..sound_piece[2]).contains(&x) && (sound_piece[1]..sound_piece[3]).contains(&y) {
                    self.set_volume(self.volume + delta * 0.03);
                } else if !self.sound && self.snap.brightness.is_some() && (display_piece[0]..display_piece[2]).contains(&x) && (display_piece[1]..display_piece[3]).contains(&y) {
                    self.set_brightness(self.bright_want.map_or(self.bright_shown, |(value, _)| value) + delta * 0.05);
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
                key @ (VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) if self.hot == Some(Hit::Brightness) => {
                    let value = self.bright_want.map_or(self.bright_shown, |(value, _)| value);
                    self.set_brightness(value + if matches!(key, VK_RIGHT | VK_UP) { 0.05 } else { -0.05 });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_center_fits_the_local_display_at_mixed_scales() {
        for top in [-1080, 0, 1440] {
            let screen = RECT { left: -1440, top, right: 0, bottom: top + 720 };
            assert_eq!(panel_scale(screen, top + 43, 1.0, HEIGHT), 1.0);
            assert_eq!(panel_scale(screen, top + 86, 2.0, SOUND_PANEL), 2.0);
            let scale = panel_scale(screen, top + 86, 2.0, HEIGHT);
            assert!((1.4..1.5).contains(&scale));
            assert!(top + 86 + (HEIGHT * scale).ceil() as i32 <= screen.bottom - 4);
        }
    }
}
