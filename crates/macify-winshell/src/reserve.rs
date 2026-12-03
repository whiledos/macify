//! The menu bar and the dock each keep a strip of the primary screen for themselves (an appbar), so that
//! maximized windows stop at them instead of sliding underneath.
//!
//! The shell can lose these reservations: Explorer restarts, a game or another program resets the work area,
//! a run that was ended by force is rolled back a moment after the next one has started. And everything that
//! talks to the shell (`SHAppBarMessage`, `SystemParametersInfo(SPI_SETWORKAREA)` with its broadcast to every
//! window) can block for seconds while Explorer or one window is busy: one log had frames of 14 s. So none of
//! it runs on the frame loop. [`reserve_later`], [`release_later`] and [`check_work_area`] only record what is
//! wanted and wake the thread of this module, which does the talking, one slow call at a time.

use std::{
    sync::{
        Condvar, Mutex, MutexGuard, Once, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HWND, RECT},
    UI::{
        Shell::{ABE_BOTTOM, ABE_TOP, ABM_NEW, ABM_REMOVE, ABM_SETPOS, APPBARDATA, SHAppBarMessage},
        WindowsAndMessaging::{
            GetSystemMetrics, IsWindow, SM_CXSCREEN, SM_CYSCREEN, SPI_GETWORKAREA, SPI_SETWORKAREA, SPIF_SENDCHANGE,
            SystemParametersInfoW,
        },
    },
};

/// How long the shell is given to fix the work area itself before it is set by hand.
const SETTLE: Duration = Duration::from_millis(80);
/// Least time between two repairs; doubled (up to 6.4 s) while repairs keep coming, which means that
/// something else keeps taking the strips back. Explorer does that for a while after the taskbar was given back
/// and taken again (Macify restarted by its setup): every repair then resized the maximized windows once more, and
/// they flickered for as long as the two kept at it. Backing off lets Explorer settle first.
const MIN_GAP: Duration = Duration::from_millis(400);
/// How long the work area has to stay put before windows are fitted to it again (see `settled`).
const STEADY: Duration = Duration::from_millis(1500);
/// How long the shell is given to take in a strip it was just told about: it changes the work area after the call
/// has returned. Looked at right away, every repair set the work area by hand as well, and with Explorer's hidden
/// taskbar that ended in a loop: Explorer dropped the strips again, every few seconds, for as long as Macify ran.
const APPLY: Duration = Duration::from_millis(400);

/// When the last repair was made.
static LAST_REPAIR: Mutex<Option<Instant>> = Mutex::new(None);

/// The gap before repair number `streak + 1` of a run of repairs.
fn backoff(streak: u32) -> Duration {
    MIN_GAP * (1 << streak.min(4))
}

/// Whether the strips are in place and have stayed so for a moment (no repair lately): only then are windows
/// fitted to the work area, so they are not resized again with every round of a quarrel with the shell.
pub fn settled() -> bool {
    in_place() && LAST_REPAIR.lock().unwrap_or_else(PoisonError::into_inner).is_none_or(|when| when.elapsed() >= STEADY)
}

/// One strip of the primary screen that an appbar window keeps for itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Strip {
    hwnd: isize,
    edge: u32,
    thickness: i32,
    message: u32,
}

struct State {
    /// What must be reserved.
    strips: Vec<Strip>,
    /// The shell has to be told about the strips again (new or changed).
    resend: bool,
    /// Windows to take out of the shell's list.
    removed: Vec<isize>,
    /// The work area lost a strip: put it back.
    repair: bool,
    stop: bool,
}

