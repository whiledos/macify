use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{
    Networking::Connectivity::{NetworkInformation, NetworkStatusChangedEventHandler},
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
        Globalization::{
            ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx, GetLocaleInfoW, GetTimeFormatEx,
            LOCALE_SISO639LANGNAME2, TIME_NOSECONDS,
        },
        Graphics::{
            Direct2D::{
                D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_ROUNDED_RECT, ID2D1Bitmap1,
            },
            DirectWrite::{DWRITE_LINE_METRICS, IDWriteTextLayout},
            Gdi::{CombineRgn, CreateRectRgn, DeleteObject, RGN_OR, ScreenToClient, SetWindowRgn},
        },
        Media::Audio::{
            AUDIO_VOLUME_NOTIFICATION_DATA,
            Endpoints::{
                IAudioEndpointVolume, IAudioEndpointVolumeCallback,
                IAudioEndpointVolumeCallback_Impl,
            },
            IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender,
        },
        System::{
            Com::{CLSCTX_ALL, CoCreateInstance},
            LibraryLoader::GetModuleHandleW,
            Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
            SystemInformation::GetLocalTime,
        },
        UI::{
            Controls::WM_MOUSELEAVE,
            Input::KeyboardAndMouse::*,
            Shell::ABE_TOP,
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, Result, implement, w},
};
use windows_numerics::Vector2;

use crate::symbols::{self, Symbol};
use macify_glass::{
    gfx::{Canvas, Gfx, TEXT_FONT, color, rect},
    monitors::{self, Monitor},
};
use macify_winshell::{
    appmenu::{self, MenuItem, TopMenu},
    apps::{self, Win},
    shell::{self, Action, Entry, Menu, Reply},
    tray::{self, Gesture},
};

// The menu bar of the Tahoe design files ("Desktop Templates", the 1512 x 982 desktop), points. Spacing is
// measured between inks; vertical places from the top of the screen.
const HEIGHT: f32 = 37.0;
const LOGO_LEFT: f32 = 20.22;
const AFTER_LOGO: f32 = 22.5;
const MENU_GAP: f32 = 20.0;
const RIGHT_MARGIN: f32 = 21.33;
const STATUS_GAP: f32 = 19.7;
const BEFORE_CLOCK: f32 = 18.6;
// The template sits its content 3 pt below the middle of a 37 pt bar (the pill's centre is 21.5 pt down), which
// on screen left more room above than below: everything moves up by that much so the pill is centred.
const CENTRE_SHIFT: f32 = HEIGHT / 2.0 - 21.5;
const BASELINE: f32 = 27.14 + CENTRE_SHIFT;
const ICON_MIDDLE: f32 = 22.0 + CENTRE_SHIFT;
const PILL_HEIGHT: f32 = 25.0;
const PILL_MIDDLE: f32 = 21.5 + CENTRE_SHIFT;
const PILL_PAD: f32 = 14.3;
const LOGO_PILL_PAD: f32 = 14.1;
const ITEM: f32 = 18.0;
const MENUS: [&str; 5] = ["File", "Edit", "View", "Window", "Help"];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Logo,
    App,
    Menu(usize),
    Item(usize),
    Language,
    Battery,
    Network,
    Volume,
    Search,
    Control,
    Clock,
}

struct Slot {
    kind: Kind,
    symbol: Option<Symbol>,
    layout: Option<IDWriteTextLayout>,
    /// Where the ink starts and how wide it is (pixels); `ink_offset` is the ink's start inside the text layout.
    ink_left: f32,
    ink_width: f32,
    ink_offset: f32,
    /// What a click hits.
    left: f32,
    width: f32,
}

/// Where each item's ink starts (pixels), given the ink widths: the first `leading` items (Apple, the app, its
/// menus) from the left edge, the rest (status items, the clock last) from the right edge.
fn arrange(inks: &[f32], leading: usize, width: f32, s: f32) -> Vec<f32> {
    let mut lefts = vec![0.0; inks.len()];
    let mut x = LOGO_LEFT * s;
    for index in 0..leading.min(inks.len()) {
        if index > 0 {
            x += if index == 1 { AFTER_LOGO } else { MENU_GAP } * s;
        }
        lefts[index] = x;
        x += inks[index];
    }
    let mut x = width - RIGHT_MARGIN * s;
    for index in (leading..inks.len()).rev() {
        x -= inks[index];
        lefts[index] = x;
        x -= if index == inks.len() - 1 { BEFORE_CLOCK } else { STATUS_GAP } * s;
    }
    lefts
}

/// The least room between the app's menus and the status items, in points.
const CROWD_GAP: f32 = 24.0;

/// Whether the leading items (Apple, the app, its menus) and the status items run into each other on a bar
/// `width` pixels wide: a narrow (4:3, 5:4) screen with an app of many menus and a full tray.
fn crowded(inks: &[f32], leading: usize, width: f32, s: f32) -> bool {
    if leading == 0 || leading >= inks.len() {
        return false;
    }
    let lefts = arrange(inks, leading, width, s);
    lefts[leading - 1] + inks[leading - 1] + CROWD_GAP * s > lefts[leading]
}

/// Which slot gives way on a crowded bar: the app's last menu first (as on macOS, a menu that does not fit is not
/// shown), then the leftmost tray icon. `None` when only Apple, the app and the system items are left.
fn give_way(kinds: &[Kind], leading: usize) -> Option<usize> {
    kinds[..leading]
        .iter()
        .rposition(|kind| matches!(kind, Kind::Menu(_)))
        .or_else(|| kinds[leading..].iter().position(|kind| matches!(kind, Kind::Item(_))).map(|index| leading + index))
}

/// The ink of a text layout: its start from the layout's origin and its width (side bearings excluded).
fn ink_of(layout: &IDWriteTextLayout, extent: Vector2) -> (f32, f32) {
    let Ok(overhang) = (unsafe { layout.GetOverhangMetrics() }) else { return (0.0, extent.X) };
    let (left, right) = (-overhang.left, unsafe { layout.GetMaxWidth() } + overhang.right);
    if right > left && right - left < extent.X * 1.5 { (left, right - left) } else { (0.0, extent.X) }
}

/// Look at what is behind the bar about once a second on a thread of its own, and have the bar redrawn when it
/// turns from light to dark or back. Not while the bar is hidden (a fullscreen game). One thread per bar window.
fn watch_backdrop(bar: HWND, strip: RECT, pale: &Arc<AtomicBool>) {
    let window = bar.0 as isize;
    let sample = Arc::downgrade(pale);
    let _ = std::thread::Builder::new().name("macify-bar-backdrop".into()).spawn(move || {
        let bar = HWND(window as _);
        loop {
            std::thread::sleep(Duration::from_millis(1000));
            // A rebuild can replace a bar and Windows can reuse its HWND.
            let Some(sample) = sample.upgrade() else { return };
            if !unsafe { IsWindowVisible(bar) }.as_bool() {
                continue;
            }
            let pale = !shell::bright(strip);
            if sample.swap(pale, Ordering::Relaxed) != pale {
                let _ = unsafe { PostMessageW(Some(bar), macify_winshell::msg::WM_STATUS, WPARAM(0), LPARAM(0)) };
            }
        }
    });
}

