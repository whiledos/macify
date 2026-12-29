//! The island window: placement, click-through hit testing and the 16 ms input loop
//! (hover, volume keys, Caps Lock, battery, fullscreen detection, native volume flyout).

use std::ffi::c_void;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize};
use windows::core::w;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyState};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::state::{now_ms, State};

/// Logical height of the transparent stage window.
const STAGE_HEIGHT: f64 = 340.0;

const VK_LBUTTON: i32 = 0x01;
const VK_CAPITAL: i32 = 0x14;
const VK_VOLUME_MUTE: i32 = 0xAD;
const VK_VOLUME_DOWN: i32 = 0xAE;
const VK_VOLUME_UP: i32 = 0xAF;

const EX_BASE: isize = (WS_EX_LAYERED.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) as isize;
const EX_CLICK_THROUGH: isize = WS_EX_TRANSPARENT.0 as isize;

/// Stretch the window across the top of the primary monitor.
pub fn place_window(app: &AppHandle) {
    let Some(win) = app.get_webview_window(crate::WINDOW) else { return };
    let Ok(Some(mon)) = app.primary_monitor() else { return };
    let scale = mon.scale_factor();
    let size = mon.size();
    let _ = win.set_size(PhysicalSize::new(size.width, (STAGE_HEIGHT * scale).round() as u32));
    let _ = win.set_position(PhysicalPosition::new(mon.position().x, mon.position().y));
}

fn hwnd_of(app: &AppHandle) -> Option<HWND> {
    let win = app.get_webview_window(crate::WINDOW)?;
    let raw = win.hwnd().ok()?;
    Some(HWND(raw.0 as *mut c_void))
}

fn set_click_through(hwnd: HWND, through: bool) {
    unsafe {
        // Only the click-through bit is changed: the window's other styles (topmost, the framework's own) stay. Written
        // whole, the style differed on every look, and rewriting it 60 times a second made Explorer weigh the screen
        // again and again and drop the menu bar's and the Dock's strips from the work area each time.
        let cur = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let want = (cur & !EX_CLICK_THROUGH) | EX_BASE | if through { EX_CLICK_THROUGH } else { 0 };
        if cur != want {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want);
        }
    }
}

/// Take the top again from another program's window. Only then: raised every second regardless, the island came up
/// over Macify's own menus, panels and switcher. Those rise above it again by their layer (`macify_core::zorder`).
fn keep_topmost(hwnd: HWND) {
    if !macify_core::zorder::covered(hwnd) {
        return;
    }
    unsafe {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
    }
}

fn key_down(vk: i32) -> bool {
    unsafe { GetAsyncKeyState(vk) != 0 }
}

/// Hide the Windows 11 volume flyout (hosted by `XamlExplorerHostIslandWindow`).
fn hide_native_volume_popup() {
    unsafe {
        // Windows 11 hosts the volume flyout in one of these (the second class since the Windows App SDK
        // version of the shell); it is hidden as soon as it appears. An empty window is left alone.
        for class in [w!("XamlExplorerHostIslandWindow"), w!("XamlExplorerHostIslandWindow_WASDK")] {
            let mut prev: Option<HWND> = None;
            for _ in 0..0x40 {
                let Ok(found) = FindWindowExW(None, prev, class, None) else { break };
                if IsWindowVisible(found).as_bool() {
                    let mut area = RECT::default();
                    let _ = GetWindowRect(found, &mut area);
                    if area.right > area.left && area.bottom > area.top {
                        let _ = ShowWindow(found, SW_HIDE);
                    }
                }
                prev = Some(found);
            }
        }
    }
}

fn battery_status() -> serde_json::Value {
    let mut sps = SYSTEM_POWER_STATUS::default();
    let ok = unsafe { GetSystemPowerStatus(&mut sps).is_ok() };
    // BatteryFlag: 128 = no system battery, 255 = unknown.
    let present = ok && sps.BatteryFlag != 128 && sps.BatteryFlag != 255 && sps.BatteryLifePercent <= 100;
    json!({
        "present": present,
        "percent": if present { sps.BatteryLifePercent as f64 } else { 0.0 },
        "charging": sps.ACLineStatus == 1,
    })
}

