//! The protocol between `macify.exe` and its watchdog `macify-guard.exe` (PLAN.md 2.5).
//!
//! The guard waits for the main process. When that process ends — however it ends — the guard
//! applies the rollback journal. It also owns the emergency hotkey, so it still works when
//! Macify itself hangs: it asks Macify to quit through a named event and, if Macify does not
//! go away within two seconds, terminates it.

use std::{os::windows::process::CommandExt, process::Command, thread};

use windows::{
    Win32::{
        Foundation::{CloseHandle, E_FAIL, HANDLE},
        System::Threading::{
            CREATE_NO_WINDOW, CreateEventW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent, WaitForSingleObject,
        },
    },
    core::{Error, HSTRING, Result},
};

pub const EXE: &str = "macify-guard.exe";
pub const EMERGENCY_HOTKEY: &str = "Ctrl+Alt+Shift+Esc";
/// How long the guard gives Macify to leave on its own before it terminates it.
pub const QUIT_GRACE_MS: u32 = 2000;

pub fn quit_event_name(pid: u32) -> String {
    format!("Local\\MacifyQuit.{pid}")
}

/// Start the guard next to the running executable. Fails when it is missing (a bare `cargo run`).
pub fn spawn() -> std::io::Result<()> {
    let exe = std::env::current_exe()?.with_file_name(EXE);
    Command::new(exe)
        .arg("--pid")
        .arg(std::process::id().to_string())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .map(|_| ())
}

/// Macify side: run `on_quit` once the guard signals the emergency exit. Create the event
/// *before* spawning the guard so the signal can never arrive early.
pub fn on_quit_request(on_quit: impl FnOnce() + Send + 'static) -> Result<()> {
    let name = HSTRING::from(quit_event_name(std::process::id()));
    let event = unsafe { CreateEventW(None, true, false, &name)? };
    let raw = event.0 as isize; // HANDLE is not Send; the event lives as long as the process
    thread::Builder::new()
        .name("macify-quit".into())
        .spawn(move || {
            unsafe { WaitForSingleObject(HANDLE(raw as *mut _), INFINITE) };
            on_quit();
        })
        .map(|_| ())
        .map_err(|error| Error::new(E_FAIL, error.to_string()))
}

/// Guard side: ask the Macify process `pid` to quit. `false` if it is not listening.
pub fn request_quit(pid: u32) -> bool {
    unsafe {
        let Ok(event) = OpenEventW(EVENT_MODIFY_STATE, false, &HSTRING::from(quit_event_name(pid))) else {
            return false;
        };
        let signalled = SetEvent(event).is_ok();
        let _ = CloseHandle(event);
        signalled
    }
}
