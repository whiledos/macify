//! The rollback journal (PLAN.md 2.5).
//!
//! Macify hides the taskbar and switches off the system minimize animation. Before each such
//! change the *original* state is written to `%LOCALAPPDATA%\Macify\rollback.json`; a clean exit
//! removes the entry again. If the process dies instead, three independent paths read the journal
//! and put the system back: the panic hook, `macify-guard.exe`, and [`recover_stale`] on the next start.

use std::{fs, io, path::PathBuf, sync::Mutex};

use serde::{Deserialize, Serialize};
use windows::{
    Win32::{
        Foundation::{CloseHandle, FILETIME, HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromPoint},
        System::Threading::{GetCurrentProcessId, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        UI::{
            Shell::{ABM_GETTASKBARPOS, ABM_REMOVE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage},
            WindowsAndMessaging::{
                ANIMATIONINFO, FindWindowExW, FindWindowW, GetWindowRect, HWND_BROADCAST, SPI_SETANIMATION, SPI_SETWORKAREA,
                SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
                SendNotifyMessageW, SetWindowPos, ShowWindow, SystemParametersInfoW, WM_SETTINGCHANGE,
            },
        },
    },
    core::w,
};

use crate::paths;

/// One reversible change to the system, with the value to put back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Undo {
    /// The taskbar was hidden and set to auto-hide. `appbar_state` is its original `ABS_*` state.
    Taskbar { appbar_state: u32 },
    /// "Animate windows when minimizing" was switched off. `value` is the original `iMinAnimate`.
    MinAnimate { value: i32 },
    /// The menu bar and the Dock registered these windows with Explorer as appbars (strips of the screen). A run that
    /// is killed cannot take them out again, and Explorer kept the dead entries: the next Macify then fought it over
    /// the work area. Undone by taking them out of Explorer's list.
    Appbars { windows: Vec<isize> },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Journal {
    /// The process that made the changes. Together with `started` it identifies that exact run,
    /// so a reused process id is never mistaken for the owner.
    pub pid: u32,
    pub started: u64,
    pub entries: Vec<Undo>,
}

impl Undo {
    fn same_kind(&self, other: &Undo) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

/// The journal file. Tests point it at a scratch directory; production code uses [`Log::system`].
pub struct Log {
    path: PathBuf,
}

impl Log {
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn system() -> Self {
        Self::at(paths::rollback_file())
    }

    pub fn read(&self) -> Option<Journal> {
        serde_json::from_str(&fs::read_to_string(&self.path).ok()?).ok()
    }

    fn write(&self, journal: &Journal) -> io::Result<()> {
        if let Some(folder) = self.path.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::write(&self.path, serde_json::to_vec_pretty(journal).map_err(io::Error::other)?)
    }

    fn delete(&self) {
        let _ = fs::remove_file(&self.path);
    }

    /// Remember `undo` for the run `(pid, started)`. If that run already recorded the same kind
    /// of change, the earlier (original) value is kept. A journal left by another run is replaced.
    pub fn record(&self, pid: u32, started: u64, undo: Undo) -> io::Result<()> {
        let mut journal = self
            .read()
            .filter(|journal| journal.pid == pid && journal.started == started)
            .unwrap_or(Journal { pid, started, entries: Vec::new() });
        if !journal.entries.iter().any(|entry| entry.same_kind(&undo)) {
            journal.entries.push(undo);
        }
        self.write(&journal)
    }

    /// Add an appbar window to the run's `Appbars` entry (made when there is none).
    pub fn record_appbar(&self, pid: u32, started: u64, window: isize) -> io::Result<()> {
        let mut journal = self
            .read()
            .filter(|journal| journal.pid == pid && journal.started == started)
            .unwrap_or(Journal { pid, started, entries: Vec::new() });
        match journal.entries.iter_mut().find_map(|entry| match entry {
            Undo::Appbars { windows } => Some(windows),
            _ => None,
        }) {
            Some(windows) if windows.contains(&window) => return Ok(()),
            Some(windows) => windows.push(window),
            None => journal.entries.push(Undo::Appbars { windows: vec![window] }),
        }
        self.write(&journal)
    }

    /// Drop every entry of the given kind; the file goes away when nothing is left.
    pub fn forget(&self, kind: &Undo) {
        let Some(mut journal) = self.read() else { return };
        journal.entries.retain(|entry| !entry.same_kind(kind));
        if journal.entries.is_empty() {
            self.delete();
        } else {
            let _ = self.write(&journal);
        }
    }
}

// All in-process access goes through one lock; the guard process only reads.
static LOCK: Mutex<()> = Mutex::new(());

/// Creation time of a *running* process as raw FILETIME ticks, `None` if it is gone.
pub fn process_started(pid: u32) -> Option<u64> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut created, mut exited, mut kernel, mut user) =
            (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let read = GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user).is_ok();
        let _ = CloseHandle(process);
        let still_running = exited.dwLowDateTime == 0 && exited.dwHighDateTime == 0;
        (read && still_running).then(|| (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
    }
}

fn this_run() -> (u32, u64) {
    let pid = unsafe { GetCurrentProcessId() };
    (pid, process_started(pid).unwrap_or(0))
}

/// Call *before* changing the system.
pub fn record(undo: Undo) {
    let _lock = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (pid, started) = this_run();
    if let Err(error) = Log::system().record(pid, started, undo) {
        crate::log::error(format!("could not write the rollback journal: {error}"));
    }
}

/// Call after the change has been undone in-process.
pub fn forget_taskbar() {
    let _lock = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    Log::system().forget(&Undo::Taskbar { appbar_state: 0 });
}

/// Call when an appbar window is registered with Explorer.
pub fn record_appbar(window: isize) {
    let _lock = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (pid, started) = this_run();
    if let Err(error) = Log::system().record_appbar(pid, started, window) {
        crate::log::error(format!("could not write the rollback journal: {error}"));
    }
}

/// Call when the appbars were taken out again (a clean exit).
pub fn forget_appbars() {
    let _lock = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    Log::system().forget(&Undo::Appbars { windows: Vec::new() });
}

pub fn forget_min_animate() {
    let _lock = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    Log::system().forget(&Undo::MinAnimate { value: 0 });
}

/// On a vertical stack an auto-hidden taskbar can lie almost entirely on the screen below.
/// Sample just above the bar, inside the display it slides out of.
fn taskbar_anchor(bar: RECT) -> POINT {
    POINT { x: bar.left + (bar.right - bar.left) / 2, y: bar.top - 1 }
}

pub fn taskbar_screen(bar: RECT) -> Option<RECT> {
    let monitor = unsafe { MonitorFromPoint(taskbar_anchor(bar), MONITOR_DEFAULTTONULL) };
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool().then_some(info.rcMonitor)
}

/// Give the taskbar `appbar_state` (an `ABS_*` value) and, when that state does not auto-hide, put every
/// taskbar back in its place. Windows 11 switches auto-hide off but leaves a bar that had slid away where it
/// was, off the screen edge, until the pointer touches it: the taskbar looked gone after Macify quit, and a
/// Macify started over a slid-away bar had a work area that did not match it.
pub fn settle_taskbar(tray: HWND, appbar_state: u32) {
    unsafe {
        let mut data = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: tray, lParam: LPARAM(appbar_state as isize), ..Default::default() };
        SHAppBarMessage(ABM_SETSTATE, &mut data);
        if appbar_state & ABS_AUTOHIDE != 0 {
            return;
        }
        // the main bar: where the shell says it belongs
        let mut place = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: tray, ..Default::default() };
        if SHAppBarMessage(ABM_GETTASKBARPOS, &mut place) != 0 && !tray.is_invalid() {
            let r = place.rc;
            let _ = SetWindowPos(tray, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW);
        }
        // the bars of the other monitors: at the bottom edge of their monitor, as tall as they are
        let mut last = None;
        while let Ok(bar) = FindWindowExW(None, last, w!("Shell_SecondaryTrayWnd"), None) {
            last = Some(bar);
            let mut rect = RECT::default();
            if GetWindowRect(bar, &mut rect).is_ok() && let Some(screen) = taskbar_screen(rect) {
                let tall = rect.bottom - rect.top;
                if tall > 0 && rect.top > screen.bottom - tall {
                    let _ = SetWindowPos(bar, None, screen.left, screen.bottom - tall, screen.right - screen.left, tall, SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW);
                }
            }
        }
        // every window learns the work area again (posted: a hung window must not hold this up)
        let _ = SendNotifyMessageW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(SPI_SETWORKAREA.0 as usize), LPARAM(0));
    }
}

