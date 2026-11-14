//! The Finder's backend (PLAN.md phase 8). No UI and no Tauri in here: directory listings, sorting
//! and grouping, the sidebar places, tags, file operations through `IFileOperation`, search, Get Info,
//! Quick Look previews and the shell's icons and thumbnails. The Finder window (`ui/finder`) reaches it
//! through the commands in `app/src-tauri/src/finder.rs`.
//!
//! Everything that can be pure is pure and tested; the Win32 parts are tested against throw-away
//! folders in the temp directory, never against the user's files.

pub mod clipboard;
pub mod icons;
pub mod info;
pub mod listing;
pub mod ops;
pub mod places;
pub mod preview;
pub mod search;
pub mod shellmenu;
pub mod sort;
pub mod tags;
pub mod text;

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

/// Initialise COM (single-threaded apartment) on the calling thread, once. The shell's item, icon
/// and file-operation objects need it; worker threads of the async runtime start without.
pub fn ensure_com() {
    thread_local! {
        static READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    READY.with(|ready| {
        if !ready.get() {
            // A thread that is already in another apartment answers RPC_E_CHANGED_MODE; it can
            // still use COM, so the result is not an error here.
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            ready.set(true);
        }
    });
}
