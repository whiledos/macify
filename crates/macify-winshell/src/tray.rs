use std::{
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering},
    },
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{
            BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC,
            DeleteObject, GdiFlush, SelectObject,
        },
        System::{DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW},
        UI::WindowsAndMessaging::*,
    },
    core::{GUID, Result, w},
};

use crate::shell;

pub const EDGE: usize = 32;
const SIGNATURE: i32 = 0x3475_3423;
const TIMER: usize = 19;
const ADD: u32 = 0;
const MODIFY: u32 = 1;
const DELETE: u32 = 2;
const SET_VERSION: u32 = 4;
const HAS_MESSAGE: u32 = 1;
const HAS_ICON: u32 = 2;
const HAS_TIP: u32 = 4;
const HAS_STATE: u32 = 8;
const HAS_GUID: u32 = 0x20;
const SELECT: u32 = WM_USER;
/// What SHQueryUserNotificationState sends to the first `Shell_TrayWnd`. Explorer's answer has to come back: with 0
/// programs such as Discord take it that Windows shows no notifications now and do not post theirs.
const NOTIFICATION_STATE: u32 = WM_USER + 239;

#[repr(C)]
struct Notify {
    size: u32,
    window: u32,
    id: u32,
    flags: u32,
    callback: u32,
    icon: u32,
    tip: [u16; 128],
    state: u32,
    mask: u32,
    info: [u16; 256],
    version: u32,
    title: [u16; 64],
    info_flags: u32,
    guid: GUID,
    balloon: u32,
}

#[repr(C)]
struct Packet {
    signature: i32,
    message: u32,
    notify: Notify,
}

#[repr(C)]
struct Locate {
    signature: i32,
    message: i32,
    size: i32,
    padding: i32,
    window: u32,
    id: u32,
    guid: GUID,
}

#[derive(Clone)]
pub struct Icon {
    pub owner: isize,
    pub id: u32,
    guid: Option<GUID>,
    callback: u32,
    version: u32,
    hidden: bool,
    pub tip: String,
    pub pixels: Arc<[u8]>,
    place: RECT,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Gesture {
    Click,
    Double,
    Menu,
}

struct Model {
    icons: Vec<Icon>,
}

thread_local!(static MODEL: RefCell<Model> = const { RefCell::new(Model { icons: Vec::new() }) });
// The work-area thread also needs to distinguish our tray from Explorer's.
static HOST: AtomicIsize = AtomicIsize::new(0);
static ASIDE: AtomicUsize = AtomicUsize::new(0);
static WATCHER: AtomicIsize = AtomicIsize::new(0);
static POSTED: AtomicBool = AtomicBool::new(false);
static ANNOUNCING: AtomicBool = AtomicBool::new(false);
/// Explorer's tray window was found in front of ours since the programs were last asked for their icons.
static LOST: AtomicBool = AtomicBool::new(false);

/// Whether the programs may be asked for their icons again (not more than every 5 s: each one re-adds all of them).
fn ask_again_due() -> bool {
    thread_local!(static LAST: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) });
    LAST.with(|last| {
        let due = last.get().is_none_or(|when| when.elapsed() >= std::time::Duration::from_secs(5));
        if due {
            last.set(Some(std::time::Instant::now()));
        }
        due
    })
}

pub struct TrayHost {
    hwnd: HWND,
}

unsafe fn picture(icon: HICON) -> Option<Arc<[u8]>> {
    unsafe {
        let memory = CreateCompatibleDC(None);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: EDGE as i32,
                biHeight: -(EDGE as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(memory);
            return None;
        };
        let previous = SelectObject(memory, bitmap.into());
        let surface = std::slice::from_raw_parts_mut(bits as *mut u8, EDGE * EDGE * 4);
        let mut passes = [Vec::new(), Vec::new()];
        let mut drawn = true;
        for (pass, fill) in passes.iter_mut().zip([0u8, 255]) {
            surface.fill(fill);
            drawn &= DrawIconEx(memory, 0, 0, icon, EDGE as i32, EDGE as i32, 0, None, DI_NORMAL).is_ok();
            let _ = GdiFlush();
            *pass = surface.to_vec();
        }
        SelectObject(memory, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        if !drawn {
            return None;
        }
        let mut pixels = Vec::with_capacity(EDGE * EDGE * 4);
        for (black, white) in passes[0].as_chunks::<4>().0.iter().zip(passes[1].chunks_exact(4)) {
            let gap = (0..3).map(|channel| white[channel] as i32 - black[channel] as i32).max().unwrap_or(255);
            pixels.extend([black[0], black[1], black[2], (255 - gap.clamp(0, 255)) as u8]);
        }
        pixels.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 0).then(|| pixels.into())
    }
}

fn text(units: &[u16]) -> String {
    let len = units.iter().position(|&unit| unit == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..len]).split_whitespace().collect::<Vec<_>>().join(" ")
}

