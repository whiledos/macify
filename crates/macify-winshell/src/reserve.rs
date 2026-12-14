//! Each menu bar and the single Dock reserve a strip on their own monitor (an appbar), so that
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
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromRect},
    UI::{
        Shell::{ABE_BOTTOM, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA, SHAppBarMessage},
        WindowsAndMessaging::{IsWindow, SPI_SETWORKAREA, SPIF_SENDCHANGE, SystemParametersInfoW},
    },
};

/// How long the shell is given to fix the work area itself before it is set by hand.
const SETTLE: Duration = Duration::from_millis(80);
/// Least time between two repairs; doubled (up to 6.4 s) while repairs keep coming, which means that
/// something else keeps taking the strips back. Explorer does that for a while after the taskbar was given back
/// and taken again (Macify restarted by its setup): every repair then resized the maximized windows once more, and
/// they flickered for as long as the two kept at it. Backing off lets Explorer settle first.
const MIN_GAP: Duration = Duration::from_millis(400);
/// How long the work area has to stay put before windows are fitted to it again (see `settled_on`).
const STEADY: Duration = Duration::from_millis(1500);
/// How long the shell is given to take in a strip it was just told about: it changes the work area after the call
/// has returned. Looked at right away, every repair set the work area by hand as well, and with Explorer's hidden
/// taskbar that ended in a loop: Explorer dropped the strips again, every few seconds, for as long as Macify ran.
const APPLY: Duration = Duration::from_millis(400);

/// The gap before repair number `streak + 1` of a run of repairs.
fn backoff(streak: u32) -> Duration {
    MIN_GAP * (1 << streak.min(4))
}

/// Bounds and thickness are in physical desktop pixels, including negative monitor origins.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Strip {
    hwnd: isize,
    edge: u32,
    thickness: i32,
    message: u32,
    screen: RECT,
}

impl Strip {
    fn bounds(&self, available: RECT) -> RECT {
        if self.edge == ABE_BOTTOM {
            RECT { top: available.bottom - self.thickness, ..available }
        } else {
            RECT { bottom: available.top + self.thickness, ..available }
        }
    }
}

/// A fullscreen app or a stubborn Explorer on one display must not block repairs on another.
#[derive(Default)]
struct MonitorState {
    screen: RECT,
    paused: bool,
    last_repair: Option<Instant>,
    streak: u32,
}

impl MonitorState {
    fn due(&self) -> bool {
        !self.paused && self.last_repair.is_none_or(|when| when.elapsed() >= backoff(self.streak))
    }
}

#[derive(Default)]
struct State {
    /// What must be reserved.
    strips: Vec<Strip>,
    /// The shell has to be told about the strips again (new or changed).
    resend: Vec<isize>,
    monitors: Vec<MonitorState>,
    /// Before/after pairs only for monitors that needed a manual SPI_SETWORKAREA fallback.
    overrides: Vec<Override>,
    /// Windows to take out of the shell's list.
    removed: Vec<isize>,
    /// The work area lost a strip: put it back.
    repair: bool,
    stop: bool,
}

static STATE: Mutex<State> = Mutex::new(State {
    strips: Vec::new(), resend: Vec::new(), monitors: Vec::new(), overrides: Vec::new(),
    removed: Vec::new(), repair: false, stop: false,
});
static WAKE: Condvar = Condvar::new();
/// This process registered appbars (and wrote them to the rollback journal).
static RECORDED: AtomicBool = AtomicBool::new(false);
static START: Once = Once::new();
static THREAD: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Reject stale bounds after unplugging, rotating or rearranging screens. Falling back to the
/// nearest monitor would apply a queued repair to a different display.
pub fn work_area_on(screen: RECT) -> Option<RECT> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let monitor = unsafe { MonitorFromRect(&screen, MONITOR_DEFAULTTONULL) };
    let found = unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool();
    (found && info.rcMonitor == screen).then_some(info.rcWork)
}

