//! One Macify per user session, via a named mutex (the dock used `TahoeDockInstance`).

use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE},
        System::Threading::CreateMutexW,
    },
    core::HSTRING,
};

pub struct SingleInstance(HANDLE);

impl SingleInstance {
    /// `None` when another process already holds `name`.
    pub fn acquire(name: &str) -> Option<Self> {
        unsafe {
            let handle = CreateMutexW(None, true, &HSTRING::from(name)).ok()?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(handle);
                return None;
            }
            Some(Self(handle))
        }
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}