const CLOCK_TIMER: usize = 1;

fn next_clock_tick(seconds: bool, second: u16, millis: u16) -> u32 {
    let left = if seconds { 1 } else { 60 - second as u32 };
    left * 1000 - millis as u32 + 50
}

/// The bar's timer that watches the Notification Center while the clock is highlighted.
const CENTER_TIMER: usize = 2;
/// Looks at the keyboard language: switching it sends the bar nothing, and it showed the old one until the next minute.
const LANGUAGE_TIMER: usize = 3;

fn slot_kind_is_clock(slots: &[Slot], index: usize) -> bool {
    slots.get(index).is_some_and(|slot| slot.kind == Kind::Clock)
}

/// Whether the Notification Center window (a window of Macify titled so) is on screen.
fn center_visible() -> bool {
    unsafe {
        let Ok(window) = FindWindowW(PCWSTR::null(), w!("Notification Center")) else { return false };
        let mut pid = 0;
        GetWindowThreadProcessId(window, Some(&mut pid));
        macify_winshell::apps::is_macify_process(pid) && IsWindowVisible(window).as_bool()
    }
}

/// Distance from the layout's top to its first baseline.
fn baseline_of(layout: &IDWriteTextLayout) -> f32 {
    let mut lines = [DWRITE_LINE_METRICS::default(); 1];
    let mut count = 0;
    let _ = unsafe { layout.GetLineMetrics(Some(&mut lines), &mut count) };
    lines[0].baseline
}

#[implement(IAudioEndpointVolumeCallback)]
struct Listener(isize);

impl IAudioEndpointVolumeCallback_Impl for Listener_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        unsafe { PostMessageW(Some(HWND(self.0 as _)), macify_winshell::msg::WM_STATUS, WPARAM(0), LPARAM(0)) }
    }
}

pub struct Bar {
    pub hwnd: HWND,
    strip: RECT,
    active: bool,
    /// Shown after its first drawing (see `draw`).
    revealed: std::cell::Cell<bool>,
    canvas: Canvas,
    slots: Vec<Slot>,
    dpi: f32,
    pale: Arc<AtomicBool>,
    open: Option<usize>,
    /// While the clock is highlighted: since when, and whether the Notification Center was seen open yet.
    center_since: Option<Instant>,
    center_seen: bool,
    hot: Option<usize>,
    tracking: bool,
    front: HWND,
    app: String,
    name: String,
    volume: Option<IAudioEndpointVolume>,
    listener: Option<IAudioEndpointVolumeCallback>,
    network: Option<i64>,
    logo: Option<ID2D1Bitmap1>,
    items: Vec<tray::Icon>,
    pictures: Vec<(Arc<[u8]>, ID2D1Bitmap1)>,
    pressed: Option<usize>,
    clicked: Option<(isize, u32, Instant)>,
    /// The real menu bar of the app in front, when it has one (`appmenu`).
    app_menus: Option<Vec<TopMenu>>,
    /// The keyboard language as drawn (two letters).
    language: String,
}

fn clock(hwnd: HWND) -> String {
    let prefs = macify_core::settings::try_get().map(|all| all.menu_bar).unwrap_or_default();
    let mut date = [0u16; 64];
    let mut time = [0u16; 64];
    let mut flags: windows::Win32::Globalization::TIME_FORMAT_FLAGS =
        if prefs.show_seconds { Default::default() } else { TIME_NOSECONDS };
    if prefs.clock_24h {
        flags |= windows::Win32::Globalization::TIME_FORCE24HOURFORMAT;
    }
    unsafe {
        // Align all displays to the same boundary, including immediately after a format change.
        let now = GetLocalTime();
        let wait = next_clock_tick(prefs.show_seconds, now.wSecond, now.wMilliseconds);
        SetTimer(Some(hwnd), CLOCK_TIMER, wait, None);
        let days = GetDateFormatEx(
            PCWSTR::null(),
            ENUM_DATE_FORMATS_FLAGS(0),
            None,
            w!("ddd MMM d"),
            Some(&mut date),
            PCWSTR::null(),
        );
        let hours = GetTimeFormatEx(PCWSTR::null(), flags, None, PCWSTR::null(), Some(&mut time));
        let time_text = String::from_utf16_lossy(&time[..(hours - 1).max(0) as usize]);
        if prefs.show_date {
            format!("{}  {}", String::from_utf16_lossy(&date[..(days - 1).max(0) as usize]), time_text)
        } else {
            time_text
        }
    }
}

fn language(front: HWND) -> String {
    let mut code = [0u16; 9];
    unsafe {
        let layout = GetKeyboardLayout(GetWindowThreadProcessId(front, None));
        let len = GetLocaleInfoW(layout.0 as usize as u32 & 0xFFFF, LOCALE_SISO639LANGNAME2, Some(&mut code));
        String::from_utf16_lossy(&code[..(len - 1).max(0) as usize]).to_uppercase()
    }
}

fn power() -> SYSTEM_POWER_STATUS {
    let mut status = SYSTEM_POWER_STATUS::default();
    let _ = unsafe { GetSystemPowerStatus(&mut status) };
    status
}

fn keys(label: &str, keys: &'static [VIRTUAL_KEY]) -> Entry {
    Entry::new(label, Action::Keys(keys))
}

impl Bar {
    pub fn new(gfx: &Gfx) -> Result<Self> {
        Self::on_monitor(gfx, monitors::at(POINT::default()))
    }

