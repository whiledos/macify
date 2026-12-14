use std::{
    f32::consts::PI,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT},
        Graphics::{
            Direct2D::{
                D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                ID2D1Bitmap1,
            },
            DirectWrite::{DWRITE_WORD_WRAPPING_NO_WRAP, IDWriteTextLayout},
            Gdi::{CreateRectRgn, SetWindowRgn},
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE,
            Input::KeyboardAndMouse::{
                ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
            },
            Shell::ABE_BOTTOM,
            WindowsAndMessaging::*,
        },
    },
    core::{Error, Result, w},
};
use windows_numerics::Vector2;

use crate::fisheye::Fish;
use crate::tile::{self, Art};

use macify_core::settings::{self, DockSettings, FinderApp, IconStyle};
use macify_glass::{
    engine::{MAX_SHAPES, Scene, Shape, ShapeKind},
    gfx::{Canvas, Capture, Gfx, Lens, TEXT_FONT, color, rect, live_change, sift},
    look, monitors::{self, Monitor},
};
use macify_winshell::{
    apps::{self, TRASH, Win},
    shell::{self, Action, Entry, Menu, Reply},
};

// Proportions of the Dock in Apple's macOS 26 UI Kit (36 pt icon, 8 pt above it and 11 pt below it in a 55 pt
// dock, 8 pt at the sides, corner radius 15, a divider cell of 11 pt) scaled by 1.5 to this dock's 54 px icon.
const ICON: f32 = 54.0;
const REST: f32 = 16.5;
// The divider cell: in the Desktop Templates dock the icons on both sides of the 1 pt line are 65 pt apart
// centre to centre (20 pt more than two neighbours), times 1.5.
const GAP: f32 = 30.0;
const EDGE: f32 = 12.0;
const PILL: f32 = 82.5;
const RADIUS: f32 = 22.5;
const FLOAT: f32 = 8.0;
const HEIGHT: f32 = 320.0;
const BOUNCE: f32 = 0.56;
const LAUNCH: Duration = Duration::from_secs(12);
const SIZES: [(&str, f32); 3] = [("Small", 0.75), ("Medium", 1.0), ("Large", 1.3)];
const LIMITS: (f32, f32) = (0.6, 1.6);
pub const SETTLE: usize = 2;
const CALM: u8 = 3;
pub const RECYCLE_TIMER: usize = 3;
/// Polls the pointer while the dock hides itself at the screen edge.
pub const AUTOHIDE_TIMER: usize = 4;
/// Fires once the pointer has rested on an icon with two or more windows (see `peek_target`).
pub const PEEK_TIMER: usize = 5;

/// An icon the pointer rests on whose windows can be picked from (the compositor shows them over it).
pub struct Peek {
    /// `apps::key` of the item.
    pub id: String,
    pub windows: Vec<isize>,
    /// The top centre of the icon on the screen.
    pub anchor: POINT,
    pub icon: Option<ID2D1Bitmap1>,
}
const MAX_RECENTS: usize = 3;
const HIDE_DELAY: Duration = Duration::from_millis(350);
const POOF: Duration = Duration::from_millis(350);

/// An icon being dragged to a new place (or out of the dock).
struct Reorder {
    id: String,
    /// Pointer offset from the icon's centre when it was picked up.
    grab: f32,
    /// Held far enough above the dock to be dropped as "remove".
    removing: bool,
}

/// The slot a dragged icon drops into: how many of the other icons' centres lie to its left.
fn slot_for(centers: &[f32], cursor: f32) -> usize {
    centers.iter().filter(|center| **center < cursor).count()
}

/// `app` becomes the most recent; pinned apps never appear in the recents, duplicates collapse.
fn updated_recents(recents: &[String], app: &str, pins: &[String], max: usize) -> Vec<String> {
    let id = apps::key(app);
    if app == TRASH || pins.iter().any(|pin| apps::key(pin) == id) {
        return recents.to_vec();
    }
    let mut next = vec![app.to_owned()];
    next.extend(recents.iter().filter(|recent| apps::key(recent) != id).cloned());
    next.retain(|recent| !pins.iter().any(|pin| apps::key(pin) == apps::key(recent)));
    next.truncate(max);
    next
}
/// A bundled PNG as premultiplied BGRA pixels.
fn embedded(bytes: &[u8]) -> Option<macify_winshell::apps::Pixels> {
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?.to_rgba8();
    // the bundled icons keep a transparent margin; the other icons of the dock are trimmed of it, so these must be too
    let image = {
        let (w, h) = image.dimensions();
        let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
        for (x, y, px) in image.enumerate_pixels() {
            if px[3] > 12 {
                (left, top, right, bottom) = (left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1));
            }
        }
        if right > left && bottom > top { image::imageops::crop_imm(&image, left, top, right - left, bottom - top).to_image() } else { image }
    };
    let (width, height) = image.dimensions();
    let mut data = Vec::with_capacity(image.as_raw().len());
    for px in image.pixels() {
        let [r, g, b, a] = px.0;
        let premultiply = |c: u8| ((c as u32 * a as u32 + 127) / 255) as u8;
        data.extend_from_slice(&[premultiply(b), premultiply(g), premultiply(r), a]);
    }
    Some(macify_winshell::apps::Pixels { width, height, data })
}

const FINDER_PNG: &[u8] = include_bytes!("../assets/finder.png");
const APPS_PNG: &[u8] = include_bytes!("../assets/apps.png");
const FINDER_DARK_PNG: &[u8] = include_bytes!("../assets/finder-dark.png");
const APPS_DARK_PNG: &[u8] = include_bytes!("../assets/apps-dark.png");

/// A dock icon for the current theme. `%LOCALAPPDATA%\Macify\icons\<name>-dark.png` (dark theme) or
/// `<name>.png` (any theme) wins if the user put one there, e.g. the real macOS 26 icons of both looks;
/// otherwise the bundled icon of the theme is used (see assets/CREDITS.md). `name` is `finder` or `apps`.
fn themed_icon(gfx: &Gfx, name: &str, dark: bool) -> Option<ID2D1Bitmap1> {
    let style = tile::style();
    // Glass and Tinted need a symbol to show: the drawn Finder face and Apps grid have one (their pictures are
    // full artwork the restyle cannot tell apart from their plates), so the caller falls back to those
    if style.symbolic() {
        return None;
    }
    // the Dark and Light tones are the artwork of that look, as it is
    let dark = match style.tone {
        IconStyle::Dark => true,
        IconStyle::Light => false,
        IconStyle::Default => dark,
    };
    let style = tile::Style::default();
    let folder = macify_core::paths::state_dir().join("icons");
    let mut files = Vec::new();
    if dark {
        files.push(folder.join(format!("{name}-dark.png")));
    }
    files.push(folder.join(format!("{name}.png")));
    let pixels = files
        .iter()
        .find_map(|path| std::fs::read(path).ok().and_then(|bytes| embedded(&bytes)))
        .or_else(|| {
            embedded(match (name == "finder", dark) {
                (true, false) => FINDER_PNG,
                (true, true) => FINDER_DARK_PNG,
                (false, false) => APPS_PNG,
                (false, true) => APPS_DARK_PNG,
            })
        })?;
    tile::bake_as(gfx, Art::Bare(&pixels), style).ok()
}

enum Kind {
    Finder,
    Start,
    App(String),
    Divider,
}

struct Item {
    kind: Kind,
    id: String,
    name: String,
    icon: Option<ID2D1Bitmap1>,
    label: Option<(IDWriteTextLayout, Vector2)>,
    windows: Vec<HWND>,
    presence: f32,
    leaving: bool,
    bounce: Option<f32>,
    launched: Option<Instant>,
    left: f32,
    width: f32,
    scale: f32,
    drawn: Option<RECT>,
}

