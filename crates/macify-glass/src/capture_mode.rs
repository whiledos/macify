use std::{
    cell::RefCell,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::{
                GetRawInputData, HRAWINPUT, KeyboardAndMouse::{GetAsyncKeyState, VIRTUAL_KEY, VK_LWIN, VK_RWIN, VK_S, VK_SHIFT, VK_SNAPSHOT},
                RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT, RIDEV_INPUTSINK, RIM_TYPEKEYBOARD,
                RegisterRawInputDevices,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{Result, w},
};

use macify_winshell::apps;

const TIMER: usize = 1;
const SETTLE: Duration = Duration::from_millis(200);
const GRACE: Duration = Duration::from_millis(1200);
const LIMIT: Duration = Duration::from_secs(20);
const SNIPPERS: [&str; 3] = ["snippingtool", "screenclippinghost", "screensketch"];

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Live,
    Shown { manual: bool, since: Instant },
    Settling(Instant),
}

struct Surface {
    id: u64,
    hwnd: HWND,
    excluded: bool,
}

struct State {
    surfaces: Vec<Surface>,
    next_id: u64,
    window: HWND,
    mode: Mode,
    resume: bool,
}

thread_local! {
    static STATE: RefCell<State> = const {
        RefCell::new(State { surfaces: Vec::new(), next_id: 0, window: HWND(std::ptr::null_mut()), mode: Mode::Live, resume: false })
    };
}

pub struct CaptureMode {
    window: HWND,
}

pub(crate) struct SurfaceGuard {
    id: u64,
}

type Foreign = Box<dyn Fn(isize, bool) + Send + Sync>;
static FOREIGN: std::sync::OnceLock<Foreign> = std::sync::OnceLock::new();

/// Windows only lets a process change the capture affinity of its own windows. For a window of another process that
/// glass is drawn under, `change(window, excluded)` is called instead, and has that process do it.
pub fn on_foreign_window(change: impl Fn(isize, bool) + Send + Sync + 'static) {
    let _ = FOREIGN.set(Box::new(change));
}

fn is_foreign(hwnd: HWND) -> bool {
    let mut owner = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner)) };
    owner != 0 && owner != unsafe { windows::Win32::System::Threading::GetCurrentProcessId() }
}

/// Keep a surface out of screen capture, or let it back in.
fn set_excluded(hwnd: HWND, excluded: bool) -> Result<()> {
    if is_foreign(hwnd) {
        if let Some(change) = FOREIGN.get() {
            change(hwnd.0 as isize, excluded);
        }
        return Ok(());
    }
    unsafe { SetWindowDisplayAffinity(hwnd, if excluded { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE }) }
}

fn apply(shown: bool) {
    let targets: Vec<HWND> = STATE.with_borrow(|state| {
        state.surfaces.iter().filter(|surface| surface.excluded).map(|surface| surface.hwnd).collect()
    });
    for hwnd in targets {
        let _ = set_excluded(hwnd, !shown);
    }
}

fn show(manual: bool) {
    let window = STATE.with_borrow_mut(|state| {
        if matches!(state.mode, Mode::Shown { manual: true, .. }) && !manual {
            return None;
        }
        state.mode = Mode::Shown { manual, since: Instant::now() };
        state.resume = false;
        Some(state.window)
    });
    let Some(window) = window else { return };
    CLEAN.set(None);
    apply(true);
    unsafe {
        if manual {
            let _ = KillTimer(Some(window), TIMER);
        } else {
            SetTimer(Some(window), TIMER, 100, None);
        }
    }
}

fn conceal() {
    CLEAN.set(None);
    apply(false);
    let window = STATE.with_borrow_mut(|state| {
        state.mode = Mode::Settling(Instant::now() + SETTLE);
        state.window
    });
    unsafe { SetTimer(Some(window), TIMER, 50, None) };
}