    pub fn on_monitor(gfx: &Gfx, monitor: Monitor) -> Result<Self> {
        unsafe {
            let dpi = monitor.scale();
            let width = monitor.width();
            let height = (HEIGHT * dpi) as i32;
            let strip = RECT { bottom: monitor.rect.top + height, ..monitor.rect };
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                macify_winshell::msg::CLASS,
                w!("Tahoe Menu Bar"),
                WS_POPUP,
                strip.left,
                strip.top,
                width,
                height,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            macify_core::zorder::set_layer(hwnd, macify_core::zorder::Layer::Strip);
            let canvas = gfx.canvas(hwnd, width as u32, height as u32)?;
            let window = hwnd.0 as isize;

            let volume = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .and_then(|devices| devices.GetDefaultAudioEndpoint(eRender, eMultimedia))
                .and_then(|device| device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)).ok();
            let logo = match apps::picture(&apps::folder().join("logo.png")) {
                Some(pixels) => Some(gfx.bitmap(pixels.width, pixels.height, &pixels.data)?),
                None => None,
            };
            // One subscription per global event. The compositor forwards status changes to every bar.
            let mut listener = None;
            let mut network = None;
            if monitor.primary {
                if let Some(endpoint) = &volume {
                    let callback: IAudioEndpointVolumeCallback = Listener(window).into();
                    if endpoint.RegisterControlChangeNotify(&callback).is_ok() {
                        listener = Some(callback);
                    }
                }
                network = NetworkInformation::NetworkStatusChanged(&NetworkStatusChangedEventHandler::new(
                    move |_| PostMessageW(Some(HWND(window as _)), macify_winshell::msg::WM_STATUS, WPARAM(0), LPARAM(0)),
                )).ok();
                tray::watch(hwnd);
                let _ = RegisterShellHookWindow(hwnd);
            }
            shell::reserve(hwnd, ABE_TOP, height, macify_winshell::msg::WM_APPBAR, monitor.rect);
            let pale = Arc::new(AtomicBool::new(!shell::bright(strip)));
            watch_backdrop(hwnd, strip, &pale);
            SetTimer(Some(hwnd), CLOCK_TIMER, 400, None);
            SetTimer(Some(hwnd), LANGUAGE_TIMER, 250, None);
            // shown by its first `draw`: shown now, an empty (black) bar flashed up before the first picture
            Ok(Self {
                revealed: std::cell::Cell::new(false),
                hwnd,
                strip,
                active: true,
                canvas,
                slots: Vec::new(),
                dpi,
                pale,
                open: None,
                center_since: None,
                center_seen: false,
                hot: None,
                tracking: false,
                front: HWND::default(),
                app: String::new(),
                name: String::new(),
                volume,
                listener,
                network,
                logo,
                items: Vec::new(),
                pictures: Vec::new(),
                pressed: None,
                clicked: None,
                app_menus: None,
                language: String::new(),
            })
        }
    }

    /// Dim the inactive display without changing its hit targets.
    pub fn set_active(&mut self, gfx: &Gfx, active: bool) -> Result<()> {
        if self.active != active {
            self.active = active;
            if active {
                self.place_icons();
            }
            let origin = Vector2::new(0.0, 0.0);
            self.canvas.set_presentation(gfx, 1.0, origin, origin, if active { 1.0 } else { 0.60 })?;
        }
        Ok(())
    }

    pub fn target_window(&self) -> HWND {
        self.front
    }

    pub fn focus(&mut self, gfx: &Gfx, front: HWND, app: String, name: String) -> Result<()> {
        if front == self.front && app == self.app {
            return Ok(());
        }
        self.front = front;
        self.app = app;
        self.name = name;
        self.app_menus = appmenu::read(front);
        self.refresh(gfx)
    }

    pub fn show(&self, visible: bool) {
        // decided from outside now (a fullscreen program at start): the first drawing must not show it after all
        self.revealed.set(true);
        let _ = unsafe { ShowWindow(self.hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE }) };
    }

    pub fn closed(&mut self, gfx: &Gfx) -> Result<()> {
        if self.open.take().is_some() {
            self.draw(gfx)?;
        }
        Ok(())
    }

    pub fn anchor(&self, sound: bool) -> POINT {
        self.system_anchor(if sound { Kind::Volume } else { Kind::Control })
    }

    fn system_anchor(&self, kind: Kind) -> POINT {
        let slot = self.slots.iter().find(|slot| slot.kind == kind);
        POINT {
            x: slot.map_or(self.strip.right - 1, |slot| self.strip.left + (slot.left + slot.width) as i32),
            y: self.strip.bottom + (6.0 * self.dpi) as i32,
        }
    }

    pub fn volume_endpoint(&self) -> Option<IAudioEndpointVolume> {
        self.volume.clone()
    }

    pub fn opened(&mut self, gfx: &Gfx, sound: bool) -> Result<()> {
        let kind = if sound { Kind::Volume } else { Kind::Control };
        self.open = self.slots.iter().position(|slot| slot.kind == kind);
        self.draw(gfx)
    }

    pub fn set_volume(&mut self, level: f32) -> Result<()> {
        if let Some(endpoint) = &self.volume {
            unsafe {
                endpoint.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null())?;
                if level > 0.0 {
                    endpoint.SetMute(false, std::ptr::null())?;
                }
            }
        }
        Ok(())
    }

    pub fn toggle_mute(&mut self) -> Result<()> {
        if let Some(endpoint) = &self.volume {
            unsafe { endpoint.SetMute(!endpoint.GetMute()?.as_bool(), std::ptr::null())? };
        }
        Ok(())
    }

    fn sound_state(&self) -> (f32, bool) {
        match &self.volume {
            Some(endpoint) => unsafe {
                (
                    endpoint.GetMasterVolumeLevelScalar().unwrap_or(0.0),
                    endpoint.GetMute().is_ok_and(|muted| muted.as_bool()),
                )
            },
            None => (0.0, false),
        }
    }

    fn content(&self, kind: Kind) -> Option<(String, &'static str, i32, f32)> {
        match kind {
            Kind::App => Some((self.name.clone(), TEXT_FONT, 700, 13.0)),
            Kind::Menu(index) => {
                let title = self.app_menus.as_ref().and_then(|menus| menus.get(index)).map_or_else(|| MENUS[index].to_owned(), |menu| menu.title.clone());
                // the template: the app's name bold, the menu titles and the clock in Medium (their ink widths
                // match SF Pro Text 510, not 590)
                Some((title, TEXT_FONT, 510, 13.0))
            }
            Kind::Clock => Some((clock(self.hwnd), TEXT_FONT, 510, 13.0)),
            Kind::Language => Some((self.language.chars().take(2).collect(), TEXT_FONT, 700, 10.0)),
            _ => None,
        }
    }

    fn symbol(&self, kind: Kind) -> Option<Symbol> {
        Some(match kind {
            Kind::Logo => Symbol::Apple,
            Kind::Search => Symbol::Search,
            Kind::Control => Symbol::Switches,
            Kind::Network => match NetworkInformation::GetInternetConnectionProfile() {
                Ok(profile) if profile.IsWlanConnectionProfile() == Ok(true) => Symbol::Wifi(true),
                Ok(_) => Symbol::Globe,
                Err(_) => Symbol::Wifi(false),
            },
            Kind::Battery => {
                let status = power();
                Symbol::Battery(status.BatteryLifePercent.min(100) as f32 / 100.0, status.ACLineStatus == 1)
            }
            Kind::Volume => {
                let (level, muted) = self.sound_state();
                Symbol::Volume(level, muted)
            }
            _ => return None,
        })
    }

    pub fn refresh(&mut self, gfx: &Gfx) -> Result<()> {
        let s = self.dpi;
        self.language = language(self.front);
        let (width, height) = (self.canvas.width as i32, self.canvas.height as i32);
        let open_kind = self.open.and_then(|index| self.slots.get(index)).map(|slot| slot.kind);
        let hot_kind = self.hot.and_then(|index| self.slots.get(index)).map(|slot| slot.kind);
        self.items = tray::icons();
        let mut pictures = Vec::with_capacity(self.items.len());
        for item in &self.items {
            pictures.push(match self.pictures.iter().find(|(pixels, _)| Arc::ptr_eq(pixels, &item.pixels)) {
                Some(known) => known.clone(),
                None => (item.pixels.clone(), gfx.bitmap(tray::EDGE as u32, tray::EDGE as u32, &item.pixels)?),
            });
        }
        self.pictures = pictures;

        let mut kinds = vec![Kind::Logo, Kind::App];
        let menu_count = self.app_menus.as_ref().map_or(MENUS.len(), Vec::len);
        kinds.extend((0..menu_count).map(Kind::Menu));
        let leading = kinds.len();
        kinds.extend((0..self.items.len()).map(Kind::Item));
        if unsafe { GetKeyboardLayoutList(None) } > 1 {
            kinds.push(Kind::Language);
        }
        if power().BatteryFlag & 128 == 0 {
            kinds.push(Kind::Battery);
        }
        kinds.push(Kind::Network);
        if self.volume.is_some() {
            kinds.push(Kind::Volume);
        }
        kinds.extend([Kind::Search, Kind::Control, Kind::Clock]);

        self.slots.clear();
        for kind in kinds {
            let symbol = self.symbol(kind);
            let (layout, ink) = match self.content(kind) {
                Some((text, font, weight, size)) => {
                    let (layout, extent) = gfx.layout(&text, font, weight, size * s)?;
                    let ink = ink_of(&layout, extent);
                    (Some(layout), ink)
                }
                None if matches!(kind, Kind::Item(_)) => (None, (0.0, ITEM * s)),
                None => (None, (0.0, symbol.map_or(15.0, Symbol::width) * s)),
            };
            // the language badge is drawn 3.6 pt around its letters
            let ink = if kind == Kind::Language { (ink.0 - 3.6 * s, ink.1 + 7.2 * s) } else { ink };
            self.slots.push(Slot { kind, symbol, layout, ink_left: 0.0, ink_width: ink.1, ink_offset: ink.0, left: 0.0, width: 0.0 });
        }
        // A narrow screen cannot hold everything: menus, then tray icons give way until nothing overlaps.
        let mut leading = leading;
        loop {
            let inks: Vec<f32> = self.slots.iter().map(|slot| slot.ink_width).collect();
            if !crowded(&inks, leading, width as f32, s) {
                break;
            }
            let kinds: Vec<Kind> = self.slots.iter().map(|slot| slot.kind).collect();
            let Some(index) = give_way(&kinds, leading) else { break };
            self.slots.remove(index);
            if index < leading {
                leading -= 1;
            }
        }
        // System slots can appear/disappear after keyboard or power changes;
        // retain selection by identity instead of letting an index drift.
        self.open = open_kind.and_then(|kind| self.slots.iter().position(|slot| slot.kind == kind));
        self.hot = hot_kind.and_then(|kind| self.slots.iter().position(|slot| slot.kind == kind));

        // The template's spacing is between the inks: the Apple 20.2 pt from the edge, 22.5 pt to the app's
        // name, 20 pt between the menu titles; on the right 21.3 pt from the edge to the clock, 18.6 pt before
        // it and 19.7 pt between the status items.
        let count = self.slots.len();
        let inks: Vec<f32> = self.slots.iter().map(|slot| slot.ink_width).collect();
        for (slot, left) in self.slots.iter_mut().zip(arrange(&inks, leading, width as f32, s)) {
            slot.ink_left = left;
        }
        // what a click hits: halfway to the neighbours, the outer ones to the screen edge
        let hits = |slots: &mut [Slot], range: std::ops::Range<usize>, gap_after: f32, gap_before: f32| {
            for index in range.clone() {
                let start = if index == range.start { (slots[index].ink_left - gap_before).max(0.0) } else {
                    (slots[index - 1].ink_left + slots[index - 1].ink_width + slots[index].ink_left) / 2.0
                };
                let end = if index + 1 == range.end { slots[index].ink_left + slots[index].ink_width + gap_after } else {
                    (slots[index].ink_left + slots[index].ink_width + slots[index + 1].ink_left) / 2.0
                };
                slots[index].left = start;
                slots[index].width = end - start;
            }
        };
        hits(&mut self.slots, 0..leading, MENU_GAP * s / 2.0, LOGO_LEFT * s);
        hits(&mut self.slots, leading..count, RIGHT_MARGIN * s, STATUS_GAP * s / 2.0);
        let near = self.slots.get(leading.saturating_sub(1)).map_or(0.0, |slot| slot.left + slot.width);
        let far = self.slots.get(leading).map_or(width as f32, |slot| slot.left);
        if self.active {
            self.place_icons();
        }
        unsafe {
            let shape = CreateRectRgn(0, 0, near.ceil() as i32, height);
            let trailing = CreateRectRgn(far as i32, 0, width, height);
            CombineRgn(Some(shape), Some(shape), Some(trailing), RGN_OR);
            let _ = DeleteObject(trailing.into());
            SetWindowRgn(self.hwnd, Some(shape), false);
        }
        self.draw(gfx)
    }

    fn icon_rect(&self, slot: &Slot) -> RECT {
        RECT {
            left: self.strip.left + slot.left as i32,
            right: self.strip.left + (slot.left + slot.width) as i32,
            ..self.strip
        }
    }

    fn place_icons(&self) {
        for slot in &self.slots {
            if let Kind::Item(index) = slot.kind {
                tray::place(&self.items[index], self.icon_rect(slot));
            }
        }
    }

    fn draw(&self, gfx: &Gfx) -> Result<()> {
        let s = self.dpi;
        self.canvas.clear(gfx);
        let pictures: Vec<&ID2D1Bitmap1> = self.pictures.iter().map(|(_, bitmap)| bitmap).collect();
        let pale = self.pale.load(Ordering::Relaxed);
        self.canvas.paint(gfx, |dc| unsafe { paint(gfx, dc, &self.slots, self.open, &pictures, self.logo.as_ref(), pale, s) })?;
        self.canvas.present(0)?;
        if !self.revealed.replace(true) {
            let _ = unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
        }
        Ok(())
    }
}