static STATE: Mutex<State> = Mutex::new(State { strips: Vec::new(), resend: false, removed: Vec::new(), repair: false, stop: false });
static WAKE: Condvar = Condvar::new();
/// Set while the dock and bar are hidden for a fullscreen program: it owns the screen then.
static PAUSED: AtomicBool = AtomicBool::new(false);
/// This process registered appbars (and wrote them to the rollback journal).
static RECORDED: AtomicBool = AtomicBool::new(false);
static START: Once = Once::new();
static THREAD: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn screen() -> (i32, i32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

/// The work area of the primary monitor: where maximized windows go.
pub fn work_area() -> RECT {
    let mut area = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut area as *mut _ as _), Default::default());
    }
    area
}

/// The work area the strips leave: the screen less the top strip and the bottom strip.
fn wanted(strips: &[Strip], screen: (i32, i32)) -> RECT {
    let taken = |edge: u32| strips.iter().filter(|strip| strip.edge == edge).map(|strip| strip.thickness).max().unwrap_or(0);
    RECT { left: 0, top: taken(ABE_TOP), right: screen.0, bottom: screen.1 - taken(ABE_BOTTOM) }
}

/// Windows can reach into a strip when the work area starts above, or ends below, what is wanted.
/// (A work area that is smaller than wanted is left alone: windows still keep clear.)
fn lost(have: RECT, want: RECT) -> bool {
    have.top < want.top - 1 || have.bottom > want.bottom + 1
}

fn appbar(hwnd: isize) -> APPBARDATA {
    APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: HWND(hwnd as _), ..Default::default() }
}

/// Register (or move) one strip with the shell. Slow when the shell is busy: never on the frame loop.
fn register(strip: &Strip) {
    let (width, height) = screen();
    let top = if strip.edge == ABE_BOTTOM { height - strip.thickness } else { 0 };
    let mut data = APPBARDATA {
        uCallbackMessage: strip.message,
        uEdge: strip.edge,
        rc: RECT { left: 0, top, right: width, bottom: top + strip.thickness },
        ..appbar(strip.hwnd)
    };
    unsafe {
        SHAppBarMessage(ABM_NEW, &mut data);
        SHAppBarMessage(ABM_SETPOS, &mut data);
    }
}

fn unregister(hwnd: isize) {
    let mut data = appbar(hwnd);
    unsafe { SHAppBarMessage(ABM_REMOVE, &mut data) };
}

/// Make the strip part of what is wanted (replacing an earlier one of the same window).
fn note(strip: Strip) {
    let mut state = state();
    match state.strips.iter_mut().find(|known| known.hwnd == strip.hwnd) {
        Some(known) => *known = strip,
        None => {
            state.strips.push(strip);
            // in the journal, so a run that is killed does not leave it registered with Explorer
            macify_core::rollback::record_appbar(strip.hwnd);
            RECORDED.store(true, Ordering::Relaxed);
        }
    }
    state.removed.retain(|&hwnd| hwnd != strip.hwnd);
}

fn forget(hwnd: isize) -> bool {
    let mut state = state();
    let known = state.strips.len();
    state.strips.retain(|strip| strip.hwnd != hwnd);
    state.strips.len() != known
}

fn start() {
    START.call_once(|| match thread::Builder::new().name("macify-reserve".into()).spawn(work) {
        Ok(handle) => *THREAD.lock().unwrap_or_else(PoisonError::into_inner) = Some(handle),
        Err(error) => macify_core::log::error(format!("could not start the thread that keeps the work area: {error}")),
    });
}

/// Keep a strip of the screen for `hwnd`, telling the shell now, on this thread. For start-up, when the
/// window has to hold its strip before it is shown.
pub fn reserve(hwnd: HWND, edge: u32, thickness: i32, message: u32) {
    let strip = Strip { hwnd: hwnd.0 as isize, edge, thickness, message };
    note(strip);
    register(&strip);
    start();
}

/// The same, for a strip that changes while the shell runs (the dock's size, auto-hide): the worker tells the
/// shell, and several changes in a row (a slider) collapse into the last one.
pub fn reserve_later(hwnd: HWND, edge: u32, thickness: i32, message: u32) {
    note(Strip { hwnd: hwnd.0 as isize, edge, thickness, message });
    state().resend = true;
    start();
    WAKE.notify_one();
}

