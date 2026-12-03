//! Macify's windows on Win32 and DirectComposition. A standard window keeps Windows' frame, shadow, snapping and
//! animations but has Macify's toolbar where the title bar was; a panel is a frameless window over everything, whose
//! glass the shell draws under it. One UI thread owns them all; other threads reach it through a [`Proxy`].

use std::{
    any::Any,
    cell::{Cell, RefCell},
    collections::{BTreeMap, VecDeque},
    ffi::c_void,
    rc::{Rc, Weak},
    sync::{Arc, Mutex, Once},
    time::{Duration, Instant},
};

use macify_core::zorder::Layer;
use macify_glass::{backing::Region, engine::Variant};
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::{
                DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
                DWMWCP_ROUND, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
            },
            Gdi::{ClientToScreen, GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, ScreenToClient, ValidateRect},
        },
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
            LibraryLoader::GetModuleHandleW,
            Ole::OleInitialize,
        },
        UI::{
            Controls::MARGINS,
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, GetDpiForWindow, GetSystemMetricsForDpi, MDT_EFFECTIVE_DPI, SetThreadDpiAwarenessContext},
            Input::{
                Ime::{
                    CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT, COMPOSITIONFORM, GCS_COMPSTR, GCS_CURSORPOS, GCS_RESULTSTR, HIMC, IACE_DEFAULT, IME_COMPOSITION_STRING, ISC_SHOWUICOMPOSITIONWINDOW,
                    ImmAssociateContextEx, ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, ImmSetCandidateWindow, ImmSetCompositionWindow,
                },
                KeyboardAndMouse::{GetDoubleClickTime, GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent},
            },
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, HSTRING, PCWSTR, Result, w},
};

#[path = "a11y.rs"]
pub mod a11y;

use crate::{
    app::{App, Event, Key, Mods, Request},
    clipboard::SystemClipboard,
    dnd::{self, DropEvent},
    engine::{Engine, Input, part_at},
    geometry::{Point, Size},
    i18n::Lang,
    layout::Layout,
    node::Kind,
    paint::{self, Backdrop, Options},
    render::{Driver, GlassLayers, Renderer, SwapChain, device_lost},
    theme::Theme,
};

const WINDOW_CLASS: PCWSTR = w!("Macify.UI.Window");
const PANEL_CLASS: PCWSTR = w!("Macify.UI.Panel");
const INBOX_CLASS: PCWSTR = w!("Macify.UI.Inbox");
const WM_TASKS: u32 = WM_APP + 1;
const WM_REPAINT: u32 = WM_APP + 2;
const WM_MOUSELEAVE: u32 = 0x02A3;
/// DIP a notch of the wheel scrolls for each line Windows is set to scroll.
const LINE: f32 = 33.0;
/// How long a closing panel stays on the screen while it fades.
const LEAVE: Duration = Duration::from_millis(180);
/// The timer that takes a faded panel away.
const LEAVE_TIMER: usize = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// A resizable window with the traffic lights in its toolbar.
    Window,
    /// A panel over everything: no frame, no taskbar button.
    Panel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    /// Windows 11's window background (the wallpaper's color showing through).
    Mica,
    /// A blurred view of what is behind.
    Acrylic,
    /// The theme's window color.
    Solid,
    /// Transparent: the shell draws glass under the view's glass nodes.
    Glass,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub title: String,
    pub style: Style,
    pub material: Material,
    /// The content's size, DIP.
    pub size: Size,
    pub min: Size,
    /// Top left in physical pixels; without it the window is centred on the pointer's screen.
    pub at: Option<(i32, i32)>,
    /// A panel that hears [`Event::Outside`] when another window comes to the front.
    pub dismiss: bool,
    /// A panel moved by its drag regions.
    pub movable: bool,
    /// A panel's place among Macify's topmost windows; windows with a frame have none.
    pub layer: Layer,
}

impl Spec {
    pub fn window(title: impl Into<String>, size: Size) -> Self {
        Self { title: title.into(), style: Style::Window, material: Material::Mica, size, min: Size::new(480.0, 360.0), at: None, dismiss: false, movable: false, layer: Layer::Menu }
    }

    pub fn panel(title: impl Into<String>, size: Size) -> Self {
        Self { title: title.into(), style: Style::Panel, material: Material::Glass, size, min: Size::new(0.0, 0.0), at: None, dismiss: true, movable: false, layer: Layer::Menu }
    }
}

/// Told a window's handle.
pub type Created = Box<dyn Fn(isize)>;
/// Told a panel's window, scale and glass.
pub type GlassChanged = Box<dyn Fn(isize, f32, Vec<Region>)>;
/// Told that a window is gone.
pub type Closed = Box<dyn FnOnce(&Ui)>;
type SystemChanged = Rc<dyn Fn(&Ui)>;

/// What the program wants to know about one of its windows.
#[derive(Default)]
pub struct Hooks {
    /// The window exists (to mark it as Macify's own).
    pub created: Option<Created>,
    /// The glass under a panel changed: regions in physical pixels, none while it is hidden.
    pub glass: Option<GlassChanged>,
    /// The window was destroyed.
    pub closed: Option<Closed>,
}

type Task = Box<dyn FnOnce(&Ui) + Send>;

/// The UI thread, as other threads see it.
#[derive(Clone)]
pub struct Proxy {
    inbox: isize,
    queue: Arc<Mutex<VecDeque<Task>>>,
}

impl Proxy {
    /// Do this on the UI thread.
    pub fn run(&self, task: impl FnOnce(&Ui) + Send + 'static) {
        self.queue.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push_back(Box::new(task));
        unsafe {
            let _ = PostMessageW(Some(HWND(self.inbox as *mut _)), WM_TASKS, WPARAM(0), LPARAM(0));
        }
    }

    /// Hand a message to a window's app ([`App::message`]).
    pub fn message(&self, window: WindowId, message: impl Any + Send) {
        let message: Box<dyn Any + Send> = Box::new(message);
        self.run(move |ui| ui.message(window, message));
    }

    pub fn quit(&self) {
        self.run(Ui::quit);
    }
}

struct Shared {
    driver: Driver,
    renderer: RefCell<Option<Renderer>>,
    windows: RefCell<BTreeMap<WindowId, Rc<Window>>>,
    next: Cell<u32>,
    inbox: Cell<isize>,
    queue: Arc<Mutex<VecDeque<Task>>>,
    system_changed: RefCell<Option<SystemChanged>>,
}

/// The windows of this thread.
#[derive(Clone)]
pub struct Ui(Rc<Shared>);