/// Draw the bar's contents (pixels, top-left at the screen's top-left). Apart from Bar so the offscreen test
/// can draw it too.
#[allow(clippy::too_many_arguments)]
unsafe fn paint(
    gfx: &Gfx,
    dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext,
    slots: &[Slot],
    open: Option<usize>,
    pictures: &[&ID2D1Bitmap1],
    logo: Option<&ID2D1Bitmap1>,
    pale: bool,
    s: f32,
) -> Result<()> {
    // the template: white text and symbols over a dark backdrop, black at 85 % over a light one, no shadow
    let (tone, alpha) = if pale { (1.0, 1.0) } else { (0.0, 0.85) };
    unsafe {
            // an open menu's title sits on a 25 pt pill reaching 14.3 pt past its ink: black at 8 % (plus-darker)
            // over light backdrops, white at 8 % (plus-lighter) over dark ones
            if let Some(slot) = open.and_then(|index| slots.get(index)) {
                let pad = if slot.kind == Kind::Logo { LOGO_PILL_PAD } else { PILL_PAD } * s;
                let (top, bottom) = ((PILL_MIDDLE - PILL_HEIGHT / 2.0) * s, (PILL_MIDDLE + PILL_HEIGHT / 2.0) * s);
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: rect(slot.ink_left - pad, top, slot.ink_left + slot.ink_width + pad, bottom),
                        radiusX: PILL_HEIGHT * s / 2.0,
                        radiusY: PILL_HEIGHT * s / 2.0,
                    },
                    gfx.ink(color(tone, tone, tone, 0.08)),
                );
            }
            let ink = gfx.ink(color(tone, tone, tone, alpha));
            for slot in slots {
                let centre = slot.ink_left + slot.ink_width / 2.0;
                if let Some(layout) = &slot.layout {
                    // text sits on the template's baseline (27.1 pt down there), moved to the bar's middle
                    let at = Vector2::new(slot.ink_left - slot.ink_offset, BASELINE * s - baseline_of(layout));
                    dc.DrawTextLayout(at, layout, ink, D2D1_DRAW_TEXT_OPTIONS_NONE);
                    if slot.kind == Kind::Language {
                        let middle = (BASELINE - 3.6) * s;
                        let reach = (slot.ink_width / 2.0, 7.4 * s);
                        dc.DrawRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: rect(centre - reach.0, middle - reach.1, centre + reach.0, middle + reach.1),
                                radiusX: 3.4 * s,
                                radiusY: 3.4 * s,
                            },
                            ink,
                            1.15 * s,
                            None,
                        );
                    }
                } else if let Kind::Item(index) = slot.kind {
                    let reach = ITEM * s / 2.0;
                    let middle = ICON_MIDDLE * s;
                    dc.DrawBitmap(
                        pictures[index],
                        Some(&rect(centre - reach, middle - reach, centre + reach, middle + reach)),
                        1.0,
                        D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                        None,
                        None,
                    );
                } else if slot.kind == Kind::Logo && let Some(logo) = logo {
                    // a picture of the user's own (`logo.png`) wins over the Apple
                    let shape = logo.GetSize();
                    let fit = 16.5 * s / shape.width.max(shape.height);
                    let (w, h) = (shape.width * fit / 2.0, shape.height * fit / 2.0);
                    let middle = ICON_MIDDLE * s;
                    dc.DrawBitmap(
                        logo,
                        Some(&rect(centre - w, middle - h, centre + w, middle + h)),
                        1.0,
                        D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                        None,
                        None,
                    );
                } else if let Some(symbol) = slot.symbol {
                    // the template's outlines at the template's height; the others centred on the icon line
                    let middle = symbols::template_middle(symbol).map_or(ICON_MIDDLE, |middle| middle + CENTRE_SHIFT) * s;
                    symbols::draw(gfx, dc, symbol, Vector2::new(centre, middle), s, tone, alpha)?;
                }
            }
            Ok(())
    }
}

