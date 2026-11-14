//! The low-level keyboard hook, on a thread of its own with its own message loop. The callback
//! does nothing but ask `HookState` and post a message: Windows removes a hook that is slow.
//!
//! Limit (UIPI): a low-level hook does not see keys typed into a window that runs elevated, so
//! Alt+Tab keeps its Windows behaviour there unless Macify itself is started elevated.

use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};

use windows::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::{
            INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VK_CONTROL,
        },
        WindowsAndMessaging::{
            CallNextHookEx, DispatchMessageW, GetMessageW, KBDLLHOOKSTRUCT, MSG, PostThreadMessageW, SetWindowsHookExW,
            TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN,
            WM_SYSKEYUP,
        },
    },
};

use crate::keys::{Features, HookState, Key, Reaction, Signal};

/// The thread message the hook posts to the compositor thread: `wParam`/`lParam` are `Signal::encode`.
pub const WM_SWITCHER: u32 = WM_APP + 40;
/// Marks the Ctrl tap this module injects ("MACI"), so the hook can tell it from real typing.
const MARKER: usize = 0x4D41_4349;

static ENABLED: AtomicBool = AtomicBool::new(false);
static BACKTICK: AtomicBool = AtomicBool::new(true);
static TARGET: AtomicU32 = AtomicU32::new(0);

thread_local! {
    static STATE: RefCell<HookState> = RefCell::new(HookState::default());
}

/// Switch the interception on or off (Settings -> App Switcher).
pub fn configure(enabled: bool, backtick: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
    BACKTICK.store(backtick, Ordering::Relaxed);
}

fn tap_ctrl() {
    let key = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_CONTROL, dwFlags: flags, dwExtraInfo: MARKER, ..Default::default() } },
    };
    unsafe { SendInput(&[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32) };
}

unsafe extern "system" fn procedure(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // HC_ACTION == 0; anything else must be passed on untouched.
    if code == 0 {
        let message = wparam.0 as u32;
        let down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
        let up = message == WM_KEYUP || message == WM_SYSKEYUP;
        if down || up {
            let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
            let features = Features { enabled: ENABLED.load(Ordering::Relaxed), backtick: BACKTICK.load(Ordering::Relaxed) };
            let reaction = STATE.with(|state| match state.try_borrow_mut() {
                Ok(mut state) => state.handle(Key::from_vk(info.vkCode), down, info.dwExtraInfo == MARKER, features),
                Err(_) => Reaction::default(),
            });
            if reaction.cancel_menu {
                tap_ctrl();
            }
            if let Some(signal) = reaction.signal {
                let (code, extra) = signal.encode();
                let thread = TARGET.load(Ordering::Relaxed);
                if thread != 0 {
                    let _ = unsafe { PostThreadMessageW(thread, WM_SWITCHER, WPARAM(code), LPARAM(extra)) };
                }
            }
            if reaction.swallow {
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

pub fn decode(wparam: WPARAM, lparam: LPARAM) -> Option<Signal> {
    Signal::decode(wparam.0, lparam.0)
}

/// The hook thread. Dropping it removes the hook.
pub struct Hook {
    thread: u32,
    join: Option<JoinHandle<()>>,
}

/// Install the hook; its signals are posted to `target_thread` (the compositor).
pub fn install(target_thread: u32) -> Result<Hook, String> {
    TARGET.store(target_thread, Ordering::Relaxed);
    let (ready, installed) = mpsc::channel::<Result<u32, String>>();
    let join = thread::Builder::new()
        .name("macify-input".into())
        .spawn(move || unsafe {
            let module = GetModuleHandleW(None).map(Into::into).unwrap_or_default();
            match SetWindowsHookExW(WH_KEYBOARD_LL, Some(procedure), Some(module), 0) {
                Ok(hook) => {
                    let _ = ready.send(Ok(GetCurrentThreadId()));
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    let _ = UnhookWindowsHookEx(hook);
                }
                Err(error) => {
                    let _ = ready.send(Err(error.to_string()));
                }
            }
        })
        .map_err(|error| error.to_string())?;
    match installed.recv() {
        Ok(Ok(thread)) => Ok(Hook { thread, join: Some(join) }),
        Ok(Err(error)) => Err(error),
        Err(_) => Err("the input thread ended before it installed the hook".into()),
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        ENABLED.store(false, Ordering::Relaxed);
        TARGET.store(0, Ordering::Relaxed);
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
