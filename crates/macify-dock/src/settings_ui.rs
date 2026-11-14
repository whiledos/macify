//! The old Win32 "Dock Settings" window (a stop-gap until the Settings app of phase 3).
//! It edits the shared store in `macify-core`; the store saves the change and tells the compositor.

use std::cell::RefCell;
use windows::{
    Win32::{
        Foundation::{E_FAIL, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{
            CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, DEFAULT_CHARSET,
            DEFAULT_PITCH, DeleteObject, FF_DONTCARE, GetSysColorBrush, HFONT,
            OUT_DEFAULT_PRECIS, COLOR_BTNFACE,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{Controls::*, WindowsAndMessaging::*},
    },
    core::{Error, HSTRING, Result, w},
};

use macify_core::settings::{self as store, DockSettings};
use macify_winshell::shell;

const SAVE_TIMER: usize = 1;
const SLIDER_BASE: usize = 100;
const CHECK_BASE: usize = 200;
const RESET: usize = 300;
const DONE: usize = 1;
const CANCEL: usize = 2;
const RIGHT_ALIGNED: WINDOW_STYLE = WINDOW_STYLE(0x0002); // SS_RIGHT
// TBM_GETPOS aliases WM_USER in commctrl.h and is omitted by windows-rs metadata.
const TRACKBAR_GET_POSITION: u32 = WM_USER;

struct PreferencesWindow {
    hwnd: HWND,
    sliders: [HWND; 6],
    values: [HWND; 6],
    checks: [HWND; 5],
    status: HWND,
    fonts: [HFONT; 2],
}

impl Drop for PreferencesWindow {
    fn drop(&mut self) {
        for font in self.fonts {
            if !font.is_invalid() { let _ = unsafe { DeleteObject(font.into()) }; }
        }
    }
}

thread_local! {
    static WINDOW: RefCell<Option<PreferencesWindow>> = const { RefCell::new(None) };
}

/// Called when the dock itself changes its size (resize by dragging the divider): store it
/// and move the slider.
pub fn set_size(size: f32) -> std::io::Result<()> {
    store::update(|all| all.dock.size = size);
    sync_controls();
    store::global().flush()
}

fn positions(settings: DockSettings) -> [i32; 6] {
    [(settings.size * 100.0).round() as i32, (settings.magnification * 100.0).round() as i32,
        settings.hover_range.round() as i32, settings.spacing.round() as i32,
        (settings.frost * 100.0).round() as i32, settings.window_effect_ms.round() as i32]
}

fn value_text(settings: DockSettings) -> [String; 6] {
    [format!("{}%", (settings.size * 100.0).round() as i32),
     format!("{:.2}x", settings.magnification),
     format!("{} px", settings.hover_range.round() as i32),
     format!("{} px", settings.spacing.round() as i32),
     format!("{}%", (settings.frost * 100.0).round() as i32),
     format!("{} ms", settings.window_effect_ms.round() as i32)]
}

fn sync_controls() {
    let settings = store::dock();
    WINDOW.with_borrow(|window| {
        let Some(window) = window else { return };
        let positions = positions(settings);
        let labels = value_text(settings);
        let flags = [settings.labels, settings.indicators, settings.bounce,
            settings.window_effects, settings.reduced_motion];
        unsafe {
            for index in 0..6 {
                SendMessageW(window.sliders[index], TBM_SETPOS, Some(WPARAM(1)), Some(LPARAM(positions[index] as isize)));
                let _ = SetWindowTextW(window.values[index], &HSTRING::from(labels[index].as_str()));
            }
            for (control, checked) in window.checks.iter().zip(flags) {
                SendMessageW(*control, BM_SETCHECK, Some(WPARAM(if checked { 1 } else { 0 })), None);
            }
        }
    });
}

fn from_controls(hwnd: HWND) {
    let changed = WINDOW.with_borrow(|window| {
        let Some(window) = window else { return None };
        unsafe {
            let values = window.sliders.map(|control| SendMessageW(control, TRACKBAR_GET_POSITION, None, None).0 as f32);
            let flags = window.checks.map(|control| SendMessageW(control, BM_GETCHECK, None, None).0 == 1);
            let settings = DockSettings {
                size: values[0] / 100.0, magnification: values[1] / 100.0,
                hover_range: values[2], spacing: values[3], frost: values[4] / 100.0,
                labels: flags[0], indicators: flags[1], bounce: flags[2],
                window_effects: flags[3], window_effect_ms: values[5],
                reduced_motion: flags[4],
            }.sanitized();
            for (control, label) in window.values.iter().zip(value_text(settings)) {
                let _ = SetWindowTextW(*control, &HSTRING::from(label));
            }
            let _ = SetWindowTextW(window.status, w!("Changes apply immediately"));
            Some(settings)
        }
    });
    if let Some(settings) = changed {
        store::update(|all| all.dock = settings);
        unsafe { SetTimer(Some(hwnd), SAVE_TIMER, 250, None); }
    }
}

fn save_now(hwnd: HWND) {
    let _ = unsafe { KillTimer(Some(hwnd), SAVE_TIMER) };
    let text = match store::global().flush() {
        Ok(()) => "Settings saved".to_owned(),
        Err(error) => format!("Could not save settings: {error}"),
    };
    WINDOW.with_borrow(|window| {
        if let Some(window) = window {
            let _ = unsafe { SetWindowTextW(window.status, &HSTRING::from(text)) };
        }
    });
}

pub fn preprocess(message: &MSG) -> bool {
    // Copy the handle before IsDialogMessageW: it can synchronously invoke our
    // window procedure, which must be able to borrow WINDOW itself.
    let hwnd = WINDOW.with_borrow(|window| window.as_ref().map(|window| window.hwnd));
    hwnd.is_some_and(|hwnd| unsafe {
        IsWindowVisible(hwnd).as_bool()
            && (message.hwnd == hwnd || IsChild(hwnd, message.hwnd).as_bool())
            && IsDialogMessageW(hwnd, message).as_bool()
    })
}

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_HSCROLL => { from_controls(hwnd); LRESULT(0) }
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            if (CHECK_BASE..CHECK_BASE + 5).contains(&id) {
                from_controls(hwnd);
            } else if id == RESET {
                store::update(|all| all.dock = DockSettings::default());
                sync_controls();
                save_now(hwnd);
            } else if id == DONE || id == CANCEL {
                save_now(hwnd);
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == SAVE_TIMER => { save_now(hwnd); LRESULT(0) }
        WM_CLOSE => {
            save_now(hwnd);
            let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            LRESULT(0)
        }
        WM_NCDESTROY => {
            WINDOW.with_borrow_mut(|window| { window.take(); });
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

pub fn show() -> Result<()> {
    let existing = WINDOW.with_borrow(|window| window.as_ref().map(|window| window.hwnd));
    if let Some(hwnd) = existing {
        sync_controls();
        unsafe { let _ = ShowWindow(hwnd, SW_SHOWNORMAL); let _ = SetForegroundWindow(hwnd); }
        return Ok(());
    }
    unsafe {
        InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        }).ok()?;
        let instance = GetModuleHandleW(None)?;
        let class = w!("TahoeDockPreferences");
        // Reusing the registered class is harmless if the window was destroyed.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
            lpszClassName: class,
            ..Default::default()
        });
        let mut work = RECT {
            left: 0, top: 0,
            right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN),
        };
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0,
            Some(&mut work as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let dpi = shell::scale()
            .min(((work.bottom - work.top - 80) as f32 / 696.0).max(0.65))
            .min(((work.right - work.left - 40) as f32 / 460.0).max(0.65));
        let px = |value: f32| (value * dpi).round() as i32;
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut outer = RECT { left: 0, top: 0, right: px(460.0), bottom: px(696.0) };
        AdjustWindowRectEx(&mut outer, style, false, WS_EX_CONTROLPARENT)?;
        let width = outer.right - outer.left;
        let height = outer.bottom - outer.top;
        let hwnd = CreateWindowExW(
            WS_EX_CONTROLPARENT, class, w!("Dock Settings"), style,
            work.left + ((work.right - work.left - width) / 2).max(0),
            work.top + ((work.bottom - work.top - height) / 2).max(0), width, height,
            None, None, Some(instance.into()), None,
        )?;
        let make_font = |size: f32, weight: i32| CreateFontW(
            -px(size), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32, &HSTRING::from(macify_glass::typography::text_family()),
        );
        let fonts = [make_font(14.0, 400), make_font(22.0, 600)];
        let make = |class, text: &str, style: WINDOW_STYLE, id: usize,
                    x: f32, y: f32, width: f32, height: f32, font: HFONT| -> Result<HWND> {
            let control = CreateWindowExW(
                WINDOW_EX_STYLE(0), class, &HSTRING::from(text), WS_CHILD | WS_VISIBLE | style,
                px(x), px(y), px(width), px(height), Some(hwnd),
                Some(HMENU(id as _)), Some(instance.into()), None,
            )?;
            SendMessageW(control, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
            Ok(control)
        };
        // On a failed child-control creation, close the partial window before
        // returning the error; no partially initialized state is exposed.
        let create_controls = || -> Result<PreferencesWindow> {
            make(w!("STATIC"), "Dock Settings", WINDOW_STYLE(0), 0, 24.0, 18.0, 410.0, 32.0, fonts[1])?;
            make(w!("STATIC"), &format!("Interface font: {}", macify_glass::typography::description()),
                WINDOW_STYLE(0), 0, 24.0, 53.0, 410.0, 20.0, fonts[0])?;
            let names = ["Dock size", "Magnification", "Hover influence range", "Icon spacing", "Glass frost", "Window animation duration"];
            let limits = [(60, 160), (100, 220), (60, 360), (4, 28), (0, 100), (180, 800)];
            let mut sliders = [HWND::default(); 6];
            let mut values = [HWND::default(); 6];
            for index in 0..6 {
                let y = 86.0 + index as f32 * 58.0;
                make(w!("STATIC"), names[index], WINDOW_STYLE(0), 0, 24.0, y, 310.0, 22.0, fonts[0])?;
                values[index] = make(w!("STATIC"), "", RIGHT_ALIGNED, 0, 354.0, y, 80.0, 22.0, fonts[0])?;
                sliders[index] = make(w!("msctls_trackbar32"), "", WS_TABSTOP | WINDOW_STYLE(TBS_NOTICKS),
                    SLIDER_BASE + index, 20.0, y + 22.0, 418.0, 30.0, fonts[0])?;
                SendMessageW(sliders[index], TBM_SETRANGEMIN, Some(WPARAM(0)), Some(LPARAM(limits[index].0)));
                SendMessageW(sliders[index], TBM_SETRANGEMAX, Some(WPARAM(1)), Some(LPARAM(limits[index].1)));
                SendMessageW(sliders[index], TBM_SETPAGESIZE, None, Some(LPARAM(match index { 3 => 2, 5 => 20, _ => 10 })));
            }
            let names = ["Show app names on hover", "Show running-app indicators", "Bounce icons when launching",
                "Genie window animations", "Reduce motion"];
            let mut checks = [HWND::default(); 5];
            for index in 0..5 {
                checks[index] = make(w!("BUTTON"), names[index], WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
                    CHECK_BASE + index, 24.0, 446.0 + index as f32 * 27.0, 410.0, 24.0, fonts[0])?;
            }
            make(w!("STATIC"), "Close uses the app's own animation once.", WINDOW_STYLE(0), 0, 24.0, 590.0, 412.0, 22.0, fonts[0])?;
            let status = make(w!("STATIC"), "Changes apply immediately", WINDOW_STYLE(0), 0, 24.0, 619.0, 412.0, 24.0, fonts[0])?;
            make(w!("BUTTON"), "Reset defaults", WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32), RESET,
                24.0, 656.0, 132.0, 30.0, fonts[0])?;
            make(w!("BUTTON"), "Done", WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32), DONE,
                336.0, 656.0, 100.0, 30.0, fonts[0])?;
            Ok(PreferencesWindow { hwnd, sliders, values, checks, status, fonts })
        };
        let window = match create_controls() {
            Ok(window) => window,
            Err(error) => {
                let _ = DestroyWindow(hwnd);
                for font in fonts { if !font.is_invalid() { let _ = DeleteObject(font.into()); } }
                return Err(error);
            }
        };
        if window.fonts.iter().any(|font| font.is_invalid()) {
            let _ = DestroyWindow(hwnd);
            return Err(Error::new(E_FAIL, "Could not create the Dock Settings font."));
        }
        WINDOW.set(Some(window));
        sync_controls();
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(hwnd);
    }
    Ok(())
}