fn changed() {
    if !POSTED.swap(true, Ordering::AcqRel) {
        let watcher = HWND(WATCHER.load(Ordering::Relaxed) as _);
        if unsafe { PostMessageW(Some(watcher), crate::msg::WM_TRAY, WPARAM(0), LPARAM(0)) }.is_err() {
            POSTED.store(false, Ordering::Release);
        }
    }
}

unsafe fn record(packet: &Packet) -> bool {
    let notify = &packet.notify;
    let guid = (notify.flags & HAS_GUID != 0).then_some(notify.guid);
    let same = |icon: &Icon| match guid {
        Some(guid) => icon.guid == Some(guid),
        None => icon.guid.is_none() && icon.owner == notify.window as isize && icon.id == notify.id,
    };
    MODEL.with_borrow_mut(|model| {
        let found = model.icons.iter().position(same);
        match packet.message {
            DELETE => {
                if let Some(index) = found {
                    model.icons.remove(index);
                    changed();
                }
                false
            }
            SET_VERSION => {
                if let Some(index) = found {
                    model.icons[index].version = notify.version;
                }
                false
            }
            ADD | MODIFY => {
                let fresh = if notify.flags & HAS_ICON != 0 { unsafe { picture(HICON(notify.icon as usize as _)) } } else { None };
                let index = match (found, fresh.clone()) {
                    (Some(index), _) => index,
                    (None, Some(pixels)) => {
                        model.icons.push(Icon {
                            owner: notify.window as isize,
                            id: notify.id,
                            guid,
                            callback: 0,
                            version: 0,
                            hidden: false,
                            tip: String::new(),
                            pixels,
                            place: RECT::default(),
                        });
                        model.icons.len() - 1
                    }
                    (None, None) => return false,
                };
                let icon = &mut model.icons[index];
                icon.owner = notify.window as isize;
                icon.id = notify.id;
                if let Some(pixels) = fresh {
                    icon.pixels = pixels;
                }
                if notify.flags & HAS_MESSAGE != 0 {
                    icon.callback = notify.callback;
                }
                if notify.flags & HAS_TIP != 0 {
                    icon.tip = text(&notify.tip);
                }
                if notify.flags & HAS_STATE != 0 && notify.mask & 1 != 0 {
                    icon.hidden = notify.state & 1 != 0;
                }
                changed();
                true
            }
            _ => false,
        }
    })
}

unsafe fn locate(request: &Locate) -> Option<LRESULT> {
    let place = MODEL.with_borrow(|model| {
        model
            .icons
            .iter()
            .find(|icon| icon.guid == Some(request.guid) || (icon.owner == request.window as isize && icon.id == request.id))
            .map(|icon| icon.place)
    })?;
    let pack = |x: i32, y: i32| LRESULT(((y as u16 as u32) << 16 | x as u16 as u32) as isize);
    match request.message {
        1 => Some(pack(place.left, place.top)),
        2 => Some(pack(place.right, place.bottom)),
        _ => None,
    }
}

/// Pass a message on to Explorer's own (hidden) tray, waiting at most a moment: this runs on the thread that animates
/// the Dock, and a busy or hung Explorer froze all of Macify with it.
fn forward(explorer: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let mut result = 0usize;
    let answered = unsafe { SendMessageTimeoutW(explorer, msg, wparam, lparam, SMTO_ABORTIFHUNG | SMTO_NORMAL, 300, Some(&mut result)) };
    if answered.0 == 0 { LRESULT(0) } else { LRESULT(result as isize) }
}

unsafe extern "system" fn host(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let explorer = shell::taskbar();
        match msg {
            WM_COPYDATA if lparam.0 != 0 => {
                let copy = &*(lparam.0 as *const COPYDATASTRUCT);
                let size = copy.cbData as usize;
                let mut kept = false;
                if copy.dwData == 1 && !copy.lpData.is_null() && size >= size_of::<Packet>() {
                    let packet = &*(copy.lpData as *const Packet);
                    if packet.signature == SIGNATURE {
                        kept = record(packet);
                    }
                }
                if copy.dwData == 3 && !copy.lpData.is_null() && size >= size_of::<Locate>() {
                    let request = &*(copy.lpData as *const Locate);
                    if let Some(answer) = locate(request) {
                        return answer;
                    }
                }
                let passed = explorer.map_or(LRESULT(0), |explorer| forward(explorer, msg, wparam, lparam));
                if kept { LRESULT(1) } else { passed }
            }
            WM_TIMER if wparam.0 == TIMER => {
                // Programs find the tray as the first `Shell_TrayWnd` window; while Explorer's own one was in front
                // (it raises itself now and then), their icons went to Explorer and never showed in the menu bar.
                // Ours goes back in front, and once it was not for a while the programs are asked to add their
                // icons again (as when the taskbar restarts), at most every few seconds.
                if ASIDE.load(Ordering::Acquire) == 0 {
                    if FindWindowW(w!("Shell_TrayWnd"), None).ok() != Some(hwnd) {
                        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                        LOST.store(true, Ordering::Relaxed);
                    } else if LOST.load(Ordering::Relaxed) && ask_again_due() {
                        LOST.store(false, Ordering::Relaxed);
                        announce();
                    }
                }
                let gone = MODEL.with_borrow_mut(|model| {
                    let before = model.icons.len();
                    model.icons.retain(|icon| IsWindow(Some(HWND(icon.owner as _))).as_bool());
                    before != model.icons.len()
                });
                if gone {
                    changed();
                }
                LRESULT(0)
            }
            WM_COMMAND | WM_ACTIVATEAPP | NOTIFICATION_STATE => explorer.map_or(LRESULT(0), |explorer| forward(explorer, msg, wparam, lparam)),
            WM_USER..0xC000 => {
                if let Some(explorer) = explorer {
                    let _ = PostMessageW(Some(explorer), msg, wparam, lparam);
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

impl TrayHost {
    pub fn install() -> Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(None)?;
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(host),
                hInstance: instance.into(),
                lpszClassName: w!("Shell_TrayWnd"),
                ..Default::default()
            });
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                w!("Shell_TrayWnd"),
                w!(""),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )?;
            HOST.store(hwnd.0 as isize, Ordering::Release);
            // often: every moment Explorer's tray window is in front, new icons go to it instead
            SetTimer(Some(hwnd), TIMER, 100, None);
            Ok(Self { hwnd })
        }
    }
}

