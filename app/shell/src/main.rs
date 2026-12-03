//! `macify.exe`, the shell (PLAN.md section 3). It is native: no web view runs in this process.
//!
//! * the **compositor thread** (`macify-compositor`) owns the Dock, the menu bar, menus and the other glass;
//! * the **panels thread** (`panels`) shows Spotlight, Sound, the Notification Center and the Glass Lab;
//! * the **main thread** owns the tray icon;
//! * the **children** run apart and talk over `macify-ipc`: `macify-island.exe` (while the island is on),
//!   `macify-apps.exe` (one per open app: Finder, Settings);
//! * `macify-guard.exe` watches this process and undoes the system changes if it dies.

#![windows_subsystem = "windows"]

mod children;
mod ipc;
mod menu;
mod open;
mod panels;
mod spotlight_keys;
mod supervisor;
mod theme;
mod tray;
mod update;

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use macify_core::{
    autostart, guard, log,
    instance::SingleInstance,
    paths, rollback, settings, zorder,
};
use macify_ipc::{Server, SpotlightMode, Window, pipe};
use macify_store::upgrade;
use windows::{
    Win32::UI::{
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
        WindowsAndMessaging::{MB_ICONERROR, MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW},
    },
    core::{HSTRING, w},
};

use crate::{children::Children, menu::Choice, open::Opener, panels::Panels};

/// How long the children get to save and quit before they are ended.
const CHILDREN_QUIT: Duration = Duration::from_secs(3);

fn alert(text: &str) {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Macify"), MB_ICONERROR | MB_TOPMOST | MB_SETFOREGROUND) };
}

/// `macify.exe --windows [file]`: write down how the windows are stacked right now, for a bug report, and leave. It
/// only looks, so it runs beside a working Macify; that is also why it comes before the rest of `main`, whose
/// failure handling puts the taskbar back.
fn report_windows() -> bool {
    let mut args = std::env::args_os().skip_while(|arg| arg != "--windows");
    if args.next().is_none() {
        return false;
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let file = args.next().map_or_else(|| paths::state_dir().join("windows.txt"), std::path::PathBuf::from);
    let folder = file.parent().filter(|folder| !folder.as_os_str().is_empty());
    match folder.map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&file, zorder::report())) {
        Ok(()) => log::info(format!("window report written to {}", file.display())),
        Err(error) => alert(&format!("Could not write {}: {error}", file.display())),
    }
    true
}

fn main() {
    if report_windows() {
        return;
    }
    // One policy for every thread: put the system back, say what happened, leave. A half-alive shell without a
    // taskbar would be worse. The children notice the closed pipe and quit.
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
    // before the first window of any thread
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    // `macify.exe --restore` (run by the uninstaller): put the taskbar back and undo anything a dead run left
    // behind, then leave. It touches nothing else.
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
        let asked = quit_running(Duration::from_secs(8));
        log::info(format!("quit requested: {asked} running Macify asked to leave"));
        return Ok(());
    }
    let Some(_instance) = SingleInstance::acquire("Macify.SingleInstance") else {
        return Ok(());
    };
    log::info(format!("macify {} starts", env!("CARGO_PKG_VERSION")));
    // a previous run that died without its guard leaves a journal; undo it before touching anything
    let recovered = rollback::recover_stale();
    if recovered {
        log::warn("the previous run did not restore the system; rolled it back");
    }
    // 1.5's files are copied before this version changes any of them
    let copy_failed = match upgrade::back_up_1_5(&upgrade::Dirs::system()) {
        Ok(Some(folder)) => {
            log::info(format!("kept a copy of the previous settings in {}", folder.display()));
            false
        }
        Ok(None) => false,
        Err(error) => {
            log::error(format!("could not copy the previous settings: {error}"));
            true
        }
    };

    let store = settings::init();
    let initial = store.get();
    if let Err(error) = autostart::sync(initial.general.open_at_login) {
        log::warn(format!("could not update the login entry: {error}"));
    }

    // the main thread's queue must exist before the guard can signal
    tray::prepare();
    guard::on_quit_request(|| {
        log::warn("emergency exit requested");
        tray::request_quit();
    })
    .map_err(|error| format!("could not arm the emergency exit: {error}"))?;
    match guard::spawn() {
        Ok(()) => log::info(format!("guard started; emergency exit: {}", guard::EMERGENCY_HOTKEY)),
        Err(error) => log::warn(format!("guard not started ({error}); a crash is only rolled back on the next start")),
    }
    // WinRT (media, notifications, HTTP) works from plain worker threads
    unsafe {
        let _ = windows::Win32::System::Com::CoIncrementMTAUsage();
    }

    let folder = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_owned))
        .ok_or("could not find the folder Macify runs from")?;
    let pipe_name = pipe::unique_name("Macify");
    let children = Children::start(children::starter(folder, pipe_name.clone()))
        .map_err(|error| format!("could not start: {error}"))?;
    // without them Spotlight, Sound and the Notification Center cannot be opened; the rest of the shell runs
    let panels = Panels::start(children.clone()).map_err(|error| log::error(format!("could not start the panels: {error}"))).ok();
    let opener = Opener::new(children.clone(), panels.clone());
    set_openers(&opener);

    // the Dock and the bar first: they are the part that can fail, and they must not leave half a shell behind
    let compositor = macify_compositor::spawn(tray::request_quit)?;
    // menus, panels, the island and the switcher keep their order over each other (PLAN-FIX.md section 1)
    if let Err(error) = zorder::keep() {
        log::warn(format!("could not keep the window order: {error}"));
    }
    if recovered {
        macify_compositor::notify("", "Macify", "The taskbar was put back after the last run ended unexpectedly.");
    }
    if copy_failed {
        macify_compositor::notify("", "Macify", "A copy of your previous settings could not be made. Details are in the log.");
    }
    // the notifications of other programs, shown as Macify banners
    macify_notify::system::start();

    // the pipe before any child is started
    let server = match Server::start(&pipe_name, Arc::new(ipc::Shell::new(children.clone()))) {
        Ok(server) => {
            follow_settings(&children, &initial);
            children.want_island(initial.island.enabled);
            Some(server)
        }
        Err(error) => {
            log::error(format!("could not open the channel to the other processes: {error}"));
            macify_compositor::notify("", "Macify", "The Dynamic Island and the windows cannot start. Restart Macify.");
            None
        }
    };
    spotlight_keys::start(opener.clone());
    theme::start_sync();

    let chooser = (opener.clone(), children.clone());
    let tray = tray::Tray::install(move |choice| choose(&chooser.0, &chooser.1, choice))
        .map_err(|error| log::error(format!("could not make the tray icon: {error}")))
        .ok();
    developer_aids(&opener);
    // a newer Macify is offered in an alert a few seconds after start
    update::start();
    log::info("macify is up");

    tray::run_loop();

    // leaving: data first, then the windows and the island, the shell last
    drop(tray);
    if let Some(panels) = &panels {
        panels.quit();
    }
    settings::flush();
    children.shutdown(CHILDREN_QUIT);
    drop(server);
    compositor.quit();
    // Windows' own banners come back with Macify gone, or notifications would go unseen
    macify_notify::system::restore_banners();
    settings::flush();
    log::info("macify exited cleanly");
    Ok(())
}

