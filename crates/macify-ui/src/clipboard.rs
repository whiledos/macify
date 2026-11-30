//! The system clipboard for text fields.

use windows::Win32::{
    Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND},
    System::{
        DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData},
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
    },
};

use crate::engine::Clipboard;

const CF_UNICODETEXT: u32 = 13;
/// What a paste into a field reads at most, in UTF-16 units.
const LIMIT: usize = 4 << 20;

pub struct SystemClipboard {
    pub window: isize,
}

impl SystemClipboard {
    /// Another program may hold the clipboard for a moment.
    fn open(&self) -> bool {
        let window = HWND(self.window as *mut _);
        (0..5).any(|attempt| {
            if attempt > 0 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            unsafe { OpenClipboard(Some(window)).is_ok() }
        })
    }
}

impl Clipboard for SystemClipboard {
    fn get(&mut self) -> Option<String> {
        if !self.open() {
            return None;
        }
        let text = unsafe {
            GetClipboardData(CF_UNICODETEXT).ok().and_then(|handle| {
                let memory = HGLOBAL(handle.0);
                let start = GlobalLock(memory) as *const u16;
                if start.is_null() {
                    return None;
                }
                let room = (GlobalSize(memory) / 2).min(LIMIT);
                let units = std::slice::from_raw_parts(start, room);
                let end = units.iter().position(|&unit| unit == 0).unwrap_or(room);
                let text = String::from_utf16_lossy(&units[..end]);
                let _ = GlobalUnlock(memory);
                Some(text)
            })
        };
        unsafe {
            let _ = CloseClipboard();
        }
        text
    }

    fn set(&mut self, text: &str) {
        // Windows programs expect CR LF
        let units: Vec<u16> = text.replace("\r\n", "\n").replace('\n', "\r\n").encode_utf16().chain(std::iter::once(0)).collect();
        if !self.open() {
            return;
        }
        unsafe {
            if EmptyClipboard().is_ok()
                && let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2)
            {
                let start = GlobalLock(memory) as *mut u16;
                let given = !start.is_null() && {
                    std::ptr::copy_nonoverlapping(units.as_ptr(), start, units.len());
                    let _ = GlobalUnlock(memory);
                    SetClipboardData(CF_UNICODETEXT, Some(HANDLE(memory.0))).is_ok()
                };
                // the clipboard owns the memory only after it took it
                if !given {
                    let _ = GlobalFree(Some(memory));
                }
            }
            let _ = CloseClipboard();
        }
    }
}