fn wanted(strips: &[Strip], screen: RECT) -> RECT {
    let taken = |edge| strips.iter().filter(|s| s.screen == screen && s.edge == edge).map(|s| s.thickness).max().unwrap_or(0);
    RECT { top: screen.top + taken(ABE_TOP), bottom: screen.bottom - taken(ABE_BOTTOM), ..screen }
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
    if work_area_on(strip.screen).is_none() || !unsafe { IsWindow(Some(HWND(strip.hwnd as _))) }.as_bool() {
        return;
    }
    let mut data = APPBARDATA {
        uCallbackMessage: strip.message,
        uEdge: strip.edge,
        rc: strip.bounds(strip.screen),
        ..appbar(strip.hwnd)
    };
    crate::tray::with_explorer(|| unsafe {
        SHAppBarMessage(ABM_NEW, &mut data);
        SHAppBarMessage(ABM_QUERYPOS, &mut data);
        data.rc = strip.bounds(data.rc);
        SHAppBarMessage(ABM_SETPOS, &mut data);
    });
    // An in-flight worker call can finish after release() on the compositor.
    if !state().strips.iter().any(|s| s.hwnd == strip.hwnd) {
        unregister(strip.hwnd);
    }
}

fn unregister(hwnd: isize) {
    let mut data = appbar(hwnd);
    crate::tray::with_explorer(|| unsafe { SHAppBarMessage(ABM_REMOVE, &mut data) });
}

impl State {
    fn trim(&mut self) {
        self.monitors.retain(|m| self.strips.iter().any(|s| s.screen == m.screen));
    }

    fn note(&mut self, strip: Strip, later: bool) -> bool {
        let new = match self.strips.iter_mut().find(|s| s.hwnd == strip.hwnd) {
            Some(known) => {
                if known.screen != strip.screen && !self.removed.contains(&strip.hwnd) {
                    // Explorer can keep the previous monitor's bottom strip when the same HWND moves.
                    self.removed.push(strip.hwnd);
                }
                *known = strip;
                false
            }
            None => {
                self.strips.push(strip);
                true
            }
        };
        self.trim();
        if !self.monitors.iter().any(|m| m.screen == strip.screen) {
            self.monitors.push(MonitorState { screen: strip.screen, ..Default::default() });
        }
        if later && !self.resend.contains(&strip.hwnd) {
            self.resend.push(strip.hwnd);
        }
        new
    }

    fn forget(&mut self, hwnd: isize, later: bool) {
        let known = self.strips.len();
        self.strips.retain(|s| s.hwnd != hwnd);
        self.trim();
        self.resend.retain(|&h| h != hwnd);
        if !later {
            self.removed.retain(|&h| h != hwnd);
        } else if self.strips.len() != known && !self.removed.contains(&hwnd) {
            self.removed.push(hwnd);
        }
    }

    fn settled(&self, screen: RECT) -> bool {
        self.monitors.iter().find(|m| m.screen == screen).is_some_and(|m| {
            !m.paused && m.last_repair.is_none_or(|when| when.elapsed() >= STEADY)
        })
    }

    fn valid(&self, strip: &Strip) -> bool {
        !self.stop && self.strips.contains(strip) && self.monitors.iter().any(|m| m.screen == strip.screen && !m.paused)
    }
}

fn note(strip: Strip, later: bool) {
    if state().note(strip, later) {
        macify_core::rollback::record_appbar(strip.hwnd);
        RECORDED.store(true, Ordering::Relaxed);
    }
}

fn start() {
    START.call_once(|| match thread::Builder::new().name("macify-reserve".into()).spawn(work) {
        Ok(handle) => *THREAD.lock().unwrap_or_else(PoisonError::into_inner) = Some(handle),
        Err(error) => macify_core::log::error(format!("could not start the thread that keeps the work area: {error}")),
    });
}

