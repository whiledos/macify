//! `macify-island.exe`: the Dynamic Island (Islet by vexar, reconstructed from its decompilation), a process of its
//! own that the shell runs while the island is switched on. A crash here leaves the rest of Macify as it is, and the
//! shell starts the island again.
//!
//! Threads: the main one runs Tauri and the island's window; `shell` (window placement, hover and click-through, the
//! 16 ms input loop), `audio` (volume, meter, devices), `media` (SMTC) and `calls` (microphone sessions, camera);
//! and one that follows the shell (settings, the timer, quitting). The page is `ui/island` and talks to
//! [`commands`] and the events each module emits.

#![windows_subsystem = "windows"]

mod audio;
mod calls;
mod commands;
mod explicit;
mod media;
mod shelf;
mod shell;
mod state;

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::Receiver,
    },
    thread,
};

use macify_core::{log, settings};
use macify_ipc::{Client, Command, Role, args::Args, client::{self, Received}};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};

/// Label of the island's WebView window.
pub const WINDOW: &str = "island";

/// Set once the shell asked the island to leave: its window going away then is expected.
static LEAVING: AtomicBool = AtomicBool::new(false);

/// Push the island section of the settings to the island's page (event `settings`, camelCase: the shape the original
/// frontend expects).
pub fn emit_settings(app: &AppHandle) {
    let _ = app.emit("settings", &settings::island());
}

fn create_window(app: &AppHandle) -> tauri::Result<()> {
    WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::App("index.html".into()))
        .title("Macify Island")
        .inner_size(1920.0, 340.0)
        .position(0.0, 0.0)
        .transparent(true)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .resizable(false)
        .focused(false)
        .focusable(false)
        // shown once the page is ready
        .visible(false)
        .build()
        .map(|_| ())
}

/// Register the shared state, place the window and start the worker threads.
fn start(app: &AppHandle) {
    // lets WinRT (SMTC, HttpClient) work from plain worker threads
    unsafe {
        let _ = windows::Win32::System::Com::CoIncrementMTAUsage();
    }
    let st = state::Shared::new();
    app.manage(st.clone());
    shell::place_window(app);
    shell::spawn(app.clone(), st.clone());
    audio::spawn(app.clone(), st.clone());
    media::spawn(app.clone(), st.clone());
    calls::spawn(app.clone(), st);
}

/// Do what the shell says until it says to leave, or goes away.
fn follow(app: AppHandle, received: Receiver<Received>) {
    thread::spawn(move || {
        for message in received {
            match message {
                Received::Command(Command::Settings { settings: sent }) => {
                    if let Some(next) = settings::from_value(&sent) {
                        let before = settings::island();
                        settings::global().replace(next);
                        if settings::island() != before {
                            emit_settings(&app);
                        }
                    }
                }
                Received::Command(Command::IslandTimer { seconds }) => {
                    let _ = app.emit("timer", seconds);
                }
                Received::Command(Command::Quit) | Received::Closed => break,
                Received::Command(_) => {}
            }
        }
        LEAVING.store(true, Ordering::Release);
        client::leave_soon();
        app.exit(0);
    });
}

fn fail(error: impl std::fmt::Display) -> ! {
    log::error(format!("island: {error}"));
    std::process::exit(1)
}

fn main() {
    // a half-alive island is worse than none: end, and let the shell start a new one
    std::panic::set_hook(Box::new(|info| fail(format!("panic: {info}"))));
    // before the first window
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let args = Args::from_env().unwrap_or_else(|error| fail(error));
    let welcomed = Client::connect(&args.pipe, args.shell, Role::Island, None).unwrap_or_else(|error| fail(error));
    settings::init_mirror(settings::from_value(&welcomed.settings).unwrap_or_default());
    let received = welcomed.received;
    // kept for the whole run: the island only listens
    let _link = welcomed.client;
    let smoke = args.smoke;
    let app = tauri::Builder::default()
        .setup(move |app| {
            let handle = app.handle().clone();
            if !smoke {
                create_window(&handle)?;
                start(&handle);
            }
            follow(handle, received);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::ready,
            commands::set_capture,
            commands::set_meter,
            commands::set_hit_rect,
            commands::set_volume,
            commands::media_cmd,
            commands::media_seek,
            commands::toggle_mic,
            commands::toggle_sound,
            commands::call_focus,
            commands::announce_output,
            commands::explicit_lookup,
            commands::shelf_info,
            commands::shelf_drag,
            commands::shelf_import,
        ])
        .build(tauri::generate_context!())
        .unwrap_or_else(|error| fail(format!("could not start: {error}")));
    app.run(|_, event| match event {
        // only the shell ends the island
        RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
        RunEvent::WindowEvent { event: WindowEvent::Destroyed, .. } if !LEAVING.load(Ordering::Acquire) => {
            fail("the island's window closed unexpectedly")
        }
        _ => {}
    });
}
