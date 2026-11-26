//! Spotlight (PLAN.md phase 9): the hotkey, the window, and the search commands. Matching and the
//! app list are in `macify-spotlight`; file search reuses `macify-files`.

use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use macify_core::{
    log,
    settings::{self, SpotlightHotkey},
};
use macify_files::{
    ops,
    places::{desktop, documents, downloads},
    search::{self, Query},
};
use macify_spotlight::{
    apps::{self, App},
    clipboard,
    score::score,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use windows::Win32::{
    System::Threading::GetCurrentThreadId,
    UI::{
        Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_SPACE},
        WindowsAndMessaging::{GetMessageW, MSG, PostThreadMessageW, WM_APP, WM_HOTKEY},
    },
};

const LABEL: &str = "spotlight";
const HOTKEY_ID: i32 = 0x4D53;

#[derive(Serialize)]
pub struct Hit {
    /// `app`, `file`, `folder`, `action`, `clip`
    kind: &'static str,
    title: String,
    subtitle: String,
    /// What `spotlight_run` needs: a launch target, a path, an action id or the text.
    target: String,
    /// What `finder_icon` can draw (a path or a `shell:AppsFolder\...` path); none for actions.
    icon: Option<String>,
    score: u32,
}

// ---- apps (cached) ------------------------------------------------------------------------------

static APPS: Mutex<Option<(Instant, Vec<App>)>> = Mutex::new(None);

fn all_apps() -> Vec<App> {
    let mut cache = APPS.lock().unwrap();
    if let Some((when, list)) = cache.as_ref()
        && when.elapsed() < Duration::from_secs(300)
    {
        return list.clone();
    }
    let list = apps::installed();
    *cache = Some((Instant::now(), list.clone()));
    list
}

#[derive(Serialize)]
pub struct AppEntry {
    name: String,
    target: String,
}

#[tauri::command]
pub async fn spotlight_apps() -> Result<Vec<AppEntry>, String> {
    tauri::async_runtime::spawn_blocking(|| all_apps().into_iter().map(|app| AppEntry { target: app.target(), name: app.name }).collect())
        .await
        .map_err(|error| error.to_string())
}

// ---- actions ----------------------------------------------------------------------------------------

const ACTIONS: &[(&str, &str, &str)] = &[
    ("lock", "Lock Screen", "Lock this PC"),
    ("sleep", "Sleep", "Put this PC to sleep"),
    ("restart", "Restart\u{2026}", "Restart this PC"),
    ("shutdown", "Shut Down\u{2026}", "Shut down this PC"),
    ("settings", "Macify Settings", "Open Settings"),
    ("finder", "Finder", "Open a Finder window"),
    ("appearance", "Toggle Dark Mode", "Switch between Light and Dark"),
];

fn run_action(app: &AppHandle, id: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    match id {
        "lock" => unsafe { windows::Win32::System::Shutdown::LockWorkStation() }.map_err(|error| error.to_string()),
        "sleep" => {
            unsafe { windows::Win32::System::Power::SetSuspendState(false, false, false) };
            Ok(())
        }
        "restart" | "shutdown" => {
            let flag = if id == "restart" { "/r" } else { "/s" };
            std::process::Command::new("shutdown").args([flag, "/t", "0"]).creation_flags(0x0800_0000).spawn().map(|_| ()).map_err(|error| error.to_string())
        }
        "settings" => {
            crate::tray::open_settings(app, None);
            Ok(())
        }
        "finder" => {
            crate::finder::show(app);
            Ok(())
        }
        "appearance" => {
            let dark = settings::get().appearance.mode == settings::AppearanceMode::Dark;
            settings::update(|s| s.appearance.mode = if dark { settings::AppearanceMode::Light } else { settings::AppearanceMode::Dark });
            Ok(())
        }
        other => Err(format!("unknown action '{other}'")),
    }
}

// ---- searching --------------------------------------------------------------------------------------

fn first_line(text: &str, max: usize) -> String {
    let line = text.lines().find(|line| !line.trim().is_empty()).unwrap_or("").trim();
    if line.chars().count() > max { format!("{}\u{2026}", line.chars().take(max).collect::<String>()) } else { line.to_owned() }
}

