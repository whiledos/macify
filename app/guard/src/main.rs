//! `macify-guard.exe` — the watchdog (PLAN.md 2.5). No window, no UI.
//!
//! It waits for the `macify.exe` it was started for (`--pid`). However that process ends —
//! clean exit, crash, `taskkill /f` — the guard then applies the rollback journal: taskbar shown
//! again and its auto-hide state put back, minimize animation switched back on.
//!
//! It also owns the emergency hotkey **Ctrl+Alt+Shift+Esc**, so the shell can be shut down even
//! when Macify itself is hung: the guard asks it to quit and, if it does not go within two
//! seconds, terminates it. Either way the rollback follows.

#![windows_subsystem = "windows"]

use macify_core::{guard, log, rollback};
use windows::Win32::{
    Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject},
    UI::{
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
        Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, VK_ESCAPE},
        WindowsAndMessaging::{MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT, WM_HOTKEY},
    },
};

const EMERGENCY: i32 = 1;

fn pid_argument() -> Option<u32> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--pid" {
            return args.next()?.parse().ok();
        }
    }
    None
}

/// Ask Macify to leave; terminate it if it is hung.
fn emergency_exit(process: HANDLE, pid: u32) {
    log::warn("guard: emergency hotkey pressed");
    guard::request_quit(pid);
    if unsafe { WaitForSingleObject(process, guard::QUIT_GRACE_MS) } == WAIT_TIMEOUT {
        log::warn("guard: macify did not exit in time; terminating it");
        let _ = unsafe { TerminateProcess(process, 1) };
    }
}

fn main() {
    let Some(pid) = pid_argument() else { return };
    // Restore every taskbar in the same physical desktop coordinates as the shell.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let Ok(process) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, pid) }) else {
        // Already gone before the guard could attach: undo whatever it left behind.
        if rollback::recover_for(pid) {
            log::warn("guard: the watched process was already gone; rolled the system back");
        }
        return;
    };
    unsafe {
        if let Err(error) =
            RegisterHotKey(None, EMERGENCY, MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, u32::from(VK_ESCAPE.0))
        {
            log::warn(format!("guard: could not register {}: {error}", guard::EMERGENCY_HOTKEY));
        }
        let mut msg = MSG::default();
        loop {
            // Wakes for the process ending or for any message (the hotkey).
            if MsgWaitForMultipleObjects(Some(&[process]), false, INFINITE, QS_ALLINPUT) == WAIT_OBJECT_0 {
                break;
            }
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_HOTKEY {
                    emergency_exit(process, pid);
                }
            }
        }
    }
    if rollback::recover_for(pid) {
        log::warn("guard: the process ended without restoring the system; rolled it back");
    }
}