/// A fullscreen video can keep playing on the Island's screen while the user works on another.
fn island_screen_covered(own: HWND, last: &mut HWND) -> bool {
    unsafe {
        let front = GetForegroundWindow();
        let mon = MonitorFromWindow(own, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut info).as_bool() {
            return false;
        }
        let m = info.rcMonitor;
        let covers = |rect: RECT| rect.left <= m.left && rect.top <= m.top && rect.right >= m.right && rect.bottom >= m.bottom;
        let mut rect = RECT::default();
        if front != own && GetWindowRect(front, &mut rect).is_ok()
            && (MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST) == mon || covers(rect))
        {
            *last = front;
        }
        let fg = *last;
        if fg.is_invalid() || IsIconic(fg).as_bool() || !IsWindowVisible(fg).as_bool() {
            return false;
        }
        let mut class = [0u16; 64];
        let n = GetClassNameW(fg, &mut class) as usize;
        let class = String::from_utf16_lossy(&class[..n]);
        if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
            return false;
        }
        if GetWindowRect(fg, &mut rect).is_err() || !covers(rect) {
            return false;
        }
        // a borderless game (Minecraft) may keep the title bar in its style while its content fills the window
        let mut client = RECT::default();
        GetWindowLongW(fg, GWL_STYLE) as u32 & WS_CAPTION.0 != WS_CAPTION.0
            || !IsZoomed(fg).as_bool() && GetClientRect(fg, &mut client).is_ok()
                && client.right == rect.right - rect.left && client.bottom == rect.bottom - rect.top
    }
}

/// Emit the one-shot snapshot the UI needs right after `ready`.
pub fn emit_snapshot(app: &AppHandle, st: &State) {
    let _ = app.emit("battery", battery_status());
    let _ = app.emit("fullscreen", st.fullscreen.load(Ordering::Relaxed));
}

pub fn spawn(app: AppHandle, st: State) {
    thread::Builder::new()
        .name("islet-shell".into())
        .spawn(move || run(app, st))
        .expect("spawn shell thread");
}