fn file_hits(text: &str) -> Vec<Hit> {
    let roots: Vec<PathBuf> = [desktop(), documents(), downloads()].into_iter().filter(|root| root.is_dir()).collect();
    let cancel = AtomicBool::new(false);
    let mut hits = Vec::new();
    let per_root = Duration::from_millis(250 / roots.len().max(1) as u64 + 40);
    for root in roots {
        let found = search::search(&root, &Query { text, show_hidden: false, limit: 6, budget: per_root }, &cancel);
        for entry in found.entries {
            let rank = score(text, &entry.name).unwrap_or(50);
            let parent = Path::new(&entry.path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            hits.push(Hit { kind: if entry.is_dir { "folder" } else { "file" }, title: entry.name, subtitle: parent, icon: Some(entry.path.clone()), target: entry.path, score: rank });
        }
    }
    hits.sort_by(|a, b| b.score.cmp(&a.score));
    hits.truncate(6);
    hits
}

/// `scope`: `all`, `apps`, `files`, `actions` or `clipboard`.
#[tauri::command]
pub async fn spotlight_query(query: String, scope: String) -> Result<Vec<Hit>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let prefs = settings::get().spotlight;
        let text = query.trim();
        let wants = |name: &str| scope == "all" || scope == name;
        let mut hits: Vec<Hit> = Vec::new();
        if scope == "clipboard" {
            return clipboard::recent(text)
                .into_iter()
                .take(20)
                .map(|clip| Hit { kind: "clip", title: first_line(&clip, 90), subtitle: format!("{} characters", clip.chars().count()), target: clip, icon: None, score: 0 })
                .collect();
        }
        if text.is_empty() {
            return hits;
        }
        if wants("apps") {
            let mut found: Vec<Hit> = all_apps()
                .into_iter()
                .filter_map(|app| score(text, &app.name).map(|rank| Hit { kind: "app", subtitle: "Application".into(), icon: Some(app.target()), target: app.target(), title: app.name, score: rank + 50 }))
                .collect();
            found.sort_by(|a, b| b.score.cmp(&a.score));
            found.truncate(if scope == "apps" { 12 } else { 5 });
            hits.extend(found);
        }
        if wants("actions") {
            hits.extend(ACTIONS.iter().filter_map(|(id, title, about)| {
                score(text, title).map(|rank| Hit { kind: "action", title: (*title).into(), subtitle: (*about).into(), target: (*id).into(), icon: None, score: rank })
            }));
        }
        if wants("files") && prefs.search_files && text.chars().count() >= 2 {
            hits.extend(file_hits(text));
        }
        if scope == "all" {
            hits.sort_by(|a, b| b.score.cmp(&a.score));
        }
        hits
    })
    .await
    .map_err(|error| error.to_string())
}

/// Do what a result says. `kind` is the `Hit::kind` (or `copy` for text that should go to the clipboard).
#[tauri::command]
pub async fn spotlight_run(app: AppHandle, kind: String, target: String) -> Result<(), String> {
    hide(&app);
    tauri::async_runtime::spawn_blocking(move || {
        macify_files::ensure_com();
        match kind.as_str() {
            "app" => {
                macify_winshell::apps::open(&target);
                Ok(())
            }
            "file" | "folder" if kind == "folder" => {
                crate::finder::open(&app, Some(target));
                Ok(())
            }
            "file" => {
                ops::open(Path::new(&target));
                Ok(())
            }
            "action" => run_action(&app, &target),
            "clip" | "copy" => clipboard::set_text(&target),
            other => Err(format!("unknown result kind '{other}'")),
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

// ---- window -------------------------------------------------------------------------------------------

#[tauri::command]
pub fn spotlight_hide(app: AppHandle) {
    hide(&app);
}

/// Counts hides and shows, so that a pending "close the hidden window" knows whether it is still the last word.
static VISITS: AtomicU64 = AtomicU64::new(0);

fn hide(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.hide();
        // A hidden WebView still costs memory: close it when nobody comes back for a while (two minutes after
        // the last time it was hidden; showing it again, or hiding it again, cancels the earlier wait).
        let visit = VISITS.fetch_add(1, Ordering::Relaxed) + 1;
        let app = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(120));
            if VISITS.load(Ordering::Relaxed) == visit
                && let Some(window) = app.get_webview_window(LABEL)
                && !window.is_visible().unwrap_or(true)
            {
                let _ = window.close();
            }
        });
    }
}

/// Show Spotlight (`search`) or the Apps view (`apps`); the same call again hides it.
pub fn toggle(app: &AppHandle, mode: &str) {
    let app = app.clone();
    let mode = mode.to_owned();
    std::thread::spawn(move || {
        if let Some(window) = app.get_webview_window(LABEL) {
            if window.is_visible().unwrap_or(false) {
                hide(&app);
                return;
            }
            VISITS.fetch_add(1, Ordering::Relaxed);
            place(&window, &mode);
            let _ = window.show();
            let _ = window.set_focus();
            let _ = app.emit_to(LABEL, "spotlight:show", &mode);
            return;
        }
        let url = format!("spotlight/index.html#{mode}");
        let built = WebviewWindowBuilder::new(&app, LABEL, WebviewUrl::App(url.into()))
            .title("Spotlight")
            .inner_size(size(&mode).0, size(&mode).1)
            .transparent(true)
            .decorations(false)
            .shadow(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .visible(false)
            .focused(true)
            .build();
        match built {
            Ok(window) => {
                place(&window, &mode);
                let _ = window.show();
                let _ = window.set_focus();
                let handle = app.clone();
                window.on_window_event(move |event| {
                    if let WindowEvent::Focused(false) = event {
                        // let the page fade out first
                        let _ = handle.emit_to(LABEL, "spotlight:leave", ());
                        let later = handle.clone();
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_millis(130));
                            hide(&later);
                        });
                    }
                });
            }
            Err(error) => log::error(format!("could not open Spotlight: {error}")),
        }
    });
}

fn size(mode: &str) -> (f64, f64) {
    if mode == "apps" { (940.0, 660.0) } else { (720.0, 540.0) }
}