struct Window {
    id: WindowId,
    style: Style,
    movable: bool,
    hwnd: Cell<isize>,
    ui: Weak<Shared>,
    state: RefCell<State>,
    created: Option<Created>,
    glass: Option<GlassChanged>,
    closed: RefCell<Option<Closed>>,
    /// Set by a test whose window must not hear the keyboard of whoever is typing on the machine.
    #[cfg(test)]
    deaf: Cell<bool>,
}

struct State {
    engine: Engine,
    spec: Spec,
    /// Physical pixels per DIP.
    scale: f32,
    swap: Option<SwapChain>,
    layers: Option<GlassLayers>,
    backdrop: Backdrop,
    /// When the last frame of a running animation was drawn.
    last_frame: Option<Instant>,
    /// The last press: when, where, and how many in a row.
    click: Option<(Instant, Point, u32)>,
    pressed: bool,
    surrogate: Option<u16>,
    tracking: bool,
    tracking_frame: bool,
    ime: bool,
    regions: Vec<Region>,
    /// When it was last hidden.
    hidden: Option<Instant>,
    /// Shown, or being shown: only then does the shell draw glass under a panel (a window drawn ahead of time
    /// asks for none).
    showing: bool,
    /// A panel fading out since then: still on the screen, but closed to everyone else.
    closing: Option<Instant>,
    /// What a screen reader was last told.
    told: a11y::Told,
}

fn register() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).map(Into::into).unwrap_or_default();
        // the program's own icon, when it has one
        let icon = LoadIconW(Some(instance), PCWSTR(std::ptr::without_provenance(1))).unwrap_or_default();
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        for (name, procedure) in [(WINDOW_CLASS, window_proc as unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT), (PANEL_CLASS, window_proc), (INBOX_CLASS, inbox_proc)] {
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: instance, hIcon: icon, hCursor: cursor, lpszClassName: name, ..Default::default() });
        }
    });
}

/// The thickness of a resizable window's border, physical pixels.
fn frame_width(dpi: u32) -> i32 {
    unsafe { GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) }
}

/// The outer size of a window whose content is `size`.
fn outer_size(style: Style, size: Size, dpi: u32) -> (i32, i32) {
    let scale = dpi as f32 / 96.0;
    let (w, h) = ((size.w * scale).round() as i32, (size.h * scale).round() as i32);
    match style {
        // borders left, right and below; the top is ours
        Style::Window => (w + 2 * frame_width(dpi), h + frame_width(dpi)),
        Style::Panel => (w, h),
    }
}

/// The work area and DPI of the screen at a point.
fn screen_at(point: POINT) -> (RECT, u32) {
    unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut x, mut y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        (info.rcWork, x)
    }
}

fn client_size(hwnd: HWND) -> (u32, u32) {
    let mut rect = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rect);
    }
    ((rect.right - rect.left).max(0) as u32, (rect.bottom - rect.top).max(0) as u32)
}

/// Dark title area, rounded corners and the window's material. Returns what the painter must put behind the view.
fn apply_material(hwnd: HWND, style: Style, material: Material, theme: &Theme) -> Backdrop {
    unsafe {
        let set = |attribute, value: *const c_void, size: usize| DwmSetWindowAttribute(hwnd, attribute, value, size as u32);
        let dark = BOOL::from(theme.dark);
        let _ = set(DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const dark).cast(), size_of::<BOOL>());
        // a panel's shape is its glass; rounding the window would cut it
        let corners = if style == Style::Panel { DWMWCP_DONOTROUND } else { DWMWCP_ROUND };
        let _ = set(DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const corners).cast(), size_of_val(&corners));
        let wanted = match material {
            Material::Mica if !theme.reduce_transparency => Some(DWMSBT_MAINWINDOW),
            Material::Acrylic if !theme.reduce_transparency => Some(DWMSBT_TRANSIENTWINDOW),
            _ => None,
        };
        if style == Style::Window {
            let margins = if wanted.is_some() { -1 } else { 0 };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cxLeftWidth: margins, cxRightWidth: margins, cyTopHeight: margins, cyBottomHeight: margins });
        }
        let kind = wanted.unwrap_or(DWMSBT_NONE);
        let made = style == Style::Window && set(DWMWA_SYSTEMBACKDROP_TYPE, (&raw const kind).cast(), size_of_val(&kind)).is_ok();
        match material {
            Material::Glass => Backdrop::Desktop,
            _ if wanted.is_some() && made => Backdrop::Material,
            _ => Backdrop::Solid(theme.window),
        }
    }
}

/// The glass a panel's view asks the shell to draw under it, physical pixels.
pub fn glass_regions(layout: &Layout, scale: f32) -> Vec<Region> {
    layout
        .items
        .iter()
        .enumerate()
        .filter(|(index, item)| item.node.glass.is_some() && item.glass == Some(*index) && !item.rect.is_empty() && !item.overlay)
        .filter_map(|(_, item)| {
            let glass = item.node.glass?;
            // glass scrolled out of its list goes with it
            let rect = item.rect.intersect(item.clip).snap(scale);
            if rect.is_empty() {
                return None;
            }
            let radius = item.node.radius.min(rect.h / 2.0).min(rect.w / 2.0);
            let mut region = Region::new([rect.x * scale, rect.y * scale, rect.w * scale, rect.h * scale], radius * scale);
            region.variant = if glass.clear { Variant::Clear } else { Variant::Regular };
            region.frost = glass.frost;
            region.adapt = glass.adapt;
            region.opacity = item.opacity;
            Some(region)
        })
        .collect()
}

fn low(value: isize) -> i32 {
    i32::from(value as u16 as i16)
}

fn high(value: isize) -> i32 {
    i32::from((value >> 16) as u16 as i16)
}

fn held(key: i32) -> bool {
    unsafe { GetKeyState(key) < 0 }
}

fn modifiers() -> Mods {
    Mods { ctrl: held(0x11), shift: held(0x10), alt: held(0x12) }
}

fn key_of(code: u32) -> Option<Key> {
    Some(match code {
        0x08 => Key::Backspace,
        0x09 => Key::Tab,
        0x0D => Key::Enter,
        0x1B => Key::Escape,
        0x20 => Key::Space,
        0x21 => Key::PageUp,
        0x22 => Key::PageDown,
        0x23 => Key::End,
        0x24 => Key::Home,
        0x25 => Key::Left,
        0x26 => Key::Up,
        0x27 => Key::Right,
        0x28 => Key::Down,
        0x2E => Key::Delete,
        0x30..=0x39 | 0x41..=0x5A => Key::Char(char::from(code as u8)),
        0x70..=0x87 => Key::Function((code - 0x6F) as u8),
        _ => return None,
    })
}

