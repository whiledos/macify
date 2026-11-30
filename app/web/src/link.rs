//! The connection to the shell (`macify.exe`): the settings (the shell owns them), what only the shell knows
//! (clipboard history, notifications), and what it asks this process to do.

use std::{
    sync::{OnceLock, mpsc::Receiver},
    thread,
    time::Duration,
};

use macify_core::{
    log,
    settings::{self, Settings},
};
use macify_ipc::{Call, Client, Command, Event, Role, args::Args, client::{self, Received}};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{GetWindowThreadProcessId, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE},
};

static CLIENT: OnceLock<Client> = OnceLock::new();

/// How often the shell is told how many windows are on screen (it closes this process after two minutes with none).
const REPORT: Duration = Duration::from_secs(10);

/// A notification Macify has shown.
#[derive(Deserialize)]
pub struct Notification {
    /// Seconds since 1970.
    pub time: u64,
    pub app: String,
    pub title: String,
    pub body: String,
}

/// Connect, and take over the shell's settings. What the shell sends from then on is for [`follow`].
pub fn connect(args: &Args) -> Result<Receiver<Received>, String> {
    let welcomed = Client::connect(&args.pipe, args.shell, Role::Web, None)?;
    settings::init_mirror(settings::from_value(&welcomed.settings).unwrap_or_default());
    let _ = CLIENT.set(welcomed.client);
    Ok(welcomed.received)
}

fn call<T: DeserializeOwned>(request: Call) -> Result<T, String> {
    let client = CLIENT.get().ok_or("Macify is not connected")?;
    serde_json::from_value(client.call(request)?).map_err(|error| error.to_string())
}

pub fn event(report: Event) {
    if let Some(client) = CLIENT.get() {
        client.event(report);
    }
}

/// Take the settings the shell answered with into the mirror.
fn adopt(answer: Value) -> Result<Settings, String> {
    let next = settings::from_value(&answer).ok_or("Macify sent no settings")?;
    settings::global().replace(next.clone());
    Ok(next)
}

/// Change one setting. Done in order on the calling thread: a dragged slider sends many.
pub fn settings_set(path: &str, value: Value) -> Result<Settings, String> {
    adopt(call(Call::SettingsSet { path: path.to_owned(), value })?)
}

pub fn settings_reset(section: &str) -> Result<Settings, String> {
    adopt(call(Call::SettingsReset { section: section.to_owned() })?)
}

pub fn clipboard(query: &str) -> Vec<String> {
    call(Call::ClipboardRecent { query: query.to_owned() }).unwrap_or_else(|error| {
        log::warn(format!("clipboard history: {error}"));
        Vec::new()
    })
}

pub fn notifications() -> Vec<Notification> {
    call(Call::NotificationHistory).unwrap_or_else(|error| {
        log::warn(format!("notification history: {error}"));
        Vec::new()
    })
}

pub fn clear_notifications() {
    if let Err(error) = call::<Value>(Call::ClearNotifications) {
        log::warn(format!("could not clear the notifications: {error}"));
    }
}

/// Keep one of this process's windows out of screen capture while the shell draws glass under it, or let it back in.
fn exclude(window: i64, excluded: bool) {
    let window = HWND(window as isize as _);
    let mut owner = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut owner)) };
    if owner == std::process::id()
        && let Err(error) = unsafe { SetWindowDisplayAffinity(window, if excluded { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE }) }
    {
        log::warn(format!("could not change a window's capture affinity: {error}"));
    }
}

/// Do what the shell says until it says to leave, or goes away. In a smoke test no window is opened.
pub fn follow(app: AppHandle, received: Receiver<Received>, smoke: bool) {
    thread::spawn(move || {
        for message in received {
            match message {
                Received::Command(Command::Settings { settings: sent }) => {
                    if let Some(next) = settings::from_value(&sent) {
                        settings::global().replace(next);
                    }
                }
                Received::Command(Command::Open { window }) if !smoke => crate::views::open(&app, window),
                Received::Command(Command::Exclude { window, excluded }) => exclude(window, excluded),
                Received::Command(Command::Quit) | Received::Closed => break,
                Received::Command(_) => {}
            }
        }
        client::leave_soon();
        app.exit(0);
    });
}

/// Tell the shell now and then how many windows are on screen (a minimized one counts).
pub fn report_windows(app: AppHandle) {
    thread::spawn(move || {
        loop {
            thread::sleep(REPORT);
            let open = app.webview_windows().values().filter(|window| window.is_visible().unwrap_or(true)).count();
            event(Event::Surfaces { open: open as u32 });
        }
    });
}

/// Every settings change reaches the pages.
pub fn emit_settings(app: &AppHandle) {
    let app = app.clone();
    settings::global().subscribe(move |now| {
        let _ = app.emit("settings:all", now);
    });
}