impl Bar {
    /// The entries of a real drop-down. Sub-menus are flattened, indented under their parent.
    fn real_entries(&self, index: usize) -> Vec<Entry> {
        fn push(hwnd: HWND, items: &[MenuItem], depth: usize, out: &mut Vec<Entry>) {
            for item in items {
                if item.separator {
                    if out.last().is_some_and(|last| last.action.is_some() || !last.label.is_empty()) {
                        out.push(Entry::line());
                    }
                    continue;
                }
                let indent = "    ".repeat(depth);
                let label = match &item.shortcut {
                    Some(shortcut) => format!("{indent}{}\t{shortcut}", item.label),
                    None => format!("{indent}{}", item.label),
                };
                let runnable = item.enabled && item.children.is_empty() && item.id != 0;
                out.push(Entry { label, action: runnable.then_some(Action::MenuCommand(hwnd, item.id)), checked: item.checked });
                push(hwnd, &item.children, depth + 1, out);
            }
        }
        let mut entries = Vec::new();
        if let Some(menu) = self.app_menus.as_ref().and_then(|menus| menus.get(index)) {
            push(self.front, &menu.items, 0, &mut entries);
        }
        entries
    }

    fn menu(&self, kind: Kind, wins: &[Win]) -> Vec<Entry> {
        let id = apps::key(&self.app);
        let (mine, others): (Vec<&Win>, Vec<&Win>) = wins.iter().partition(|win| apps::key(&win.app) == id);
        let handles = |wins: &[&Win]| wins.iter().map(|win| win.hwnd).collect::<Vec<_>>();
        let name = &self.name;
        match kind {
            Kind::Logo => vec![
                Entry::new("About This PC", Action::Open("ms-settings:about")),
                Entry::line(),
                Entry::new("Windows Settings…", Action::Open("ms-settings:")),
                Entry::new("System Settings…", Action::Settings("general")),
                Entry::new("Control Center…", Action::ControlCenter),
                Entry {
                    label: "Recording Mode".into(),
                    action: Some(Action::ScreenshotMode),
                    checked: macify_glass::capture_mode::recording(),
                },
                Entry::new("App Store…", Action::Open("ms-windows-store:")),
                Entry::line(),
                Entry::new("Force Quit…", Action::Open("taskmgr.exe")),
                Entry::line(),
                Entry::new("Sleep", Action::Sleep),
                Entry::new("Restart…", Action::Power("Restart this PC now?", &["/r", "/t", "0"])),
                Entry::new("Shut Down…", Action::Power("Shut down this PC now?", &["/s", "/t", "0"])),
                Entry::line(),
                Entry::new("Lock Screen", Action::Lock),
                Entry::new("Log Out…", Action::Power("Log out now?", &["/l"])),
                Entry::line(),
                Entry::new("Quit Macify", Action::Quit),
            ],
            Kind::App => vec![
                Entry::new(format!("Hide {name}"), Action::Minimize(handles(&mine))),
                Entry::new("Hide Others", Action::Minimize(handles(&others))),
                Entry::line(),
                Entry::new(format!("Quit {name}"), Action::Close(handles(&mine))),
            ],
            Kind::Menu(index) if self.app_menus.is_some() => self.real_entries(index),
            Kind::Menu(0) => vec![
                keys("New Window\tCtrl+N", &[VK_CONTROL, VK_N]),
                keys("New Tab\tCtrl+T", &[VK_CONTROL, VK_T]),
                keys("Open…\tCtrl+O", &[VK_CONTROL, VK_O]),
                Entry::line(),
                keys("Save\tCtrl+S", &[VK_CONTROL, VK_S]),
                keys("Print…\tCtrl+P", &[VK_CONTROL, VK_P]),
                Entry::line(),
                keys("Close Tab\tCtrl+W", &[VK_CONTROL, VK_W]),
                keys("Close Window\tAlt+F4", &[VK_MENU, VK_F4]),
            ],
            Kind::Menu(1) => vec![
                keys("Undo\tCtrl+Z", &[VK_CONTROL, VK_Z]),
                keys("Redo\tCtrl+Y", &[VK_CONTROL, VK_Y]),
                Entry::line(),
                keys("Cut\tCtrl+X", &[VK_CONTROL, VK_X]),
                keys("Copy\tCtrl+C", &[VK_CONTROL, VK_C]),
                keys("Paste\tCtrl+V", &[VK_CONTROL, VK_V]),
                keys("Select All\tCtrl+A", &[VK_CONTROL, VK_A]),
                Entry::line(),
                keys("Find…\tCtrl+F", &[VK_CONTROL, VK_F]),
            ],
            Kind::Menu(2) => vec![
                keys("Zoom In\tCtrl++", &[VK_CONTROL, VK_OEM_PLUS]),
                keys("Zoom Out\tCtrl+-", &[VK_CONTROL, VK_OEM_MINUS]),
                keys("Actual Size\tCtrl+0", &[VK_CONTROL, VK_0]),
                Entry::line(),
                keys("Enter Full Screen\tF11", &[VK_F11]),
            ],
            Kind::Menu(3) => {
                let mut entries = vec![
                    Entry::new("Minimize", Action::Minimize(vec![self.front])),
                    Entry::new("Zoom", Action::Zoom(self.front)),
                    Entry::line(),
                    keys("Tile Left\tWin+Left", &[VK_LWIN, VK_LEFT]),
                    keys("Tile Right\tWin+Right", &[VK_LWIN, VK_RIGHT]),
                    Entry::line(),
                    Entry::new("Mission Control", Action::MissionControl),
                ];
                if !mine.is_empty() {
                    entries.push(Entry::line());
                }
                for win in mine {
                    let title: String = apps::title(win.hwnd).chars().take(48).collect();
                    entries.push(Entry { label: title, action: Some(Action::Activate(win.hwnd)), checked: win.hwnd == self.front });
                }
                entries
            }
            Kind::Network => {
                // As the Wi-Fi menu of macOS 26: the title, the network in use under "Known Network", the other
                // networks, and the settings at the bottom. Wired, it is the same menu for Ethernet.
                let profile = NetworkInformation::GetInternetConnectionProfile().ok();
                let name = profile.as_ref().and_then(|profile| profile.ProfileName().ok()).map(|name| name.to_string());
                let wireless = profile.as_ref().is_some_and(|profile| profile.IsWlanConnectionProfile() == Ok(true));
                // Windows' own list of networks to join (the Wi-Fi flyout)
                let others = Entry::new("Other Networks…", Action::Open("ms-availablenetworks:"));
                match name {
                    Some(name) if wireless => vec![
                        Entry::title("Wi-Fi"),
                        Entry::section("Known Network"),
                        Entry { label: name, action: Some(Action::Open("ms-settings:network-wifi")), checked: true },
                        others,
                        Entry::line(),
                        Entry::new("Wi-Fi Settings…", Action::Open("ms-settings:network-wifi")),
                    ],
                    Some(name) => vec![
                        Entry::title("Ethernet\tConnected"),
                        Entry { label: name, action: Some(Action::Open("ms-settings:network-ethernet")), checked: true },
                        Entry::line(),
                        others,
                        Entry::line(),
                        Entry::new("Network Settings…", Action::Open("ms-settings:network-status")),
                    ],
                    None => vec![
                        Entry::title("Wi-Fi"),
                        Entry { label: "Not Connected".into(), action: None, checked: false },
                        others,
                        Entry::line(),
                        Entry::new("Network Settings…", Action::Open("ms-settings:network-status")),
                    ],
                }
            }
            Kind::Battery => {
                let status = power();
                let title = if status.BatteryLifePercent <= 100 {
                    format!("Battery\t{}%", status.BatteryLifePercent)
                } else {
                    "Battery".into()
                };
                vec![
                    Entry { label: title, action: None, checked: false },
                    Entry {
                        label: if status.ACLineStatus == 1 { "Power adapter connected" } else { "On battery power" }.into(),
                        action: None,
                        checked: false,
                    },
                    Entry::line(),
                    Entry::new("Power & Battery Settings…", Action::Open("ms-settings:powersleep")),
                ]
            }
            Kind::Language => vec![
                keys("Switch Input Language\tWin+Space", &[VK_LWIN, VK_SPACE]),
                Entry::new("Language Settings…", Action::Open("ms-settings:regionlanguage")),
                Entry::new("Typing Settings…", Action::Open("ms-settings:typing")),
            ],
            Kind::Control => vec![Entry::new("Control Center…", Action::ControlCenter)],
            Kind::Volume | Kind::Item(_) => Vec::new(),
            Kind::Clock => vec![
                Entry { label: clock(self.hwnd), action: None, checked: false },
                Entry::line(),
                keys("Notification Center\tWin+N", &[VK_LWIN, VK_N]),
                Entry::new("Date & Time Settings…", Action::Open("ms-settings:dateandtime")),
                Entry::new("Notification Settings…", Action::Open("ms-settings:notifications")),
            ],
            _ => vec![keys(&format!("{name} Help\tF1"), &[VK_F1])],
        }
    }