fn run(app: AppHandle, st: State) {
    let Some(hwnd) = hwnd_of(&app) else { return };
    let win = app.get_webview_window(crate::WINDOW).expect("main window");
    macify_core::zorder::set_layer(hwnd, macify_core::zorder::Layer::Island);

    let mut scale = win.scale_factor().unwrap_or(1.0);
    // Click-through from the start: the stage spans the whole top of the screen, and until the pointer had once been
    // on the island it caught every click there (nothing set the style before the first change of interactive).
    set_click_through(hwnd, true);
    let mut hover = false;
    let mut interactive = false;
    let mut caps = unsafe { GetKeyState(VK_CAPITAL) } & 1 != 0;
    let mut keys_prev = false;
    let mut battery_prev = String::new();
    let mut fullscreen_prev = false;
    let mut local_front = HWND::default();
    // The pointer is in (or the mouse is held on) the island's strip: it is followed every frame. Elsewhere there is
    // nothing to hover, and every other frame is enough for the keys, Caps Lock and the timers below.
    let mut near = true;
    let started = Instant::now();
    let (mut next_topmost, mut next_scale, mut next_battery) = (started + Duration::from_secs(1), started, started);
    let mut next_place = started + Duration::from_secs(2);
    let (mut next_fullscreen, mut next_popup) = (started + Duration::from_millis(500), started);

    loop {
        thread::sleep(Duration::from_millis(if near { 16 } else { 33 }));
        if !st.ready.load(Ordering::Relaxed) {
            continue;
        }
        let now = Instant::now();

        if now >= next_topmost {
            next_topmost = now + Duration::from_secs(1);
            keep_topmost(hwnd);
        }

        // --- hover / click-through -------------------------------------------------------
        // A blocking round trip to the UI thread. The scale only changes with the monitor, so
        // ask about once a second instead of on every tick.
        if now >= next_scale {
            next_scale = now + Duration::from_secs(1);
            scale = win.scale_factor().unwrap_or(scale);
        }
        let hit = *st.hit.lock().unwrap();
        let mut pt = POINT::default();
        let mut wr = RECT::default();
        let (inside, in_strip) = unsafe {
            if GetCursorPos(&mut pt).is_ok() && GetWindowRect(hwnd, &mut wr).is_ok() {
                let in_strip = pt.x >= wr.left && pt.x < wr.right && pt.y >= wr.top && pt.y < wr.bottom;
                let x = (pt.x - wr.left) as f64 / scale;
                let y = (pt.y - wr.top) as f64 / scale;
                let inside = hit.w > 0
                    && hit.h > 0
                    && x >= hit.x as f64
                    && x < (hit.x + hit.w) as f64
                    && y >= hit.y as f64
                    && y < (hit.y + hit.h) as f64;
                (inside, in_strip)
            } else {
                (false, false)
            }
        };
        let captured = st.capture.load(Ordering::Relaxed);
        let mouse_down = unsafe { GetAsyncKeyState(VK_LBUTTON) } < 0;
        // A press that started on the island keeps the window interactive until released.
        let want = inside || captured || (mouse_down && interactive);
        interactive = want;
        // every tick: the window may get its style back from the framework (shown again, reloaded); a no-op otherwise
        set_click_through(hwnd, !interactive);
        let now_hover = inside || captured;
        if now_hover != hover {
            hover = now_hover;
            let _ = app.emit("hover", hover);
        }
        near = in_strip || interactive;

        // --- volume keys + native flyout ---------------------------------------------------
        let keys = key_down(VK_VOLUME_MUTE) || key_down(VK_VOLUME_DOWN) || key_down(VK_VOLUME_UP);
        if keys && !keys_prev {
            let _ = app.emit("volkey", ());
            if macify_core::settings::island().hide_popup {
                st.hide_popup_until.store(now_ms() + 1500, Ordering::Relaxed);
            }
        }
        keys_prev = keys;
        if now_ms() < st.hide_popup_until.load(Ordering::Relaxed) && now >= next_popup {
            next_popup = now + Duration::from_millis(32);
            hide_native_volume_popup();
        }

        // --- keep the stage at the very top of the screen (the work area moves when the menu bar and
        // the dock reserve their strips, and the shell may push the window down with it) -------------------
        if now >= next_place {
            next_place = now + Duration::from_secs(1);
            if let (Some(win), Ok(Some(mon))) = (app.get_webview_window(crate::WINDOW), app.primary_monitor())
                && let Ok(at) = win.outer_position()
                && let Ok(size) = win.outer_size()
                && (at != *mon.position() || size.width != mon.size().width
                    || size.height != (STAGE_HEIGHT * mon.scale_factor()).round() as u32)
            {
                place_window(&app);
            }
        }

        // --- Caps Lock ----------------------------------------------------------------------
        let caps_now = unsafe { GetKeyState(VK_CAPITAL) } & 1 != 0;
        if caps_now != caps {
            caps = caps_now;
            let _ = app.emit("caps", caps);
        }

        // --- battery (every ~3 s) -------------------------------------------------------------
        if now >= next_battery {
            next_battery = now + Duration::from_secs(3);
            let status = battery_status();
            let key = status.to_string();
            if key != battery_prev {
                battery_prev = key;
                let _ = app.emit("battery", status);
            }
        }

        // --- fullscreen (every ~0.5 s) ------------------------------------------------------
        if now >= next_fullscreen {
            next_fullscreen = now + Duration::from_millis(500);
            let fs = island_screen_covered(hwnd, &mut local_front);
            st.fullscreen.store(fs, Ordering::Relaxed);
            if fs != fullscreen_prev {
                fullscreen_prev = fs;
                let _ = app.emit("fullscreen", fs);
            }
        }
    }
}