/// Keep a strip of the screen for `hwnd`, telling the shell now, on this thread. For start-up, when the
/// window has to hold its strip before it is shown.
pub fn reserve(hwnd: HWND, edge: u32, thickness: i32, message: u32, screen: RECT) {
    let strip = Strip { hwnd: hwnd.0 as isize, edge, thickness, message, screen };
    note(strip, false);
    register(&strip);
    start();
}

/// The same, for a strip that changes while the shell runs (the dock's size, auto-hide): the worker tells the
/// shell, and several changes in a row (a slider) collapse into the last one.
pub fn reserve_later(hwnd: HWND, edge: u32, thickness: i32, message: u32, screen: RECT) {
    note(Strip { hwnd: hwnd.0 as isize, edge, thickness, message, screen }, true);
    start();
    WAKE.notify_one();
}

/// Give the strip back now, on this thread (the window is about to be destroyed).
pub fn release(hwnd: HWND) {
    state().forget(hwnd.0 as isize, false);
    unregister(hwnd.0 as isize);
    release_overrides();
}

/// Give the strip back through the worker (the window stays, e.g. a dock that hides itself).
pub fn release_later(hwnd: HWND) {
    state().forget(hwnd.0 as isize, true);
    start();
    WAKE.notify_one();
}

/// Thickness reserved at this display's top edge in pixels, excluding its desktop offset.
pub fn taken_top_on(screen: RECT) -> i32 {
    wanted(&state().strips, screen).top - screen.top
}

/// Whether the work area on this display currently keeps both strips clear.
pub fn in_place_on(screen: RECT) -> bool {
    work_area_on(screen).is_some_and(|area| !lost(area, wanted(&state().strips, screen)))
}

/// Fit windows only after the display's own reservations have stopped changing.
pub fn settled_on(screen: RECT) -> bool {
    in_place_on(screen) && state().settled(screen)
}

/// Stop keeping the strips while a fullscreen program owns the screen, and keep them again afterwards.
pub fn pause_on(screen: RECT, paused: bool) {
    if let Some(monitor) = state().monitors.iter_mut().find(|m| m.screen == screen) {
        monitor.paused = paused;
    }
}

/// One cheap work-area check per display. The worker handles any slow Explorer calls.
pub fn check_work_area() {
    let mut state = state();
    if state.stop || state.strips.is_empty() || state.repair {
        return;
    }
    if state.monitors.iter().any(|m| {
        m.due() && work_area_on(m.screen).is_some_and(|have| lost(have, wanted(&state.strips, m.screen)))
    }) {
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
    let mut left = std::mem::take(&mut state().removed);
    left.extend(std::mem::take(&mut state().strips).iter().map(|s| s.hwnd));
    for hwnd in left {
        unregister(hwnd);
    }
    release_overrides();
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

/// An explicit work-area change is a last resort. Keep enough information to give that space back
/// when the Dock moves or shrinks, even if Explorer never took its registration.
#[derive(Clone, Copy)]
struct Override {
    screen: RECT,
    before: RECT,
    after: RECT,
}

impl Override {
    fn update(&mut self, have: RECT, want: RECT) -> RECT {
        // If someone else has since claimed an edge, their value takes precedence.
        if have.top != self.after.top {
            self.before.top = have.top;
        }
        if have.bottom != self.after.bottom {
            self.before.bottom = have.bottom;
        }
        self.after = RECT { top: self.before.top.max(want.top), bottom: self.before.bottom.min(want.bottom), ..have };
        self.after
    }

    fn active(&self) -> bool {
        self.after.top != self.before.top || self.after.bottom != self.before.bottom
    }
}

fn set_work_area(screen: RECT, mut area: RECT) {
    if area.top >= area.bottom || work_area_on(screen).is_none() {
        return;
    }
    unsafe {
        let _ = SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&mut area as *mut _ as _), SPIF_SENDCHANGE);
    }
}

