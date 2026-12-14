//! The monitors, their DPI and whether they are in HDR mode.
//!
//! One desktop capture serves one monitor, and every glass surface on that monitor shares it.
//! A surface's position is in virtual-screen coordinates; the capture frame is in the monitor's
//! own coordinates, so `Capture` translates by the monitor's top-left corner.

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT},
        Graphics::{
            Dxgi::{
                CreateDXGIFactory1,
                Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020,
                IDXGIFactory1, IDXGIOutput6,
            },
            Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST, MonitorFromPoint, MonitorFromWindow},
        },
        UI::{HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI}, WindowsAndMessaging::{GetCursorPos, GetForegroundWindow, GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN}},
    },
    core::{BOOL, Interface},
};

/// `MONITORINFOF_PRIMARY`
const MONITORINFOF_PRIMARY: u32 = 1;

#[derive(Clone, Copy, Debug)]
pub struct Monitor {
    pub handle: HMONITOR,
    /// Whole monitor, virtual-screen pixels.
    pub rect: RECT,
    /// Without the taskbar and appbars.
    pub work: RECT,
    /// Effective DPI (96 = 100%).
    pub dpi: u32,
    pub primary: bool,
    /// The monitor is in HDR mode (a PQ / Rec.2020 desktop).
    pub hdr: bool,
}

impl Monitor {
    pub fn scale(&self) -> f32 {
        self.dpi as f32 / 96.0
    }

    pub fn contains(&self, p: POINT) -> bool {
        (self.rect.left..self.rect.right).contains(&p.x) && (self.rect.top..self.rect.bottom).contains(&p.y)
    }

    pub fn width(&self) -> i32 {
        self.rect.right - self.rect.left
    }

    pub fn height(&self) -> i32 {
        self.rect.bottom - self.rect.top
    }
}

/// Handles of the monitors that DXGI reports in HDR mode.
fn hdr_monitors() -> Vec<isize> {
    let mut found = Vec::new();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return found };
        let mut adapter_index = 0;
        while let Ok(adapter) = factory.EnumAdapters1(adapter_index) {
            adapter_index += 1;
            let mut output_index = 0;
            while let Ok(output) = adapter.EnumOutputs(output_index) {
                output_index += 1;
                let Ok(output) = output.cast::<IDXGIOutput6>() else { continue };
                if let Ok(desc) = output.GetDesc1()
                    && desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
                {
                    found.push(desc.Monitor.0 as isize);
                }
            }
        }
    }
    found
}

// Geometry lookups are on input paths. Only list() needs to enumerate DXGI outputs for HDR.
fn geometry(monitor: HMONITOR) -> Option<Monitor> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        let (mut dpi, mut vertical) = (96, 96);
        let _ = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical) };
        return Some(Monitor {
            handle: monitor,
            rect: info.rcMonitor,
            work: info.rcWork,
            dpi: dpi.max(96),
            primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
            hdr: false,
        });
    }
    None
}

pub fn at(point: POINT) -> Monitor {
    unsafe {
        let handle = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        geometry(handle).unwrap_or_else(|| {
            // The display may have disappeared between the two calls.
            let rect = RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) };
            Monitor { handle, rect, work: rect, dpi: 96, primary: true, hdr: false }
        })
    }
}

pub fn cursor() -> Monitor {
    let mut point = POINT::default();
    let _ = unsafe { GetCursorPos(&mut point) };
    at(point)
}

pub fn for_window(window: HWND) -> Option<Monitor> {
    if window.is_invalid() { return None; }
    geometry(unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) })
}

pub fn active() -> Monitor {
    for_window(unsafe { GetForegroundWindow() }).unwrap_or_else(cursor)
}

unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
    let list = unsafe { &mut *(out.0 as *mut Vec<Monitor>) };
    list.extend(geometry(monitor));
    true.into()
}

/// Every attached monitor, the primary one first.
pub fn list() -> Vec<Monitor> {
    let mut monitors: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&mut monitors as *mut _ as isize));
    }
    let hdr = hdr_monitors();
    for monitor in &mut monitors {
        monitor.hdr = hdr.contains(&(monitor.handle.0 as isize));
    }
    monitors.sort_by_key(|monitor| !monitor.primary);
    monitors
}

pub fn primary() -> Option<Monitor> {
    list().into_iter().find(|monitor| monitor.primary)
}

#[cfg(test)]
mod tests {
    #[test]
    fn there_is_exactly_one_primary_monitor_and_it_has_a_size() {
        let monitors = super::list();
        assert!(!monitors.is_empty(), "no monitor reported");
        assert_eq!(monitors.iter().filter(|monitor| monitor.primary).count(), 1);
        assert!(monitors[0].primary, "the primary monitor comes first");
        let primary = monitors[0];
        assert!(primary.width() > 0 && primary.height() > 0);
        assert!(primary.dpi >= 96 && primary.scale() >= 1.0);
        assert!(primary.work.right - primary.work.left <= primary.width(), "the work area fits in the monitor");
    }
}