/// Put the system back as described by `journal`. Safe to run more than once.
pub fn apply(journal: &Journal) {
    for entry in &journal.entries {
        undo(entry);
    }
}

fn undo(entry: &Undo) {
    unsafe {
        match *entry {
            Undo::Taskbar { appbar_state } => {
                for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
                    let mut last = None;
                    while let Ok(bar) = FindWindowExW(None, last, class, None) {
                        let _ = ShowWindow(bar, SW_SHOWNOACTIVATE);
                        last = Some(bar);
                    }
                }
                settle_taskbar(FindWindowW(w!("Shell_TrayWnd"), None).unwrap_or_default(), appbar_state);
            }
            Undo::Appbars { ref windows } => {
                for &window in windows {
                    let mut data = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: HWND(window as _), ..Default::default() };
                    SHAppBarMessage(ABM_REMOVE, &mut data);
                }
            }
            Undo::MinAnimate { value } => {
                let mut info = ANIMATIONINFO { cbSize: size_of::<ANIMATIONINFO>() as u32, iMinAnimate: value };
                let _ = SystemParametersInfoW(
                    SPI_SETANIMATION,
                    info.cbSize,
                    Some(&mut info as *mut _ as _),
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
                );
            }
        }
    }
}

/// For `macify-guard`: the watched process `pid` is gone; undo what it left behind.
pub fn recover_for(pid: u32) -> bool {
    let log = Log::system();
    match log.read() {
        Some(journal) if journal.pid == pid => {
            apply(&journal);
            log.delete();
            true
        }
        _ => false,
    }
}

