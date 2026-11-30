//! The tray icon, and the main thread's message loop it lives in. A click opens the menu of `menu.rs`; the icon is
//! put back when Explorer restarts.

use std::{
    cell::RefCell,
    rc::Rc,
    sync::atomic::{AtomicIsize, AtomicU32, Ordering},
};

use macify_core::{log, settings};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
        UI::{
            Shell::{
                NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION, NIN_SELECT,
                NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, PCWSTR, w},
};

use crate::menu::{self, Choice, Entry};

/// What the icon sends to its window.
const CALLBACK: u32 = WM_APP + 1;
/// Macify should leave.
const LEAVE: u32 = WM_APP + 2;
/// The keyboard's version of a click on the icon (`NIN_SELECT | NINF_KEY`).
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
const ICON: u32 = 1;

static MAIN_THREAD: AtomicU32 = AtomicU32::new(0);
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

type OnChoice = Rc<dyn Fn(Choice)>;

thread_local! {
    static ON_CHOICE: RefCell<Option<OnChoice>> = const { RefCell::new(None) };
}

/// Call first on the main thread: from now on [`request_quit`] reaches it, even before the icon exists.
pub fn prepare() {
    let mut message = MSG::default();
    // makes the thread's message queue
    let _ = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE) };
    MAIN_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::Release);
}

/// Ask the main thread to leave Macify (from any thread).
pub fn request_quit() {
    let window = WINDOW.load(Ordering::Acquire);
    unsafe {
        // to the window when there is one: a thread message is lost while a menu is open
        if window != 0 && PostMessageW(Some(HWND(window as _)), LEAVE, WPARAM(0), LPARAM(0)).is_ok() {
            return;
        }
        let thread = MAIN_THREAD.load(Ordering::Acquire);
        if thread != 0 {
            let _ = PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

/// The main thread's loop; returns once Macify should leave.
pub fn run_loop() {
    let mut message = MSG::default();
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

pub struct Tray {
    window: HWND,
}

impl Tray {
    /// Put the icon in the tray. `on_choice` runs on this (the main) thread.
    pub fn install(on_choice: impl Fn(Choice) + 'static) -> windows::core::Result<Tray> {
        ON_CHOICE.set(Some(Rc::new(on_choice)));
        unsafe {
            TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Release);
            let instance = GetModuleHandleW(None)?.into();
            let class = w!("MacifyTray");
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(window_proc), hInstance: instance, lpszClassName: class, ..Default::default() });
            // a hidden top-level window: a message-only window would not hear that Explorer restarted
            let window = CreateWindowExW(WS_EX_TOOLWINDOW, class, w!("Macify"), WS_POPUP, 0, 0, 0, 0, None, None, Some(instance), None)?;
            WINDOW.store(window.0 as isize, Ordering::Release);
            add(window);
            Ok(Tray { window })
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        WINDOW.store(0, Ordering::Release);
        let data = data(self.window);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            let _ = DestroyWindow(self.window);
        }
        ON_CHOICE.set(None);
    }
}

fn data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: window, uID: ICON, ..Default::default() }
}

/// The program's icon at the tray's size.
fn icon() -> HICON {
    unsafe {
        let own = GetModuleHandleW(None).ok().and_then(|instance| {
            LoadImageW(
                Some(instance.into()),
                // the resource id the build script gives the icon
                PCWSTR(32512 as _),
                IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_DEFAULTCOLOR,
            )
            .ok()
        });
        match own {
            Some(handle) => HICON(handle.0),
            None => LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
        }
    }
}

fn add(window: HWND) {
    let mut data = data(window);
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    data.uCallbackMessage = CALLBACK;
    data.hIcon = icon();
    for (slot, unit) in data.szTip.iter_mut().zip("Macify".encode_utf16()) {
        *slot = unit;
    }
    unsafe {
        if !Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
            // Explorer may not be up yet; "TaskbarCreated" brings us back here
            log::warn("could not add the tray icon");
            return;
        }
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
    }
}

/// Add `entries` to `menu`; a chosen item's id is its place in `choices` plus one.
unsafe fn fill(menu: HMENU, entries: &[Entry], choices: &mut Vec<Choice>) -> windows::core::Result<()> {
    unsafe {
        for entry in entries {
            match entry {
                Entry::Separator => AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null())?,
                Entry::Item { choice, label, checked, enabled } => {
                    choices.push(*choice);
                    let mut flags = MF_STRING;
                    if *checked {
                        flags |= MF_CHECKED;
                    }
                    if !*enabled {
                        flags |= MF_GRAYED;
                    }
                    AppendMenuW(menu, flags, choices.len(), &HSTRING::from(*label))?;
                }
                Entry::Menu { label, enabled, entries } => {
                    let sub = CreatePopupMenu()?;
                    fill(sub, entries, choices)?;
                    let flags = if *enabled { MF_POPUP } else { MF_POPUP | MF_GRAYED };
                    AppendMenuW(menu, flags, sub.0 as usize, &HSTRING::from(*label))?;
                }
            }
        }
        Ok(())
    }
}

unsafe fn show_menu(window: HWND, x: i32, y: i32) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let mut choices = Vec::new();
        let chosen = match fill(menu, &menu::entries(&settings::get()), &mut choices) {
            Ok(()) => {
                // without this the menu stays open when the user clicks elsewhere
                let _ = SetForegroundWindow(window);
                let id = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN).0, x, y, window, None);
                let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
                usize::try_from(id.0).ok().and_then(|id| id.checked_sub(1)).and_then(|index| choices.get(index).copied())
            }
            Err(error) => {
                log::warn(format!("could not build the tray menu: {error}"));
                None
            }
        };
        let _ = DestroyMenu(menu);
        // submenus are destroyed with their menu
        if let Some(choice) = chosen {
            let on_choice = ON_CHOICE.with_borrow(Clone::clone);
            if let Some(on_choice) = on_choice {
                on_choice(choice);
            }
        }
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            CALLBACK => {
                // version 4: the event in the low word of lparam, the click's screen position in wparam
                let event = (lparam.0 as u32) & 0xFFFF;
                if matches!(event, NIN_SELECT | NIN_KEYSELECT | WM_CONTEXTMENU) {
                    let x = (wparam.0 & 0xFFFF) as u16 as i16 as i32;
                    let y = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
                    show_menu(window, x, y);
                }
                LRESULT(0)
            }
            LEAVE => {
                let _ = EndMenu();
                PostQuitMessage(0);
                LRESULT(0)
            }
            // signing out or shutting down: Windows ends the process after this
            WM_ENDSESSION if wparam.0 != 0 => {
                settings::flush();
                LRESULT(0)
            }
            // closed from outside (a task killer asking nicely): leave properly
            WM_CLOSE => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            created if created != 0 && created == TASKBAR_CREATED.load(Ordering::Acquire) => {
                add(window);
                LRESULT(0)
            }
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}