fn release_overrides() {
    let changes = {
        let mut state = state();
        let State { strips, overrides, .. } = &mut *state;
        let mut changes = Vec::new();
        overrides.retain_mut(|entry| {
            let Some(have) = work_area_on(entry.screen) else { return false };
            let want = wanted(strips, entry.screen);
            // Only release excess space here. New strips are always offered to Explorer first.
            let area = entry.update(have, RECT { top: have.top.min(want.top), bottom: have.bottom.max(want.bottom), ..want });
            if area != have {
                changes.push((entry.screen, area));
            }
            entry.active()
        });
        changes
    };
    for (screen, area) in changes {
        set_work_area(screen, area);
    }
}

/// Abort a queued repair if the monitor, its strips or fullscreen state changed while Explorer was busy.
fn current(screen: RECT, strips: &[Strip]) -> bool {
    let state = state();
    !state.stop && state.monitors.iter().any(|m| m.screen == screen && !m.paused)
        && state.strips.iter().filter(|s| s.screen == screen).eq(strips.iter())
}

fn repair(screen: RECT) {
    let strips: Vec<_> = {
        let mut state = state();
        let Some(have) = work_area_on(screen) else { return };
        if !lost(have, wanted(&state.strips, screen)) {
            return;
        }
        let Some(monitor) = state.monitors.iter_mut().find(|m| m.screen == screen && m.due()) else { return };
        monitor.streak = match monitor.last_repair {
            Some(when) if when.elapsed() < Duration::from_secs(60) => monitor.streak.saturating_add(1),
            _ => 0,
        };
        monitor.last_repair = Some(Instant::now());
        state.strips.iter().filter(|s| s.screen == screen).copied().collect()
    };
    macify_core::log::warn(format!("repairing the work area on the display at ({}, {})", screen.left, screen.top));
    for (index, strip) in strips.iter().enumerate() {
        if !current(screen, &strips) {
            return;
        }
        register(strip);
        let want = wanted(&strips[..=index], screen);
        let deadline = Instant::now() + APPLY;
        while work_area_on(screen).is_some_and(|have| lost(have, want)) && Instant::now() < deadline {
            if !nap(Duration::from_millis(20)) || !current(screen, &strips) {
                return;
            }
        }
    }
    let want = wanted(&strips, screen);
    let Some(have) = work_area_on(screen) else { return };
    if !lost(have, want) || !current(screen, &strips) {
        return;
    }
    let area = {
        let mut state = state();
        let mut entry = Override { screen, before: have, after: have };
        if let Some(index) = state.overrides.iter().position(|entry| entry.screen == screen) {
            entry = state.overrides.swap_remove(index);
        }
        let area = entry.update(have, want);
        state.overrides.push(entry);
        area
    };
    macify_core::log::warn("the shell did not reserve the strips; setting the work area by hand");
    set_work_area(screen, area);
}

