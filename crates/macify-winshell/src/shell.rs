use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT},
        Graphics::Gdi::{
            BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC,
            DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, HALFTONE,
            MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint, ReleaseDC, SRCCOPY, SelectObject,
            SetStretchBltMode, StretchBlt,
        },
        System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
        UI::{
            Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{
                INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
                SendInput, VIRTUAL_KEY,
            },
            Shell::{ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage},
            WindowsAndMessaging::*,
        },
    },
    core::{Error, Result, w},
};

#[derive(Clone)]
pub enum Action {
    Activate(HWND),
    Launch(String),
    Keep(String, bool),
    Size(f32),
    Close(Vec<HWND>),
    /// Kill the processes behind these windows.
    EndTask(Vec<HWND>),
    Minimize(Vec<HWND>),
    Zoom(HWND),
    Keys(&'static [VIRTUAL_KEY]),
    Open(&'static str),
    EmptyTrash,
    Power(&'static str, &'static [&'static str]),
    Sleep,
    Lock,
    /// Mission Control: every window as a live thumbnail.
    MissionControl,
    /// Run a command of another app's own menu (`WM_COMMAND` with its id).
    MenuCommand(HWND, u32),
    /// Open the Settings window at this panel (`general`, `dock`, ...).
    Settings(&'static str),
    /// Open (or bring forward) the Finder window.
    Finder,
    /// Choose what the Dock's Finder icon opens: File Explorer (`true`) or Macify's Finder.
    FinderUsesExplorer(bool),
    /// The dock's Apps button: the Apps view, or the Start menu when that is switched off.
    Apps,
    /// Open Spotlight search.
    Spotlight,
    /// The Notification Center: notifications and widgets, opened from the clock.
    NotificationCenter,
    ControlCenter,
    Sound,
    ScreenshotMode,
    Volume(f32),
    Mute,
    Quit,
}

pub struct Entry {
    pub label: String,
    pub action: Option<Action>,
    pub checked: bool,
}

pub struct Menu {
    pub at: POINT,
    pub above: bool,
    pub entries: Vec<Entry>,
}

pub enum Reply {
    Pass,
    Done(isize),
    Act(Action),
    Menu(Menu),
    Dismiss(bool),
}

impl Entry {
    pub fn new(label: impl Into<String>, action: Action) -> Self {
        Self { label: label.into(), action: Some(action), checked: false }
    }

    pub fn line() -> Self {
        Self { label: String::new(), action: None, checked: false }
    }

    /// The bold heading of a status menu ("Wi-Fi", "Ethernet"), in full colour; text after a tab goes to the right.
    pub fn title(label: impl Into<String>) -> Self {
        Self { label: format!("{TITLE}{}", label.into()), action: None, checked: false }
    }

    /// A small grey section heading ("Known Network").
    pub fn section(label: impl Into<String>) -> Self {
        Self { label: format!("{SECTION}{}", label.into()), action: None, checked: false }
    }
}

/// How a label marks a menu title or a section heading (see `Entry::title`, `Entry::section`).
pub const TITLE: char = '\u{1}';
pub const SECTION: char = '\u{2}';

pub fn dark_theme() -> bool {
    let mut light = 1u32;
    let mut size = 4u32;
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut light as *mut _ as _),
            Some(&mut size),
        );
    }
    light == 0
}

pub fn bright(area: RECT) -> bool {
    luma(area) > 165.0 / 255.0
}

/// Mean Rec. 601 luma (0..1, gamma-encoded) of what the screen shows in `area`.
pub fn luma(area: RECT) -> f32 {
    const SAMPLE: (i32, i32) = (64, 4);
    unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, SAMPLE.0, SAMPLE.1);
        let previous = SelectObject(memory, bitmap.into());
        SetStretchBltMode(memory, HALFTONE);
        let _ = StretchBlt(
            memory,
            0,
            0,
            SAMPLE.0,
            SAMPLE.1,
            Some(screen),
            area.left,
            area.top,
            area.right - area.left,
            area.bottom - area.top,
            SRCCOPY,
        );
        SelectObject(memory, previous);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SAMPLE.0,
                biHeight: -SAMPLE.1,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (SAMPLE.0 * SAMPLE.1 * 4) as usize];
        GetDIBits(memory, bitmap, 0, SAMPLE.1 as u32, Some(pixels.as_mut_ptr() as _), &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        let luma: u32 = pixels
            .as_chunks::<4>().0.iter()
            .map(|p| (p[2] as u32 * 299 + p[1] as u32 * 587 + p[0] as u32 * 114) / 1000)
            .sum();
        luma as f32 / (SAMPLE.0 * SAMPLE.1) as f32 / 255.0
    }
}

