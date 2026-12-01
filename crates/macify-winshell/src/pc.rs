//! "About This PC" facts, for Settings.

use serde::Serialize;
use windows::Win32::System::SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use winreg::{RegKey, enums::HKEY_LOCAL_MACHINE};

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    pub device: String,
    pub os: String,
    pub cpu: String,
    pub gpu: String,
    pub memory: String,
    pub uptime: String,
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
    fn this_pc_describes_itself() {
        let info = system_info();
        assert!(info.os.starts_with("Windows"), "{}", info.os);
        assert!(!info.cpu.is_empty() && !info.memory.is_empty() && !info.device.is_empty());
    }
}