fn snipping() -> bool {
    unsafe {
        let front = GetForegroundWindow();
        let mut frame = RECT::default();
        let _ = GetWindowRect(front, &mut frame);
        let covers = (frame.right - frame.left) * 10 >= GetSystemMetrics(SM_CXSCREEN) * 9
            && (frame.bottom - frame.top) * 10 >= GetSystemMetrics(SM_CYSCREEN) * 9;
        covers
            && apps::app_of(front).is_some_and(|app| {
                let app = app.to_lowercase();
                SNIPPERS.iter().any(|name| app.contains(name))
            })
    }
}

unsafe fn shortcut(lparam: LPARAM) -> bool {
    unsafe {
        let mut input = RAWINPUT::default();
        let mut size = size_of::<RAWINPUT>() as u32;
        let read = GetRawInputData(
            HRAWINPUT(lparam.0 as _),
            RID_INPUT,
            Some(&mut input as *mut _ as _),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        );
        if read == u32::MAX || input.header.dwType != RIM_TYPEKEYBOARD.0 {
            return false;
        }
        let key = input.data.keyboard;
        let held = |key: VIRTUAL_KEY| GetAsyncKeyState(key.0 as i32) < 0;
        key.Flags & RI_KEY_BREAK as u16 == 0
            && (key.VKey == VK_SNAPSHOT.0 || (key.VKey == VK_S.0 && held(VK_SHIFT) && (held(VK_LWIN) || held(VK_RWIN))))
    }
}

unsafe extern "system" fn watcher(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_INPUT => {
            if unsafe { shortcut(lparam) } {
                show(false);
            }
        }
        WM_TIMER if wparam.0 == TIMER => {
            match STATE.with_borrow(|state| state.mode) {
                Mode::Shown { manual: false, since } if since.elapsed() > LIMIT || (since.elapsed() > GRACE && !snipping()) => {
                    conceal();
                }
                Mode::Settling(until) if Instant::now() >= until => {
                    STATE.with_borrow_mut(|state| {
                        state.mode = Mode::Live;
                        state.resume = true;
                    });
                    let _ = unsafe { KillTimer(Some(hwnd), TIMER) };
                }
                Mode::Live => {
                    let _ = unsafe { KillTimer(Some(hwnd), TIMER) };
                }
                _ => {}
            }
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

impl CaptureMode {
    pub fn install() -> Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(None)?.into();
            let class = w!("TahoeScreenshotMode");
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(watcher), hInstance: instance, lpszClassName: class, ..Default::default() });
            let window = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                w!(""),
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance),
                None,
            )?;
            STATE.with_borrow_mut(|state| state.window = window);
            let keyboard = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: RIDEV_INPUTSINK, hwndTarget: window };
            let _ = RegisterRawInputDevices(&[keyboard], size_of::<RAWINPUTDEVICE>() as u32);
            Ok(Self { window })
        }
    }
}

impl Drop for CaptureMode {
    fn drop(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.window), TIMER);
            let _ = DestroyWindow(self.window);
        }
        STATE.with_borrow_mut(|state| {
            state.window = HWND::default();
            state.mode = Mode::Live;
            state.resume = false;
        });
    }
}

impl SurfaceGuard {
    pub(crate) fn register(hwnd: HWND) -> Result<Self> {
        let id = STATE.with_borrow_mut(|state| {
            state.next_id += 1;
            state.surfaces.push(Surface { id: state.next_id, hwnd, excluded: false });
            state.next_id
        });
        Ok(Self { id })
    }

    pub(crate) fn exclude_from_backdrop(&self) -> Result<()> {
        let target = STATE.with_borrow_mut(|state| {
            let shown = matches!(state.mode, Mode::Shown { .. });
            state.surfaces.iter_mut().find(|surface| surface.id == self.id).map(|surface| {
                surface.excluded = true;
                (surface.hwnd, shown)
            })
        });
        if let Some((hwnd, shown)) = target {
            set_excluded(hwnd, !shown)?;
        }
        Ok(())
    }
}

impl Drop for SurfaceGuard {
    fn drop(&mut self) {
        let removed = STATE.with_borrow_mut(|state| {
            let index = state.surfaces.iter().position(|surface| surface.id == self.id)?;
            Some(state.surfaces.remove(index))
        });
        // Another process's window stays (our own surfaces go away with their guard): it is given back to capture.
        if let Some(surface) = removed
            && surface.excluded
            && is_foreign(surface.hwnd)
        {
            let _ = set_excluded(surface.hwnd, false);
        }
    }
}

