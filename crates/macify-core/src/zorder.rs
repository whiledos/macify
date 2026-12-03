//! One order for Macify's always-on-top windows (PLAN-FIX.md section 1).
//!
//! Every such window names its [`Layer`] in a window property, which any process can read. The shell runs [`keep`]:
//! when windows appear or change places, it puts the layers back in order. It moves only Macify's own windows, and
//! only the ones that are out of order, so another program's topmost window keeps its place where it can.
//!
//! Nothing here reads window titles or asks a window anything that waits for its thread, except moving it, and a
//! window whose thread does not answer is left alone.

use std::{
    cell::Cell,
    ffi::c_void,
    fmt::Write as _,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, RECT},
        Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        UI::{
            Accessibility::{HWINEVENTHOOK, SetWinEventHook},
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, PCWSTR, w},
};

use crate::{diagnostics, log};

/// The layers, bottom to top. A window of a higher layer is never left under one of a lower layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layer {
    /// The menu bar and the Dock.
    Strip = 1,
    Island,
    /// Menus, Control Center and the panels opened from the bar.
    Menu,
    Spotlight,
    /// Notification banners and the volume indicator.
    Notice,
    /// Alerts that wait for an answer.
    Alert,
    /// The App Switcher, the window picker and Mission Control: they take over the screen while they are up.
    Switcher,
}

impl Layer {
    const ALL: [Layer; 7] = [Self::Strip, Self::Island, Self::Menu, Self::Spotlight, Self::Notice, Self::Alert, Self::Switcher];
}

/// The layer of a window; [`UNORDERED`] for Macify's windows that place themselves.
const LAYER: PCWSTR = w!("MacifyLayer");
/// For the glass under a panel: the window it lies under.
const UNDER: PCWSTR = w!("MacifyUnder");
const UNORDERED: usize = 100;

fn set(hwnd: HWND, name: PCWSTR, value: usize) {
    if let Err(error) = unsafe { SetPropW(hwnd, name, Some(HANDLE(value as *mut c_void))) } {
        log::warn(format!("could not mark a window's layer: {error}"));
    }
}

fn get(hwnd: HWND, name: PCWSTR) -> usize {
    unsafe { GetPropW(hwnd, name) }.0 as usize
}

/// Say which layer a topmost window belongs to.
pub fn set_layer(hwnd: HWND, layer: Layer) {
    set(hwnd, LAYER, layer as usize);
}

/// A window of Macify's that places itself (the Dock's effects, the tile preview): never moved from here, and not
/// mistaken for another program's window.
pub fn set_unordered(hwnd: HWND) {
    set(hwnd, LAYER, UNORDERED);
}

/// The window lies directly under `target` and follows it (the glass of a panel).
pub fn set_under(hwnd: HWND, target: HWND) {
    set(hwnd, UNDER, target.0 as usize);
}

pub fn layer(hwnd: HWND) -> Option<Layer> {
    let value = get(hwnd, LAYER);
    Layer::ALL.into_iter().find(|&layer| layer as usize == value)
}

/// Whether a window is Macify's: marked, or of this process.
fn ours(hwnd: HWND) -> bool {
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process)) };
    process == std::process::id() || get(hwnd, LAYER) != 0 || get(hwnd, UNDER) != 0
}

fn visible(hwnd: HWND) -> bool {
    unsafe { IsWindowVisible(hwnd) }.as_bool()
}

/// Visible to the system but not to the user (another virtual desktop, a suspended app).
fn cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    let read = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size_of::<u32>() as u32) };
    read.is_ok() && cloaked != 0
}

fn topmost(hwnd: HWND) -> bool {
    unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 }
}

fn rect(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd, &mut rect) };
    rect
}

