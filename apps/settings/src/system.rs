//! What Windows says about itself, for the panels of settings that are Windows' own: Macify shows the current state
//! read through documented APIs and opens Windows' page to change it (PLAN.md section 9.11). No switch here pretends
//! to change anything it cannot.

use macify_ui::{Color, Symbol};
use windows::{
    Devices::Radios::{Radio, RadioKind, RadioState},
    Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation},
    Win32::{
        Foundation::{LPARAM, RECT},
        Globalization::{GetLocaleInfoW, LOCALE_SLOCALIZEDDISPLAYNAME},
        Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW},
        System::{
            Com::{COINIT_MULTITHREADED, CoInitializeEx},
            Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
        },
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::GetKeyboardLayoutList,
            WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON, SPI_GETDESKWALLPAPER, SPI_GETMOUSE, SPI_GETMOUSESPEED, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW},
        },
    },
    core::{BOOL, PCWSTR},
};

/// One of Windows' own settings pages, as Macify shows it.
#[derive(Debug)]
pub struct Page {
    pub id: &'static str,
    pub title: &'static str,
    pub symbol: Symbol,
    pub color: Color,
    /// Windows' page.
    pub target: &'static str,
    pub keywords: &'static str,
}

const fn page(id: &'static str, title: &'static str, symbol: Symbol, color: Color, target: &'static str, keywords: &'static str) -> Page {
    Page { id, title, symbol, color, target, keywords }
}

const BLUE: Color = Color::rgb(10, 132, 255);
const GREY: Color = Color::rgb(142, 142, 147);

pub const PAGES: [Page; 10] = [
    page("wifi", "Wi-Fi", Symbol::Wifi, BLUE, "ms-settings:network-wifi", "wireless network internet"),
    page("bluetooth", "Bluetooth", Symbol::Bluetooth, BLUE, "ms-settings:bluetooth", "wireless devices headphones"),
    page("network", "Network", Symbol::Network, BLUE, "ms-settings:network-status", "internet ethernet vpn connection"),
    page("battery", "Battery", Symbol::Battery, Color::rgb(52, 199, 89), "ms-settings:batterysaver", "power charge energy"),
    page("displays", "Displays", Symbol::Display, BLUE, "ms-settings:display", "monitor resolution scale refresh brightness night light"),
    page("wallpaper", "Wallpaper", Symbol::Picture, Color::rgb(90, 200, 250), "ms-settings:personalization-background", "background desktop picture"),
    page("sound", "Sound", Symbol::Speaker, Color::rgb(255, 55, 95), "ms-settings:sound", "volume output input speakers microphone"),
    page("keyboard", "Keyboard", Symbol::Keyboard, GREY, "ms-settings:typing", "typing layout language input"),
    page("mouse", "Mouse", Symbol::Mouse, GREY, "ms-settings:mousetouchpad", "pointer speed scroll touchpad"),
    page("users", "Users", Symbol::Person, GREY, "ms-settings:yourinfo", "account sign in profile"),
];

pub fn find(id: &str) -> Option<&'static Page> {
    PAGES.iter().find(|page| page.id == id)
}

/// A label (translated when shown) and its value (names stay as Windows gives them).
pub type Facts = Vec<(String, String)>;

fn com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

fn radios() -> Vec<Radio> {
    com();
    Radio::GetRadiosAsync().ok().and_then(|operation| operation.join().ok()).map(|list| list.into_iter().collect()).unwrap_or_default()
}

fn radio_on(kind: RadioKind) -> Option<bool> {
    radios().iter().find(|radio| radio.Kind().is_ok_and(|found| found == kind)).map(|radio| radio.State().is_ok_and(|state| state == RadioState::On))
}

fn power() -> SYSTEM_POWER_STATUS {
    let mut status = SYSTEM_POWER_STATUS::default();
    let _ = unsafe { GetSystemPowerStatus(&mut status) };
    status
}

fn has_battery() -> bool {
    let flag = power().BatteryFlag;
    flag != 255 && flag & 128 == 0
}

