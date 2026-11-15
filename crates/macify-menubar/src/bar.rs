use std::{
    sync::Arc,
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
                CLSID_D2D1Shadow, Common::D2D1_COMPOSITE_MODE_SOURCE_OVER,
                D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_INTERPOLATION_MODE_LINEAR,
                ID2D1Bitmap1,
                D2D1_PROPERTY_TYPE_FLOAT, D2D1_PROPERTY_TYPE_VECTOR4, D2D1_ROUNDED_RECT,
                D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION, D2D1_SHADOW_PROP_COLOR,
            },
            DirectWrite::IDWriteTextLayout,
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

use crate::keyline;
use crate::symbols::{self, Symbol};
use macify_glass::gfx::{Canvas, Gfx, TEXT_FONT, color, rect};
use macify_winshell::{
    appmenu::{self, MenuItem, TopMenu},
    apps::{self, Win},
    shell::{self, Action, Entry, Menu, Reply},
    tray::{self, Gesture},
};

const HEIGHT: f32 = 28.0;
const ITEM: f32 = 18.0;
const MENUS: [&str; 5] = ["File", "Edit", "View", "Window", "Help"];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Logo,
    App,
    Menu(usize),
    Recording,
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
    extent: Vector2,
    left: f32,
    width: f32,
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
    canvas: Canvas,
    slots: Vec<Slot>,
    dpi: f32,
    pale: bool,
    /// The key line's style: the backdrop under the bar counts as dark (keyline.rs).
    dark_backdrop: bool,
    open: Option<usize>,
    hot: Option<usize>,
    tracking: bool,
    front: HWND,
    app: String,
    name: String,
    volume: Option<(IAudioEndpointVolume, IAudioEndpointVolumeCallback)>,
    network: i64,
    logo: Option<ID2D1Bitmap1>,
    items: Vec<tray::Icon>,
    pictures: Vec<(Arc<[u8]>, ID2D1Bitmap1)>,
    pressed: Option<usize>,
    clicked: Option<(isize, u32, Instant)>,
    sampled: Option<Instant>,
    /// The real menu bar of the app in front, when it has one (`appmenu`).
    app_menus: Option<Vec<TopMenu>>,
}

