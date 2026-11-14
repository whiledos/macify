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
            Shell::{
                ABE_BOTTOM, ABM_GETSTATE, ABM_NEW, ABM_REMOVE, ABM_SETPOS, ABM_SETSTATE,
                ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage,
            },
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
    /// The dock's Apps button: the Apps view, or the Start menu when that is switched off.
    Apps,
    /// Open Spotlight search.
    Spotlight,
    ControlCenter,
    Sound,
    Output(String),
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
}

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
            .chunks_exact(4)
            .map(|p| (p[2] as u32 * 299 + p[1] as u32 * 587 + p[0] as u32 * 114) / 1000)
            .sum();
        luma / (SAMPLE.0 * SAMPLE.1) as u32 > 165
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

pub fn reserve(hwnd: HWND, edge: u32, thickness: i32, message: u32) {
    unsafe {
        let (width, height) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let top = if edge == ABE_BOTTOM { height - thickness } else { 0 };
        let mut data = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: hwnd,
            uCallbackMessage: message,
            uEdge: edge,
            rc: RECT { left: 0, top, right: width, bottom: top + thickness },
            ..Default::default()
        };
        SHAppBarMessage(ABM_NEW, &mut data);
        SHAppBarMessage(ABM_SETPOS, &mut data);
    }
}

pub fn release(hwnd: HWND) {
    let mut data = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: hwnd, ..Default::default() };
    unsafe { SHAppBarMessage(ABM_REMOVE, &mut data) };
}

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
    show_taskbar(true);
    if RESTORE_TASKBAR_STATE.swap(false, Ordering::AcqRel) {
        let mut data = tray();
        data.lParam = LPARAM(ORIGINAL_TASKBAR_STATE.load(Ordering::Acquire) as isize);
        unsafe { SHAppBarMessage(ABM_SETSTATE, &mut data) };
        macify_core::rollback::forget_taskbar();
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