fn intersects(a: RECT, b: RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

fn above(hwnd: HWND) -> Option<HWND> {
    unsafe { GetWindow(hwnd, GW_HWNDPREV) }.ok().filter(|window| !window.0.is_null())
}

/// Whether another program's window lies over this one. Raising a window only then keeps Macify's own order quiet.
pub fn covered(hwnd: HWND) -> bool {
    let own = rect(hwnd);
    let mut next = above(hwnd);
    // the bound ends a walk through an order that changes under it
    for _ in 0..4096 {
        let Some(window) = next else { break };
        if visible(window) && !ours(window) && !cloaked(window) && intersects(own, rect(window)) {
            return true;
        }
        next = above(window);
    }
    false
}

/// Every top-level window, top to bottom.
fn all_windows() -> Vec<HWND> {
    unsafe extern "system" fn add(hwnd: HWND, list: LPARAM) -> BOOL {
        unsafe { (*(list.0 as *mut Vec<HWND>)).push(hwnd) };
        true.into()
    }
    let mut list: Vec<HWND> = Vec::with_capacity(512);
    let _ = unsafe { EnumWindows(Some(add), LPARAM((&raw mut list) as isize)) };
    list
}

/// The moves that put `windows` (top to bottom, with their layers) in order, to be made one after another:
/// `(window, other)` puts `window` directly above `other`. Windows of one layer keep their order among themselves.
fn moves<T: Copy + PartialEq>(windows: &[(T, Layer)]) -> Vec<(T, T)> {
    let mut stack = windows.to_vec();
    let mut made = Vec::new();
    // the lowest layer first: each one then only has to rise above what is below it
    for layer in Layer::ALL {
        let members: Vec<T> = stack.iter().filter(|(_, at)| *at == layer).map(|(window, _)| *window).collect();
        for window in members {
            let Some(lower) = stack.iter().position(|(_, at)| *at < layer) else { continue };
            let Some(from) = stack.iter().position(|(other, _)| *other == window) else { continue };
            if from < lower {
                continue;
            }
            made.push((window, stack[lower].0));
            let item = stack.remove(from);
            stack.insert(lower, item);
        }
    }
    made
}

/// Put the visible layered windows in order. Returns how many were moved.
pub fn restack() -> usize {
    let windows: Vec<(HWND, Layer)> = all_windows().into_iter().filter(|&hwnd| visible(hwnd)).filter_map(|hwnd| Some((hwnd, layer(hwnd)?))).collect();
    let mut moved = 0;
    for (window, other) in moves(&windows) {
        if unsafe { IsHungAppWindow(window) }.as_bool() {
            continue;
        }
        // directly above `other` is directly below whatever is above it now; a window that is not topmost must not
        // be that anchor, or the moved window would lose its place among the topmost ones
        let after = above(other).filter(|&anchor| anchor != window && topmost(anchor)).unwrap_or(HWND_TOPMOST);
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        // a window of a program with higher rights cannot be used as an anchor: take the top then
        let done = unsafe { SetWindowPos(window, Some(after), 0, 0, 0, 0, flags).or_else(|_| SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, flags)) };
        if done.is_ok() {
            moved += 1;
        }
    }
    moved
}

/// Waits this long after a change, so a burst of them is answered once.
const SETTLE: u32 = 30;
/// More rounds with moves than this in a second means something keeps undoing them: rest until the next second.
const ROUNDS_A_SECOND: u32 = 20;

thread_local! {
    static TIMER: Cell<usize> = const { Cell::new(0) };
}

fn schedule() {
    TIMER.with(|timer| {
        if timer.get() == 0 {
            timer.set(unsafe { SetTimer(None, 0, SETTLE, None) });
        }
    });
}

unsafe extern "system" fn changed(_: HWINEVENTHOOK, event: u32, hwnd: HWND, object: i32, _: i32, _: u32, _: u32) {
    let ours_moved = match event {
        EVENT_SYSTEM_FOREGROUND => true,
        EVENT_OBJECT_SHOW => object == OBJID_WINDOW.0 && get(hwnd, LAYER) != 0,
        // top-level windows changing places is reported on the desktop
        EVENT_OBJECT_REORDER => hwnd == unsafe { GetDesktopWindow() } || get(hwnd, LAYER) != 0,
        _ => false,
    };
    if ours_moved {
        schedule();
    }
}

/// Keep the order for as long as the process runs, on a thread of its own: moving another thread's window waits for
/// that thread, which a thread that draws frames must not do.
pub fn keep() -> std::io::Result<()> {
    std::thread::Builder::new().name("macify-zorder".into()).spawn(|| unsafe {
        let hooks = [
            SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(changed), 0, 0, WINEVENT_OUTOFCONTEXT),
            SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_REORDER, None, Some(changed), 0, 0, WINEVENT_OUTOFCONTEXT),
        ];
        if hooks.iter().any(|hook| hook.is_invalid()) {
            log::warn("could not watch the windows; their order is not kept");
        }
        schedule();
        let (mut second, mut rounds) = (Instant::now(), 0);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            if message.message != WM_TIMER || !message.hwnd.0.is_null() {
                DispatchMessageW(&message);
                continue;
            }
            let _ = KillTimer(None, message.wParam.0);
            TIMER.set(0);
            if second.elapsed() >= Duration::from_secs(1) {
                (second, rounds) = (Instant::now(), 0);
            }
            if rounds >= ROUNDS_A_SECOND {
                // look again when this second is over
                TIMER.set(SetTimer(None, 0, 1000, None));
                continue;
            }
            if restack() > 0 {
                rounds += 1;
                if rounds == ROUNDS_A_SECOND {
                    log::warn("the window order keeps changing; resting for a second");
                }
            }
        }
    })?;
    Ok(())
}

fn class(hwnd: HWND) -> String {
    let mut name = [0u16; 128];
    let length = unsafe { GetClassNameW(hwnd, &mut name) };
    String::from_utf16_lossy(&name[..length.max(0) as usize])
}