/// The pages this PC has something for. May take a moment (asks the radios).
pub fn available() -> Vec<&'static str> {
    let radios = radios();
    let has = |kind: RadioKind| radios.iter().any(|radio| radio.Kind().is_ok_and(|found| found == kind));
    PAGES
        .iter()
        .map(|page| page.id)
        .filter(|&id| match id {
            "wifi" => has(RadioKind::WiFi),
            "bluetooth" => has(RadioKind::Bluetooth),
            "battery" => has_battery(),
            _ => true,
        })
        .collect()
}

fn on_off(on: bool) -> String {
    (if on { "On" } else { "Off" }).into()
}

fn yes_no(yes: bool) -> String {
    (if yes { "Yes" } else { "No" }).into()
}

fn fact(label: impl Into<String>, value: impl Into<String>) -> (String, String) {
    (label.into(), value.into())
}

fn network(facts: &mut Facts) {
    com();
    let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else {
        facts.push(fact("Status", "Not connected"));
        return;
    };
    facts.push(fact("Status", "Connected"));
    if let Ok(name) = profile.ProfileName() {
        facts.push(fact("Network name", name.to_string()));
    }
    let kind = if profile.IsWlanConnectionProfile().unwrap_or(false) {
        "Wi-Fi"
    } else if profile.IsWwanConnectionProfile().unwrap_or(false) {
        "Mobile data"
    } else {
        "Ethernet"
    };
    facts.push(fact("Connection", kind));
    let internet = profile.GetNetworkConnectivityLevel().is_ok_and(|level| level == NetworkConnectivityLevel::InternetAccess);
    facts.push(fact("Internet access", yes_no(internet)));
}

fn wifi(facts: &mut Facts) {
    facts.push(fact("Wi-Fi", radio_on(RadioKind::WiFi).map_or_else(|| "—".into(), on_off)));
    let ssid = NetworkInformation::GetInternetConnectionProfile()
        .and_then(|profile| profile.WlanConnectionProfileDetails())
        .and_then(|details| details.GetConnectedSsid());
    facts.push(fact("Network name", ssid.map_or_else(|_| "Not connected".into(), |name| name.to_string())));
}

struct Monitor {
    primary: bool,
    width: u32,
    height: u32,
    hertz: u32,
    scale: u32,
}

fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
        unsafe {
            let out = &mut *(out.0 as *mut Vec<Monitor>);
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(monitor, (&raw mut info).cast()).as_bool() {
                let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
                if EnumDisplaySettingsW(PCWSTR(info.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode).as_bool() {
                    let (mut x, mut y) = (96, 96);
                    let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
                    // MONITORINFOF_PRIMARY
                    out.push(Monitor { primary: info.monitorInfo.dwFlags & 1 != 0, width: mode.dmPelsWidth, height: mode.dmPelsHeight, hertz: mode.dmDisplayFrequency, scale: x * 100 / 96 });
                }
            }
        }
        true.into()
    }
    let mut found: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM((&raw mut found) as isize));
    }
    found.sort_by_key(|monitor| !monitor.primary);
    found
}

fn displays(facts: &mut Facts) {
    for (index, monitor) in monitors().iter().enumerate() {
        let name = if monitor.primary { "Main display".to_owned() } else { format!("Display {}", index + 1) };
        facts.push(fact(name, format!("{} × {}, {} Hz, {}%", monitor.width, monitor.height, monitor.hertz, monitor.scale)));
    }
}

fn locale_name(language: u16) -> Option<String> {
    let mut text = [0u16; 128];
    let len = unsafe { GetLocaleInfoW(u32::from(language), LOCALE_SLOCALIZEDDISPLAYNAME, Some(&mut text)) };
    (len > 1).then(|| String::from_utf16_lossy(&text[..len as usize - 1]))
}