pub fn press(keys: &[VIRTUAL_KEY]) {
    let stroke = |key: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: key, dwFlags: flags, ..Default::default() } },
    };
    let mut inputs: Vec<INPUT> = keys.iter().map(|&key| stroke(key, KEYBD_EVENT_FLAGS(0))).collect();
    inputs.extend(keys.iter().rev().map(|&key| stroke(key, KEYEVENTF_KEYUP)));
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
}

pub fn scale() -> f32 {
    let (mut dpi, mut vertical) = (96, 96);
    unsafe {
        let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical);
    }
    dpi as f32 / 96.0
}

pub fn class(hwnd: HWND) -> String {
    let mut name = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut name) };
    String::from_utf16_lossy(&name[..len as usize])
}

pub use crate::reserve::{check_work_area, in_place as strips_in_place, settled as strips_settled, pause as pause_keeping, release, release_later, reserve, reserve_later, taken_top, work_area};

static HIDDEN: AtomicBool = AtomicBool::new(false);
static ORIGINAL_TASKBAR_STATE: AtomicU32 = AtomicU32::new(0);
static RESTORE_TASKBAR_STATE: AtomicBool = AtomicBool::new(false);

pub struct Taskbar {
    hook: HWINEVENTHOOK,
}

fn is_taskbar(hwnd: HWND) -> bool {
    matches!(class(hwnd).as_str(), "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") && hwnd != crate::tray::host_window()
}

pub fn taskbar() -> Option<HWND> {
    let ours = crate::tray::host_window();
    let mut last = None;
    loop {
        let next = unsafe { FindWindowExW(None, last, w!("Shell_TrayWnd"), None) }.ok()?;
        if next != ours {
            return Some(next);
        }
        last = Some(next);
    }
}

unsafe extern "system" fn keep_hidden(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if object == OBJID_WINDOW.0 && HIDDEN.load(Ordering::Relaxed) && is_taskbar(hwnd) {
        let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
    }
}