pub struct Dock {
    pub hwnd: HWND,
    canvas: Canvas,
    lens: Lens,
    items: Vec<Item>,
    pins: Vec<String>,
    screen: RECT,
    area: RECT,
    region: RECT,
    focus: RECT,
    pill: (f32, f32),
    dpi: f32,
    size: f32,
    settings: DockSettings,
    zoom_velocity: f32,
    dark: bool,
    visible: bool,
    cursor: f32,
    hover: bool,
    zoom: f32,
    pressed: Option<usize>,
    tagged: Option<usize>,
    drag: Option<(f32, f32)>,
    grip: bool,
    tracking: bool,
    recycle_full: Option<bool>,
    probing: bool,
    reprobe: bool,
    calm: u8,
    stale: bool,
    /// When this surface last drew its glass (see `live_change`).
    drawn_at: std::time::Instant,
    recents: Vec<String>,
    /// 0 = shown, 1 = slid off the screen edge (autohide).
    hide: f32,
    hide_target: f32,
    region_hidden: bool,
    /// Whether the dock was put back on top for the icons that rise now (see `clip`).
    raised: bool,
    /// The icon style the icons were baked in (rebaked when it changes, see `restyle`).
    style: tile::Style,
    leave_since: Option<Instant>,
    /// A pinned icon under a pressed button: (index, x, y). Becomes a drag once it moves.
    candidate: Option<(usize, f32, f32)>,
    reorder: Option<Reorder>,
    /// Where the "poof" of a removed icon is, and since when.
    poof: Option<(f32, f32, Instant)>,
    /// The item (`apps::key`) whose window picker is waiting for `PEEK_TIMER`.
    peek: Option<String>,
    /// The window picker is open over an icon: the dock stays magnified (and shown) while the pointer is on it.
    held: bool,
    /// How far the dock is shrunk to fit the screen (1 = the size the user chose); see `fit_factor`.
    fit: f32,
    loader: Loader,
    /// The window is to be shown once its next drawing is presented (never with an old or empty picture).
    reveal: bool,
}

/// The margin the Dock keeps from each side of the screen when it has to shrink, in points.
const SIDE: f32 = 10.0;

/// How much the dock shrinks so that it fits the screen, as macOS's Dock does: 1 when it fits, less on a narrow
/// screen (a 4:3 or 5:4 monitor with many apps open). `natural` is its width at the chosen size, `room` the width
/// it may take.
fn fit_factor(natural: f32, room: f32) -> f32 {
    if natural <= room || natural <= 0.0 || room <= 0.0 { 1.0 } else { (room / natural).max(0.25) }
}

fn dock_area(screen: RECT, dpi: f32) -> RECT {
    RECT { top: (screen.bottom - (HEIGHT * dpi) as i32).max(screen.top), ..screen }
}

fn anchor(screen: RECT, x: f32, y: i32) -> POINT {
    POINT {
        x: (screen.left + x.round() as i32).clamp(screen.left, screen.right - 1),
        y: y.clamp(screen.top, screen.bottom - 1),
    }
}

/// Both the edge and the magnified hit area end at this display's boundaries.
fn above_dock(screen: RECT, at: POINT, top: i32, pill: (f32, f32), shown: bool) -> bool {
    if !(screen.left..screen.right).contains(&at.x) || !(screen.top..screen.bottom).contains(&at.y) {
        return false;
    }
    let x = (at.x - screen.left) as f32;
    at.y == screen.bottom - 1 || (shown && at.y >= top && x >= pill.0 && x < pill.0 + pill.1)
}

fn approach(value: &mut f32, target: f32, rate: f32, dt: f32) -> bool {
    let previous = *value;
    let next = target + (*value - target) * (-rate * dt).exp();
    *value = if (next - target).abs() < 0.002 { target } else { next };
    *value != target || *value != previous
}

fn spring(value: &mut f32, velocity: &mut f32, target: f32, dt: f32) -> bool {
    // Exact damped-spring integration: missed frames advance by elapsed time
    // rather than stretching a short hover animation into slow motion.
    let previous = *value;
    let dt = dt.clamp(0.0, 0.25);
    let decay = (-17.0 * dt).exp();
    let frequency = 151.0_f32.sqrt();
    let (sine, cosine) = (frequency * dt).sin_cos();
    let offset = *value - target;
    let speed = *velocity;
    *value = target + decay * (offset * cosine + (speed + 17.0 * offset) / frequency * sine);
    *velocity = decay * (speed * cosine - (17.0 * speed + 440.0 * offset) / frequency * sine);
    *value = (*value).clamp(0.0, 1.04);
    if (*value - target).abs() < 0.001 && (*velocity).abs() < 0.01 {
        *value = target;
        *velocity = 0.0;
        *value != previous
    } else {
        true
    }
}

/// Windows that the Finder icon gathers: Macify's Finder windows, and File Explorer's when the icon opens Explorer.
fn under_finder(app: &str, explorer: bool) -> bool {
    app == apps::FINDER_APP || (explorer && apps::is_explorer(app))
}

/// What a click on an icon with these windows does: open the app, hide its only window when it is in front,
/// or bring its windows forward.
fn focus(windows: &[HWND], open: Action) -> Action {
    let front = unsafe { GetForegroundWindow() };
    match windows {
        [] => open,
        [only] if *only == front => Action::Minimize(vec![front]),
        [.., last] if windows.contains(&front) => Action::Activate(*last),
        [first, ..] => Action::Activate(*first),
    }
}

/// Finds the names and icons of apps that just opened on a thread of its own: asking the shell for them took up to
/// a fifth of a second on the Dock's thread, and the Dock froze exactly while the new app's icon bounced in.
struct Loader {
    ask: std::sync::mpsc::Sender<String>,
    got: std::sync::mpsc::Receiver<(String, String, Option<macify_winshell::apps::Pixels>)>,
}

impl Loader {
    /// `dock` is woken when an answer is ready (the Dock's loop may be idle).
    fn start(dock: HWND) -> Self {
        let (ask, asked) = std::sync::mpsc::channel::<String>();
        let (found, got) = std::sync::mpsc::channel();
        let window = dock.0 as isize;
        let _ = std::thread::Builder::new().name("macify-dock-icons".into()).spawn(move || {
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
            }
            for app in asked {
                let answer = (app.clone(), apps::name(&app), apps::icon(&app));
                if found.send(answer).is_err() {
                    return;
                }
                let _ = unsafe { PostMessageW(Some(HWND(window as _)), WM_NULL, windows::Win32::Foundation::WPARAM(0), LPARAM(0)) };
            }
        });
        Self { ask, got }
    }
}

fn load(gfx: &Gfx, app: &str) -> Result<Option<ID2D1Bitmap1>> {
    match apps::icon(app) {
        Some(pixels) => Ok(Some(tile::bake(gfx, Art::Icon(&pixels))?)),
        None => Ok(None),
    }
}

impl Item {
    fn new(kind: Kind, name: String, icon: Option<ID2D1Bitmap1>) -> Self {
        let id = match &kind {
            Kind::App(app) => apps::key(app),
            Kind::Finder => apps::key(apps::FINDER_APP),
            _ => String::new(),
        };
        Self {
            kind,
            id,
            name,
            icon,
            label: None,
            windows: Vec::new(),
            presence: 0.0,
            leaving: false,
            bounce: None,
            launched: None,
            left: 0.0,
            width: 0.0,
            scale: 1.0,
            drawn: None,
        }
    }

    fn app(gfx: &Gfx, app: &str) -> Result<Self> {
        Ok(Self::new(Kind::App(app.into()), apps::name(app), load(gfx, app)?))
    }

    fn span(&self, spacing: f32) -> f32 {
        self.presence * if matches!(self.kind, Kind::Divider) { GAP } else { ICON + spacing }
    }
}

impl Dock {
    pub fn new(gfx: &Gfx) -> Result<Self> {
        Self::on_monitor(gfx, monitors::at(POINT::default()))
    }