/// For startup: a journal whose owner is no longer running is a crash that nobody cleaned up
/// (for instance the guard was killed with it). Undo it before touching anything.
pub fn recover_stale() -> bool {
    let _lock = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let log = Log::system();
    let Some(journal) = log.read() else { return false };
    if process_started(journal.pid) == Some(journal.started) {
        return false;
    }
    apply(&journal);
    log.delete();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hidden_taskbar_stays_attached_to_the_upper_display() {
        let hidden = RECT { left: -800, right: 1120, top: 0, bottom: 48 };
        let at = taskbar_anchor(hidden);
        assert_eq!((at.x, at.y), (160, -1));
    }

    fn log(name: &str) -> Log {
        let dir = std::env::temp_dir().join(format!("macify-rollback-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Log::at(dir.join("rollback.json"))
    }

    #[test]
    fn the_first_recorded_value_of_a_kind_is_the_one_kept() {
        let log = log("original");
        log.record(7, 100, Undo::MinAnimate { value: 1 }).unwrap();
        // A second Genie (after a rebuild) would read the already-switched-off value.
        log.record(7, 100, Undo::MinAnimate { value: 0 }).unwrap();
        log.record(7, 100, Undo::Taskbar { appbar_state: 2 }).unwrap();
        assert_eq!(
            log.read().unwrap(),
            Journal { pid: 7, started: 100, entries: vec![Undo::MinAnimate { value: 1 }, Undo::Taskbar { appbar_state: 2 }] }
        );
    }

    #[test]
    fn appbar_windows_gather_in_one_entry() {
        let log = log("appbars");
        log.record(7, 100, Undo::Taskbar { appbar_state: 2 }).unwrap();
        log.record_appbar(7, 100, 0x10).unwrap();
        log.record_appbar(7, 100, 0x20).unwrap();
        log.record_appbar(7, 100, 0x10).unwrap();
        assert_eq!(log.read().unwrap().entries, vec![Undo::Taskbar { appbar_state: 2 }, Undo::Appbars { windows: vec![0x10, 0x20] }]);
        let json = serde_json::to_string(&Undo::Appbars { windows: vec![1] }).unwrap();
        assert_eq!(json, r#"{"kind":"appbars","windows":[1]}"#);
        log.forget(&Undo::Appbars { windows: Vec::new() });
        assert_eq!(log.read().unwrap().entries, vec![Undo::Taskbar { appbar_state: 2 }]);
    }

    #[test]
    fn forgetting_the_last_entry_removes_the_file() {
        let log = log("forget");
        log.record(7, 100, Undo::Taskbar { appbar_state: 2 }).unwrap();
        log.record(7, 100, Undo::MinAnimate { value: 1 }).unwrap();
        log.forget(&Undo::Taskbar { appbar_state: 0 });
        assert_eq!(log.read().unwrap().entries, vec![Undo::MinAnimate { value: 1 }]);
        log.forget(&Undo::MinAnimate { value: 0 });
        assert!(log.read().is_none());
        assert!(!log.path.exists());
    }

    #[test]
    fn a_journal_from_another_run_is_replaced_not_extended() {
        let log = log("other-run");
        log.record(7, 100, Undo::Taskbar { appbar_state: 2 }).unwrap();
        log.record(7, 999, Undo::MinAnimate { value: 1 }).unwrap(); // same pid, different start time
        assert_eq!(
            log.read().unwrap(),
            Journal { pid: 7, started: 999, entries: vec![Undo::MinAnimate { value: 1 }] }
        );
    }

    #[test]
    fn the_wire_format_is_stable() {
        let journal = Journal { pid: 1, started: 2, entries: vec![Undo::Taskbar { appbar_state: 3 }, Undo::MinAnimate { value: 1 }] };
        let json = serde_json::to_string(&journal).unwrap();
        assert_eq!(
            json,
            r#"{"pid":1,"started":2,"entries":[{"kind":"taskbar","appbarState":3},{"kind":"minAnimate","value":1}]}"#
        );
        assert_eq!(serde_json::from_str::<Journal>(&json).unwrap(), journal);
    }

    #[test]
    fn process_identity_distinguishes_live_from_gone_processes() {
        let me = unsafe { GetCurrentProcessId() };
        let first = process_started(me).expect("the current process is running");
        assert_eq!(process_started(me), Some(first), "stable across calls");
        assert_eq!(process_started(0xFFFF_FFF0), None, "no such process");
    }
}
