//! Reports when the user starts and stops dragging a window (a WinEvent hook). The hook is
//! installed on the compositor thread and delivers on it, so the report is a plain thread message.

use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        WindowsAndMessaging::{
            EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART, OBJID_WINDOW, PostThreadMessageW, WINEVENT_OUTOFCONTEXT, WM_APP,
        },
    },
};

/// `wParam` is 1 when a drag starts and 0 when it ends; `lParam` is the window.
pub const WM_MOVESIZE: u32 = WM_APP + 41;

static TARGET: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn report(_: HWINEVENTHOOK, event: u32, hwnd: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object != OBJID_WINDOW.0 || (event != EVENT_SYSTEM_MOVESIZESTART && event != EVENT_SYSTEM_MOVESIZEEND) {
        return;
    }
    let thread = TARGET.load(Ordering::Relaxed);
    if thread != 0 {
        let start = (event == EVENT_SYSTEM_MOVESIZESTART) as usize;
        let _ = unsafe { PostThreadMessageW(thread, WM_MOVESIZE, WPARAM(start), LPARAM(hwnd.0 as isize)) };
    }
}

pub struct Watch(HWINEVENTHOOK);

/// Call on the thread that pumps messages and should receive `WM_MOVESIZE`.
pub fn install(thread: u32) -> Option<Watch> {
    TARGET.store(thread, Ordering::Relaxed);
    let hook = unsafe { SetWinEventHook(EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND, None, Some(report), 0, 0, WINEVENT_OUTOFCONTEXT) };
    (!hook.is_invalid()).then_some(Watch(hook))
}

impl Drop for Watch {
    fn drop(&mut self) {
        TARGET.store(0, Ordering::Relaxed);
        let _ = unsafe { UnhookWinEvent(self.0) };
    }
}