    pub fn on_monitor(gfx: &Gfx, monitor: Monitor) -> Result<Self> {
        unsafe {
            let dpi = monitor.scale();
            let screen = monitor.rect;
            let area = dock_area(screen, dpi);
            let (width, height) = (monitor.width(), area.bottom - area.top);
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                macify_winshell::msg::CLASS,
                w!("Tahoe Dock"),
                WS_POPUP,
                area.left,
                area.top,
                width,
                height,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            macify_core::zorder::set_layer(hwnd, macify_core::zorder::Layer::Strip);
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)?;
            let canvas = gfx.canvas(hwnd, width as u32, height as u32)?;
            let lens = Lens::new(gfx, &canvas)?;

            apps::set_dark(look::current().dark);
            let style = tile::Style::of(&settings::dock(), look::current().dark);
            tile::set_style(style);
            let pins = apps::load_pins();
            // The macOS 26 icons for Finder and Apps (see CREDITS.md); the drawn tiles are the fallback.
            // A tile that fails to draw must not stop the dock from starting.
            let finder_icon = themed_icon(gfx, "finder", look::current().dark);
            let apps_icon = themed_icon(gfx, "apps", look::current().dark);
            let mut items = vec![
                Item::new(Kind::Finder, "Finder".into(), finder_icon.or_else(|| tile::bake(gfx, Art::Finder).ok())),
                Item::new(Kind::Start, "Apps".into(), Some(match apps_icon {
                    Some(icon) => icon,
                    None => tile::bake(gfx, Art::Grid)?,
                })),
            ];
            for pin in &pins {
                items.push(Item::app(gfx, pin)?);
            }
            let preferences = settings::dock();
            let recents = apps::load_recents();
            if preferences.show_recents {
                for app in recents.iter().filter(|app| !pins.iter().any(|pin| apps::key(pin) == apps::key(app))) {
                    items.push(Item::app(gfx, app)?);
                }
            }
            items.push(Item::new(Kind::Divider, String::new(), None));
            items.push(Item::new(Kind::App(TRASH.into()), apps::name(TRASH), None));

            let size = preferences.size;
            if !preferences.autohide {
                shell::reserve(hwnd, ABE_BOTTOM, ((FLOAT * 2.0 + PILL) * dpi * size) as i32, macify_winshell::msg::WM_APPBAR, screen);
            }
            let mut dock = Self {
                hwnd,
                canvas,
                lens,
                items,
                pins,
                screen,
                area,
                region: RECT::default(),
                focus: RECT::default(),
                pill: (0.0, 0.0),
                dpi,
                size,
                settings: preferences,
                zoom_velocity: 0.0,
                dark: look::current().dark,
                visible: false,
                cursor: 0.0,
                hover: false,
                zoom: 0.0,
                pressed: None,
                tagged: None,
                drag: None,
                grip: false,
                tracking: false,
                recycle_full: None,
                probing: false,
                reprobe: false,
                calm: 0,
                stale: true,
                drawn_at: std::time::Instant::now(),
                recents,
                hide: 0.0,
                hide_target: 0.0,
                region_hidden: false,
                raised: false,
                style,
                leave_since: None,
                candidate: None,
                reorder: None,
                poof: None,
                peek: None,
                held: false,
                fit: 1.0,
                loader: Loader::start(hwnd),
                reveal: false,
            };
            if preferences.autohide && SetTimer(Some(hwnd), AUTOHIDE_TIMER, 60, None) == 0 {
                return Err(Error::from_thread());
            }
            dock.refresh_recycle_bin(gfx)?;
            // Refresh when Explorer or another app changes the bin, even if
            // the pointer never enters the dock. Only state changes reload it.
            if SetTimer(Some(hwnd), RECYCLE_TIMER, 1500, None) == 0 {
                return Err(Error::from_thread());
            }
            Ok(dock)
        }
    }

    pub fn screen(&self) -> RECT {
        self.screen
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some() || self.reorder.is_some() || self.pressed.is_some()
    }

    /// Move one Dock, preserving its app list, icon cache, animations, timers and shell registration.
    /// Show it with the new backdrop on the next draw, never with a frame from the old display.
    pub fn move_to(&mut self, gfx: &Gfx, monitor: Monitor) -> Result<()> {
        let dpi = monitor.scale();
        if self.screen == monitor.rect && self.dpi == dpi {
            return Ok(());
        }
        let area = dock_area(monitor.rect, dpi);
        let (width, height) = (monitor.width(), area.bottom - area.top);
        self.canvas.resize(gfx, width as u32, height as u32)?;
        self.lens = Lens::new(gfx, &self.canvas)?;
        unsafe {
            SetWindowPos(self.hwnd, None, area.left, area.top, width, height, SWP_HIDEWINDOW | SWP_NOACTIVATE | SWP_NOZORDER)?;
            let _ = KillTimer(Some(self.hwnd), SETTLE);
        }
        self.canvas.set_presentation(gfx, 1.0, Vector2::default(), Vector2::default(), 1.0)?;
        self.screen = monitor.rect;
        self.area = area;
        self.dpi = dpi;
        self.probing = false;
        self.reprobe = false;
        self.disarm_peek();
        self.tracking = false;
        self.held = false;
        self.hover = false;
        self.grip = false;
        self.tagged = None;
        self.zoom = 0.0;
        self.zoom_velocity = 0.0;
        self.hide = 0.0;
        self.hide_target = 0.0;
        self.region_hidden = false;
        self.leave_since = None;
        self.poof = None;
        for item in &mut self.items {
            item.drawn = None;
            item.label = None;
        }
        self.stale = true;
        self.reveal = self.visible;
        self.reserve_space();
        Ok(())
    }

    pub fn invalidate(&mut self) {
        self.stale = true;
    }

    pub fn refresh_recycle_bin(&mut self, gfx: &Gfx) -> Result<()> {
        let Some(full) = apps::recycle_bin_full() else { return Ok(()) };
        let is_trash = |item: &&Item| matches!(&item.kind, Kind::App(app) if app.eq_ignore_ascii_case(TRASH));
        if self.recycle_full == Some(full)
            && self.items.iter().filter(is_trash).all(|item| item.icon.is_some())
        {
            return Ok(());
        }
        // Keep the last good icon if a transient Shell call fails, and retry
        // next time rather than remembering a state we have not displayed.
        // the installed macOS trash can (its -dark file in the dark theme), else Windows' Recycle Bin
        let Some(pixels) = apps::recycle_bin_art(full) else { return Ok(()) };
        let icon = tile::bake(gfx, Art::Bare(&pixels))?;
        for item in &mut self.items {
            if matches!(&item.kind, Kind::App(app) if app.eq_ignore_ascii_case(TRASH)) {
                item.icon = Some(icon.clone());
            }
        }
        self.recycle_full = Some(full);
        self.stale = true;
        Ok(())
    }

    pub fn reserved(&self) -> i32 {
        if self.settings.autohide { 0 } else { ((FLOAT * 2.0 + PILL) * self.dpi * self.size) as i32 }
    }

    /// Reserve the bottom strip of the work area, or give it back while the dock hides itself. The shell is
    /// told on another thread (it can be slow to answer), and a slider's many steps become the last one.
    fn reserve_space(&self) {
        if self.settings.autohide {
            shell::release_later(self.hwnd);
        } else {
            shell::reserve_later(self.hwnd, ABE_BOTTOM, self.reserved(), macify_winshell::msg::WM_APPBAR, self.screen);
        }
    }

    /// Pixels per point of the dock's drawing: the screen's scale, the chosen size, and the shrink to fit.
    fn scale(&self) -> f32 {
        self.dpi * self.size * self.fit
    }

    /// Shrink the dock when its icons at the chosen size would run past the screen's edges.
    fn update_fit(&mut self) {
        let s = self.dpi * self.size;
        let natural = self.items.iter().map(|item| item.span(self.settings.spacing) * s).sum::<f32>() + 2.0 * EDGE * s;
        self.fit = fit_factor(natural, self.canvas.width as f32 - 2.0 * SIDE * self.dpi);
    }

    fn magnify(&self) -> f32 {
        if self.settings.magnification_enabled { self.settings.magnification } else { 1.0 }
    }

    fn is_pinned(&self, index: usize) -> bool {
        let item = &self.items[index];
        matches!(&item.kind, Kind::App(app) if app != TRASH) && self.pins.iter().any(|pin| apps::key(pin) == item.id)
    }

    /// Record `app` as recently used and keep the file in step.
    fn note_recent(&mut self, app: &str) {
        let next = updated_recents(&self.recents, app, &self.pins, MAX_RECENTS);
        if next != self.recents {
            self.recents = next;
            let _ = apps::save_recents(&self.recents);
        }
    }

    /// Make sure every recent app has an icon (the setting may have just been switched on).
    pub fn ensure_recents(&mut self, gfx: &Gfx) -> Result<()> {
        if self.settings.show_recents {
            for app in self.recents.clone() {
                let id = apps::key(&app);
                if !self.items.iter().any(|item| item.id == id) {
                    self.items.insert(self.items.len() - 2, Item::app(gfx, &app)?);
                }
            }
        }
        self.settle();
        Ok(())
    }

    pub fn name(&self, app: &str) -> Option<&str> {
        let id = apps::key(app);
        self.items.iter().find(|item| item.id == id).map(|item| item.name.as_str())
    }

    /// The baked icon of an app (by `apps::key`), for the App Switcher.
    pub fn icon(&self, id: &str) -> Option<ID2D1Bitmap1> {
        self.items.iter().find(|item| item.id == id).and_then(|item| item.icon.clone())
    }

    pub fn rect(&self) -> RECT {
        RECT {
            left: self.area.left + self.region.left,
            top: self.area.top + self.region.top,
            right: self.area.left + self.region.right,
            bottom: self.area.top + self.region.bottom,
        }
    }

    /// The last drawn icon bounds in screen pixels, including hover size and
    /// launch bounce. Window animations use Tahoe's dock, never Explorer's tray.
    pub fn window_target(&self, hwnd: HWND) -> Option<RECT> {
        self.items.iter().find(|item| item.windows.contains(&hwnd)).and_then(|item| item.drawn)
    }

    /// The item under the pointer, if its windows can be picked from: an app (or the Finder) with two or more.
    fn peekable(&self) -> Option<usize> {
        if !self.settings.window_previews || !self.hover || self.pressed.is_some() || self.reorder.is_some() || self.drag.is_some() || self.grip {
            return None;
        }
        self.hit(self.cursor)
            .filter(|&index| matches!(self.items[index].kind, Kind::App(_) | Kind::Finder) && self.items[index].windows.len() >= 2)
    }

    /// Start (or keep) waiting for the pointer to rest on an icon with several windows; stop when it is on another.
    fn arm_peek(&mut self) {
        let wanted = self.peekable().map(|index| self.items[index].id.clone());
        if wanted == self.peek {
            return;
        }
        self.peek = wanted;
        unsafe {
            if self.peek.is_some() {
                SetTimer(Some(self.hwnd), PEEK_TIMER, self.settings.window_preview_delay_ms.round() as u32, None);
            } else {
                let _ = KillTimer(Some(self.hwnd), PEEK_TIMER);
            }
        }
    }

    fn disarm_peek(&mut self) {
        if self.peek.take().is_some() {
            let _ = unsafe { KillTimer(Some(self.hwnd), PEEK_TIMER) };
        }
    }

    /// `PEEK_TIMER` fired, or the picker asks what is under the pointer now: the icon and its windows.
    pub fn peek_target(&mut self) -> Option<Peek> {
        if let Some(index) = self.peekable() {
            let item = &self.items[index];
            let s = self.scale();
            let floor = self.canvas.height as f32 - (FLOAT + REST) * s;
            let top = item.drawn.map_or(self.area.top + (floor - ICON * s * item.scale) as i32, |drawn| drawn.top);
            return Some(Peek {
                id: item.id.clone(),
                windows: item.windows.iter().map(|window| window.0 as isize).collect(),
                anchor: anchor(self.screen, item.left + item.width / 2.0, top),
                icon: item.icon.clone(),
            });
        }
        None
    }

    /// The timer fired: stop it (the picker opens, or nothing does).
    pub fn peek_fired(&mut self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), PEEK_TIMER) };
    }

    /// The item (`apps::key`) under the pointer while it is on the dock.
    pub fn hovered(&self) -> Option<&str> {
        if !self.hover {
            return None;
        }
        self.hit(self.cursor).map(|index| self.items[index].id.as_str()).filter(|id| !id.is_empty())
    }

    /// The window picker opened (or closed) over an icon: keep the dock magnified meanwhile.
    pub fn hold(&mut self, held: bool) {
        if self.held != held {
            self.held = held;
            self.stale = true;
            if !held {
                self.peek = None;
                // the pointer came back to the icon it left: wait again before the picker reopens
                self.arm_peek();
            }
        }
    }

    pub fn bounce(&mut self, app: &str) {
        self.note_recent(app);
        if !self.settings.bounce || self.settings.reduced_motion { return; }
        let id = apps::key(app);
        if let Some(item) = self.items.iter_mut().find(|item| item.id == id) {
            item.bounce = Some(0.0);
            item.launched = Some(Instant::now());
        }
    }

    pub fn attention(&mut self, window: HWND) {
        if !self.settings.bounce || self.settings.reduced_motion {
            return;
        }
        if let Some(item) = self.items.iter_mut().find(|item| item.windows.contains(&window))
            && item.bounce.is_none()
        {
            item.bounce = Some(0.0);
        }
    }

    pub fn sync(&mut self, wins: &[Win]) -> Result<()> {
        let ids: Vec<String> = wins.iter().map(|win| apps::key(&win.app)).collect();
        let explorer = self.settings.finder_app == FinderApp::Explorer;
        let mut changed = false;
        for (win, id) in wins.iter().zip(&ids) {
            if under_finder(&win.app, explorer) {
                continue; // grouped under the Finder icon
            }
            if !self.items.iter().any(|item| item.id == *id) {
                // its name and icon come from the loader a moment later (see `take_loaded`)
                self.items.insert(self.items.len() - 2, Item::new(Kind::App(win.app.clone()), apps::stem(&win.app), None));
                let _ = self.loader.ask.send(win.app.clone());
                self.note_recent(&win.app);
                changed = true;
            }
        }
        let mut moved = false;
        for item in &mut self.items {
            if matches!(item.kind, Kind::Finder) {
                let open: Vec<HWND> = wins.iter().filter(|win| under_finder(&win.app, explorer)).map(|win| win.hwnd).collect();
                changed |= open != item.windows;
                item.windows = open;
                continue;
            }
            let Kind::App(app) = &mut item.kind else { continue };
            // (a pinned File Explorer keeps its place but not its windows while they belong to the Finder icon)
            let mut running = wins
                .iter()
                .zip(&ids)
                .filter(|(win, id)| **id == item.id && !under_finder(&win.app, explorer))
                .map(|(win, _)| win)
                .peekable();
            if let Some(first) = running.peek()
                && first.app != *app
            {
                if let Some(pin) = self.pins.iter_mut().find(|pin| *pin == app) {
                    *pin = first.app.clone();
                    moved = true;
                }
                *app = first.app.clone();
            }
            let open: Vec<HWND> = running.map(|win| win.hwnd).collect();
            changed |= open != item.windows;
            item.windows = open;
        }
        if moved {
            apps::save_pins(&self.pins)?;
        }
        if changed {
            self.settle();
        }
        Ok(())
    }

    pub fn keep(&mut self, app: &str, keep: bool) -> std::io::Result<()> {
        let id = apps::key(app);
        self.pins.retain(|pin| apps::key(pin) != id);
        if keep {
            self.pins.push(app.into());
            self.recents.retain(|recent| apps::key(recent) != id);
            let _ = apps::save_recents(&self.recents);
        }
        self.settle();
        apps::save_pins(&self.pins)
    }

    pub fn resize(&mut self, size: f32) -> std::io::Result<()> {
        self.size = size.clamp(LIMITS.0, LIMITS.1);
        self.stale = true;
        self.reserve_space();
        self.settings.size = self.size;
        // The Settings window follows through the store.
        settings::update(|all| all.dock.size = self.size);
        Ok(())
    }

    pub fn apply_settings(&mut self, preferences: DockSettings) -> Result<()> {
        let previous_size = self.size;
        let was_autohide = self.settings.autohide;
        self.settings = preferences.sanitized();
        self.size = self.settings.size;
        if !self.settings.labels { self.tagged = None; }
        if !self.settings.bounce || self.settings.reduced_motion {
            for item in &mut self.items { item.bounce = None; }
        }
        if self.settings.reduced_motion {
            self.zoom = if self.hover { 1.0 } else { 0.0 };
            self.zoom_velocity = 0.0;
        }
        // "Show suggested and recent apps" changed: closed apps leave (or stay) right away.
        self.settle();
        self.stale = true;
        if previous_size != self.size || was_autohide != self.settings.autohide {
            self.reserve_space();
        }
        if self.settings.autohide && !was_autohide {
            if unsafe { SetTimer(Some(self.hwnd), AUTOHIDE_TIMER, 60, None) } == 0 {
                return Err(Error::from_thread());
            }
        } else if !self.settings.autohide && was_autohide {
            let _ = unsafe { KillTimer(Some(self.hwnd), AUTOHIDE_TIMER) };
            self.hide_target = 0.0;
            self.leave_since = None;
        }
        Ok(())
    }

    fn settle(&mut self) {
        let mut kept: Vec<String> = self.pins.iter().map(|pin| apps::key(pin)).collect();
        if self.settings.show_recents {
            kept.extend(self.recents.iter().map(|recent| apps::key(recent)));
        }
        for item in &mut self.items {
            if let Kind::App(app) = &item.kind {
                item.leaving = item.windows.is_empty() && app != TRASH && !kept.contains(&item.id);
            }
        }
        self.stale = true;
    }

    pub fn show(&mut self, visible: bool) {
        if !visible {
            self.visible = false;
            self.reveal = false;
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        } else if self.is_hidden() && !self.reveal {
            // Back from hiding (a fullscreen program left): drawn at once and shown with that drawing. It used to wait
            // for the next captured frame, and a desktop that does not change never sent one, so the dock stayed gone;
            // shown before drawing, the picture from before it hid (or an empty, black one) flashed up first.
            self.visible = true;
            self.stale = true;
            self.reveal = true;
        }
    }

    /// Whether the dock's window is actually on screen when it should be (a safety net for the poll).
    pub fn is_hidden(&self) -> bool {
        !self.visible || (!self.reveal && !unsafe { IsWindowVisible(self.hwnd) }.as_bool())
    }

    pub fn frame(&mut self, gfx: &Gfx, capture: &Capture, dirty: &[RECT], own: &[RECT]) -> Result<()> {
        if !self.visible {
            self.visible = true;
            self.stale = true;
            self.reveal = true;
            return Ok(());
        }
        let focus = RECT {
            left: self.area.left + self.focus.left,
            top: self.area.top + self.focus.top,
            right: self.area.left + self.focus.right,
            bottom: self.area.top + self.focus.bottom,
        };
        let (foreign, echo) = sift(dirty, own, focus);
        if live_change(foreign, echo, self.drawn_at) {
            self.stale = true;
        }
        if self.probing {
            self.reprobe |= foreign || echo;
        } else if foreign || echo {
            self.recheck(gfx, capture)?;
        }
        Ok(())
    }

    pub fn recheck(&mut self, gfx: &Gfx, capture: &Capture) -> Result<()> {
        match self.lens.changed(gfx, capture, self.area, self.focus)? {
            None => {
                self.probing = true;
                unsafe { SetTimer(Some(self.hwnd), SETTLE, 16, None) };
            }
            Some(differs) => {
                self.probing = false;
                let _ = unsafe { KillTimer(Some(self.hwnd), SETTLE) };
                let again = std::mem::take(&mut self.reprobe);
                if differs {
                    self.calm = 0;
                    self.stale = true;
                } else {
                    self.calm = (self.calm + 1).min(CALM);
                    if again {
                        return self.recheck(gfx, capture);
                    }
                }
            }
        }
        Ok(())
    }

    /// Names and icons the loader found: given to their items and drawn.
    fn take_loaded(&mut self, gfx: &Gfx) {
        while let Ok((app, name, pixels)) = self.loader.got.try_recv() {
            let id = apps::key(&app);
            let icon = pixels.and_then(|pixels| tile::bake(gfx, Art::Icon(&pixels)).ok());
            for item in self.items.iter_mut().filter(|item| item.id == id) {
                item.name = name.clone();
                item.label = None;
                if icon.is_some() {
                    item.icon = icon.clone();
                }
            }
            self.stale = true;
        }
    }

    pub fn tick(&mut self, gfx: &Gfx, capture: &Capture, dt: f32) -> Result<bool> {
        self.take_loaded(gfx);
        if !self.visible {
            return Ok(false);
        }
        let target = if self.hover || self.held { 1.0 } else { 0.0 };
        // Autohide: slide off the screen edge. While it is off, the window takes no input.
        let slide_target = self.hide_target;
        let sliding = if self.settings.reduced_motion {
            let changed = self.hide != slide_target;
            self.hide = slide_target;
            changed
        } else {
            approach(&mut self.hide, slide_target, 9.0, dt)
        };
        if sliding {
            let offset = self.hide * ((FLOAT * 2.0 + PILL + 10.0) * self.scale());
            self.canvas.set_presentation(gfx, 1.0, Vector2::new(0.0, offset), Vector2::new(0.0, 0.0), 1.0)?;
            if (self.hide >= 0.999) != self.region_hidden {
                self.region_hidden = self.hide >= 0.999;
                self.stale = true;
            }
        }
        let mut moving = sliding;
        moving |= if self.settings.reduced_motion {
            let changed = self.zoom != target;
            self.zoom = target;
            self.zoom_velocity = 0.0;
            changed
        } else {
            spring(&mut self.zoom, &mut self.zoom_velocity, target, dt)
        };
        if let Some((_, _, since)) = self.poof {
            if since.elapsed() > POOF {
                self.poof = None;
            }
            moving = true;
            self.stale = true;
        }
        for item in &mut self.items {
            let target = if item.leaving { 0.0 } else { 1.0 };
            if self.settings.reduced_motion {
                moving |= item.presence != target;
                item.presence = target;
            } else {
                moving |= approach(&mut item.presence, target, 11.0, dt);
            }
            if let Some(time) = item.bounce {
                let next = time + dt;
                let opening = item.windows.is_empty() && item.launched.is_some_and(|since| since.elapsed() < LAUNCH);
                let landed = (next / BOUNCE).floor() > (time / BOUNCE).floor();
                item.bounce = if landed && !opening { None } else { Some(next) };
                if item.bounce.is_none() {
                    item.launched = None;
                }
                moving = true;
            }
        }
        let count = self.items.len();
        self.items.retain(|item| !item.leaving || item.presence > 0.0);
        if self.items.len() != count {
            self.pressed = None;
            self.candidate = None;
            self.tagged = None;
        }
        if moving || self.stale {
            self.stale = false;
            self.draw(gfx, capture)?;
        }
        Ok(moving)
    }

    fn arrange(&mut self) -> (f32, f32) {
        let s = self.scale();
        let rest: f32 = self.items.iter().map(|item| item.span(self.settings.spacing) * s).sum();
        let start = (self.canvas.width as f32 - rest) / 2.0;
        // macOS 27's fisheye (fisheye.rs): the pointer, clamped to the bar, is the fish centre; every tile
        // edge moves along the sine curve and a tile is as wide as the gap between its moved edges.
        let cursor = self.cursor.clamp(start, start + rest);
        let tile = (ICON + self.settings.spacing) * s;
        let fish = Fish::new(cursor, tile, tile * self.magnify(), self.settings.hover_range * s, self.zoom);
        let mut x = start;
        for item in &mut self.items {
            let span = item.span(self.settings.spacing) * s;
            let (left, right) = (fish.map(x), fish.map(x + span));
            item.left = left;
            item.width = right - left;
            item.scale = match item.kind {
                Kind::Divider => 1.0,
                _ if span > 1e-3 => item.width / span,
                _ => 1.0,
            };
            x += span;
        }
        let (left, right) = (fish.map(start), fish.map(start + rest));
        (left - EDGE * s, right - left + EDGE * s * 2.0)
    }

    fn clip(&mut self) {
        let s = self.scale();
        let (left, width) = self.pill;
        let height = self.canvas.height as i32;
        let lifted = self.zoom > 0.0 || self.drag.is_some() || self.reorder.is_some() || self.poof.is_some()
            || self.items.iter().any(|item| item.bounce.is_some());
        let region = if lifted {
            let rest: f32 = self.items.iter().map(|item| item.span(self.settings.spacing) * s).sum();
            let start = (self.canvas.width as f32 - rest) / 2.0;
            RECT {
                left: (start - 150.0 * s).min(left - 40.0 * s).max(0.0) as i32,
                top: 0,
                right: (start + rest + 150.0 * s).max(left + width + 40.0 * s)
                    .min(self.canvas.width as f32) as i32,
                bottom: height,
            }
        } else {
            RECT {
                left: (left - 20.0 * s) as i32,
                top: height - ((FLOAT + PILL + 14.0) * s) as i32,
                right: (left + width + 20.0 * s) as i32,
                bottom: height,
            }
        };
        self.focus = if lifted {
            region
        } else {
            RECT {
                left: (left - FLOAT * s) as i32,
                top: height - ((FLOAT * 2.0 + PILL) * s) as i32,
                right: (left + width + FLOAT * s) as i32,
                bottom: height,
            }
        };
        // Another always-on-top window raised after the dock (a browser's picture-in-picture, an app's "stay on top")
        // sits above it in the topmost band and cut off the magnified icons: the dock takes the top again whenever
        // its icons rise above the bar and such a window lies over it. Macify's higher layers rise again after it
        // (macify_core::zorder).
        if lifted && !self.raised && macify_core::zorder::covered(self.hwnd) {
            unsafe {
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING);
            }
        }
        self.raised = lifted;
        let region = if self.region_hidden { RECT::default() } else { region };
        if region != self.region {
            self.region = region;
            unsafe {
                let shape = CreateRectRgn(region.left, region.top, region.right, region.bottom);
                SetWindowRgn(self.hwnd, Some(shape), false);
            }
        }
    }

    fn draw(&mut self, gfx: &Gfx, capture: &Capture) -> Result<()> {
        self.update_fit();
        let (dpi, s) = (self.dpi, self.scale());
        let (width, height) = (self.canvas.width as f32, self.canvas.height as f32);
        let floor = height - (FLOAT + REST) * s;
        let (left, span) = self.arrange();
        self.pill = (left, span);
        self.clip();

        // (the window picker over an icon takes the place of its name)
        if self.zoom == 0.0 || !self.settings.labels || self.held {
            self.tagged = None;
        } else if self.hover {
            self.tagged = self.hit(self.cursor).filter(|&index| !matches!(self.items[index].kind, Kind::Divider));
        }
        // The dock is regular glass, as in the liquid-glass prototype: light over light content,
        // dark over dark, with the Settings slider pushing it toward Tinted.
        let look = look::current();
        let style = tile::Style::of(&self.settings, look.dark);
        if self.dark != look.dark || self.style != style {
            // the theme or the icon style changed: every icon is baked again (Finder and Apps switch to the icons of
            // the new look)
            self.dark = look.dark;
            self.style = style;
            tile::set_style(style);
            let dark = self.dark;
            apps::set_dark(dark);
            for item in &mut self.items {
                let icon = match &item.kind {
                    Kind::Finder => themed_icon(gfx, "finder", dark).or_else(|| tile::bake(gfx, Art::Finder).ok()),
                    Kind::Start => themed_icon(gfx, "apps", dark).or_else(|| tile::bake(gfx, Art::Grid).ok()),
                    // an app with a dark icon of its own wears it in the dark theme
                    Kind::App(app) if !app.eq_ignore_ascii_case(TRASH) => load(gfx, app).ok().flatten(),
                    _ => continue,
                };
                if icon.is_some() {
                    item.icon = icon;
                }
            }
            // the trash can has a -dark file of its own too
            self.recycle_full = None;
            self.refresh_recycle_bin(gfx)?;
        }
        let mut scene = Scene::new([width, height], dpi, look);
        scene.shapes.push(
            Shape::rounded(
                [left + span / 2.0, height - (FLOAT + PILL / 2.0) * s],
                [span / 2.0, PILL * s / 2.0],
                RADIUS * s,
            )
            // The liquid-glass prototype's look. The "Glass frost" setting moves the scattering
            // up or down from its default of 0.10 (4 mip levels over the whole range).
            .scatter_bias((self.settings.frost - 0.10) * 4.0)
            .dock_body(),
        );
        // Clear icons: every tile is a lens set into the Dock's glass (an inlay), at the same place and size as
        // the icon drawn over it below
        if style.glass && !look.reduce_transparency {
            let held = self.reorder.as_ref().map(|r| (r.id.clone(), self.cursor - r.grab));
            for item in &self.items {
                if matches!(item.kind, Kind::Divider) || item.icon.is_none() || item.presence < 0.02 {
                    continue;
                }
                if scene.shapes.len() >= MAX_SHAPES - 1 {
                    break;
                }
                let dragging = held.as_ref().filter(|(id, _)| *id == item.id && !item.id.is_empty());
                let center = dragging.map_or(item.left + item.width / 2.0, |(_, at)| *at);
                let side = ICON * s * item.scale * item.presence;
                let lift = item.bounce.map_or(0.0, |time| (time * PI / BOUNCE).sin().abs() * ICON * s * 0.52)
                    + if dragging.is_some() { ICON * s * 0.3 } else { 0.0 };
                scene.shapes.push(
                    Shape::new(ShapeKind::Squircle, [center, floor - side / 2.0 - lift], [side / 2.0, side / 2.0])
                        .scatter_bias((self.settings.frost - 0.10) * 4.0)
                        .dock_body()
                        .inlay()
                        .opacity(item.presence.min(1.0)),
                );
            }
        }
        let mut caption = None;
        if let Some(item) = self.tagged.map(|index| &mut self.items[index]) {
            if item.label.is_none() {
                let (layout, mut extent) = gfx.layout(&item.name, TEXT_FONT, 500, 13.0 * dpi)?;
                let room = (width - 32.0 * dpi).max(1.0);
                if extent.X > room {
                    unsafe {
                        layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                        layout.SetMaxWidth(room)?;
                    }
                    gfx.ellipsis(&layout)?;
                    extent.X = room;
                }
                item.label = Some((layout, extent));
            }
            let (layout, extent) = item.label.clone().unwrap();
            let reach = ((extent.X / 2.0 + 12.0 * dpi).min(width / 2.0), extent.Y / 2.0 + 5.0 * dpi);
            let x = (item.left + item.width / 2.0).clamp(reach.0, width - reach.0);
            let y = floor - ICON * s * item.scale - 16.0 * dpi - reach.1;
            // The caption carries text, so it follows the appearance instead of the backdrop.
            scene.shapes.push(
                Shape::rounded([x, y], [reach.0, reach.1], reach.1.min(10.0 * dpi))
                    .frost(0.35)
                    .adapt(0.0)
                    .opacity(self.zoom),
            );
            caption = Some((layout, Vector2::new(x - extent.X / 2.0, y - extent.Y / 2.0)));
        }

        self.lens.draw(gfx, capture, &self.canvas, self.area, &scene)?;
        self.drawn_at = std::time::Instant::now();
        let tone = if self.dark { 1.0 } else { 0.0 };
        let dragged = self.reorder.as_ref().map(|r| (r.id.clone(), self.cursor - r.grab, r.removing));
        let poof = self.poof;
        self.canvas.paint(gfx, |dc| unsafe {
            for (index, item) in self.items.iter_mut().enumerate() {
                item.drawn = None;
                let dragging = dragged.as_ref().filter(|(id, _, _)| *id == item.id && !item.id.is_empty());
                let center = dragging.map_or(item.left + item.width / 2.0, |(_, at, _)| *at);
                if matches!(item.kind, Kind::Divider) {
                    // the template's divider: 1 pt, as tall as an icon, #404040 plus-lighter (white at 25 %)
                    let reach = ICON * s * 0.5 * item.presence;
                    let middle = floor - ICON * s / 2.0;
                    dc.FillRectangle(
                        &rect(center - 0.75 * s, middle - reach, center + 0.75 * s, middle + reach),
                        gfx.ink(color(1.0, 1.0, 1.0, if self.grip { 0.6 } else { 0.25 })),
                    );
                    continue;
                }
                let side = ICON * s * item.scale * item.presence;
                let lift = item.bounce.map_or(0.0, |time| (time * PI / BOUNCE).sin().abs() * ICON * s * 0.52)
                    + if dragging.is_some() { ICON * s * 0.3 } else { 0.0 };
                let frame = rect(center - side / 2.0, floor - side - lift, center + side / 2.0, floor - lift);
                let opacity = item.presence
                    * if self.pressed == Some(index) { 0.55 } else { 1.0 }
                    * if dragging.is_some_and(|(_, _, removing)| *removing) { 0.5 } else { 1.0 };
                if let Some(icon) = &item.icon {
                    let bleed = side * tile::BLEED;
                    dc.DrawBitmap(
                        icon,
                        Some(&rect(frame.left - bleed, frame.top - bleed, frame.right + bleed, frame.bottom + bleed)),
                        opacity,
                        D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                        None,
                        None,
                    );
                    if opacity > 0.01 && side >= 1.0 {
                        item.drawn = Some(RECT {
                            left: self.area.left + frame.left.floor() as i32,
                            top: self.area.top + frame.top.floor() as i32,
                            right: self.area.left + frame.right.ceil() as i32,
                            bottom: self.area.top + frame.bottom.ceil() as i32,
                        });
                    }
                }
                if self.settings.indicators && !item.windows.is_empty() {
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2::new(center, height - (FLOAT + 8.5) * s),
                            radiusX: 1.7 * s,
                            radiusY: 1.7 * s,
                        },
                        gfx.ink(color(tone, tone, tone, 0.85 * item.presence)),
                    );
                }
            }
            if let Some((px, py, since)) = poof {
                let t = (since.elapsed().as_secs_f32() / POOF.as_secs_f32()).clamp(0.0, 1.0);
                let radius = ICON * s * (0.35 + 0.85 * t);
                dc.FillEllipse(
                    &D2D1_ELLIPSE { point: Vector2::new(px, py), radiusX: radius, radiusY: radius },
                    gfx.ink(color(tone, tone, tone, 0.34 * (1.0 - t))),
                );
            }
            if let Some((layout, at)) = &caption {
                dc.DrawTextLayout(*at, layout, gfx.ink(color(tone, tone, tone, self.zoom.clamp(0.0, 1.0))), D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
            Ok(())
        })?;
        self.canvas.present(0)?;
        if std::mem::take(&mut self.reveal) {
            let _ = unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
        }
        Ok(())
    }

    /// The autohide timer: reveal the dock when the pointer touches the bottom edge, hide it a
    /// moment after the pointer leaves.
    pub fn poll_autohide(&mut self) {
        if !self.settings.autohide {
            return;
        }
        let mut at = POINT::default();
        if unsafe { GetCursorPos(&mut at) }.is_err() {
            return;
        }
        let s = self.scale();
        let top = self.area.bottom - ((FLOAT * 2.0 + PILL + ICON * (self.magnify() - 1.0)) * s) as i32;
        if above_dock(self.screen, at, top, self.pill, self.hide_target == 0.0) || self.held || self.dragging() {
            self.leave_since = None;
            self.hide_target = 0.0;
        } else if self.hide_target == 0.0 {
            let since = *self.leave_since.get_or_insert_with(Instant::now);
            if since.elapsed() > HIDE_DELAY {
                self.hide_target = 1.0;
            }
        }
    }

    /// An icon is being dragged: move it among the other pinned icons, and mark it for removal
    /// when it is held well above the dock.
    fn drag_icon(&mut self, x: f32, y: f32) {
        self.stale = true;
        self.hover = true;
        self.cursor = x;
        self.tagged = None; // indexes shift while icons trade places
        let s = self.scale();
        let Some((id, grab)) = self.reorder.as_ref().map(|held| (held.id.clone(), held.grab)) else { return };
        let top = self.canvas.height as f32 - (FLOAT * 2.0 + PILL) * s;
        if let Some(held) = &mut self.reorder {
            held.removing = y < top - 70.0 * s;
        }
        let pinned: Vec<usize> = (0..self.items.len()).filter(|&index| self.is_pinned(index)).collect();
        let centers: Vec<f32> = pinned
            .iter()
            .filter(|&&index| self.items[index].id != id)
            .map(|&index| self.items[index].left + self.items[index].width / 2.0)
            .collect();
        let slot = slot_for(&centers, x - grab);
        let Some(mut at) = pinned.iter().position(|&index| self.items[index].id == id) else { return };
        // Walk the icon to its slot by swapping with its pinned neighbours.
        while at < slot {
            self.items.swap(pinned[at], pinned[at + 1]);
            at += 1;
        }
        while at > slot {
            self.items.swap(pinned[at], pinned[at - 1]);
            at -= 1;
        }
        self.pins = pinned
            .iter()
            .filter_map(|&index| match &self.items[index].kind {
                Kind::App(app) => Some(app.clone()),
                _ => None,
            })
            .collect();
    }

    fn hit(&self, x: f32) -> Option<usize> {
        self.items.iter().position(|item| x >= item.left && x < item.left + item.width)
    }

    fn click(&self, index: usize) -> Option<Action> {
        let item = &self.items[index];
        let Kind::App(app) = &item.kind else {
            return match item.kind {
                Kind::Start => Some(Action::Apps),
                // Macify's Finder raises or opens its own window; File Explorer behaves like any app
                Kind::Finder if self.settings.finder_app == FinderApp::Explorer => Some(focus(&item.windows, Action::Launch(apps::explorer()))),
                // like any app: a click shows the windows, or hides the only one when it is in front
                Kind::Finder => Some(focus(&item.windows, Action::Finder)),
                _ => None,
            };
        };
        let open = if app == apps::SETTINGS_APP { Action::Settings("general") } else { Action::Launch(app.clone()) };
        Some(focus(&item.windows, open))
    }

    fn menu(&self, index: Option<usize>) -> Menu {
        let s = self.scale();
        let mut entries = Vec::new();
        let mut x = self.cursor;
        let mut lift = PILL * s;
        if let Some(item) = index.map(|index| &self.items[index])
            && let Kind::App(app) = &item.kind
        {
            x = item.left + item.width / 2.0;
            lift = (REST + ICON * item.scale) * s;
            for &hwnd in &item.windows {
                let title: String = apps::title(hwnd).chars().take(48).collect();
                entries.push(Entry::new(title, Action::Activate(hwnd)));
            }
            if !item.windows.is_empty() {
                entries.push(Entry::line());
            }
            if app == TRASH {
                entries.push(Entry::new("Open", Action::Launch(app.clone())));
                entries.push(Entry::new("Empty Recycle Bin", Action::EmptyTrash));
            } else {
                let kept = self.pins.iter().any(|pin| apps::key(pin) == item.id);
                if app == apps::SETTINGS_APP {
                    entries.push(Entry::new("Open Settings", Action::Settings("general")));
                } else {
                    entries.push(Entry::new("New Window", Action::Launch(app.clone())));
                }
                entries.push(Entry::new(
                    if kept { "Remove from Dock" } else { "Keep in Dock" },
                    Action::Keep(app.clone(), !kept),
                ));
                if !item.windows.is_empty() {
                    entries.push(Entry::new("Quit", Action::Close(item.windows.clone())));
                    entries.push(Entry::new("End Task", Action::EndTask(item.windows.clone())));
                }
            }
            entries.push(Entry::line());
            entries.push(Entry::new("Dock Settings…", Action::Settings("dock")));
        } else if let Some(item) = index.map(|index| &self.items[index])
            && matches!(item.kind, Kind::Finder)
        {
            // the Finder icon: its windows, a new window, and which file manager it stands for
            x = item.left + item.width / 2.0;
            lift = (REST + ICON * item.scale) * s;
            let explorer = self.settings.finder_app == FinderApp::Explorer;
            for &hwnd in &item.windows {
                let title: String = apps::title(hwnd).chars().take(48).collect();
                entries.push(Entry::new(title, Action::Activate(hwnd)));
            }
            if !item.windows.is_empty() {
                entries.push(Entry::line());
            }
            entries.push(Entry::new("New Window", if explorer { Action::Launch(apps::explorer()) } else { Action::Finder }));
            entries.push(Entry::line());
            entries.push(Entry { label: "Open With".into(), action: None, checked: false });
            entries.push(Entry { label: "Finder".into(), action: Some(Action::FinderUsesExplorer(false)), checked: !explorer });
            entries.push(Entry { label: "File Explorer".into(), action: Some(Action::FinderUsesExplorer(true)), checked: explorer });
            entries.push(Entry::line());
            entries.push(Entry::new("Dock Settings…", Action::Settings("dock")));
        } else {
            entries.push(Entry { label: "Dock Size".into(), action: None, checked: false });
            for (label, size) in SIZES {
                entries.push(Entry {
                    label: label.into(),
                    action: Some(Action::Size(size)),
                    checked: (self.size - size).abs() < 0.02,
                });
            }
            entries.push(Entry::line());
            entries.push(Entry::new("Dock Settings…", Action::Settings("dock")));
            entries.push(Entry::new("Quit Macify", Action::Quit));
        }
        let top = self.area.bottom as f32 - FLOAT * s - lift - 8.0 * self.dpi;
        Menu { at: anchor(self.screen, x, top.round() as i32), above: true, entries }
    }

    pub fn message(&mut self, gfx: &Gfx, msg: u32, lparam: LPARAM) -> Result<Reply> {
        let s = self.scale();
        let x = (lparam.0 & 0xFFFF) as i16 as f32;
        let y = (lparam.0 >> 16 & 0xFFFF) as i16 as f32;
        let over = if self.hover { self.hit(x) } else { None };
        Ok(match msg {
            WM_MOUSEACTIVATE => Reply::Done(MA_NOACTIVATE as isize),
            WM_SETCURSOR if self.grip || self.drag.is_some() => {
                unsafe { SetCursor(Some(LoadCursorW(None, IDC_SIZENS)?)) };
                Reply::Done(1)
            }
            WM_MOUSEMOVE => {
                self.stale = true;
                if let Some((origin, size)) = self.drag {
                    self.size = (size + (origin - y) / (PILL * self.dpi)).clamp(LIMITS.0, LIMITS.1);
                    return Ok(Reply::Done(0));
                }
                if let Some((index, px, py)) = self.candidate
                    && unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x01) } < 0
                    && ((x - px).abs() > 8.0 * self.dpi || (y - py).abs() > 8.0 * self.dpi)
                {
                    let item = &self.items[index];
                    self.reorder = Some(Reorder { id: item.id.clone(), grab: x - (item.left + item.width / 2.0), removing: false });
                    self.candidate = None;
                    self.pressed = None;
                    unsafe { SetCapture(self.hwnd) };
                }
                if self.reorder.is_some() {
                    self.drag_icon(x, y);
                    return Ok(Reply::Done(0));
                }
                if !self.tracking {
                    self.tracking = true;
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe { TrackMouseEvent(&mut track)? };
                    self.refresh_recycle_bin(gfx)?;
                }
                let (left, width) = self.pill;
                let reach = self.canvas.height as f32 - (FLOAT + PILL + ICON * (self.magnify() - 1.0)) * s;
                self.hover = x >= left && x < left + width && y >= reach;
                if self.hover {
                    self.cursor = x;
                }
                self.grip = self.hover && self.hit(x).is_some_and(|index| matches!(self.items[index].kind, Kind::Divider));
                self.arm_peek();
                Reply::Done(0)
            }
            WM_MOUSELEAVE => {
                self.disarm_peek();
                self.tracking = false;
                self.candidate = None;
                self.hover = false;
                self.grip = false;
                self.pressed = None;
                self.stale = true;
                Reply::Done(0)
            }
            WM_LBUTTONDOWN => {
                // a click answers the icon: no picker over it until the pointer moves on to another one
                self.disarm_peek();
                self.peek = over.map(|index| self.items[index].id.clone());
                if self.grip {
                    self.drag = Some((y, self.size));
                    self.hover = false;
                    unsafe { SetCapture(self.hwnd) };
                } else {
                    self.pressed = over;
                    self.candidate = over.filter(|&index| self.is_pinned(index)).map(|index| (index, x, y));
                }
                self.stale = true;
                Reply::Done(0)
            }
            WM_LBUTTONUP => {
                self.stale = true;
                self.candidate = None;
                if let Some(held) = self.reorder.take() {
                    unsafe { ReleaseCapture()? };
                    if held.removing {
                        let floor = self.canvas.height as f32 - (FLOAT + REST + ICON / 2.0) * s;
                        self.poof = Some((self.cursor - held.grab, floor, Instant::now()));
                        if let Some(Kind::App(app)) = self.items.iter().find(|item| item.id == held.id).map(|item| &item.kind) {
                            return Ok(Reply::Act(Action::Keep(app.clone(), false)));
                        }
                    } else {
                        let _ = apps::save_pins(&self.pins);
                    }
                    return Ok(Reply::Done(0));
                }
                if self.drag.take().is_some() {
                    unsafe { ReleaseCapture()? };
                    return Ok(Reply::Act(Action::Size(self.size)));
                }
                match self.pressed.take() {
                    Some(index) if over == Some(index) => self.click(index).map_or(Reply::Done(0), Reply::Act),
                    _ => Reply::Done(0),
                }
            }
            WM_CAPTURECHANGED => {
                self.drag = None;
                self.reorder = None;
                self.candidate = None;
                self.stale = true;
                Reply::Done(0)
            }
            WM_MBUTTONUP => match over.map(|index| &self.items[index].kind) {
                Some(Kind::App(app)) => Reply::Act(Action::Launch(app.clone())),
                _ => Reply::Done(0),
            },
            WM_RBUTTONUP => {
                self.disarm_peek();
                self.peek = over.map(|index| self.items[index].id.clone());
                Reply::Menu(self.menu(over))
            }
            _ => Reply::Pass,
        })
    }
}