fn keyboard(facts: &mut Facts) {
    let mut layouts = [Default::default(); 16];
    let count = unsafe { GetKeyboardLayoutList(Some(&mut layouts)) }.clamp(0, 16) as usize;
    let mut names: Vec<String> = layouts[..count].iter().filter_map(|layout: &windows::Win32::UI::Input::KeyboardAndMouse::HKL| locale_name(layout.0 as usize as u16)).collect();
    names.dedup();
    for (index, name) in names.into_iter().enumerate() {
        facts.push(fact(if index == 0 { "Input languages" } else { "" }, name));
    }
}

fn mouse(facts: &mut Facts) {
    let (mut speed, mut precision) = (10u32, [0u32; 3]);
    unsafe {
        let none = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
        let _ = SystemParametersInfoW(SPI_GETMOUSESPEED, 0, Some((&raw mut speed).cast()), none);
        let _ = SystemParametersInfoW(SPI_GETMOUSE, 0, Some(precision.as_mut_ptr().cast()), none);
    }
    facts.push(fact("Pointer speed", format!("{speed} / 20")));
    facts.push(fact("Enhance pointer precision", on_off(precision[2] != 0)));
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    facts.push(fact("Primary button", if swapped { "Right" } else { "Left" }));
}

fn wallpaper(facts: &mut Facts) {
    let mut path = [0u16; 260];
    let read = unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, path.len() as u32, Some(path.as_mut_ptr().cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    let end = path.iter().position(|&c| c == 0).unwrap_or(path.len());
    let path = String::from_utf16_lossy(&path[..end]);
    let name = std::path::Path::new(&path).file_name().map(|name| name.to_string_lossy().into_owned());
    facts.push(fact("Picture", match name {
        Some(name) if read.is_ok() => name,
        _ => "Solid color".into(),
    }));
}

fn sound(facts: &mut Facts) {
    let (outputs, inputs) = macify_audio::devices();
    let used = |devices: Vec<macify_audio::Device>| devices.into_iter().find(|device| device.default).map_or_else(|| "—".to_owned(), |device| device.name);
    facts.push(fact("Output", used(outputs)));
    facts.push(fact("Input", used(inputs)));
}

fn battery(facts: &mut Facts) {
    let status = power();
    if status.BatteryLifePercent <= 100 {
        facts.push(fact("Level", format!("{}%", status.BatteryLifePercent)));
    }
    let source = if status.BatteryFlag & 8 != 0 {
        "Charging"
    } else if status.ACLineStatus == 1 {
        "Plugged in"
    } else {
        "On battery"
    };
    facts.push(fact("Power", source));
}

/// The state of a page right now. May take a moment.
pub fn read(id: &str) -> Facts {
    let mut facts = Facts::new();
    match id {
        "wifi" => wifi(&mut facts),
        "bluetooth" => facts.push(fact("Bluetooth", radio_on(RadioKind::Bluetooth).map_or_else(|| "—".into(), on_off))),
        "network" => network(&mut facts),
        "battery" => battery(&mut facts),
        "displays" => displays(&mut facts),
        "wallpaper" => wallpaper(&mut facts),
        "sound" => sound(&mut facts),
        "keyboard" => keyboard(&mut facts),
        "mouse" => mouse(&mut facts),
        "users" => {
            facts.push(fact("User name", std::env::var("USERNAME").unwrap_or_default()));
            facts.push(fact("Computer", std::env::var("COMPUTERNAME").unwrap_or_default()));
        }
        _ => {}
    }
    facts
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reading this machine's state: nothing is changed.
    #[test]
    fn every_page_reads_something_on_this_machine() {
        let available = available();
        assert!(available.contains(&"displays") && available.contains(&"mouse"));
        for id in available {
            let facts = read(id);
            assert!(!facts.is_empty(), "{id} read nothing");
            assert!(facts.iter().all(|(_, value)| !value.is_empty()), "{id}: {facts:?}");
        }
    }

    #[test]
    fn pages_are_unique_and_open_windows_settings() {
        for page in &PAGES {
            assert_eq!(PAGES.iter().filter(|other| other.id == page.id).count(), 1);
            assert!(page.target.starts_with("ms-settings:"), "{}", page.target);
        }
    }
}
