//! `macify-web.exe`: the windows of Macify that are still web pages (Finder, Settings, Spotlight, Notification
//! Center, Sound and the Glass Lab) until each is native (PLAN.md phases 3 and 4). The shell starts it when one of
//! them is wanted and closes it after two minutes with none on screen. It has no Dock, tray or hotkeys of its own.

#![windows_subsystem = "windows"]

mod center;
mod commands;
mod finder;
mod link;
mod place;
mod sound;
mod spotlight;
mod system;
mod views;

use macify_core::log;
use macify_ipc::args::Args;
use tauri::RunEvent;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};

fn fail(error: impl std::fmt::Display) -> ! {
    log::error(format!("windows: {error}"));
    std::process::exit(1)
}

fn main() {
    // end rather than stay half alive: the shell starts a new one for the next window
    std::panic::set_hook(Box::new(|info| fail(format!("panic: {info}"))));
    // before the first window
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let args = Args::from_env().unwrap_or_else(|error| fail(error));
    let received = link::connect(&args).unwrap_or_else(|error| fail(error));
    let smoke = args.smoke;
    let app = tauri::Builder::default()
        .setup(move |app| {
            let handle = app.handle().clone();
            link::emit_settings(&handle);
            // the web Spotlight is shown only for comparison (MACIFY_WEB_UI=1); the shell's is native
            if !smoke && std::env::var_os("MACIFY_WEB_UI").is_some() {
                spotlight::warm_up();
            }
            link::report_windows(handle.clone());
            link::follow(handle, received, smoke);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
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
        .unwrap_or_else(|error| fail(format!("could not start the interface: {error}")));
    app.run(|_, event| {
        // closing the last window does not end the process: the shell decides when it goes
        if let RunEvent::ExitRequested { code: None, api, .. } = event {
            api.prevent_exit();
        }
    });
}