pub fn show_taskbar(visible: bool) {
    HIDDEN.store(!visible, Ordering::Relaxed);
    unsafe {
        let mut bars = Vec::new();
        bars.extend(taskbar());
        let mut last = None;
        while let Ok(next) = FindWindowExW(None, last, w!("Shell_SecondaryTrayWnd"), None) {
            bars.push(next);
            last = Some(next);
        }
        for bar in bars {
            let _ = ShowWindow(bar, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
}

// End-session processing can terminate the process without unwinding run().
// Keep restoration explicit and idempotent as well as using the normal guard.
pub fn restore_taskbar() {
    // The strips of the bar and the dock are given back with the taskbar; nothing may take them again.
    crate::reserve::stop(std::time::Duration::from_millis(1500));
    show_taskbar(true);
    if RESTORE_TASKBAR_STATE.swap(false, Ordering::AcqRel) {
        // the original state, and the bar back in its place if it does not auto-hide
        macify_core::rollback::settle_taskbar(taskbar().unwrap_or_default(), ORIGINAL_TASKBAR_STATE.load(Ordering::Acquire));
        macify_core::rollback::forget_taskbar();
    }
}

/// Whether an auto-hide taskbar `bar` (screen rectangle) has slid off its monitor's edge (`monitor`), leaving
/// at most the few pixels Windows keeps for the pointer to bring it back.
fn slid_away(bar: RECT, monitor: RECT) -> bool {
    let tall = (bar.bottom - bar.top).min(bar.right - bar.left);
    let showing = |overlap: i32| overlap > 4.min(tall);
    let inside = |a0: i32, a1: i32, b0: i32, b1: i32| (a1.min(b1) - a0.max(b0)).max(0);
    let across = inside(bar.left, bar.right, monitor.left, monitor.right);
    let down = inside(bar.top, bar.bottom, monitor.top, monitor.bottom);
    // a bottom or top bar shows `down` pixels, a side bar `across` pixels
    if bar.right - bar.left >= bar.bottom - bar.top { !showing(down) } else { !showing(across) }
}

/// Wait (at most `limit`, a few polls) until the auto-hide taskbar has slid away, or until there is nothing to wait for.
fn settle_slide(tray: HWND, limit: std::time::Duration) {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    if tray.is_invalid() {
        return;
    }
    let started = std::time::Instant::now();
    unsafe {
        while IsWindowVisible(tray).as_bool() {
            let mut bar = RECT::default();
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetWindowRect(tray, &mut bar).is_err() || !GetMonitorInfoW(MonitorFromWindow(tray, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() {
                return;
            }
            if slid_away(bar, info.rcMonitor) {
                return;
            }
            if started.elapsed() >= limit {
                macify_core::log::info("the taskbar did not slide away by itself; hiding it anyway");
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    #[test]
    fn an_auto_hide_taskbar_is_away_once_only_its_edge_shows() {
        let monitor = at(0, 0, 1920, 1080);
        assert!(!slid_away(at(0, 1032, 1920, 1080), monitor), "up at the bottom");
        assert!(!slid_away(at(0, 1060, 1920, 1108), monitor), "half way down");
        assert!(slid_away(at(0, 1078, 1920, 1126), monitor), "only the 2 px edge shows");
        assert!(slid_away(at(0, 1080, 1920, 1128), monitor), "off the screen");
        assert!(slid_away(at(0, -46, 1920, 2), monitor), "a top bar slid up");
        assert!(!slid_away(at(0, 0, 48, 1080), monitor), "a left bar showing");
        assert!(slid_away(at(-46, 0, 2, 1080), monitor), "a left bar slid away");
    }
}

fn tray() -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: taskbar().unwrap_or_default(),
        ..Default::default()
    }
}

impl Taskbar {
    pub fn hide() -> Result<Self> {
        unsafe {
            let mut data = tray();
            let state = SHAppBarMessage(ABM_GETSTATE, &mut data) as u32;
            // A bar that does not auto-hide but sits off the screen edge (left there by an earlier exit) is put
            // back first, so the work area Macify starts from is the real one; no need to hover over it first.
            if state & ABS_AUTOHIDE == 0 {
                show_taskbar(true);
                macify_core::rollback::settle_taskbar(data.hWnd, state);
            }
            let hook = SetWinEventHook(
                EVENT_OBJECT_SHOW,
                EVENT_OBJECT_SHOW,
                None,
                Some(keep_hidden),
                // Explorer can restart without restarting Tahoe. Class checks
                // in keep_hidden restrict this hook to native taskbar windows.
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
            if hook.is_invalid() {
                return Err(Error::from_thread());
            }
            // Journal first: if this process dies, macify-guard restores the taskbar from it.
            macify_core::rollback::record(macify_core::rollback::Undo::Taskbar { appbar_state: state });
            ORIGINAL_TASKBAR_STATE.store(state, Ordering::Release);
            RESTORE_TASKBAR_STATE.store(true, Ordering::Release);
            if state & ABS_AUTOHIDE == 0 {
                data.lParam = LPARAM((state | ABS_AUTOHIDE) as isize);
                SHAppBarMessage(ABM_SETSTATE, &mut data);
            }
            // Let the bar slide away on its own before it is hidden. Hidden while still up (the pointer had not been
            // over it since it became auto-hide), Explorer kept trying to finish the slide: it showed the bar again
            // and again, reset the work area every second or two, and Macify kept hiding the bar and putting the
            // area back. Moving the pointer over the taskbar before starting Macify used to be the cure.
            settle_slide(data.hWnd, std::time::Duration::from_millis(1500));
            // Register the hook first, then hide; there is no unobserved gap.
            show_taskbar(false);
            Ok(Self { hook })
        }
    }
}

impl Drop for Taskbar {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWinEvent(self.hook);
            restore_taskbar();
        }
    }
}