/// Give the strip back now, on this thread (the window is about to be destroyed).
pub fn release(hwnd: HWND) {
    forget(hwnd.0 as isize);
    unregister(hwnd.0 as isize);
}

/// Give the strip back through the worker (the window stays, e.g. a dock that hides itself).
pub fn release_later(hwnd: HWND) {
    let hwnd = hwnd.0 as isize;
    if forget(hwnd) {
        state().removed.push(hwnd);
        start();
        WAKE.notify_one();
    }
}

/// How much of the screen's top edge the menu bar keeps (0 when nothing is registered).
pub fn taken_top() -> i32 {
    wanted(&state().strips, screen()).top
}

/// Whether the work area keeps both strips clear right now (true while nothing is registered). Windows fitted to
/// the work area only then end at the bar and the dock.
pub fn in_place() -> bool {
    !lost(work_area(), wanted(&state().strips, screen()))
}

/// Stop keeping the strips while a fullscreen program owns the screen, and keep them again afterwards.
pub fn pause(paused: bool) {
    PAUSED.store(paused, Ordering::Relaxed);
}

/// Look at the work area, which costs one cheap call and does not ask the shell; if windows could reach under the
/// bar or the dock, the worker puts the strips back. Called a couple of times a second and whenever the work
/// area changes.
pub fn check_work_area() {
    if PAUSED.load(Ordering::Relaxed) {
        return;
    }
    let mut state = state();
    if state.stop || state.strips.is_empty() || state.repair {
        return;
    }
    if lost(work_area(), wanted(&state.strips, screen())) {
        state.repair = true;
        drop(state);
        start();
        WAKE.notify_one();
    }
}

/// End the worker (the shell is being given back) and wait a moment for a call it may be in.
pub fn stop(wait: Duration) {
    state().stop = true;
    WAKE.notify_all();
    let handle = THREAD.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(handle) = handle {
        let deadline = Instant::now() + wait;
        while !handle.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        if handle.is_finished() {
            let _ = handle.join();
        }
    }
    // whatever is still registered (a panic skips the windows' own clean-up) goes out of Explorer's list
    let left = std::mem::take(&mut state().strips);
    for strip in left {
        unregister(strip.hwnd);
    }
    // only this run's own entry (`macify --restore` must not drop a dead run's before applying it)
    if RECORDED.load(Ordering::Relaxed) {
        macify_core::rollback::forget_appbars();
    }
}

/// Sleep, unless told to stop meanwhile. False when it is time to stop.
fn nap(duration: Duration) -> bool {
    let deadline = Instant::now() + duration;
    let mut state = state();
    while !state.stop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        state = WAKE.wait_timeout(state, left).unwrap_or_else(PoisonError::into_inner).0;
    }
    false
}

fn stopped() -> bool {
    state().stop
}

/// Wait until the work area keeps what `want` asks clear. False when it did not within [`APPLY`].
fn applied(want: RECT) -> bool {
    let deadline = Instant::now() + APPLY;
    loop {
        if !lost(work_area(), want) {
            return true;
        }
        if Instant::now() >= deadline || !nap(Duration::from_millis(20)) {
            return false;
        }
    }
}