impl Drop for Dock {
    fn drop(&mut self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), RECYCLE_TIMER) };
        let _ = unsafe { KillTimer(Some(self.hwnd), PEEK_TIMER) };
        shell::release(self.hwnd);
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

#[cfg(test)]
mod tests {
    use super::spring;

    #[test]
    fn hover_progress_tracks_elapsed_time_after_a_delayed_frame() {
        let (mut delayed, mut delayed_speed) = (0.0, 0.0);
        let (mut regular, mut regular_speed) = (0.0, 0.0);
        spring(&mut delayed, &mut delayed_speed, 1.0, 0.2);
        for _ in 0..12 { spring(&mut regular, &mut regular_speed, 1.0, 1.0 / 60.0); }
        assert!((delayed - regular).abs() < 0.0001);
        assert!((delayed_speed - regular_speed).abs() < 0.001);
    }
}

#[cfg(test)]
mod arrangement_tests {
    use super::{POINT, RECT, above_dock, anchor, dock_area, fit_factor, slot_for, updated_recents};

    #[test]
    fn dock_and_anchors_use_display_origin_and_scale() {
        let screen = RECT { left: -1920, top: -1200, right: 0, bottom: -120 };
        assert_eq!(dock_area(screen, 1.5), RECT { top: -600, ..screen });
        assert_eq!(anchor(screen, 960.0, -288), POINT { x: -960, y: -288 });
        assert_eq!(anchor(screen, 1920.0, -1500), POINT { x: -1, y: -1200 });
    }