thread_local! {
    /// While screenshot mode is on and the capture has no frame at all: since when the surfaces are hidden from
    /// the capture again, to take one clean frame of the desktop without them.
    static CLEAN: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// How long the surfaces stay hidden from the capture before a frame counts as clean (the affinity change has to
/// reach the compositor first: about three display frames).
const CLEAN_SETTLE: Duration = Duration::from_millis(50);
/// In Recording Mode the glass is brought up to date this often at most while the desktop changes: each time the
/// surfaces are hidden from capture for about `CLEAN_SETTLE` (a recording may lose Macify for that moment).
const CLEAN_EVERY: Duration = Duration::from_millis(500);
/// A hide that found no frame to take is undone after this, so Macify never stays hidden from a recording.
const CLEAN_GIVE_UP: Duration = Duration::from_millis(300);

thread_local! {
    static LAST_CLEAN: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// Recording Mode is on and the glass is due for a fresh clean frame (the caller saw the desktop change).
pub fn refresh_due() -> bool {
    STATE.with_borrow(|state| matches!(state.mode, Mode::Shown { manual: true, .. }))
        && LAST_CLEAN.get().is_none_or(|last| last.elapsed() >= CLEAN_EVERY)
}

/// Called every tick: a hide that is taking too long (no frame came) is undone.
pub fn settle_clean() {
    if CLEAN.get().is_some_and(|since| since.elapsed() >= CLEAN_GIVE_UP) {
        CLEAN.set(None);
        LAST_CLEAN.set(Some(Instant::now()));
        if STATE.with_borrow(|state| matches!(state.mode, Mode::Shown { .. })) {
            apply(true);
        }
    }
}

/// The capture has no frame while screenshot mode is on: hide the surfaces from it for a moment. Returns whether a
/// frame arriving now is clean (taken after they were hidden long enough).
pub fn clean_frame_ready() -> bool {
    match CLEAN.get() {
        Some(since) => since.elapsed() >= CLEAN_SETTLE,
        None => {
            if STATE.with_borrow(|state| matches!(state.mode, Mode::Shown { .. })) {
                apply(false);
                CLEAN.set(Some(Instant::now()));
                false
            } else {
                // settling back to live: a fresh capture starts once that is over
                false
            }
        }
    }
}

/// The clean frame was taken: show the surfaces to screenshots again.
pub fn clean_frame_taken() {
    LAST_CLEAN.set(Some(Instant::now()));
    if CLEAN.take().is_some() && STATE.with_borrow(|state| matches!(state.mode, Mode::Shown { .. })) {
        apply(true);
    }
}

pub fn is_active() -> bool {
    STATE.with_borrow(|state| state.mode != Mode::Live || state.resume)
}

pub fn manual_active() -> bool {
    STATE.with_borrow(|state| matches!(state.mode, Mode::Shown { manual: true, .. }))
}

pub fn take_resume_request() -> bool {
    STATE.with_borrow_mut(|state| std::mem::take(&mut state.resume))
}

pub fn cancel_for_rebuild() {
    if STATE.with_borrow(|state| matches!(state.mode, Mode::Shown { .. })) {
        conceal();
    }
}

/// The file whose presence means: screenshot mode was on when Macify last ran (it comes back by itself).
fn remembered() -> std::path::PathBuf {
    macify_core::paths::state_dir().join("capture-mode")
}

pub fn was_on() -> bool {
    remembered().exists()
}

/// Drop the remembered state of an earlier run (the mode is not restored at launch any more).
pub fn forget() -> std::io::Result<()> {
    if was_on() { std::fs::remove_file(remembered()) } else { Ok(()) }
}

pub fn toggle_manual() -> bool {
    if manual_active() {
        conceal();
        let _ = std::fs::remove_file(remembered());
        false
    } else {
        show(true);
        let _ = std::fs::write(remembered(), b"on");
        true
    }
}