fn work() {
    let mut last: Option<Instant> = None;
    let mut streak = 0u32;
    loop {
        let (strips, removed, resend, repair) = {
            let mut state = state();
            while !state.stop && !state.resend && state.removed.is_empty() && !state.repair {
                state = WAKE.wait(state).unwrap_or_else(PoisonError::into_inner);
            }
            if state.stop {
                return;
            }
            (state.strips.clone(), std::mem::take(&mut state.removed), std::mem::take(&mut state.resend), std::mem::take(&mut state.repair))
        };
        for hwnd in removed {
            unregister(hwnd);
        }
        if resend {
            for strip in strips.iter().filter(|strip| unsafe { IsWindow(Some(HWND(strip.hwnd as _))) }.as_bool()) {
                register(strip);
            }
        }
        if !repair {
            continue;
        }
        // Explorer often corrects the work area by itself a moment after changing it.
        if !nap(SETTLE) || PAUSED.load(Ordering::Relaxed) {
            continue;
        }
        let strips = state().strips.clone();
        let want = wanted(&strips, screen());
        if !lost(work_area(), want) {
            continue;
        }
        if let Some(before) = last {
            streak = if before.elapsed() < Duration::from_secs(60) { streak + 1 } else { 0 };
            if !nap(backoff(streak).saturating_sub(before.elapsed())) || PAUSED.load(Ordering::Relaxed) {
                continue;
            }
            // the shell may have settled by itself meanwhile
            if !lost(work_area(), want) {
                continue;
            }
        }
        last = Some(Instant::now());
        *LAST_REPAIR.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
        let have = work_area();
        macify_core::log::warn(format!(
            "the work area ({}..{}) lost the menu bar or the dock; putting it back ({}..{})",
            have.top, have.bottom, want.top, want.bottom
        ));
        // First through the shell, which then keeps the strips itself; by hand if it does not. One strip at a time,
        // each taken in before the next is sent.
        let mut told = Vec::new();
        for strip in strips.iter().filter(|strip| unsafe { IsWindow(Some(HWND(strip.hwnd as _))) }.as_bool()) {
            register(strip);
            told.push(*strip);
            applied(wanted(&told, screen()));
            if stopped() {
                return;
            }
        }
        if !applied(want) && !stopped() {
            // in the log, so a report shows whether the shell takes the strips or not
            macify_core::log::warn("the shell did not take the strips; setting the work area by hand");
            let mut area = want;
            unsafe {
                let _ = SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&mut area as *mut _ as _), SPIF_SENDCHANGE);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip(edge: u32, thickness: i32) -> Strip {
        Strip { hwnd: 1, edge, thickness, message: 0 }
    }

    #[test]
    fn repeated_repairs_wait_longer_and_longer() {
        assert_eq!(backoff(0), Duration::from_millis(400));
        assert_eq!(backoff(2), Duration::from_millis(1600));
        assert_eq!(backoff(4), Duration::from_millis(6400));
        assert_eq!(backoff(40), Duration::from_millis(6400), "capped");
    }

    #[test]
    fn the_work_area_is_the_screen_less_both_strips() {
        let strips = [strip(ABE_TOP, 28), strip(ABE_BOTTOM, 90)];
        let area = wanted(&strips, (3440, 1440));
        assert_eq!((area.left, area.top, area.right, area.bottom), (0, 28, 3440, 1350));
    }

    #[test]
    fn without_strips_the_whole_screen_is_wanted() {
        let area = wanted(&[], (1920, 1080));
        assert_eq!((area.top, area.bottom), (0, 1080));
        assert!(!lost(area, area));
    }

    #[test]
    fn two_strips_of_one_edge_take_the_thicker() {
        let strips = [strip(ABE_BOTTOM, 40), Strip { hwnd: 2, ..strip(ABE_BOTTOM, 90) }];
        assert_eq!(wanted(&strips, (800, 600)).bottom, 510);
    }

    #[test]
    fn a_strip_is_lost_when_windows_can_reach_it() {
        let want = RECT { left: 0, top: 28, right: 1920, bottom: 990 };
        assert!(!lost(want, want));
        assert!(lost(RECT { top: 0, ..want }, want), "windows reach under the bar");
        assert!(lost(RECT { bottom: 1080, ..want }, want), "windows reach under the dock");
        assert!(!lost(RECT { top: 27, bottom: 991, ..want }, want), "a pixel of rounding is no loss");
        assert!(!lost(RECT { top: 70, bottom: 900, ..want }, want), "a smaller area still keeps windows clear");
    }
}
