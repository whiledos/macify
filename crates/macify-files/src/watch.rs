//! Event-driven folder watching via `ReadDirectoryChangesW` (no polling).

use std::{
    path::Path,
    sync::mpsc,
    thread::{self, JoinHandle},
};

use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_NOTIFY_ENUM_DIR, ERROR_OPERATION_ABORTED, HANDLE, WAIT_OBJECT_0},
        Storage::FileSystem::{
            CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
            FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadDirectoryChangesW,
        },
        System::{
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Threading::{CreateEventW, INFINITE, ResetEvent, SetEvent, WaitForMultipleObjects, WaitForSingleObject},
        },
    },
    core::HSTRING,
};

/// The shortest time between two reports.
const QUIET_MS: u32 = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchEvent {
    Changed,
    Overflow,
    Gone,
}

#[derive(Clone, Copy)]
struct RawHandle(usize);

impl RawHandle {
    fn as_handle(self) -> HANDLE {
        HANDLE(self.0 as *mut std::ffi::c_void)
    }
}

/// Watches a folder on a background thread until dropped.
pub struct Watcher {
    stop: RawHandle,
    thread: Option<JoinHandle<()>>,
}

impl Watcher {
    pub fn start<F>(path: &Path, recursive: bool, on_event: F) -> Result<Watcher, String>
    where
        F: Fn(WatchEvent) + Send + 'static,
    {
        if path.as_os_str().is_empty() || !path.is_dir() {
            return Err("not a watchable folder".into());
        }
        let dir = unsafe {
            CreateFileW(
                &HSTRING::from(path.as_os_str()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                None,
            )
        }
        .map_err(|error| error.message())?;
        let io_event = match unsafe { CreateEventW(None, true, false, None) } {
            Ok(event) => event,
            Err(error) => {
                unsafe { let _ = CloseHandle(dir); }
                return Err(error.message());
            }
        };
        let stop_event = match unsafe { CreateEventW(None, true, false, None) } {
            Ok(event) => event,
            Err(error) => {
                unsafe {
                    let _ = CloseHandle(io_event);
                    let _ = CloseHandle(dir);
                }
                return Err(error.message());
            }
        };
        let dir_raw = RawHandle(dir.0 as usize);
        let io_raw = RawHandle(io_event.0 as usize);
        let stop_raw = RawHandle(stop_event.0 as usize);
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let thread = thread::Builder::new()
            .name("macify-watch".into())
            .spawn(move || run_watch(dir_raw, io_raw, stop_raw, recursive, ready_tx, &on_event))
            .map_err(|error| {
                unsafe {
                    let _ = CloseHandle(stop_event);
                    let _ = CloseHandle(io_event);
                    let _ = CloseHandle(dir);
                }
                error.to_string()
            })?;
        if let Ok(Err(err)) = ready_rx.recv() {
            unsafe {
                let _ = SetEvent(stop_event);
            }
            let _ = thread.join();
            unsafe {
                let _ = CloseHandle(stop_event);
            }
            return Err(err);
        }
        Ok(Watcher { stop: stop_raw, thread: Some(thread) })
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let stop = self.stop.as_handle();
        unsafe { let _ = SetEvent(stop); }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        unsafe { let _ = CloseHandle(stop); }
    }
}

fn run_watch(dir_raw: RawHandle, io_raw: RawHandle, stop_raw: RawHandle, recursive: bool, ready_tx: mpsc::SyncSender<Result<(), String>>, on_event: &dyn Fn(WatchEvent)) {
    let dir = dir_raw.as_handle();
    let io_event = io_raw.as_handle();
    let stop_event = stop_raw.as_handle();
    let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_ATTRIBUTES | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE;
    let mut buffer = vec![0u32; 16 * 1024 / 4];
    let mut ready_tx = Some(ready_tx);

    loop {
        unsafe { let _ = ResetEvent(io_event); }
        let mut overlapped = OVERLAPPED { hEvent: io_event, ..Default::default() };
        let issued = unsafe {
            ReadDirectoryChangesW(dir, buffer.as_mut_ptr().cast(), (buffer.len() * 4) as u32, recursive, filter, None, Some(&mut overlapped), None)
        };
        if let Err(error) = issued {
            if error.code() == ERROR_NOTIFY_ENUM_DIR.to_hresult() {
                if let Some(tx) = ready_tx.take() {
                    let _ = tx.send(Ok(()));
                }
                on_event(WatchEvent::Overflow);
                continue;
            }
            if let Some(tx) = ready_tx.take() {
                let _ = tx.send(Err(error.message()));
                break;
            }
            on_event(WatchEvent::Gone);
            break;
        }
        if let Some(tx) = ready_tx.take() {
            let _ = tx.send(Ok(()));
        }
        let handles = [io_event, stop_event];
        let signaled = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
        if signaled != WAIT_OBJECT_0 {
            unsafe {
                let _ = CancelIoEx(dir, Some(&overlapped));
                let mut discarded = 0u32;
                let _ = GetOverlappedResult(dir, &overlapped, &mut discarded, true);
            }
            break;
        }
        let mut bytes = 0u32;
        match unsafe { GetOverlappedResult(dir, &overlapped, &mut bytes, false) } {
            Ok(()) => {
                if bytes == 0 {
                    on_event(WatchEvent::Overflow);
                } else {
                    on_event(WatchEvent::Changed);
                }
            }
            Err(error) => {
                if error.code() == ERROR_NOTIFY_ENUM_DIR.to_hresult() {
                    on_event(WatchEvent::Overflow);
                } else if error.code() == ERROR_OPERATION_ABORTED.to_hresult() {
                    break;
                } else {
                    on_event(WatchEvent::Gone);
                    break;
                }
            }
        }
        // A file being written changes many times a second: what happens during this pause is kept by Windows
        // and reported once. Stopping ends the pause.
        if unsafe { WaitForSingleObject(stop_event, QUIET_MS) } == WAIT_OBJECT_0 {
            break;
        }
    }

    unsafe {
        let _ = CloseHandle(io_event);
        let _ = CloseHandle(dir);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;
    use crate::listing::testing::Scratch;

    #[test]
    fn watcher_reports_file_changes_and_drops_cleanly() {
        let scratch = Scratch::new("watch");
        let (tx, rx) = mpsc::channel();
        let watcher = Watcher::start(&scratch.0, false, move |event| {
            let _ = tx.send(event);
        })
        .unwrap();

        scratch.file("created.txt", "hi");
        let event = rx.recv_timeout(Duration::from_secs(5)).expect("change notification");
        assert!(matches!(event, WatchEvent::Changed | WatchEvent::Overflow));
        drop(watcher);
    }
}