fn work() {
    loop {
        let (removed, resend, check) = {
            let mut state = state();
            while !state.stop && state.resend.is_empty() && state.removed.is_empty() && !state.repair {
                state = WAKE.wait(state).unwrap_or_else(PoisonError::into_inner);
            }
            if state.stop {
                return;
            }
            let pending = std::mem::take(&mut state.resend);
            let resend: Vec<_> = state.strips.iter().filter(|s| pending.contains(&s.hwnd)).copied().collect();
            (std::mem::take(&mut state.removed), resend, std::mem::take(&mut state.repair))
        };
        for hwnd in removed {
            unregister(hwnd);
        }
        for strip in resend {
            if state().valid(&strip) {
                register(&strip);
            }
        }
        release_overrides();
        if check && nap(SETTLE) {
            let screens: Vec<_> = state().monitors.iter().filter(|m| m.due()).map(|m| m.screen).collect();
            for screen in screens {
                repair(screen);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: RECT = RECT { left: 0, top: 0, right: 3440, bottom: 1440 };
    const LEFT: RECT = RECT { left: -1920, top: -200, right: 0, bottom: 880 };

    fn strip(edge: u32, thickness: i32) -> Strip {
        Strip { hwnd: 1, edge, thickness, message: 0, screen: MAIN }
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
        let area = wanted(&strips, MAIN);
        assert_eq!((area.left, area.top, area.right, area.bottom), (0, 28, 3440, 1350));
    }

    #[test]
    fn without_strips_the_whole_screen_is_wanted() {
        let area = wanted(&[], LEFT);
        assert_eq!(area, LEFT);
        assert!(!lost(area, area));
    }

    #[test]
    fn two_strips_of_one_edge_take_the_thicker() {
        let strips = [strip(ABE_BOTTOM, 40), Strip { hwnd: 2, ..strip(ABE_BOTTOM, 90) }];
        assert_eq!(wanted(&strips, MAIN).bottom, 1350);
    }

    #[test]
    fn a_stale_display_rectangle_cannot_repair_a_neighbouring_display() {
        // This small rectangle touches the actual primary, but does not describe the display.
        assert!(work_area_on(RECT { left: -64, top: -64, right: 64, bottom: 64 }).is_none());
    }

    #[test]
    fn each_monitor_reserves_its_own_top_and_the_dock_moves_once() {
        let mut state = State::default();
        let left_bar = Strip { screen: LEFT, hwnd: 2, ..strip(ABE_TOP, 42) };
        let dock = Strip { hwnd: 3, ..strip(ABE_BOTTOM, 90) };
        state.note(strip(ABE_TOP, 28), false);
        state.note(left_bar, false);
        state.note(dock, false);
        assert_eq!(left_bar.bounds(LEFT), RECT { bottom: -158, ..LEFT });
        assert_eq!(wanted(&state.strips, MAIN), RECT { top: 28, bottom: 1350, ..MAIN });
        assert_eq!(wanted(&state.strips, LEFT), RECT { top: -158, ..LEFT });

        let moved = Strip { screen: LEFT, thickness: 135, ..dock };
        state.note(moved, true);
        state.note(moved, true);
        assert_eq!(state.removed, vec![3]);
        assert_eq!(state.resend, vec![3]);
        assert_eq!(moved.bounds(LEFT), RECT { top: 745, ..LEFT });
        assert_eq!(wanted(&state.strips, MAIN), RECT { top: 28, ..MAIN });
        assert_eq!(wanted(&state.strips, LEFT), RECT { top: -158, bottom: 745, ..LEFT });
        assert!(!state.valid(&dock), "do not replay an old worker request");

        state.forget(3, true);
        assert!(state.resend.is_empty());
        assert_eq!(state.removed, vec![3]);
        assert_eq!(wanted(&state.strips, LEFT), RECT { top: -158, ..LEFT });
    }

    #[test]
    fn fullscreen_or_a_recent_repair_only_pauses_its_own_screen() {
        let mut state = State::default();
        let left = Strip { hwnd: 2, screen: LEFT, ..strip(ABE_TOP, 42) };
        state.note(strip(ABE_TOP, 28), false);
        state.note(left, false);
        state.monitors[0].paused = true;
        assert!(!state.settled(MAIN));
        assert!(state.settled(LEFT) && state.valid(&left));
        state.monitors[0].paused = false;
        state.monitors[0].last_repair = Some(Instant::now());
        assert!(!state.settled(MAIN));
        assert!(state.settled(LEFT));
        state.forget(1, false);
        assert_eq!(state.monitors.len(), 1);
        assert_eq!(state.monitors[0].screen, LEFT);
    }

    #[test]
    fn manual_fallback_releases_only_its_own_space() {
        let before = RECT { left: -1900, top: -120, bottom: 870, ..LEFT };
        let mut entry = Override { screen: LEFT, before, after: before };
        let applied = entry.update(before, RECT { top: -158, bottom: 745, ..LEFT });
        assert_eq!(applied, RECT { bottom: 745, ..before }, "keep other appbars");
        let mut changed = entry;
        assert_eq!(entry.update(applied, LEFT), before, "Dock moved away");
        assert!(!entry.active());
        let other_app = RECT { bottom: 600, ..applied };
        assert_eq!(changed.update(other_app, LEFT), other_app);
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
