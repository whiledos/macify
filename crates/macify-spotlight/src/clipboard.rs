//! Clipboard history: recently copied text, newest first, in memory only (never written to disk).
//! `History` is plain data and tested; `listen` feeds it from the real clipboard.

use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::{
            DataExchange::{AddClipboardFormatListener, CloseClipboard, GetClipboardData, OpenClipboard},
            LibraryLoader::GetModuleHandleW,
            Memory::{GlobalLock, GlobalUnlock},
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, HWND_MESSAGE, MSG, RegisterClassW, WM_CLIPBOARDUPDATE, WNDCLASSW,
            WS_EX_NOACTIVATE,
        },
    },
    core::w,
};

const MAX_ITEMS: usize = 40;
const MAX_CHARS: usize = 4000;

#[derive(Debug, Default)]
pub struct History {
    items: Vec<String>,
}

impl History {
    /// Remember `text`; copying something again moves it to the front. Blank and huge texts are ignored.
    pub fn push(&mut self, text: &str) {
        if text.trim().is_empty() || text.chars().count() > MAX_CHARS {
            return;
        }
        self.items.retain(|item| item != text);
        self.items.insert(0, text.to_owned());
        self.items.truncate(MAX_ITEMS);
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// Items containing `query` (every item for an empty query), newest first.
    pub fn search(&self, query: &str) -> Vec<String> {
        let q = query.trim().to_lowercase();
        self.items.iter().filter(|item| q.is_empty() || item.to_lowercase().contains(&q)).cloned().collect()
    }
}

static HISTORY: Mutex<History> = Mutex::new(History { items: Vec::new() });
static RECORDING: AtomicBool = AtomicBool::new(false);

/// Put `text` on the clipboard (what choosing a history item or a calculator result does).
pub fn set_text(text: &str) -> Result<(), String> {
    use windows::Win32::System::{
        DataExchange::{EmptyClipboard, SetClipboardData},
        Memory::{GMEM_MOVEABLE, GlobalAlloc},
    };
    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        OpenClipboard(None).map_err(|error| error.message())?;
        let result = (|| {
            EmptyClipboard().map_err(|error| error.message())?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2).map_err(|error| error.message())?;
            let target = GlobalLock(memory) as *mut u16;
            if target.is_null() {
                return Err("could not lock clipboard memory".to_owned());
            }
            std::ptr::copy_nonoverlapping(units.as_ptr(), target, units.len());
            let _ = GlobalUnlock(memory);
            SetClipboardData(13, Some(windows::Win32::Foundation::HANDLE(memory.0))).map(|_| ()).map_err(|error| error.message())
        })();
        let _ = CloseClipboard();
        result
    }
}

/// Turn recording on or off. Turning it off also forgets everything.
pub fn set_recording(on: bool) {
    RECORDING.store(on, Ordering::Relaxed);
    if !on {
        HISTORY.lock().unwrap().clear();
    }
}

pub fn recent(query: &str) -> Vec<String> {
    HISTORY.lock().unwrap().search(query)
}

fn read_text() -> Option<String> {
    unsafe {
        OpenClipboard(None).ok()?;
        let text = (|| {
            let handle = GetClipboardData(13).ok()?; // CF_UNICODETEXT
            let memory = windows::Win32::Foundation::HGLOBAL(handle.0);
            let ptr = GlobalLock(memory) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0;
            while *ptr.add(len) != 0 && len <= MAX_CHARS * 2 {
                len += 1;
            }
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
            let _ = GlobalUnlock(memory);
            Some(text)
        })();
        let _ = CloseClipboard();
        text
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == WM_CLIPBOARDUPDATE && RECORDING.load(Ordering::Relaxed) {
        if let Some(text) = read_text() {
            HISTORY.lock().unwrap().push(&text);
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// Start the listener on its own thread (a hidden message-only window). Call once; it records only
/// while `set_recording(true)` is in effect.
pub fn listen() {
    std::thread::Builder::new()
        .name("macify-clipboard".into())
        .spawn(|| unsafe {
            let Ok(module) = GetModuleHandleW(None) else { return };
            let class = WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: module.into(), lpszClassName: w!("MacifyClipboard"), ..Default::default() };
            RegisterClassW(&class);
            let Ok(window) = CreateWindowExW(WS_EX_NOACTIVATE, w!("MacifyClipboard"), w!(""), Default::default(), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(module.into()), None) else {
                macify_core::log::warn("clipboard history: could not create its window");
                return;
            };
            if AddClipboardFormatListener(window).is_err() {
                macify_core::log::warn("clipboard history: could not listen");
                return;
            }
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                DispatchMessageW(&message);
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_and_a_repeat_moves_to_the_front() {
        let mut h = History::default();
        h.push("one");
        h.push("two");
        h.push("one");
        assert_eq!(h.search(""), ["one", "two"]);
    }

    #[test]
    fn blank_and_huge_texts_are_ignored_and_the_list_is_capped() {
        let mut h = History::default();
        h.push("   ");
        h.push(&"x".repeat(MAX_CHARS + 1));
        assert!(h.search("").is_empty());
        for n in 0..60 {
            h.push(&format!("item {n}"));
        }
        assert_eq!(h.search("").len(), MAX_ITEMS);
        assert_eq!(h.search("")[0], "item 59");
    }

    #[test]
    fn search_ignores_case_and_turning_recording_off_forgets_all() {
        let mut h = History::default();
        h.push("Hello World");
        h.push("other");
        assert_eq!(h.search("WORLD"), ["Hello World"]);
        set_recording(true);
        HISTORY.lock().unwrap().push("secret");
        set_recording(false);
        assert!(recent("").is_empty());
    }
}
