//! `macify.exe` — one process for the whole shell (PLAN.md phase 1).
//!
//! * the **main thread** runs Tauri: the island's WebView window and the tray;
//! * the **compositor thread** (`macify-compositor`) owns the dock, menu bar and menus;
//! * `macify-guard.exe` watches this process and undoes the system changes if it dies.

#![windows_subsystem = "windows"]

mod center;
mod commands;
mod finder;
mod place;
mod sound;
mod spotlight;
mod system;
mod tray;
mod update;

use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};

use macify_core::{
    autostart, guard, log,
    instance::SingleInstance,
    rollback,
    settings::{self, IslandSettings},
};
use tauri::{AppHandle, Emitter, Manager, RunEvent};
use windows::{
    Win32::UI::{
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
        WindowsAndMessaging::{MB_ICONERROR, MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW},
    },
    core::{HSTRING, w},
};

/// The compositor handle, kept in Tauri's state so the exit handler can stop it and let it
/// put the taskbar and work area back before the process ends.
struct Native(Mutex<Option<macify_compositor::Compositor>>);

/// For the emergency exit, which can arrive before or after Tauri is up.
static APP: OnceLock<AppHandle> = OnceLock::new();

fn alert(text: &str) {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Macify"), MB_ICONERROR | MB_TOPMOST | MB_SETFOREGROUND) };
}