    #[test]
    fn autohide_only_responds_to_its_own_edge_and_icons() {
        let screen = RECT { left: 1920, top: -240, right: 3200, bottom: 480 };
        let over = |x, y, shown| above_dock(screen, POINT { x, y }, 340, (140.0, 1000.0), shown);
        assert!(over(1920, 479, false));
        assert!(over(3199, 479, false));
        assert!(!over(1919, 479, false));
        assert!(!over(3200, 479, false));
        assert!(!over(2400, 480, true), "monitor below");
        assert!(!over(120, 1079, true), "primary edge");
        assert!(!over(2400, 410, false));
        assert!(over(2400, 410, true));
        assert!(!over(2060, 339, true));
    }

    #[test]
    fn the_dock_shrinks_only_when_it_does_not_fit() {
        assert_eq!(fit_factor(1000.0, 3420.0), 1.0, "an ultrawide screen: the chosen size");
        assert_eq!(fit_factor(1004.0, 1004.0), 1.0, "exactly fits");
        // 18 icons of 68 px on a 1024 px (4:3) screen
        let shrunk = fit_factor(18.0 * 68.0 + 24.0, 1004.0);
        assert!(shrunk < 1.0 && (18.0 * 68.0 + 24.0) * shrunk <= 1004.0 + 1e-3, "fits the screen: {shrunk}");
        assert_eq!(fit_factor(100_000.0, 1000.0), 0.25, "never smaller than a quarter");
        assert_eq!(fit_factor(500.0, 0.0), 1.0, "no room known: left as it is");
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_dragged_icon_drops_into_the_slot_under_the_pointer() {
        let centers = [50.0, 120.0, 190.0];
        assert_eq!(slot_for(&centers, 10.0), 0);
        assert_eq!(slot_for(&centers, 100.0), 1);
        assert_eq!(slot_for(&centers, 500.0), 3);
        assert_eq!(slot_for(&[], 5.0), 0);
    }

    #[test]
    fn recents_are_most_recent_first_unique_and_capped() {
        let mut recents = Vec::new();
        for app in ["C:\\a.exe", "C:\\b.exe", "C:\\c.exe", "C:\\d.exe", "C:\\b.exe"] {
            recents = updated_recents(&recents, app, &[], 3);
        }
        assert_eq!(recents, names(&["C:\\b.exe", "C:\\d.exe", "C:\\c.exe"]));
    }

    #[test]
    fn pinned_apps_never_become_recents_and_pinning_drops_them() {
        let pins = names(&["C:\\Pinned\\p.exe"]);
        let recents = updated_recents(&names(&["C:\\x.exe"]), "C:\\Pinned\\P.EXE", &pins, 3);
        assert_eq!(recents, names(&["C:\\x.exe"]), "a pinned app (any letter case) is not a recent");
        let after_pin = updated_recents(&names(&["C:\\x.exe", "C:\\Pinned\\p.exe"]), "C:\\y.exe", &pins, 3);
        assert_eq!(after_pin, names(&["C:\\y.exe", "C:\\x.exe"]), "a pinned app already in the list is dropped");
    }
}