    fn pop(&mut self, gfx: &Gfx, wins: &[Win], index: usize) -> Result<Reply> {
        let slot = &self.slots[index];
        if matches!(slot.kind, Kind::Search | Kind::Item(_)) {
            return Ok(Reply::Done(0));
        }
        if matches!(slot.kind, Kind::Volume | Kind::Control | Kind::Clock) {
            let action = match slot.kind {
                Kind::Volume => Action::Sound,
                Kind::Clock => Action::NotificationCenter,
                _ => Action::ControlCenter,
            };
            self.open = Some(index);
            self.draw(gfx)?;
            if slot_kind_is_clock(&self.slots, index) {
                // watch the Notification Center, so the highlight goes when it closes
                self.center_since = Some(Instant::now());
                self.center_seen = false;
                unsafe { SetTimer(Some(self.hwnd), CENTER_TIMER, 150, None) };
            }
            return Ok(Reply::Act(action));
        }
        let menu = Menu {
            at: POINT { x: self.strip.left + slot.left as i32, y: self.strip.bottom + (3.0 * self.dpi) as i32 },
            above: false,
            entries: self.menu(slot.kind, wins),
        };
        self.open = Some(index);
        self.draw(gfx)?;
        Ok(Reply::Menu(menu))
    }

    pub fn message(&mut self, gfx: &Gfx, wins: &[Win], msg: u32, wparam: WPARAM, lparam: LPARAM) -> Result<Reply> {
        let mut point = POINT {
            x: (lparam.0 & 0xFFFF) as i16 as i32,
            y: (lparam.0 >> 16 & 0xFFFF) as i16 as i32,
        };
        if msg == WM_MOUSEWHEEL {
            let _ = unsafe { ScreenToClient(self.hwnd, &mut point) };
        }
        let x = point.x as f32;
        let over = self.slots.iter().position(|slot| x >= slot.left && x < slot.left + slot.width);
        Ok(match msg {
            WM_MOUSEACTIVATE => Reply::Done(MA_NOACTIVATE as isize),
            WM_TIMER if wparam.0 == CENTER_TIMER => {
                // the clock stays highlighted while the Notification Center is open, and not a moment longer
                // (it also closes by itself: a click elsewhere, Escape)
                let since = self.center_since.map_or(Duration::ZERO, |since| since.elapsed());
                let visible = center_visible();
                if visible {
                    self.center_seen = true;
                }
                let gone = if self.center_seen { !visible } else { since > Duration::from_secs(3) };
                if gone {
                    let _ = unsafe { KillTimer(Some(self.hwnd), CENTER_TIMER) };
                    self.center_since = None;
                    if self.open.and_then(|open| self.slots.get(open)).is_some_and(|slot| slot.kind == Kind::Clock) {
                        self.open = None;
                        self.draw(gfx)?;
                    }
                }
                Reply::Done(0)
            }
            WM_TIMER if wparam.0 == LANGUAGE_TIMER => {
                // the window in front decides (its thread has the layout), as when the bar is drawn
                if self.slots.iter().any(|slot| slot.kind == Kind::Language) && language(self.front) != self.language {
                    self.refresh(gfx)?;
                }
                Reply::Done(0)
            }
            WM_TIMER if wparam.0 == CLOCK_TIMER => {
                self.refresh(gfx)?;
                Reply::Done(0)
            }
            WM_POWERBROADCAST | macify_winshell::msg::WM_STATUS | macify_winshell::msg::WM_TRAY => {
                self.refresh(gfx)?;
                Reply::Done(1)
            }
            WM_MOUSEWHEEL if over.is_some_and(|index| self.slots[index].kind == Kind::Volume) => {
                let delta = (wparam.0 >> 16) as i16 as f32 / 120.0;
                let (level, _) = self.sound_state();
                Reply::Act(Action::Volume((level + delta * 0.03).clamp(0.0, 1.0)))
            }
            WM_MOUSEMOVE => {
                if !self.tracking {
                    self.tracking = true;
                    let mut tracking = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe { TrackMouseEvent(&mut tracking)? };
                }
                // macOS draws no hover highlight in the menu bar: only an open menu's title gets its pill
                self.hot = over;
                match over {
                    Some(index) if matches!(self.slots[index].kind, Kind::Volume | Kind::Control)
                        && self.open.is_some_and(|open| matches!(self.slots[open].kind, Kind::Volume | Kind::Control)) => Reply::Done(0),
                    Some(index) if self.open.is_some_and(|open| open != index) => self.pop(gfx, wins, index)?,
                    _ => Reply::Done(0),
                }
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                if self.hot.take().is_some() {
                    self.draw(gfx)?;
                }
                Reply::Done(0)
            }
            WM_LBUTTONDOWN => {
                let Some(index) = over else { return Ok(Reply::Done(0)) };
                if self.open == Some(index) {
                    self.open = None;
                    self.draw(gfx)?;
                    // The Notification Center is a window of its own that keeps the focus (the bar never takes
                    // it), so a second click on the clock has to close it too, not only drop the highlight.
                    if self.slots[index].kind == Kind::Clock {
                        let _ = unsafe { KillTimer(Some(self.hwnd), CENTER_TIMER) };
                        return Ok(Reply::Act(Action::NotificationCenter));
                    }
                    return Ok(Reply::Dismiss(true));
                }
                match self.slots[index].kind {
                    Kind::Item(_) => {
                        self.pressed = Some(index);
                        Reply::Done(0)
                    }
                    Kind::Search => Reply::Act(Action::Spotlight),
                    _ => self.pop(gfx, wins, index)?,
                }
            }
            WM_LBUTTONUP | WM_RBUTTONUP => {
                let pressed = self.pressed.take();
                if let Some(index) = over
                    && let Kind::Item(item) = self.slots[index].kind
                    && (msg == WM_RBUTTONUP || pressed == Some(index))
                {
                    let icon = &self.items[item];
                    let slot = &self.slots[index];
                    let place = self.icon_rect(slot);
                    // Shell_NotifyIconGetRect can return just one rectangle for this icon.
                    tray::place(icon, place);
                    let at = POINT { x: place.left + (place.right - place.left) / 2, y: place.bottom };
                    let again = self.clicked.take().is_some_and(|(owner, id, when)| {
                        owner == icon.owner && id == icon.id && when.elapsed() < Duration::from_millis(unsafe { GetDoubleClickTime() } as u64)
                    });
                    let gesture = if msg == WM_RBUTTONUP {
                        Gesture::Menu
                    } else if again {
                        Gesture::Double
                    } else {
                        self.clicked = Some((icon.owner, icon.id, Instant::now()));
                        Gesture::Click
                    };
                    tray::invoke(icon, gesture, at);
                }
                Reply::Done(0)
            }
            WM_RBUTTONDOWN => match over.map(|index| self.slots[index].kind) {
                Some(Kind::Item(_)) => Reply::Done(0),
                Some(Kind::Control) => Reply::Act(Action::ControlCenter),
                Some(Kind::Volume) => Reply::Act(Action::Open("ms-settings:sound")),
                Some(Kind::Network) => Reply::Act(Action::Open("ms-settings:network-status")),
                Some(Kind::Clock) => Reply::Act(Action::Open("ms-settings:dateandtime")),
                _ => Reply::Act(Action::Settings("dock")),
            },
            _ => Reply::Pass,
        })
    }
}

