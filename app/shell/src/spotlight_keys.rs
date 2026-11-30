//! Spotlight's global shortcut and the clipboard history, both kept by the shell so they work while no window of
//! Macify is open. The Spotlight window itself is shown by the web window host.

use std::sync::{
    Mutex, PoisonError,
    atomic::{AtomicU32, Ordering},
};

use macify_core::{
    log,
    settings::{self, SpotlightHotkey},
};
use macify_ipc::{SpotlightMode, Window};
use macify_spotlight::clipboard;
use windows::Win32::{
    System::Threading::GetCurrentThreadId,
    UI::{
        Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_SPACE},
        WindowsAndMessaging::{GetMessageW, MSG, PostThreadMessageW, WM_APP, WM_HOTKEY},
    },
};

use crate::children::Children;

const HOTKEY_ID: i32 = 0x4D53;
const REREAD: u32 = WM_APP + 60;

static THREAD: AtomicU32 = AtomicU32::new(0);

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

/// The chosen key, or the next free one of the three; the setting itself is left alone and a banner says which key
/// is in use.
fn register() {
    unsafe {
        let _ = UnregisterHotKey(None, HOTKEY_ID);
    }
    let preferences = settings::get().spotlight;
    // a fullscreen game (or video) in front keeps its keys: the shortcut is given back until it leaves
    if !preferences.enabled || macify_compositor::fullscreen_in_front() {
        return;
    }
    if try_register(preferences.hotkey) {
        return;
    }
    log::warn(format!("Spotlight hotkey {} is taken by another app", label(preferences.hotkey)));
    let others = [SpotlightHotkey::AltSpace, SpotlightHotkey::CtrlSpace, SpotlightHotkey::CtrlAltSpace];
    match others.into_iter().filter(|key| *key != preferences.hotkey).find(|key| try_register(*key)) {
        Some(key) => macify_compositor::notify("", "Spotlight", &format!("{} is used by another app. Spotlight is on {}.", label(preferences.hotkey), label(key))),
        None => macify_compositor::notify("", "Spotlight", &format!("{} is used by another app and no other key was free.", label(preferences.hotkey))),
    }
}

fn reread() {
    let thread = THREAD.load(Ordering::Acquire);
    if thread != 0 {
        let _ = unsafe { PostThreadMessageW(thread, REREAD, Default::default(), Default::default()) };
    }
}

/// Start the shortcut's thread and the clipboard listener.
pub fn start(children: Children) {
    clipboard::listen();
    clipboard::set_recording(settings::get().spotlight.clipboard_history);
    let started = std::thread::Builder::new().name("macify-hotkey".into()).spawn(move || unsafe {
        THREAD.store(GetCurrentThreadId(), Ordering::Release);
        register();
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            match message.message {
                WM_HOTKEY if !macify_compositor::fullscreen_in_front() => {
                    children.open(Window::Spotlight { mode: SpotlightMode::Search });
                }
                REREAD => register(),
                _ => {}
            }
        }
    });
    if let Err(error) = started {
        log::error(format!("could not start Spotlight's shortcut: {error}"));
    }
    // a fullscreen program came or went: let go of the shortcut, or take it again
    macify_compositor::on_fullscreen(|_| reread());
    // settings changes: new key, on or off, clipboard recording
    let last = Mutex::new(settings::get().spotlight);
    settings::global().subscribe(move |now| {
        let mut before = last.lock().unwrap_or_else(PoisonError::into_inner);
        if *before != now.spotlight {
            if before.clipboard_history != now.spotlight.clipboard_history {
                clipboard::set_recording(now.spotlight.clipboard_history);
            }
            *before = now.spotlight;
            reread();
        }
    });
}