fn clock() -> String {
    let prefs = macify_core::settings::try_get().map(|all| all.menu_bar).unwrap_or_default();
    let mut date = [0u16; 64];
    let mut time = [0u16; 64];
    let mut flags: windows::Win32::Globalization::TIME_FORMAT_FLAGS =
        if prefs.show_seconds { Default::default() } else { TIME_NOSECONDS };
    if prefs.clock_24h {
        flags |= windows::Win32::Globalization::TIME_FORCE24HOURFORMAT;
    }
    unsafe {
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
        unsafe {
            let dpi = shell::scale();
            let width = GetSystemMetrics(SM_CXSCREEN);
            let height = (HEIGHT * dpi) as i32;
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                macify_winshell::msg::CLASS,
                w!("Tahoe Menu Bar"),
                WS_POPUP,
                0,
                0,
                width,
                height,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            let canvas = gfx.canvas(hwnd, width as u32, height as u32)?;
            let window = hwnd.0 as isize;

            let endpoint = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .and_then(|devices| devices.GetDefaultAudioEndpoint(eRender, eMultimedia))
                .and_then(|device| device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None));
            let volume = match endpoint {
                Ok(endpoint) => {
                    let listener: IAudioEndpointVolumeCallback = Listener(window).into();
                    endpoint.RegisterControlChangeNotify(&listener)?;
                    Some((endpoint, listener))
                }
                Err(_) => None,
            };
            let network = NetworkInformation::NetworkStatusChanged(&NetworkStatusChangedEventHandler::new(
                move |_| PostMessageW(Some(HWND(window as _)), macify_winshell::msg::WM_STATUS, WPARAM(0), LPARAM(0)),
            ))?;

            shell::reserve(hwnd, ABE_TOP, height, macify_winshell::msg::WM_APPBAR);
            let _ = RegisterShellHookWindow(hwnd);
            SetTimer(Some(hwnd), 1, 400, None);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(Self {
                hwnd,
                canvas,
                slots: Vec::new(),
                dpi,
                pale: true,
                dark_backdrop: true,
                open: None,
                hot: None,
                tracking: false,
                front: HWND::default(),
                app: String::new(),
                name: String::new(),
                volume,
                network,
                logo: match apps::picture(&apps::folder().join("logo.png")) {
                    Some(pixels) => Some(gfx.bitmap(pixels.width, pixels.height, &pixels.data)?),
                    None => None,
                },
                items: Vec::new(),
                pictures: Vec::new(),
                pressed: None,
                clicked: None,
                sampled: None,
            app_menus: None,
            })
        }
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
        let _ = unsafe { ShowWindow(self.hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE }) };
    }

    pub fn closed(&mut self, gfx: &Gfx) -> Result<()> {
        self.open = None;
        self.draw(gfx)
    }

    pub fn anchor(&self, sound: bool) -> POINT {
        self.system_anchor(if sound { Kind::Volume } else { Kind::Control })
    }

    fn system_anchor(&self, kind: Kind) -> POINT {
        let slot = self.slots.iter().find(|slot| slot.kind == kind);
        POINT {
            x: slot.map_or(self.canvas.width as i32, |slot| (slot.left + slot.width) as i32),
            y: self.canvas.height as i32 + (6.0 * self.dpi) as i32,
        }
    }

    pub fn volume_endpoint(&self) -> Option<IAudioEndpointVolume> {
        self.volume.as_ref().map(|(endpoint, _)| endpoint.clone())
    }

    pub fn opened(&mut self, gfx: &Gfx, sound: bool) -> Result<()> {
        let kind = if sound { Kind::Volume } else { Kind::Control };
        self.open = self.slots.iter().position(|slot| slot.kind == kind);
        self.draw(gfx)
    }

    pub fn set_volume(&mut self, level: f32) -> Result<()> {
        if let Some((endpoint, _)) = &self.volume {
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
        if let Some((endpoint, _)) = &self.volume {
            unsafe { endpoint.SetMute(!endpoint.GetMute()?.as_bool(), std::ptr::null())? };
        }
        Ok(())
    }

    fn sound_state(&self) -> (f32, bool) {
        match &self.volume {
            Some((endpoint, _)) => unsafe {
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
                // the kit sets menu titles and the clock in Semibold (590)
                Some((title, TEXT_FONT, 600, 13.0))
            }
            Kind::Clock => Some((clock(), TEXT_FONT, 600, 13.0)),
            Kind::Language => Some((language(self.front).chars().take(2).collect(), TEXT_FONT, 700, 10.0)),
            _ => None,
        }
    }

    fn symbol(&self, kind: Kind) -> Option<Symbol> {
        Some(match kind {
            Kind::Search => Symbol::Search,
            Kind::Recording => Symbol::Record,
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
        let (width, height) = (self.canvas.width as i32, self.canvas.height as i32);
        let open_kind = self.open.and_then(|index| self.slots.get(index)).map(|slot| slot.kind);
        let hot_kind = self.hot.and_then(|index| self.slots.get(index)).map(|slot| slot.kind);
        if self.sampled.is_none_or(|sampled| sampled.elapsed() > Duration::from_secs(1)) {
            let luma = shell::luma(RECT { left: 0, top: 0, right: width, bottom: height });
            self.pale = luma <= 165.0 / 255.0;
            self.dark_backdrop = keyline::backdrop_is_dark(luma, self.dark_backdrop);
            self.sampled = Some(Instant::now());
        }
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
        if macify_glass::capture_mode::manual_active() {
            kinds.push(Kind::Recording);
        }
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
            let (layout, extent) = match self.content(kind) {
                Some((text, font, weight, size)) => {
                    let (layout, extent) = gfx.layout(&text, font, weight, size * s)?;
                    (Some(layout), extent)
                }
                None if matches!(kind, Kind::Item(_)) => (None, Vector2::new(ITEM * s, ITEM * s)),
                None => (None, Vector2::new(symbol.map_or(15.0, Symbol::width) * s, 16.0 * s)),
            };
            let pad = match kind {
                // paddings of the Menu Bar component: 9 pt around titles and glyph cells, a 33 pt Apple menu
                Kind::Logo => 8.5,
                Kind::App | Kind::Menu(_) | Kind::Clock => 9.0,
                Kind::Language => 9.0,
                Kind::Item(_) => 5.0,
                _ => 9.0,
            };
            self.slots.push(Slot { kind, symbol, layout, extent, left: 0.0, width: extent.X + pad * s * 2.0 });
        }
        // System slots can appear/disappear after keyboard or power changes;
        // retain selection by identity instead of letting an index drift.
        self.open = open_kind.and_then(|kind| self.slots.iter().position(|slot| slot.kind == kind));
        self.hot = hot_kind.and_then(|kind| self.slots.iter().position(|slot| slot.kind == kind));
        let mut near = 6.0 * s;
        for slot in &mut self.slots[..leading] {
            slot.left = near;
            near += slot.width;
        }
        let mut far = width as f32 - 6.0 * s;
        for slot in self.slots[leading..].iter_mut().rev() {
            far -= slot.width;
            slot.left = far;
        }
        for slot in &self.slots {
            if let Kind::Item(index) = slot.kind {
                let place = RECT { left: slot.left as i32, top: 0, right: (slot.left + slot.width) as i32, bottom: height };
                tray::place(&self.items[index], place);
            }
        }
        unsafe {
            let shape = CreateRectRgn(0, 0, near.ceil() as i32, height);
            let trailing = CreateRectRgn(far as i32, 0, width, height);
            CombineRgn(Some(shape), Some(shape), Some(trailing), RGN_OR);
            let _ = DeleteObject(trailing.into());
            // the key line runs the whole width, along the bottom of the reserved strip
            let line = CreateRectRgn(0, height - (keyline::THICKNESS * s).ceil().max(1.0) as i32, width, height);
            CombineRgn(Some(shape), Some(shape), Some(line), RGN_OR);
            let _ = DeleteObject(line.into());
            SetWindowRgn(self.hwnd, Some(shape), false);
        }
        self.draw(gfx)
    }

    fn draw(&self, gfx: &Gfx) -> Result<()> {
        let s = self.dpi;
        let height = self.canvas.height as f32;
        let tone = if self.pale { 1.0 } else { 0.08 };
        self.canvas.clear(gfx);
        self.canvas.paint(gfx, |dc| unsafe {
            let screen = dc.GetTarget()?;
            let list = dc.CreateCommandList()?;
            dc.SetTarget(&list);
            let ink = gfx.ink(color(tone, tone, tone, 1.0));
            for slot in &self.slots {
                let middle = Vector2::new(slot.left + slot.width / 2.0, height / 2.0);
                if let Some(layout) = &slot.layout {
                    let at = Vector2::new(middle.X - slot.extent.X / 2.0, middle.Y - slot.extent.Y / 2.0);
                    dc.DrawTextLayout(at, layout, ink, D2D1_DRAW_TEXT_OPTIONS_NONE);
                    if slot.kind == Kind::Language {
                        let reach = (slot.extent.X / 2.0 + 3.6 * s, 7.4 * s);
                        dc.DrawRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: rect(middle.X - reach.0, middle.Y - reach.1, middle.X + reach.0, middle.Y + reach.1),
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
                    dc.DrawBitmap(
                        &self.pictures[index].1,
                        Some(&rect(middle.X - reach, middle.Y - reach, middle.X + reach, middle.Y + reach)),
                        1.0,
                        D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                        None,
                        None,
                    );
                } else if let Some(symbol) = slot.symbol {
                    symbols::draw(gfx, dc, symbol, middle, s, tone)?;
                } else if let Some(logo) = &self.logo {
                    let shape = logo.GetSize();
                    let fit = 16.5 * s / shape.width.max(shape.height);
                    let (w, h) = (shape.width * fit / 2.0, shape.height * fit / 2.0);
                    dc.DrawBitmap(
                        logo,
                        Some(&rect(middle.X - w, middle.Y - h, middle.X + w, middle.Y + h)),
                        1.0,
                        D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                        None,
                        None,
                    );
                } else if slot.kind == Kind::Logo {
                    // Four crisp, upright Windows 11 panes. Keep this logo
                    // explicitly white instead of inheriting the adaptive tone.
                    let white = dc.CreateSolidColorBrush(&color(1.0, 1.0, 1.0, 1.0), None)?;
                    let side = (6.0 * s).round().max(1.0);
                    let gap = (2.0 * s).round().max(1.0);
                    let start_x = (middle.X - side - gap / 2.0).round();
                    let start_y = (middle.Y - side - gap / 2.0).round();
                    for row in 0..2 {
                        for col in 0..2 {
                            let x = start_x + col as f32 * (side + gap);
                            let y = start_y + row as f32 * (side + gap);
                            dc.FillRectangle(&rect(x, y, x + side, y + side), &white);
                        }
                    }
                }
            }
            dc.SetTarget(&screen);
            list.Close()?;

            if let Some(slot) = self.open.or(self.hot).and_then(|index| self.slots.get(index)) {
                dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        // the kit: a 25 pt pill in the 28 pt bar, fully rounded, a faint veil of white/black
                        rect: rect(slot.left, 1.5 * s, slot.left + slot.width, height - 1.5 * s),
                        radiusX: (height - 3.0 * s) / 2.0,
                        radiusY: (height - 3.0 * s) / 2.0,
                    },
                    gfx.ink(color(tone, tone, tone, if self.open.is_some() { 0.16 } else { 0.08 })),
                );
            }
            if self.pale {
                let shadow = dc.CreateEffect(&CLSID_D2D1Shadow)?;
                shadow.SetInput(0, &list, true);
                shadow.SetValue(
                    D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32,
                    D2D1_PROPERTY_TYPE_FLOAT,
                    &(1.6 * s).to_ne_bytes(),
                )?;
                let dim = [0.0f32, 0.0, 0.0, 0.5].map(f32::to_ne_bytes).concat();
                shadow.SetValue(D2D1_SHADOW_PROP_COLOR.0 as u32, D2D1_PROPERTY_TYPE_VECTOR4, &dim)?;
                dc.DrawImage(
                    &shadow.GetOutput()?,
                    Some(&Vector2::new(0.0, s)),
                    None,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    D2D1_COMPOSITE_MODE_SOURCE_OVER,
                );
            }
            dc.DrawImage(&list, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            // macOS 27's key line: 1 pt of L* 50 grey, opaque over light backdrops, 35 % over dark ones
            let grey = keyline::grey();
            let thickness = (keyline::THICKNESS * s).max(1.0);
            dc.FillRectangle(
                &rect(0.0, height - thickness, self.canvas.width as f32, height),
                gfx.ink(color(grey, grey, grey, keyline::opacity(self.dark_backdrop))),
            );
            Ok(())
        })?;
        self.canvas.present(0)
    }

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
                    label: "Screenshot / Recording Mode".into(),
                    action: Some(Action::ScreenshotMode),
                    checked: macify_glass::capture_mode::manual_active(),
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
                let title = NetworkInformation::GetInternetConnectionProfile()
                    .and_then(|profile| profile.ProfileName())
                    .map(|name| name.to_string())
                    .unwrap_or_else(|_| "Not connected".into());
                vec![
                    Entry { label: title, action: None, checked: false },
                    Entry::line(),
                    Entry::new("Wi-Fi Settings…", Action::Open("ms-settings:network-wifi")),
                    Entry::new("Network Settings…", Action::Open("ms-settings:network-status")),
                    Entry::new("VPN Settings…", Action::Open("ms-settings:network-vpn")),
                ]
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
            Kind::Recording => vec![Entry::new("Turn Off Screenshot Mode", Action::ScreenshotMode)],
            Kind::Clock => vec![
                Entry { label: clock(), action: None, checked: false },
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
            return Ok(Reply::Act(action));
        }
        let menu = Menu {
            at: POINT { x: slot.left as i32, y: self.canvas.height as i32 + (3.0 * self.dpi) as i32 },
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
            WM_TIMER => {
                let now = unsafe { GetLocalTime() };
                let wait = 60_000 - (now.wSecond as u32 * 1000 + now.wMilliseconds as u32) + 50;
                unsafe { SetTimer(Some(self.hwnd), 1, wait, None) };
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
                if self.hot != over {
                    self.hot = over;
                    self.draw(gfx)?;
                }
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
                    return Ok(Reply::Dismiss(true));
                }
                match self.slots[index].kind {
                    Kind::Item(_) => {
                        self.pressed = Some(index);
                        Reply::Done(0)
                    }
                    Kind::Recording => Reply::Act(Action::ScreenshotMode),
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
                    let at = POINT { x: (slot.left + slot.width / 2.0) as i32, y: self.canvas.height as i32 };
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
            if let Some((endpoint, listener)) = &self.volume {
                let _ = endpoint.UnregisterControlChangeNotify(listener);
            }
            let _ = NetworkInformation::RemoveNetworkStatusChanged(self.network);
            shell::release(self.hwnd);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