impl Drop for Bar {
    fn drop(&mut self) {
        unsafe {
            if let (Some(endpoint), Some(listener)) = (&self.volume, &self.listener) {
                let _ = endpoint.UnregisterControlChangeNotify(listener);
            }
            if let Some(token) = self.network {
                let _ = NetworkInformation::RemoveNetworkStatusChanged(token);
            }
            shell::release(self.hwnd);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, arrange, crowded, give_way};

    #[test]
    fn the_clock_ticks_every_second_when_seconds_are_visible() {
        assert_eq!(super::next_clock_tick(true, 21, 250), 800);
        assert_eq!(super::next_clock_tick(false, 21, 250), 38_800);
        assert_eq!(super::next_clock_tick(false, 59, 999), 51);
    }

    #[test]
    fn a_narrow_bar_drops_menus_first_then_tray_icons() {
        // Apple, the app, 8 menus | 10 tray icons, Wi-Fi, volume, search, Control Center, clock
        let mut kinds = vec![Kind::Logo, Kind::App];
        kinds.extend((0..8).map(Kind::Menu));
        let leading = kinds.len();
        kinds.extend((0..10).map(Kind::Item));
        kinds.extend([Kind::Network, Kind::Volume, Kind::Search, Kind::Control, Kind::Clock]);
        let ink = |kind: &Kind| match kind {
            Kind::App => 90.0,
            Kind::Menu(_) => 45.0,
            Kind::Clock => 150.0,
            _ => 18.0,
        };
        let inks: Vec<f32> = kinds.iter().map(ink).collect();
        assert!(!crowded(&inks, leading, 3440.0, 1.0), "an ultrawide screen holds everything");
        assert!(crowded(&inks, leading, 1024.0, 1.0), "a 4:3 screen does not");

        // give way until it fits, as `refresh` does
        let (mut kinds, mut leading) = (kinds, leading);
        while crowded(&kinds.iter().map(ink).collect::<Vec<_>>(), leading, 1024.0, 1.0) {
            let index = give_way(&kinds, leading).expect("something can give way");
            if index < leading {
                leading -= 1;
            }
            kinds.remove(index);
        }
        assert!(matches!(kinds[0], Kind::Logo) && matches!(kinds[1], Kind::App), "Apple and the app stay");
        assert!(kinds.iter().any(|kind| matches!(kind, Kind::Menu(0))), "the first menus stay");
        assert!(!kinds.iter().any(|kind| matches!(kind, Kind::Menu(7))), "the last menu went");
        assert!(kinds.ends_with(&[Kind::Network, Kind::Volume, Kind::Search, Kind::Control, Kind::Clock]), "system items stay");
    }

    #[test]
    fn tray_icons_give_way_only_when_no_menu_is_left() {
        let kinds = [Kind::Logo, Kind::App, Kind::Item(0), Kind::Item(1), Kind::Clock];
        assert_eq!(give_way(&kinds, 2), Some(2), "the leftmost tray icon");
        let kinds = [Kind::Logo, Kind::App, Kind::Menu(0), Kind::Item(0), Kind::Clock];
        assert_eq!(give_way(&kinds, 3), Some(2), "a menu before any tray icon");
        assert_eq!(give_way(&[Kind::Logo, Kind::App, Kind::Clock], 2), None);
    }

    #[test]
    fn the_bar_lands_where_the_template_puts_it() {
        // Desktop Templates, the 1512 pt desktop: ink x and width of Apple, Finder, File, Edit, View, Go, Window,
        // Help on the left; Wi-Fi, Search, Control Center, the clock on the right
        let left = [(20.22, 12.78), (55.48, 41.83), (117.38, 20.75), (158.17, 23.18), (200.48, 30.1), (250.4, 26.42), (297.05, 50.05), (367.36, 27.77)];
        let right = [(1266.35, 16.5), (1302.53, 12.64), (1334.85, 13.15), (1366.61, 124.06)];
        let inks: Vec<f32> = left.iter().chain(&right).map(|(_, w)| *w).collect();
        let lefts = arrange(&inks, left.len(), 1512.0, 1.0);
        for (index, (x, _)) in left.iter().chain(&right).enumerate() {
            // the template's text gaps vary by up to a point with the letters' side bearings
            assert!((lefts[index] - x).abs() < 1.3, "item {index}: {} vs the template's {x}", lefts[index]);
        }
    }

    /// Draws the bar with the real `paint` into an offscreen bitmap and writes PNGs when `MACIFY_PREVIEW_DIR` is
    /// set (a folder): over a dark and a light backdrop, with the app's name's menu open. Not a check.
    #[test]
    fn menu_bar_pictures() {
        use super::*;
        use windows::Win32::Graphics::{
            Direct2D::{
                Common::{D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT},
                D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_CPU_READ, D2D1_BITMAP_OPTIONS_TARGET,
                D2D1_BITMAP_PROPERTIES1, D2D1_MAP_OPTIONS_READ,
            },
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        };
        let Ok(dir) = std::env::var("MACIFY_PREVIEW_DIR") else { return };
        let gfx = Gfx::new().unwrap();
        let (s, width, height) = (2.0f32, 1512u32 * 2, (HEIGHT * 2.0) as u32 + 40);
        let texts: [(Kind, Option<Symbol>, Option<(&str, i32)>); 12] = [
            (Kind::Logo, Some(Symbol::Apple), None),
            (Kind::App, None, Some(("Finder", 700))),
            (Kind::Menu(0), None, Some(("File", 510))),
            (Kind::Menu(1), None, Some(("Edit", 510))),
            (Kind::Menu(2), None, Some(("View", 510))),
            (Kind::Menu(3), None, Some(("Go", 510))),
            (Kind::Menu(4), None, Some(("Window", 510))),
            (Kind::Menu(5), None, Some(("Help", 510))),
            (Kind::Network, Some(Symbol::Wifi(true)), None),
            (Kind::Search, Some(Symbol::Search), None),
            (Kind::Control, Some(Symbol::Switches), None),
            (Kind::Clock, None, Some(("Wed Apr 1  9:41\u{202f}AM", 510))),
        ];
        let mut slots = Vec::new();
        for (kind, symbol, text) in texts {
            let (layout, ink) = match text {
                Some((text, weight)) => {
                    let (layout, extent) = gfx.layout(text, TEXT_FONT, weight, 13.0 * s).unwrap();
                    let ink = ink_of(&layout, extent);
                    (Some(layout), ink)
                }
                None => (None, (0.0, symbol.unwrap().width() * s)),
            };
            slots.push(Slot { kind, symbol, layout, ink_left: 0.0, ink_width: ink.1, ink_offset: ink.0, left: 0.0, width: 0.0 });
        }
        let inks: Vec<f32> = slots.iter().map(|slot| slot.ink_width).collect();
        for (slot, left) in slots.iter_mut().zip(arrange(&inks, 8, width as f32, s)) {
            slot.ink_left = left;
        }
        let format = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };
        let size = D2D_SIZE_U { width, height };
        for (name, pale, open, backdrop) in [
            ("menubar-dark", true, Some(1), [0.16, 0.22, 0.38]),
            ("menubar-light", false, None, [0.86, 0.88, 0.92]),
        ] {
            unsafe {
                let dc = &gfx.dc;
                let target = dc
                    .CreateBitmap(size, None, 0, &D2D1_BITMAP_PROPERTIES1 { pixelFormat: format, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET, colorContext: std::mem::ManuallyDrop::new(None) })
                    .unwrap();
                dc.SetTarget(&target);
                dc.BeginDraw();
                dc.Clear(Some(&color(backdrop[0], backdrop[1], backdrop[2], 1.0)));
                paint(&gfx, dc, &slots, open, &[], None, pale, s).unwrap();
                dc.EndDraw(None, None).unwrap();
                let read = dc
                    .CreateBitmap(size, None, 0, &D2D1_BITMAP_PROPERTIES1 { pixelFormat: format, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, colorContext: std::mem::ManuallyDrop::new(None) })
                    .unwrap();
                read.CopyFromBitmap(None, &target, None).unwrap();
                let mapped = read.Map(D2D1_MAP_OPTIONS_READ).unwrap();
                let mut rgba = Vec::with_capacity((width * height * 4) as usize);
                for y in 0..height as usize {
                    let row = std::slice::from_raw_parts(mapped.bits.add(y * mapped.pitch as usize), width as usize * 4);
                    for px in row.chunks(4) {
                        rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
                    }
                }
                read.Unmap().unwrap();
                dc.SetTarget(None);
                image::save_buffer(std::path::Path::new(&dir).join(format!("{name}.png")), &rgba, width, height, image::ColorType::Rgba8).unwrap();
            }
        }
    }

    #[test]
    fn it_scales_with_the_display() {
        let at_one = arrange(&[12.78, 40.0, 20.0, 16.5, 120.0], 3, 1512.0, 1.0);
        let at_two = arrange(&[25.56, 80.0, 40.0, 33.0, 240.0], 3, 3024.0, 2.0);
        for (a, b) in at_one.iter().zip(&at_two) {
            assert!((a * 2.0 - b).abs() < 1e-3);
        }
    }
}