fn main() {
    // One policy for every thread: put the system back, say what happened, leave. With the dock
    // alone a panic ended the process anyway; here a half-alive shell without a taskbar would be worse.
    std::panic::set_hook(Box::new(|info| {
        log::error(format!("panic: {info}"));
        macify_winshell::shell::restore_taskbar();
        rollback::recover_for(std::process::id());
        alert(&info.to_string());
        std::process::exit(1);
    }));
    if let Err(error) = run() {
        log::error(&error);
        macify_winshell::shell::restore_taskbar();
        alert(&error);
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    // Before the first window of any thread exists, so tao and the compositor agree.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    // `macify.exe --restore` (run by the uninstaller): put the taskbar back and undo anything a dead
    // run left behind, then leave. It touches nothing else.
    if std::env::args().any(|arg| arg == "--restore") {
        macify_winshell::shell::restore_taskbar();
        rollback::recover_stale();
        macify_notify::system::restore_banners();
        log::info("restore requested: system put back");
        return Ok(());
    }
    // `macify.exe --quit` (run by the setup before it replaces the files): ask a running Macify to leave the way
    // Quit does, and wait for it. Killed instead, it left its menu bar and Dock registered with Explorer, which then
    // fought the next Macify over the work area (windows flickered) until Macify was restarted by hand.
    if std::env::args().any(|arg| arg == "--quit") {
        let asked = quit_running(std::time::Duration::from_secs(6));
        log::info(format!("quit requested: {asked} running Macify asked to leave"));
        return Ok(());
    }
    let Some(_instance) = SingleInstance::acquire("Macify.SingleInstance") else {
        return Ok(());
    };
    // A previous run that died without its guard leaves a journal; undo it before touching anything.
    let recovered = rollback::recover_stale();
    if recovered {
        log::warn("the previous run did not restore the system; rolled it back");
    }

    let store = settings::init();
    let initial = store.get();
    if let Err(error) = autostart::sync(initial.general.open_at_login) {
        log::warn(format!("could not update the login entry: {error}"));
    }

    // The event must exist before the guard can signal it.
    guard::on_quit_request(|| {
        log::warn("emergency exit requested");
        match APP.get() {
            Some(app) => app.exit(0),
            None => {
                macify_winshell::shell::restore_taskbar();
                std::process::exit(0);
            }
        }
    })
    .map_err(|error| format!("could not arm the emergency exit: {error}"))?;
    match guard::spawn() {
        Ok(()) => log::info(format!("guard started; emergency exit: {}", guard::EMERGENCY_HOTKEY)),
        Err(error) => log::warn(format!("guard not started ({error}); a crash is only rolled back on the next start")),
    }

    tauri::Builder::default()
        .manage(Native(Mutex::new(None)))
        .setup(move |app| {
            let handle = app.handle().clone();
            let _ = APP.set(handle.clone());
            fan_out_settings(&handle, &initial);

            // The native shell first: it is the part that can fail, and it must not leave
            // half a shell behind.
            let on_exit = handle.clone();
            let compositor = macify_compositor::spawn(move || on_exit.exit(0))?;
            *app.state::<Native>().0.lock().unwrap() = Some(compositor);
            if recovered {
                macify_compositor::notify("", "Macify", "The taskbar was put back after the last run ended unexpectedly.");
            }

            macify_island::start(&handle);
            // the notifications of other programs, shown as Macify banners
            macify_notify::system::start();
            tray::build(&handle)?;
            let opener = handle.clone();
            macify_compositor::set_settings_opener(move |panel| tray::open_settings(&opener, Some(panel)));
            let spot = handle.clone();
            macify_compositor::set_spotlight_opener(move |mode| spotlight::toggle(&spot, mode));
            let center = handle.clone();
            macify_compositor::set_center_opener(move || center::toggle(&center));
            let volume = handle.clone();
            macify_compositor::set_sound_opener(move |x, y| sound::toggle(&volume, x, y));
            spotlight::start(&handle);
            system::start_theme_sync();
            let finder = handle.clone();
            macify_compositor::set_finder_opener(move || finder::show(&finder));
            if std::env::var_os("MACIFY_OPEN_SETTINGS").is_some() {
                tray::open_settings(&handle, None);
            }
            if std::env::var_os("MACIFY_OPEN_FINDER").is_some() {
                finder::open(&handle, std::env::var("MACIFY_OPEN_FINDER").ok().filter(|path| path.len() > 1));
            }
            // Developer aid: open the Glass Lab straight away.
            if std::env::var_os("MACIFY_OPEN_GLASS_LAB").is_some() {
                tray::open_glass_lab(&handle);
            }
            // a newer Macify is offered in an alert a few seconds after start
            update::start();
            log::info("macify is up");
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            macify_island::commands::ready,
            macify_island::commands::set_capture,
            macify_island::commands::set_meter,
            macify_island::commands::set_hit_rect,
            macify_island::commands::set_volume,
            macify_island::commands::media_cmd,
            macify_island::commands::media_seek,
            macify_island::commands::toggle_mic,
            macify_island::commands::toggle_sound,
            macify_island::commands::call_focus,
            macify_island::commands::announce_output,
            macify_island::commands::explicit_lookup,
            macify_island::commands::shelf_info,
            macify_island::commands::shelf_drag,
            macify_island::commands::shelf_import,
            commands::settings_get,
            commands::settings_set,
            commands::glass_set_regions,
            commands::settings_reset,
            commands::app_info,
            commands::open_settings,
            finder::finder_open_window,
            finder::finder_start,
            finder::finder_places,
            finder::finder_list,
            finder::finder_tagged,
            finder::finder_tags,
            finder::finder_search,
            finder::finder_search_cancel,
            finder::finder_icon,
            finder::finder_preview,
            finder::finder_info,
            finder::finder_open,
            finder::finder_reveal,
            finder::finder_open_terminal,
            finder::finder_rename,
            finder::finder_new_folder,
            finder::finder_copy,
            finder::finder_move,
            finder::finder_duplicate,
            finder::finder_trash,
            finder::finder_undo,
            finder::finder_undo_label,
            finder::finder_tag,
            finder::finder_clipboard_set,
            finder::finder_clipboard_get,
            finder::finder_shell_menu,
            spotlight::spotlight_query,
            spotlight::spotlight_apps,
            spotlight::spotlight_run,
            spotlight::spotlight_hide,
            center::center_history,
            center::center_clear,
            center::center_notes_get,
            center::center_notes_set,
            center::center_hide,
            sound::sound_state,
            sound::sound_set_default,
            sound::sound_set_volume,
            sound::sound_set_mute,
            sound::sound_set_app_volume,
            sound::sound_set_app_mute,
            sound::sound_fit,
            sound::sound_hide,
            sound::sound_settings,
            system::system_info,
        ])
        .build(tauri::generate_context!())
        .map_err(|error| format!("could not start the interface: {error}"))?
        .run(|app, event| {
            if let RunEvent::Exit = event {
                if let Some(compositor) = app.state::<Native>().0.lock().unwrap().take() {
                    compositor.quit();
                }
                // Windows' own banners come back with Macify gone, or notifications would go unseen
                macify_notify::system::restore_banners();
                settings::flush();
                log::info("macify exited cleanly");
            }
        });
    Ok(())
}

/// Ask every other running `macify.exe` to quit cleanly and wait (at most `limit`) until they are gone. Returns
/// how many were asked.
fn quit_running(limit: std::time::Duration) -> usize {
    use windows::Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0},
        System::{
            Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
            Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
        },
    };
    let me = std::process::id();
    let mut others = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return 0 };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            if String::from_utf16_lossy(&entry.szExeFile[..len]).eq_ignore_ascii_case("macify.exe") && entry.th32ProcessID != me {
                others.push(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    let started = std::time::Instant::now();
    let mut asked = 0;
    for pid in others {
        if !guard::request_quit(pid) {
            continue;
        }
        asked += 1;
        unsafe {
            if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                let left = limit.saturating_sub(started.elapsed()).as_millis() as u32;
                let _ = WaitForSingleObject(process, left) == WAIT_OBJECT_0;
                let _ = CloseHandle(process);
            }
        }
    }
    asked
}

/// Every settings change reaches the WebViews and the tray, and keeps the login entry in sync.
/// (The compositor subscribes to the same store from its own thread.)
fn fan_out_settings(app: &AppHandle, initial: &settings::Settings) {
    let handle = app.clone();
    let island = Mutex::new(initial.island.clone());
    let at_login = AtomicBool::new(initial.general.open_at_login);
    settings::global().subscribe(move |now| {
        // The island frontend reads its own section under the original event name.
        let changed = {
            let mut last: std::sync::MutexGuard<'_, IslandSettings> = island.lock().unwrap();
            let changed = *last != now.island;
            *last = now.island.clone();
            changed
        };
        if changed {
            macify_island::emit_settings(&handle);
        }
        let _ = handle.emit("settings:all", now);
        if at_login.swap(now.general.open_at_login, Ordering::Relaxed) != now.general.open_at_login
            && let Err(error) = autostart::sync(now.general.open_at_login) {
                log::warn(format!("could not update the login entry: {error}"));
            }
        tray::refresh(&handle);
    });
}