/// The window order as it is now, for a bug report: every window of Macify's and every visible topmost window of
/// other programs, top to bottom. Program names, window classes and places only, never titles.
pub fn report() -> String {
    let processes = diagnostics::processes();
    let mut text = String::from("z\tprogram\tpid\tclass\tlayer\tflags\tleft,top,width,height\tdpi\thwnd\towner\tunder\n");
    for (z, hwnd) in all_windows().into_iter().enumerate() {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        let program = processes.iter().find(|process| process.pid == pid).map_or("?", |process| process.name.as_str());
        let (shown, top, hidden) = (visible(hwnd), topmost(hwnd), cloaked(hwnd));
        if !diagnostics::is_macify(program) && !(shown && top && !hidden) {
            continue;
        }
        let flags: Vec<&str> = [(shown, "visible"), (top, "topmost"), (hidden, "cloaked")].into_iter().filter_map(|(on, name)| on.then_some(name)).collect();
        let at = rect(hwnd);
        let layer = match layer(hwnd) {
            Some(layer) => format!("{layer:?}"),
            None if get(hwnd, LAYER) == UNORDERED => "unordered".into(),
            None => "-".into(),
        };
        let owner = unsafe { GetWindow(hwnd, GW_OWNER) }.map_or(0, |owner| owner.0 as usize);
        let _ = writeln!(
            text,
            "{z}\t{program}\t{pid}\t{}\t{layer}\t{}\t{},{},{},{}\t{}\t{:#x}\t{owner:#x}\t{:#x}",
            class(hwnd),
            flags.join(","),
            at.left,
            at.top,
            at.right - at.left,
            at.bottom - at.top,
            unsafe { GetDpiForWindow(hwnd) },
            hwnd.0 as usize,
            get(hwnd, UNDER),
        );
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn applied(windows: &[(u32, Layer)]) -> Vec<(u32, Layer)> {
        let mut stack = windows.to_vec();
        for (window, other) in moves(windows) {
            let item = stack.remove(stack.iter().position(|(id, _)| *id == window).unwrap());
            let at = stack.iter().position(|(id, _)| *id == other).unwrap();
            stack.insert(at, item);
        }
        stack
    }

    #[test]
    fn windows_in_order_are_not_moved() {
        assert!(moves(&[(1, Layer::Switcher), (2, Layer::Menu), (3, Layer::Menu), (4, Layer::Strip)]).is_empty());
        assert!(moves::<u32>(&[]).is_empty());
    }

    #[test]
    fn only_the_window_that_is_too_low_rises() {
        // the island raised itself over an open menu
        let windows = [(1, Layer::Island), (2, Layer::Menu), (3, Layer::Strip)];
        assert_eq!(moves(&windows), [(2, 1)]);
    }

    #[test]
    fn every_order_ends_sorted_and_keeps_the_order_within_a_layer() {
        let set = [(0, Layer::Strip), (1, Layer::Strip), (2, Layer::Island), (3, Layer::Menu), (4, Layer::Menu), (5, Layer::Switcher)];
        let mut order: Vec<usize> = (0..set.len()).collect();
        // Heap's algorithm: all 720 orders
        let mut counters = vec![0; order.len()];
        let mut at = 1;
        let check = |order: &[usize]| {
            let windows: Vec<(u32, Layer)> = order.iter().map(|&i| set[i]).collect();
            let mut wanted = windows.clone();
            wanted.sort_by_key(|(_, layer)| std::cmp::Reverse(*layer));
            assert_eq!(applied(&windows), wanted, "from {windows:?}");
        };
        check(&order);
        while at < order.len() {
            if counters[at] < at {
                order.swap(if at % 2 == 0 { 0 } else { counters[at] }, at);
                check(&order);
                counters[at] += 1;
                at = 1;
            } else {
                counters[at] = 0;
                at += 1;
            }
        }
    }

    /// A window far off every screen: real to the window manager, never seen.
    struct Off(HWND);

    impl Off {
        fn new(layer: Layer) -> Self {
            unsafe {
                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                    w!("STATIC"),
                    w!(""),
                    WS_POPUP,
                    -30000,
                    -30000,
                    10,
                    10,
                    None,
                    None,
                    None,
                    None,
                )
                .unwrap();
                set_layer(hwnd, layer);
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                Off(hwnd)
            }
        }

        fn to_top(&self) {
            unsafe { SetWindowPos(self.0, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE).unwrap() };
        }
    }

    impl Drop for Off {
        fn drop(&mut self) {
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }

    fn is_above(upper: &Off, lower: &Off) -> bool {
        let list = all_windows();
        let at = |window: &Off| list.iter().position(|&hwnd| hwnd == window.0).unwrap();
        at(upper) < at(lower)
    }

    fn pump_until(done: impl Fn() -> bool) -> bool {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(5) {
            unsafe {
                let mut message = MSG::default();
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
            }
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    // One test, because both halves share the desktop's one window order.
    #[test]
    fn real_windows_are_put_in_order_at_once_and_kept_there() {
        let notice = Off::new(Layer::Notice);
        let strip = Off::new(Layer::Strip);
        strip.to_top();
        assert!(is_above(&strip, &notice));
        assert!(restack() > 0);
        assert!(is_above(&notice, &strip));
        assert_eq!(restack(), 0, "nothing left to move");
        assert_eq!(layer(notice.0), Some(Layer::Notice));

        keep().unwrap();
        // let the thread set its hooks
        std::thread::sleep(Duration::from_millis(200));
        strip.to_top();
        assert!(pump_until(|| is_above(&notice, &strip)), "the keeper did not answer a window that rose out of its layer");
    }
}