impl Drop for TrayHost {
    fn drop(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER);
            let _ = DestroyWindow(self.hwnd);
        }
        HOST.store(0, Ordering::Release);
        MODEL.with_borrow_mut(|model| model.icons.clear());
    }
}

pub fn announce() {
    ANNOUNCING.store(true, Ordering::Release);
    unsafe {
        let created = RegisterWindowMessageW(w!("TaskbarCreated"));
        let _ = SendNotifyMessageW(HWND_BROADCAST, created, WPARAM(0), LPARAM(0));
    }
    ANNOUNCING.store(false, Ordering::Release);
}

pub fn announcing() -> bool {
    ANNOUNCING.load(Ordering::Acquire)
}

pub fn host_window() -> HWND {
    HWND(HOST.load(Ordering::Acquire) as _)
}

/// SHAppBarMessage uses the first Shell_TrayWnd. Our own strip updates have to reach Explorer
/// directly, even when the compositor is busy and cannot forward a message from the worker.
pub(crate) fn with_explorer<T>(talk: impl FnOnce() -> T) -> T {
    let host = host_window();
    if host.is_invalid() {
        return talk();
    }
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    ASIDE.fetch_add(1, Ordering::AcqRel);
    unsafe {
        let _ = SetWindowPos(host, Some(HWND_BOTTOM), 0, 0, 0, 0, flags);
    }
    let answer = talk();
    if ASIDE.fetch_sub(1, Ordering::AcqRel) == 1 && host == host_window() {
        unsafe {
            let _ = SetWindowPos(host, Some(HWND_TOPMOST), 0, 0, 0, 0, flags | SWP_ASYNCWINDOWPOS);
        }
    }
    answer
}

pub fn watch(hwnd: HWND) {
    WATCHER.store(hwnd.0 as isize, Ordering::Relaxed);
}

pub fn icons() -> Vec<Icon> {
    POSTED.store(false, Ordering::Release);
    MODEL.with_borrow(|model| model.icons.iter().filter(|icon| !icon.hidden && icon.callback != 0).cloned().collect())
}

pub fn place(icon: &Icon, place: RECT) {
    MODEL.with_borrow_mut(|model| {
        if let Some(known) = model.icons.iter_mut().find(|known| known.owner == icon.owner && known.id == icon.id && known.guid == icon.guid) {
            known.place = place;
        }
    });
}

pub fn invoke(icon: &Icon, gesture: Gesture, at: POINT) {
    let owner = HWND(icon.owner as _);
    let mut process = 0;
    unsafe {
        GetWindowThreadProcessId(owner, Some(&mut process));
        let _ = AllowSetForegroundWindow(process);
    }
    let steps: &[u32] = match gesture {
        Gesture::Click => &[WM_LBUTTONDOWN, WM_LBUTTONUP, SELECT],
        Gesture::Double => &[WM_LBUTTONDBLCLK, WM_LBUTTONUP],
        Gesture::Menu => &[WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU],
    };
    for &step in steps {
        if matches!(step, SELECT | WM_CONTEXTMENU) && icon.version < 3 {
            continue;
        }
        let (wparam, lparam) = if icon.version > 3 {
            (((at.y as u16 as usize) << 16) | at.x as u16 as usize, ((icon.id as u16 as isize) << 16) | step as u16 as isize)
        } else {
            (icon.id as usize, step as isize)
        };
        let _ = unsafe { SendNotifyMessageW(owner, icon.callback, WPARAM(wparam), LPARAM(lparam)) };
    }
}