/// One of the IME's strings, as UTF-16.
fn composition(context: HIMC, which: IME_COMPOSITION_STRING) -> Vec<u16> {
    unsafe {
        let bytes = ImmGetCompositionStringW(context, which, None, 0);
        if bytes <= 0 {
            return Vec::new();
        }
        let mut units = vec![0u16; bytes as usize / 2];
        let got = ImmGetCompositionStringW(context, which, Some(units.as_mut_ptr().cast()), bytes as u32);
        units.truncate(got.max(0) as usize / 2);
        units
    }
}

impl Ui {
    pub fn new(driver: Driver) -> Result<Self> {
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            // OleInitialize sets up COM STA + OLE drag/drop; fallback to CoInitializeEx if mode was already set.
            if OleInitialize(None).is_err() {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
        }
        register();
        let ui = Self(Rc::new(Shared {
            driver,
            renderer: RefCell::new(None),
            windows: RefCell::default(),
            next: Cell::new(1),
            inbox: Cell::new(0),
            queue: Arc::default(),
            system_changed: RefCell::default(),
        }));
        let weak = Box::into_raw(Box::new(Rc::downgrade(&ui.0)));
        let inbox = unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), INBOX_CLASS, w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, Some(weak.cast_const().cast())) };
        match inbox {
            Ok(inbox) => ui.0.inbox.set(inbox.0 as isize),
            Err(error) => {
                drop(unsafe { Box::from_raw(weak) });
                return Err(error);
            }
        }
        Ok(ui)
    }

    pub fn proxy(&self) -> Proxy {
        Proxy { inbox: self.0.inbox.get(), queue: self.0.queue.clone() }
    }

    /// What to do when Windows changes its theme or accessibility settings.
    pub fn on_system_change(&self, handler: impl Fn(&Ui) + 'static) {
        *self.0.system_changed.borrow_mut() = Some(Rc::new(handler));
    }

    /// Make a window, still hidden.
    pub fn open(&self, spec: Spec, app: Box<dyn App>, theme: Theme, lang: Lang, hooks: Hooks) -> Result<WindowId> {
        let id = WindowId(self.0.next.replace(self.0.next.get() + 1));
        let mut cursor = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut cursor);
        }
        let (work, dpi) = screen_at(spec.at.map_or(cursor, |(x, y)| POINT { x, y }));
        let (mut w, mut h) = outer_size(spec.style, spec.size, dpi);
        if spec.style == Style::Window {
            (w, h) = (w.min(work.right - work.left), h.min(work.bottom - work.top));
        }
        let (x, y) = spec.at.unwrap_or(((work.left + work.right - w) / 2, (work.top + work.bottom - h) / 2));
        let engine = Engine::new(app, theme.clone(), lang, spec.size);
        let window = Rc::new(Window {
            id,
            style: spec.style,
            movable: spec.movable,
            hwnd: Cell::new(0),
            ui: Rc::downgrade(&self.0),
            state: RefCell::new(State {
                engine,
                spec: spec.clone(),
                scale: dpi as f32 / 96.0,
                swap: None,
                layers: None,
                backdrop: Backdrop::Solid(theme.window),
                last_frame: None,
                click: None,
                pressed: false,
                surrogate: None,
                tracking: false,
                tracking_frame: false,
                ime: true,
                regions: Vec::new(),
                hidden: None,
                showing: false,
                closing: None,
                told: a11y::Told::default(),
            }),
            created: hooks.created,
            glass: hooks.glass,
            closed: RefCell::new(hooks.closed),
            #[cfg(test)]
            deaf: Cell::new(false),
        });
        self.0.windows.borrow_mut().insert(id, window.clone());
        let (class, style, extended) = match spec.style {
            Style::Window => (WINDOW_CLASS, WS_OVERLAPPEDWINDOW, WS_EX_NOREDIRECTIONBITMAP),
            Style::Panel => (PANEL_CLASS, WS_POPUP, WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST),
        };
        // the window keeps this reference until WM_NCDESTROY
        let kept = Rc::into_raw(window.clone());
        let title = HSTRING::from(spec.title.as_str());
        let made = unsafe { CreateWindowExW(extended, class, &title, style, x, y, w, h, None, None, None, Some(kept.cast())) };
        let hwnd = match made {
            Ok(hwnd) => hwnd,
            Err(error) => {
                if window.hwnd.get() == 0 {
                    drop(unsafe { Rc::from_raw(kept) });
                }
                self.0.windows.borrow_mut().remove(&id);
                return Err(error);
            }
        };
        if spec.style == Style::Panel {
            macify_core::zorder::set_layer(hwnd, spec.layer);
        }
        {
            let mut state = window.state.borrow_mut();
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
            state.scale = dpi as f32 / 96.0;
            state.engine.set_clipboard(Box::new(SystemClipboard { window: hwnd.0 as isize }));
        }
        let backdrop = apply_material(hwnd, spec.style, spec.material, &theme);
        window.state.borrow_mut().backdrop = backdrop;
        if spec.style == Style::Window {
            // the frame was computed before the window knew its style; compute it again
            unsafe {
                let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
        window.resized();
        window.sync_ime();
        let weak_drop = Rc::downgrade(&window);
        let _ = dnd::register(hwnd, move |drop| {
            if let Some(window) = weak_drop.upgrade() {
                window.on_drop(drop);
            }
        });
        if let Some(created) = &window.created {
            created(hwnd.0 as isize);
        }
        Ok(id)
    }

    #[cfg(test)]
    pub(crate) fn deafen(&self, id: WindowId) {
        if let Some(window) = self.window(id) {
            window.deaf.set(true);
        }
    }

    fn window(&self, id: WindowId) -> Option<Rc<Window>> {
        self.0.windows.borrow().get(&id).cloned()
    }

    pub fn windows(&self) -> Vec<WindowId> {
        self.0.windows.borrow().keys().copied().collect()
    }

    pub fn hwnd(&self, id: WindowId) -> Option<isize> {
        self.window(id).map(|window| window.hwnd.get())
    }

    pub fn visible(&self, id: WindowId) -> bool {
        self.window(id).is_some_and(|window| window.closing().is_none() && unsafe { IsWindowVisible(window.handle()).as_bool() })
    }

    /// How long ago a window that is hidden now was hidden (a panel dismissed by the very click that asks for it
    /// again stays closed).
    pub fn hidden_for(&self, id: WindowId) -> Option<std::time::Duration> {
        let window = self.window(id)?;
        let hidden = window.state.try_borrow().ok()?.hidden?;
        (!self.visible(id)).then(|| hidden.elapsed())
    }

    /// Show a window and bring it to the front.
    pub fn show(&self, id: WindowId) {
        if let Some(window) = self.window(id) {
            window.show();
        }
    }

    pub fn hide(&self, id: WindowId) {
        if let Some(window) = self.window(id) {
            window.hide();
        }
    }

    /// Ask a window to close the way its close button does (a panel hides itself).
    pub fn ask_close(&self, id: WindowId) {
        if let Some(window) = self.window(id) {
            window.notify(Event::CloseRequested);
        }
    }

    pub fn close(&self, id: WindowId) {
        if let Some(window) = self.window(id) {
            unsafe {
                let _ = DestroyWindow(window.handle());
            }
        }
    }

    /// Move a window so its top left is at a point in physical pixels, with content of `size` DIP on that screen.
    pub fn place(&self, id: WindowId, x: i32, y: i32, size: Size) {
        let Some(window) = self.window(id) else { return };
        let (_, dpi) = screen_at(POINT { x, y });
        if let Ok(mut state) = window.state.try_borrow_mut() {
            state.spec.size = size;
        }
        let (w, h) = outer_size(window.style, size, dpi);
        unsafe {
            let _ = SetWindowPos(window.handle(), None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    pub fn message(&self, id: WindowId, message: Box<dyn Any + Send>) {
        if let Some(window) = self.window(id) {
            window.with(|state, renderer| state.engine.message(message, &mut renderer.text));
            window.after();
            window.invalidate();
        }
    }

    /// A new theme or language for every window.
    pub fn set_theme(&self, theme: &Theme, lang: Lang) {
        for id in self.windows() {
            let Some(window) = self.window(id) else { continue };
            let Ok(mut state) = window.state.try_borrow_mut() else { continue };
            let material = state.spec.material;
            state.engine.set_theme(theme.clone(), lang);
            drop(state);
            let backdrop = apply_material(window.handle(), window.style, material, theme);
            if let Ok(mut state) = window.state.try_borrow_mut() {
                state.backdrop = backdrop;
            }
            window.invalidate();
        }
    }

    /// Draw a window now (it is drawn by itself when it changes; a hidden one before it is placed, and tests).
    pub fn render(&self, id: WindowId) -> bool {
        let Some(window) = self.window(id) else { return false };
        let drawn = window.render(false).is_some();
        if drawn {
            window.after();
        }
        drawn
    }

    /// The size of a window's content as asked for, DIP (a panel that fits its content asks for a new height).
    pub fn size(&self, id: WindowId) -> Option<Size> {
        self.window(id)?.state.try_borrow().ok().map(|state| state.spec.size)
    }

    /// Run until [`Ui::quit`].
    pub fn run(&self) {
        let mut message = MSG::default();
        unsafe {
            while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    /// Handle what is waiting. Returns false once quitting.
    pub fn pump(&self) -> bool {
        let mut message = MSG::default();
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                if message.message == WM_QUIT {
                    return false;
                }
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        true
    }

    pub fn quit(&self) {
        unsafe { PostQuitMessage(0) };
    }

    fn run_tasks(&self) {
        loop {
            let task = self.0.queue.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).pop_front();
            let Some(task) = task else { break };
            task(self);
        }
    }

    /// The graphics device went away (a driver update, a reset): make everything again.
    fn lost_device(&self) {
        macify_core::log::warn("the graphics device was lost; making it again");
        if let Ok(mut renderer) = self.0.renderer.try_borrow_mut() {
            *renderer = None;
        }
        for id in self.windows() {
            let Some(window) = self.window(id) else { continue };
            if let Ok(mut state) = window.state.try_borrow_mut() {
                state.swap = None;
                state.layers = None;
            }
            window.invalidate();
        }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        let windows: Vec<isize> = self.windows.get_mut().values().map(|window| window.hwnd.get()).collect();
        for hwnd in windows.into_iter().chain([self.inbox.get()]) {
            unsafe {
                let _ = DestroyWindow(HWND(hwnd as *mut _));
            }
        }
    }
}

impl Window {
    fn handle(&self) -> HWND {
        HWND(self.hwnd.get() as *mut _)
    }

    /// The window's state and the renderer. `None` while either is in use further up the stack.
    fn with<R>(&self, work: impl FnOnce(&mut State, &mut Renderer) -> R) -> Option<R> {
        let ui = self.ui.upgrade()?;
        let mut state = self.state.try_borrow_mut().ok()?;
        let mut slot = ui.renderer.try_borrow_mut().ok()?;
        if slot.is_none() {
            match Renderer::new(ui.driver) {
                Ok(renderer) => *slot = Some(renderer),
                Err(error) => {
                    macify_core::log::error(format!("no renderer: {error}"));
                    return None;
                }
            }
        }
        Some(work(&mut state, slot.as_mut()?))
    }

    fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.handle()), None, false);
        }
    }

    fn closing(&self) -> Option<Instant> {
        self.state.try_borrow().ok().and_then(|state| state.closing)
    }

    fn feed(&self, input: Input) {
        // a panel on its way out takes no more clicks or keys
        if !matches!(input, Input::Active(_)) && self.closing().is_some() {
            return;
        }
        match self.with(|state, renderer| state.engine.input(input, &mut renderer.text)) {
            Some(true) => self.invalidate(),
            Some(false) => {}
            None => return,
        }
        self.after();
    }

    fn notify(&self, event: Event) {
        self.with(|state, renderer| state.engine.notify(event, &mut renderer.text));
        self.after();
        self.invalidate();
    }

    /// Do what the app asked for while handling something. Called with nothing borrowed: these calls send messages.
    fn after(&self) {
        let requests = self.state.try_borrow_mut().map(|mut state| state.engine.take_requests()).unwrap_or_default();
        let hwnd = self.handle();
        for request in requests {
            unsafe {
                match request {
                    Request::Close => {
                        let _ = DestroyWindow(hwnd);
                    }
                    Request::Minimize => {
                        let _ = ShowWindow(hwnd, SW_MINIMIZE);
                    }
                    Request::ToggleMaximize => {
                        let _ = ShowWindow(hwnd, if IsZoomed(hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
                    }
                    Request::Hide => self.hide(),
                    Request::Resize(size) => {
                        if let Ok(mut state) = self.state.try_borrow_mut() {
                            state.spec.size = size;
                        }
                        let (w, h) = outer_size(self.style, size, GetDpiForWindow(hwnd).max(96));
                        let _ = SetWindowPos(hwnd, None, 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
                    }
                    Request::Title(title) => {
                        let _ = SetWindowTextW(hwnd, &HSTRING::from(title));
                    }
                    Request::ForgetImage(key) => {
                        if let Some(ui) = self.ui.upgrade()
                            && let Ok(mut slot) = ui.renderer.try_borrow_mut()
                            && let Some(renderer) = slot.as_mut()
                        {
                            renderer.forget_image(&key);
                        }
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    Request::StartDragFiles(paths) => {
                        let _ = ReleaseCapture();
                        if let Ok(mut state) = self.state.try_borrow_mut() {
                            state.pressed = false;
                        }
                        dnd::start_file_drag(&paths);
                    }
                    Request::Quit => PostQuitMessage(0),
                    // the engine does these itself
                    Request::Focus(_)
                    | Request::FocusRange { .. }
                    | Request::Reveal { .. }
                    | Request::ScrollTop(_)
                    | Request::ScrollEnd(_)
                    | Request::Show(_)
                    | Request::Menu { .. } => {}
                }
            }
        }
        self.sync_ime();
        self.announce();
    }

    fn announce(&self) {
        let (Some(ui), Ok(mut state)) = (self.ui.upgrade(), self.state.try_borrow_mut()) else { return };
        let Some(window) = ui.windows.borrow().get(&self.id).map(Rc::downgrade) else { return };
        if let Ok(mut renderer) = ui.renderer.try_borrow_mut()
            && let Some(renderer) = renderer.as_mut()
        {
            state.engine.frame(&mut renderer.text);
        }
        let State { engine, told, .. } = &mut *state;
        let raise = a11y::announce(window, engine, told);
        drop(state);
        for event in raise {
            event();
        }
    }

    /// The IME is on only while a text field has the keyboard.
    fn sync_ime(&self) {
        let Ok(mut state) = self.state.try_borrow_mut() else { return };
        let editing = state.engine.editing();
        if editing == state.ime {
            return;
        }
        state.ime = editing;
        drop(state);
        unsafe {
            let _ = ImmAssociateContextEx(self.handle(), HIMC::default(), if editing { IACE_DEFAULT } else { 0 });
        }
    }

    /// Put the IME's candidate list next to the caret.
    fn place_ime(&self) {
        let Some(Some((caret, scale))) = self.with(|state, renderer| state.engine.caret_rect(&mut renderer.text).map(|caret| (caret, state.scale))) else {
            return;
        };
        let px = |value: f32| (value * scale).round() as i32;
        let point = POINT { x: px(caret.x), y: px(caret.y) };
        let area = RECT { left: px(caret.x), top: px(caret.y), right: px(caret.right()) + 1, bottom: px(caret.bottom()) };
        unsafe {
            let context = ImmGetContext(self.handle());
            if context.0.is_null() {
                return;
            }
            let _ = ImmSetCompositionWindow(context, &COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: point, rcArea: area });
            let _ = ImmSetCandidateWindow(context, &CANDIDATEFORM { dwIndex: 0, dwStyle: CFS_EXCLUDE, ptCurrentPos: POINT { x: area.left, y: area.bottom }, rcArea: area });
            let _ = ImmReleaseContext(self.handle(), context);
        }
    }

    fn compose(&self, flags: isize) {
        let flags = flags as u32;
        if flags == 0 {
            self.feed(Input::CompositionEnd);
            return;
        }
        let (result, composing, cursor) = unsafe {
            let context = ImmGetContext(self.handle());
            if context.0.is_null() {
                return;
            }
            let result = (flags & GCS_RESULTSTR.0 != 0).then(|| composition(context, GCS_RESULTSTR));
            let composing = (flags & GCS_COMPSTR.0 != 0).then(|| composition(context, GCS_COMPSTR));
            let cursor = (ImmGetCompositionStringW(context, GCS_CURSORPOS, None, 0) & 0xFFFF).max(0) as usize;
            let _ = ImmReleaseContext(self.handle(), context);
            (result, composing, cursor)
        };
        if let Some(result) = result {
            self.feed(Input::Commit(String::from_utf16_lossy(&result)));
        }
        if let Some(units) = composing {
            let before = String::from_utf16_lossy(&units[..cursor.min(units.len())]).chars().count();
            self.feed(Input::Composition { text: String::from_utf16_lossy(&units), cursor: before });
        }
        self.place_ime();
    }

    /// Draw a frame. Returns whether an animation wants the next one, `None` if nothing could be drawn now.
    fn render(&self, vsync: bool) -> Option<bool> {
        let hwnd = self.handle();
        let drawn = self.with(|state, renderer| state.draw(renderer, hwnd, vsync))?;
        match drawn {
            Ok(animating) => {
                self.report_glass(false);
                Some(animating)
            }
            Err(error) if device_lost(&error) => {
                if let Some(ui) = self.ui.upgrade() {
                    Ui(ui).lost_device();
                }
                None
            }
            Err(error) => {
                macify_core::log::warn(format!("a window could not be drawn: {error}"));
                None
            }
        }
    }

    /// Tell the shell where the panel's glass is now.
    fn report_glass(&self, none: bool) {
        let Some(report) = &self.glass else { return };
        let Ok(mut state) = self.state.try_borrow_mut() else { return };
        let regions = if none || !state.showing { Vec::new() } else { glass_regions(state.engine.layout(), state.scale) };
        if regions == state.regions {
            return;
        }
        state.regions.clone_from(&regions);
        let scale = state.scale;
        drop(state);
        report(self.hwnd.get(), scale, regions);
    }

    fn show(&self) {
        let hwnd = self.handle();
        // asked for again while it fades: it comes back as if it had been gone
        let appears = self.closing().is_some() || unsafe { !IsWindowVisible(hwnd).as_bool() };
        if let Ok(mut state) = self.state.try_borrow_mut() {
            state.showing = true;
            if state.closing.take().is_some() {
                let _ = unsafe { KillTimer(Some(hwnd), LEAVE_TIMER) };
            }
        }
        if appears {
            if self.style == Style::Panel
                && let Ok(mut state) = self.state.try_borrow_mut()
            {
                state.engine.appear();
            }
            self.notify(Event::Shown);
            // the first frame is ready before the window appears
            self.render(false);
        }
        unsafe {
            match self.style {
                Style::Panel => {
                    let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
                }
                Style::Window => {
                    let _ = ShowWindow(hwnd, if IsIconic(hwnd).as_bool() { SW_RESTORE } else { SW_SHOW });
                }
            }
            let _ = SetForegroundWindow(hwnd);
        }
        self.invalidate();
    }

    /// Hide: a panel on the screen fades out first, anything else goes at once.
    fn hide(&self) {
        let hwnd = self.handle();
        let visible = unsafe { IsWindowVisible(hwnd).as_bool() };
        if self.style == Style::Panel
            && visible
            && let Ok(mut state) = self.state.try_borrow_mut()
        {
            if state.closing.is_some() {
                return;
            }
            // without the timer nothing might take the window away, so then it goes at once
            if state.engine.disappear() && unsafe { SetTimer(Some(hwnd), LEAVE_TIMER, LEAVE.as_millis() as u32, None) } != 0 {
                state.closing = Some(Instant::now());
                state.hidden = state.closing;
                drop(state);
                self.invalidate();
                return;
            }
        }
        if let Ok(mut state) = self.state.try_borrow_mut() {
            state.hidden = Some(Instant::now());
        }
        self.put_away();
    }

    /// Take the window off the screen, with its glass and what it drew into.
    fn put_away(&self) {
        let hwnd = self.handle();
        if let Ok(mut state) = self.state.try_borrow_mut()
            && state.closing.take().is_some()
        {
            let _ = unsafe { KillTimer(Some(hwnd), LEAVE_TIMER) };
        }
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        if let Ok(mut state) = self.state.try_borrow_mut() {
            state.showing = false;
        }
        self.report_glass(true);
        if let Ok(mut state) = self.state.try_borrow_mut() {
            state.layers = None;
            state.last_frame = None;
        }
    }

    /// The content's size or scale changed.
    fn resized(&self) {
        let (w, h) = client_size(self.handle());
        if w == 0 || h == 0 {
            return;
        }
        if let Ok(mut state) = self.state.try_borrow_mut() {
            let size = Size::new(w as f32 / state.scale, h as f32 / state.scale);
            state.engine.resize(size);
        }
    }

    /// Client physical pixels to DIP.
    fn dip(&self, x: i32, y: i32) -> Point {
        let scale = self.state.try_borrow().map_or(1.0, |state| state.scale);
        Point::new(x as f32 / scale, y as f32 / scale)
    }

    /// A screen point from `lparam`, in client physical pixels.
    fn client_point(&self, lparam: LPARAM) -> POINT {
        let mut point = POINT { x: low(lparam.0), y: high(lparam.0) };
        unsafe {
            let _ = ScreenToClient(self.handle(), &mut point);
        }
        point
    }

    fn track(&self, frame: bool) {
        let Ok(mut state) = self.state.try_borrow_mut() else { return };
        let tracking = if frame { &mut state.tracking_frame } else { &mut state.tracking };
        if !*tracking {
            let flags = if frame { TME_LEAVE | TME_NONCLIENT } else { TME_LEAVE };
            let mut event = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: flags, hwndTrack: self.handle(), dwHoverTime: 0 };
            *tracking = unsafe { TrackMouseEvent(&mut event) }.is_ok();
        }
    }

    fn button_down(&self, at: Point, right: bool) {
        let mut clicks = 1;
        if !right && let Ok(mut state) = self.state.try_borrow_mut() {
            let now = Instant::now();
            let window = std::time::Duration::from_millis(u64::from(unsafe { GetDoubleClickTime() }));
            if let Some((then, place, count)) = state.click
                && now - then <= window
                && (place.x - at.x).abs() <= 4.0
                && (place.y - at.y).abs() <= 4.0
            {
                clicks = count % 3 + 1;
            }
            state.click = Some((now, at, clicks));
            state.pressed = true;
        }
        self.feed(Input::PointerDown { at, right, clicks, mods: modifiers() });
    }

    fn button_up(&self, at: Point) {
        if let Ok(mut state) = self.state.try_borrow_mut() {
            state.pressed = false;
        }
        self.feed(Input::PointerUp(at));
    }

    fn on_drop(&self, event: DropEvent) {
        let input = match event {
            DropEvent::Enter { x, y, copy } | DropEvent::Over { x, y, copy } => {
                Input::ExternalDrag { over: true, at: self.dip(x, y), copy }
            }
            DropEvent::Leave => Input::ExternalDrag { over: false, at: Point::default(), copy: false },
            DropEvent::Drop { paths, x, y, copy } => {
                Input::ExternalDrop { paths, at: self.dip(x, y), copy }
            }
        };
        self.feed(input);
    }

    /// Which part of the window a point is: its edges, the toolbar that moves it, the maximize light.
    fn hit_test(&self, point: POINT) -> u32 {
        let hwnd = self.handle();
        let (width, _) = client_size(hwnd);
        unsafe {
            if !IsZoomed(hwnd).as_bool() {
                let frame = frame_width(GetDpiForWindow(hwnd).max(96));
                if point.y >= 0 && point.y < frame {
                    return if point.x < frame * 2 {
                        HTTOPLEFT
                    } else if point.x >= width as i32 - frame * 2 {
                        HTTOPRIGHT
                    } else {
                        HTTOP
                    };
                }
            }
        }
        let at = self.dip(point.x, point.y);
        let Some(part) = self.with(|state, renderer| {
            let layout = state.engine.frame(&mut renderer.text);
            let hit = layout.hit(at);
            match hit.target.map(|index| &layout.items[index]) {
                // Windows offers its snap layouts over what it takes for the maximize button
                Some(item) if matches!(item.node.kind, Kind::TrafficLights) && part_at(item, at) == Some(2) => HTMAXBUTTON,
                None if hit.drag => HTCAPTION,
                _ => HTCLIENT,
            }
        }) else {
            return HTCLIENT;
        };
        part
    }

    fn message(&self, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        let hwnd = self.handle();
        let done = Some(LRESULT(0));
        let frame = self.style == Style::Window;
        #[cfg(test)]
        if self.deaf.get() && matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR) {
            return done;
        }
        match message {
            WM_NCCALCSIZE if frame && wparam.0 != 0 => {
                // Windows' borders on the sides and below, none above: the toolbar is the title bar
                unsafe {
                    let parameters = lparam.0 as *mut NCCALCSIZE_PARAMS;
                    let top = (*parameters).rgrc[0].top;
                    DefWindowProcW(hwnd, message, wparam, lparam);
                    (*parameters).rgrc[0].top = top;
                    if IsZoomed(hwnd).as_bool() {
                        (*parameters).rgrc[0].top += frame_width(GetDpiForWindow(hwnd).max(96));
                    }
                }
                done
            }
            WM_NCHITTEST if self.movable && !frame => {
                let point = self.client_point(lparam);
                let at = self.dip(point.x, point.y);
                let drags = self.with(|state, renderer| state.engine.frame(&mut renderer.text).hit(at)).is_some_and(|hit| hit.target.is_none() && hit.drag);
                Some(LRESULT(if drags { HTCAPTION } else { HTCLIENT } as isize))
            }
            WM_NCHITTEST if frame => {
                let usual = unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
                if usual.0 != HTCLIENT as isize {
                    return Some(usual);
                }
                Some(LRESULT(self.hit_test(self.client_point(lparam)) as isize))
            }
            WM_GETMINMAXINFO if frame => {
                let min = self.state.try_borrow().ok()?.spec.min;
                let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
                let mut point = POINT::default();
                unsafe {
                    let _ = ClientToScreen(hwnd, &mut point);
                }
                let (work, _) = screen_at(point);
                let (w, h) = outer_size(self.style, min, dpi);
                unsafe {
                    let limits = lparam.0 as *mut MINMAXINFO;
                    (*limits).ptMinTrackSize = POINT { x: w.min(work.right - work.left), y: h.min(work.bottom - work.top) };
                }
                done
            }
            WM_GETOBJECT => {
                let ui = self.ui.upgrade()?;
                let window = ui.windows.borrow().get(&self.id).map(Rc::downgrade)?;
                a11y::get_object(window, hwnd, wparam, lparam)
            }
            WM_DESTROY => {
                dnd::unregister(hwnd);
                a11y::released(hwnd);
                None
            }
            WM_PAINT => {
                unsafe {
                    let _ = ValidateRect(Some(hwnd), None);
                }
                let drawn = self.render(true);
                // a view that fits its content may ask for a new size while it is built
                if drawn.is_some() {
                    self.after();
                }
                // paint messages come before timers: an animation that keeps going must not keep the panel
                if self.closing().is_some_and(|since| since.elapsed() >= LEAVE) {
                    self.put_away();
                    return done;
                }
                match drawn {
                    Some(true) if unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() } => self.invalidate(),
                    Some(_) => {}
                    // in use further up the stack: draw after that
                    None if self.state.try_borrow_mut().is_err() => unsafe {
                        let _ = PostMessageW(Some(hwnd), WM_REPAINT, WPARAM(0), LPARAM(0));
                    },
                    None => {}
                }
                done
            }
            WM_REPAINT => {
                self.invalidate();
                done
            }
            WM_TIMER if wparam.0 == LEAVE_TIMER => {
                if self.closing().is_some() {
                    self.put_away();
                }
                done
            }
            WM_ERASEBKGND => Some(LRESULT(1)),
            WM_SIZE => {
                if wparam.0 as u32 != SIZE_MINIMIZED {
                    self.resized();
                    if unsafe { IsWindowVisible(hwnd).as_bool() } {
                        // drawn at once, so resizing does not stretch the old picture
                        self.render(false);
                        self.invalidate();
                    }
                }
                done
            }
            WM_DPICHANGED => {
                let dpi = (wparam.0 & 0xFFFF) as u32;
                let size = self.state.try_borrow_mut().ok().map(|mut state| {
                    state.scale = dpi as f32 / 96.0;
                    state.engine.invalidate();
                    state.spec.size
                });
                unsafe {
                    let suggested = *(lparam.0 as *const RECT);
                    let (w, h) = match (self.style, size) {
                        // a panel keeps its size in DIP
                        (Style::Panel, Some(size)) => outer_size(self.style, size, dpi),
                        _ => (suggested.right - suggested.left, suggested.bottom - suggested.top),
                    };
                    let _ = SetWindowPos(hwnd, None, suggested.left, suggested.top, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                self.resized();
                self.invalidate();
                done
            }
            WM_DISPLAYCHANGE => {
                self.invalidate();
                None
            }
            WM_ACTIVATE => {
                let active = wparam.0 & 0xFFFF != 0;
                self.feed(Input::Active(active));
                let dismiss = self.state.try_borrow().is_ok_and(|state| state.spec.dismiss);
                if !active && dismiss && self.closing().is_none() && unsafe { IsWindowVisible(hwnd).as_bool() } {
                    self.notify(Event::Outside);
                }
                None
            }
            WM_CLOSE => {
                self.notify(Event::CloseRequested);
                done
            }
            WM_SYSCOMMAND => {
                // Alt alone opens no menu (there is none); Alt+Space still opens the window's
                (wparam.0 as u32 & 0xFFF0 == SC_KEYMENU && lparam.0 != 32).then_some(LRESULT(0))
            }
            WM_SETTINGCHANGE => {
                let theme = lparam.0 != 0 && unsafe { PCWSTR(lparam.0 as *const u16).to_string() }.is_ok_and(|area| area == "ImmersiveColorSet");
                if theme || wparam.0 as u32 == SPI_SETHIGHCONTRAST.0 {
                    let ui = Ui(self.ui.upgrade()?);
                    // once, not once for every window
                    if ui.windows().first() == Some(&self.id) {
                        let handler = ui.0.system_changed.borrow().clone();
                        if let Some(handler) = handler {
                            handler(&ui);
                        }
                    }
                }
                None
            }
            WM_MOUSEMOVE => {
                self.track(false);
                self.feed(Input::PointerMove(self.dip(low(lparam.0), high(lparam.0))));
                done
            }
            WM_MOUSELEAVE => {
                if let Ok(mut state) = self.state.try_borrow_mut() {
                    state.tracking = false;
                }
                self.feed(Input::PointerLeave);
                done
            }
            WM_NCMOUSEMOVE if frame => {
                self.track(true);
                let point = self.client_point(lparam);
                self.feed(Input::PointerMove(self.dip(point.x, point.y)));
                (wparam.0 as u32 == HTMAXBUTTON).then_some(LRESULT(0))
            }
            WM_NCMOUSELEAVE if frame => {
                if let Ok(mut state) = self.state.try_borrow_mut() {
                    state.tracking_frame = false;
                }
                // moving from the toolbar into the content is not leaving
                let mut cursor = POINT::default();
                let mut outer = RECT::default();
                let outside = unsafe {
                    let _ = GetCursorPos(&mut cursor);
                    let _ = GetWindowRect(hwnd, &mut outer);
                    cursor.x < outer.left || cursor.x >= outer.right || cursor.y < outer.top || cursor.y >= outer.bottom
                };
                if outside {
                    self.feed(Input::PointerLeave);
                }
                None
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if frame && wparam.0 as u32 == HTMAXBUTTON => {
                let point = self.client_point(lparam);
                self.button_down(self.dip(point.x, point.y), false);
                done
            }
            WM_NCLBUTTONUP if frame && wparam.0 as u32 == HTMAXBUTTON => {
                let point = self.client_point(lparam);
                self.button_up(self.dip(point.x, point.y));
                done
            }
            WM_LBUTTONDOWN => {
                unsafe { SetCapture(hwnd) };
                self.button_down(self.dip(low(lparam.0), high(lparam.0)), false);
                done
            }
            WM_LBUTTONUP => {
                self.button_up(self.dip(low(lparam.0), high(lparam.0)));
                unsafe {
                    let _ = ReleaseCapture();
                }
                done
            }
            WM_CAPTURECHANGED => {
                // the press was taken away: let go without acting
                if self.state.try_borrow().is_ok_and(|state| state.pressed) {
                    self.button_up(Point::new(-1.0e6, -1.0e6));
                }
                done
            }
            WM_RBUTTONDOWN => {
                self.button_down(self.dip(low(lparam.0), high(lparam.0)), true);
                done
            }
            WM_MBUTTONUP => {
                self.feed(Input::MiddleClick(self.dip(low(lparam.0), high(lparam.0))));
                done
            }
            WM_MOUSEWHEEL => {
                let notches = f32::from((wparam.0 >> 16) as u16 as i16) / 120.0;
                let precise = (wparam.0 >> 16) as u16 as i16 % 120 != 0;
                let point = self.client_point(lparam);
                let mut lines = 3u32;
                unsafe {
                    let _ = SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, Some((&raw mut lines).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
                }
                let amount = if lines == u32::MAX {
                    // "one screen at a time"
                    self.state.try_borrow().map_or(300.0, |state| state.engine.size().h * 0.9)
                } else {
                    lines as f32 * LINE
                };
                let at = self.dip(point.x, point.y);
                let input = if modifiers().shift {
                    Input::WheelX { at, delta: -notches * amount, precise }
                } else {
                    Input::Wheel { at, delta: -notches * amount, precise }
                };
                self.feed(input);
                done
            }
            WM_MOUSEHWHEEL => {
                let notches = f32::from((wparam.0 >> 16) as u16 as i16) / 120.0;
                let precise = (wparam.0 >> 16) as u16 as i16 % 120 != 0;
                let point = self.client_point(lparam);
                self.feed(Input::WheelX { at: self.dip(point.x, point.y), delta: notches * LINE * 3.0, precise });
                done
            }
            WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT => {
                let mut cursor = POINT::default();
                unsafe {
                    let _ = GetCursorPos(&mut cursor);
                    let _ = ScreenToClient(hwnd, &mut cursor);
                }
                let at = self.dip(cursor.x, cursor.y);
                let text = self.state.try_borrow().is_ok_and(|state| {
                    let layout = state.engine.layout();
                    layout.hit(at).target.is_some_and(|index| matches!(layout.items[index].node.kind, Kind::Field { .. }))
                });
                unsafe {
                    SetCursor(LoadCursorW(None, if text { IDC_IBEAM } else { IDC_ARROW }).ok());
                }
                Some(LRESULT(1))
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let code = wparam.0 as u32;
                // Alt+F4 and Alt+Space are Windows' own
                if message == WM_SYSKEYDOWN && (code == 0x73 || code == 0x20) {
                    return None;
                }
                let mut mods = modifiers();
                let key = if code == 0x5D {
                    // the menu key is Shift+F10
                    mods.shift = true;
                    Key::Function(10)
                } else {
                    key_of(code)?
                };
                // AltGr types characters: it is not a shortcut
                if mods.ctrl && mods.alt && matches!(key, Key::Char(_)) {
                    return None;
                }
                self.feed(Input::Key { key, mods });
                done
            }
            WM_SYSCHAR => (wparam.0 != 32).then_some(LRESULT(0)),
            WM_CHAR => {
                let unit = wparam.0 as u16;
                let typed = match unit {
                    0xD800..=0xDBFF => {
                        self.state.try_borrow_mut().ok()?.surrogate = Some(unit);
                        None
                    }
                    0xDC00..=0xDFFF => {
                        let first = self.state.try_borrow_mut().ok()?.surrogate.take();
                        first.and_then(|first| char::decode_utf16([first, unit]).next()?.ok())
                    }
                    _ => char::from_u32(u32::from(unit)),
                };
                if let Some(typed) = typed {
                    self.feed(Input::Char(typed));
                }
                done
            }
            WM_IME_SETCONTEXT => {
                // the field draws the composition itself
                let kept = lparam.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize);
                Some(unsafe { DefWindowProcW(hwnd, message, wparam, LPARAM(kept)) })
            }
            WM_IME_STARTCOMPOSITION => {
                self.place_ime();
                done
            }
            WM_IME_COMPOSITION => {
                self.compose(lparam.0);
                done
            }
            WM_IME_ENDCOMPOSITION => {
                self.feed(Input::CompositionEnd);
                done
            }
            _ => None,
        }
    }
}

impl State {
    fn draw(&mut self, renderer: &mut Renderer, hwnd: HWND, vsync: bool) -> Result<bool> {
        let (width, height) = client_size(hwnd);
        if width == 0 || height == 0 {
            return Ok(false);
        }
        let swap = match &mut self.swap {
            Some(swap) => {
                renderer.resize(swap, width, height)?;
                swap
            }
            empty => empty.insert(renderer.swap_chain(hwnd, width, height)?),
        };
        let now = Instant::now();
        let seconds = self.last_frame.map_or(1.0 / 60.0, |last| (now - last).as_secs_f32().min(0.1));
        self.engine.tick(seconds);
        let options = Options { scale: self.scale, backdrop: self.backdrop, look: self.engine.theme.look() };
        let Some(target) = swap.buffer() else { return Ok(false) };
        paint::paint(renderer, &mut self.engine, target, &mut self.layers, &options)?;
        let animating = self.engine.animating();
        swap.present(vsync && animating)?;
        self.last_frame = animating.then_some(now);
        Ok(animating)
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if message == WM_NCCREATE {
            let created = lparam.0 as *const CREATESTRUCTW;
            let window = (*created).lpCreateParams as *const Window;
            if !window.is_null() {
                (*window).hwnd.set(hwnd.0 as isize);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, window as isize);
            }
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
        let kept = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Window;
        if kept.is_null() {
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
        if message == WM_NCDESTROY {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let window = Rc::from_raw(kept);
            window.report_glass(true);
            if let Some(ui) = window.ui.upgrade() {
                let ui = Ui(ui);
                ui.0.windows.borrow_mut().remove(&window.id);
                if let Some(closed) = window.closed.borrow_mut().take() {
                    closed(&ui);
                }
            }
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
        // hold the window while handling, even if handling destroys it
        Rc::increment_strong_count(kept);
        let window = Rc::from_raw(kept);
        window.message(message, wparam, lparam).unwrap_or_else(|| DefWindowProcW(hwnd, message, wparam, lparam))
    }
}

unsafe extern "system" fn inbox_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_NCCREATE => {
                let created = lparam.0 as *const CREATESTRUCTW;
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*created).lpCreateParams as isize);
            }
            WM_TASKS => {
                let weak = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Weak<Shared>;
                if let Some(ui) = weak.as_ref().and_then(Weak::upgrade) {
                    Ui(ui).run_tasks();
                }
                return LRESULT(0);
            }
            WM_NCDESTROY => {
                let weak = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut Weak<Shared>;
                if !weak.is_null() {
                    drop(Box::from_raw(weak));
                }
            }
            _ => {}
        }
        DefWindowProcW(hwnd, message, wparam, lparam)
    }
}

#[cfg(test)]
#[path = "window_tests.rs"]
mod tests;