/// Centred horizontally; the search bar sits in the upper fifth of the screen, the Apps view in the middle.
fn place(window: &tauri::WebviewWindow, mode: &str) {
    if mode == "apps" {
        // between the menu bar and the Dock, and smaller on a screen too short or narrow for it (4:3)
        let (width, height) = size(mode);
        let (width, height, x, y) = crate::place::in_work_area(width, height);
        let _ = window.set_size(tauri::LogicalSize::new(width, height));
        let _ = window.set_position(tauri::LogicalPosition::new(x, y));
        return;
    }
    let Ok(Some(monitor)) = window.primary_monitor() else { return };
    let scale = monitor.scale_factor();
    let (width, height) = size(mode);
    let _ = window.set_size(tauri::LogicalSize::new(width, height));
    let screen = monitor.size();
    let x = monitor.position().x + ((screen.width as f64 - width * scale) / 2.0) as i32;
    let y = monitor.position().y + if mode == "apps" { ((screen.height as f64 - height * scale) / 2.0) as i32 } else { (screen.height as f64 * 0.16) as i32 };
    let _ = window.set_position(PhysicalPosition::new(x, y));
}

// ---- hotkey -------------------------------------------------------------------------------------------

static HOTKEY_THREAD: AtomicU32 = AtomicU32::new(0);
const WM_REREAD: u32 = WM_APP + 60;

fn label(key: SpotlightHotkey) -> &'static str {
    match key {
        SpotlightHotkey::AltSpace => "Alt+Space",
        SpotlightHotkey::CtrlSpace => "Ctrl+Space",
        SpotlightHotkey::CtrlAltSpace => "Ctrl+Alt+Space",
    }
}

fn try_register(key: SpotlightHotkey) -> bool {
    let modifiers = match key {
        SpotlightHotkey::AltSpace => MOD_ALT,
        SpotlightHotkey::CtrlSpace => MOD_CONTROL,
        SpotlightHotkey::CtrlAltSpace => MOD_CONTROL | MOD_ALT,
    };
    unsafe { RegisterHotKey(None, HOTKEY_ID, modifiers | MOD_NOREPEAT, VK_SPACE.0 as u32) }.is_ok()
}

/// The chosen key, or the next free one of the three; the setting itself is left alone and a banner
/// says which key is in use.
fn register() {
    unsafe {
        let _ = UnregisterHotKey(None, HOTKEY_ID);
    }
    let prefs = settings::get().spotlight;
    // a fullscreen game (or video) in front keeps its keys: the shortcut is given back until it leaves
    if !prefs.enabled || macify_compositor::fullscreen_in_front() {
        return;
    }
    if try_register(prefs.hotkey) {
        return;
    }
    log::warn(format!("Spotlight hotkey {} is taken by another app", label(prefs.hotkey)));
    let others = [SpotlightHotkey::AltSpace, SpotlightHotkey::CtrlSpace, SpotlightHotkey::CtrlAltSpace];
    match others.into_iter().filter(|key| *key != prefs.hotkey).find(|key| try_register(*key)) {
        Some(key) => macify_compositor::notify("", "Spotlight", &format!("{} is used by another app. Spotlight is on {}.", label(prefs.hotkey), label(key))),
        None => macify_compositor::notify("", "Spotlight", &format!("{} is used by another app and no other key was free.", label(prefs.hotkey))),
    }
}

/// Start the hotkey thread, the clipboard listener and a warm-up of the app list.
pub fn start(app: &AppHandle) {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    clipboard::listen();
    clipboard::set_recording(settings::get().spotlight.clipboard_history);
    std::thread::spawn(|| {
        macify_files::ensure_com();
        all_apps();
    });
    let handle = app.clone();
    std::thread::Builder::new()
        .name("macify-hotkey".into())
        .spawn(move || unsafe {
            HOTKEY_THREAD.store(GetCurrentThreadId(), Ordering::Release);
            register();
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                match message.message {
                    WM_HOTKEY if !macify_compositor::fullscreen_in_front() => toggle(&handle, "search"),
                    WM_REREAD => register(),
                    _ => {}
                }
            }
        })
        .ok();
    // A fullscreen program came or went: let go of the shortcut, or take it again.
    macify_compositor::on_fullscreen(|_| {
        let thread = HOTKEY_THREAD.load(Ordering::Acquire);
        if thread != 0 {
            let _ = unsafe { PostThreadMessageW(thread, WM_REREAD, Default::default(), Default::default()) };
        }
    });
    // Settings changes: new key, on/off, clipboard recording.
    let last = Mutex::new(settings::get().spotlight);
    settings::global().subscribe(move |now| {
        let mut before = last.lock().unwrap();
        if *before != now.spotlight {
            if before.clipboard_history != now.spotlight.clipboard_history {
                clipboard::set_recording(now.spotlight.clipboard_history);
            }
            *before = now.spotlight;
            let thread = HOTKEY_THREAD.load(Ordering::Acquire);
            if thread != 0 {
                let _ = unsafe { PostThreadMessageW(thread, WM_REREAD, Default::default(), Default::default()) };
            }
        }
    });
}
