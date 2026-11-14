//! Phase 10A: "About This PC" facts and the optional Windows theme switch.

use macify_core::{
    log,
    settings::{self, AppearanceMode},
};
use serde::Serialize;
use windows::Win32::System::SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_SET_VALUE},
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    device: String,
    os: String,
    cpu: String,
    gpu: String,
    memory: String,
    uptime: String,
}

pub fn uptime_text(seconds: u64) -> String {
    let (days, hours, minutes) = (seconds / 86_400, seconds / 3_600 % 24, seconds / 60 % 60);
    match (days, hours) {
        (0, 0) => format!("{minutes} min"),
        (0, _) => format!("{hours} h {minutes} min"),
        _ => format!("{days} d {hours} h"),
    }
}

pub fn memory_text(bytes: u64) -> String {
    // 16 GB machines report a bit less than 16 GiB; show whole gigabytes as people say them.
    let gib = bytes as f64 / (1u64 << 30) as f64;
    format!("{} GB", gib.round() as u64)
}

fn read(root: &RegKey, path: &str, name: &str) -> Option<String> {
    root.open_subkey(path).ok()?.get_value::<String, _>(name).ok().map(|text| text.trim().to_owned()).filter(|text| !text.is_empty())
}

#[tauri::command]
pub fn system_info() -> SystemInfo {
    let machine = RegKey::predef(HKEY_LOCAL_MACHINE);
    let version = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let name = read(&machine, version, "ProductName").unwrap_or_else(|| "Windows".into());
    let build = read(&machine, version, "CurrentBuild").unwrap_or_default();
    let display = read(&machine, version, "DisplayVersion").unwrap_or_default();
    // "Windows 11 Pro" is still stored as "Windows 10 Pro" on Windows 11; the build number tells them apart.
    let name = if build.parse::<u32>().is_ok_and(|build| build >= 22000) { name.replace("Windows 10", "Windows 11") } else { name };
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let memory = if unsafe { GlobalMemoryStatusEx(&mut status) }.is_ok() { memory_text(status.ullTotalPhys) } else { String::new() };
    SystemInfo {
        device: std::env::var("COMPUTERNAME").unwrap_or_default(),
        os: format!("{name} {display} (build {build})").replace("  ", " "),
        cpu: read(&machine, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").unwrap_or_default(),
        gpu: read(&machine, r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0000", "DriverDesc").unwrap_or_default(),
        memory,
        uptime: uptime_text(unsafe { GetTickCount64() } / 1000),
    }
}

// ---- theme ------------------------------------------------------------------------------------

/// What `AppsUseLightTheme` and `SystemUsesLightTheme` should be for a mode; `None` leaves Windows alone.
pub fn light_flag(mode: AppearanceMode) -> Option<u32> {
    match mode {
        AppearanceMode::Light => Some(1),
        AppearanceMode::Dark => Some(0),
        AppearanceMode::Auto => None,
    }
}

fn apply_windows_theme(mode: AppearanceMode) {
    use windows::Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE},
    };
    let Some(flag) = light_flag(mode) else { return };
    let personalize = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", KEY_SET_VALUE);
    let Ok(key) = personalize else { return };
    for name in ["AppsUseLightTheme", "SystemUsesLightTheme"] {
        if let Err(error) = key.set_value(name, &flag) {
            log::warn(format!("could not set {name}: {error}"));
        }
    }
    let area: Vec<u16> = "ImmersiveColorSet\0".encode_utf16().collect();
    unsafe {
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(area.as_ptr() as isize), SMTO_ABORTIFHUNG, 200, None);
        let _ = HWND::default();
    }
}

/// Follow `appearance.mode` into Windows while `syncWindowsTheme` is on.
pub fn start_theme_sync() {
    let last = std::sync::Mutex::new((false, AppearanceMode::Auto));
    settings::global().subscribe(move |now| {
        let wanted = (now.appearance.sync_windows_theme, now.appearance.mode);
        let mut before = last.lock().unwrap();
        if *before != wanted {
            *before = wanted;
            if wanted.0 {
                apply_windows_theme(wanted.1);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uptime_reads_naturally() {
        assert_eq!(uptime_text(90), "1 min");
        assert_eq!(uptime_text(3 * 3600 + 5 * 60), "3 h 5 min");
        assert_eq!(uptime_text(2 * 86_400 + 5 * 3600), "2 d 5 h");
    }

    #[test]
    fn memory_is_whole_gigabytes() {
        assert_eq!(memory_text(16 * (1u64 << 30) - 300_000_000), "16 GB");
        assert_eq!(memory_text(31_900_000_000), "30 GB");
    }

    #[test]
    fn only_light_and_dark_touch_windows() {
        assert_eq!(light_flag(AppearanceMode::Light), Some(1));
        assert_eq!(light_flag(AppearanceMode::Dark), Some(0));
        assert_eq!(light_flag(AppearanceMode::Auto), None);
    }

    #[test]
    fn this_pc_describes_itself() {
        let info = system_info();
        assert!(info.os.starts_with("Windows"), "{}", info.os);
        assert!(!info.cpu.is_empty() && !info.memory.is_empty() && !info.device.is_empty());
    }
}