/// What the Dock, the bar and menus open; each only queues the request.
fn set_openers(opener: &Opener) {
    let open = opener.clone();
    macify_compositor::set_settings_opener(move |panel| open.open(Window::Settings { panel: Some(panel.to_owned()) }));
    let open = opener.clone();
    macify_compositor::set_spotlight_opener(move |mode| open.open(Window::Spotlight { mode: SpotlightMode::from_id(mode) }));
    let open = opener.clone();
    macify_compositor::set_center_opener(move || open.open(Window::NotificationCenter));
    let open = opener.clone();
    macify_compositor::set_sound_opener(move |x, y| open.open(Window::Sound { x, y }));
    let open = opener.clone();
    macify_compositor::set_finder_opener(move || open.open(Window::Finder { path: None }));
}

/// Every settings change reaches the children, starts or stops the island and keeps the login entry in sync.
/// (The compositor follows the same store from its own thread.)
fn follow_settings(children: &Children, initial: &settings::Settings) {
    let children = children.clone();
    let at_login = AtomicBool::new(initial.general.open_at_login);
    settings::global().subscribe(move |now| {
        children.want_island(now.island.enabled);
        children.settings_changed();
        if at_login.swap(now.general.open_at_login, Ordering::Relaxed) != now.general.open_at_login {
            let wanted = now.general.open_at_login;
            // the task scheduler takes a moment
            std::thread::spawn(move || {
                if let Err(error) = autostart::sync(wanted) {
                    log::warn(format!("could not update the login entry: {error}"));
                }
            });
        }
    });
}

/// What a choice in the tray menu does.
fn choose(opener: &Opener, children: &Children, choice: Choice) {
    match choice {
        Choice::Timer(seconds) => children.island_timer(seconds),
        Choice::Finder => opener.open(Window::Finder { path: None }),
        Choice::Settings => opener.open(Window::Settings { panel: None }),
        Choice::GlassLab => opener.open(Window::GlassLab),
        Choice::Quit => tray::request_quit(),
        other => {
            settings::update(|all| {
                menu::change(other, all);
            });
        }
    }
}

/// `MACIFY_OPEN_SETTINGS`, `MACIFY_OPEN_FINDER` (a path, or 1) and `MACIFY_OPEN_GLASS_LAB` open a window at start.
fn developer_aids(opener: &Opener) {
    if std::env::var_os("MACIFY_OPEN_SETTINGS").is_some() {
        opener.open(Window::Settings { panel: None });
    }
    if let Ok(path) = std::env::var("MACIFY_OPEN_FINDER") {
        opener.open(Window::Finder { path: Some(path).filter(|path| path.len() > 1) });
    }
    if std::env::var_os("MACIFY_OPEN_GLASS_LAB").is_some() {
        opener.open(Window::GlassLab);
    }
}

/// Ask every other running `macify.exe` to quit cleanly and wait (at most `limit`) until they are gone. Returns
/// how many were asked.
fn quit_running(limit: Duration) -> usize {
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };
    let me = std::process::id();
    let others = macify_core::diagnostics::processes()
        .into_iter()
        .filter(|process| process.name.eq_ignore_ascii_case("macify.exe") && process.pid != me);
    let started = std::time::Instant::now();
    let mut asked = 0;
    for process in others {
        if !guard::request_quit(process.pid) {
            continue;
        }
        asked += 1;
        unsafe {
            if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, process.pid) {
                let left = limit.saturating_sub(started.elapsed()).as_millis() as u32;
                WaitForSingleObject(handle, left);
                let _ = CloseHandle(handle);
            }
        }
    }
    asked
}
