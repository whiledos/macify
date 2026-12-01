//! Windows' sound, for the Sound panel and Settings: which output and microphone Windows uses (switched like its
//! Sound settings do, for every role), their levels, and a level for every app that plays sound. An app's level is
//! Windows' own per-app level: a share of the output's level, so 100 % plays as loud as the output is set.
//!
//! Every function talks to Core Audio on the calling thread and may take a few milliseconds: call them off the
//! drawing thread.

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use serde::Serialize;
use windows::{
    Win32::{
        Foundation::{CloseHandle, PROPERTYKEY, S_OK},
        Media::Audio::{
            Endpoints::{IAudioEndpointVolume, IAudioMeterInformation},
            *,
        },
        System::{
            Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, STGM_READ},
            Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
        },
    },
    core::{GUID, HSTRING, Interface, PCWSTR, PWSTR, Result},
};

/// IPolicyConfig (Windows 7 and later). Undocumented but stable: it is how every audio switcher sets the default
/// device. Only `SetDefaultEndpoint` is used; the other slots keep the vtable in order.
#[allow(non_snake_case, dead_code)]
mod policy {
    use windows::{
        Win32::{Foundation::PROPERTYKEY, Media::Audio::ERole},
        core::{HRESULT, IUnknown, IUnknown_Vtbl, PCWSTR, interface},
    };

    #[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    pub unsafe trait IPolicyConfig: IUnknown {
        fn GetMixFormat(&self, device: PCWSTR, format: *mut *mut core::ffi::c_void) -> HRESULT;
        fn GetDeviceFormat(&self, device: PCWSTR, default: i32, format: *mut *mut core::ffi::c_void) -> HRESULT;
        fn ResetDeviceFormat(&self, device: PCWSTR) -> HRESULT;
        fn SetDeviceFormat(&self, device: PCWSTR, endpoint: *mut core::ffi::c_void, mix: *mut core::ffi::c_void) -> HRESULT;
        fn GetProcessingPeriod(&self, device: PCWSTR, default: i32, period: *mut i64, minimum: *mut i64) -> HRESULT;
        fn SetProcessingPeriod(&self, device: PCWSTR, period: *mut i64) -> HRESULT;
        fn GetShareMode(&self, device: PCWSTR, mode: *mut core::ffi::c_void) -> HRESULT;
        fn SetShareMode(&self, device: PCWSTR, mode: *mut core::ffi::c_void) -> HRESULT;
        fn GetPropertyValue(&self, device: PCWSTR, store: i32, key: *const PROPERTYKEY, value: *mut core::ffi::c_void) -> HRESULT;
        fn SetPropertyValue(&self, device: PCWSTR, store: i32, key: *const PROPERTYKEY, value: *mut core::ffi::c_void) -> HRESULT;
        fn SetDefaultEndpoint(&self, device: PCWSTR, role: ERole) -> HRESULT;
        fn SetEndpointVisibility(&self, device: PCWSTR, visible: i32) -> HRESULT;
    }

    /// Make `device` the default endpoint for `role`.
    pub fn set_default(policy: &IPolicyConfig, device: PCWSTR, role: ERole) -> windows::core::Result<()> {
        unsafe { policy.SetDefaultEndpoint(device, role).ok() }
    }
}

const POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

/// What a device is, from its name: the symbol of its row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Speaker,
    Headphones,
    Display,
    Controller,
    Microphone,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    pub name: String,
    pub default: bool,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct App {
    /// The program's path ("" for the system sounds): what the level is set by.
    pub key: String,
    pub name: String,
    /// The share of the output's level, 0 .. 1.
    pub volume: f32,
    pub muted: bool,
    /// What it plays right now, 0 .. 1 (scaled by its level, like Windows' own meters).
    pub peak: f32,
    pub active: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub outputs: Vec<Device>,
    pub inputs: Vec<Device>,
    pub volume: Option<f32>,
    pub muted: bool,
    pub peak: f32,
    pub mic_volume: Option<f32>,
    pub mic_muted: bool,
    pub apps: Vec<App>,
}

fn com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

fn enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn id_of(device: &IMMDevice) -> Option<String> {
    unsafe {
        let id = device.GetId().ok()?;
        let text = id.to_string().ok();
        CoTaskMemFree(Some(id.0 as _));
        text
    }
}

fn name_of(device: &IMMDevice) -> String {
    // PKEY_Device_FriendlyName {a45c254e-df1c-4efd-8020-67d146a850e0}, 14
    let key = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };
    unsafe { device.OpenPropertyStore(STGM_READ).and_then(|store| store.GetValue(&key)).map(|value| value.to_string()).unwrap_or_default() }
}

pub fn kind_of(name: &str, input: bool) -> Kind {
    let n = name.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|word| n.contains(word));
    if input {
        Kind::Microphone
    } else if any(&["headphone", "headset", "earbuds", "buds", "airpods", "наушники", "навушники"]) {
        Kind::Headphones
    } else if any(&["display", "monitor", "hdmi", "displayport", " tv", "nvidia high definition"]) {
        Kind::Display
    } else if any(&["controller", "gamepad", "xbox", "dualsense", "dualshock"]) {
        Kind::Controller
    } else {
        Kind::Speaker
    }
}

fn flow(input: bool) -> EDataFlow {
    if input { eCapture } else { eRender }
}

fn default_device(enumerator: &IMMDeviceEnumerator, input: bool) -> Option<IMMDevice> {
    unsafe { enumerator.GetDefaultAudioEndpoint(flow(input), eMultimedia).ok() }
}

fn list(enumerator: &IMMDeviceEnumerator, input: bool) -> Vec<Device> {
    let default = default_device(enumerator, input).and_then(|device| id_of(&device));
    let mut out = Vec::new();
    unsafe {
        let Ok(all) = enumerator.EnumAudioEndpoints(flow(input), DEVICE_STATE_ACTIVE) else { return out };
        for index in 0..all.GetCount().unwrap_or(0) {
            let Ok(device) = all.Item(index) else { continue };
            let Some(id) = id_of(&device) else { continue };
            let name = name_of(&device);
            out.push(Device { default: default.as_deref() == Some(id.as_str()), kind: kind_of(&name, input), name, id });
        }
    }
    out
}

fn endpoint(input: bool) -> Option<IAudioEndpointVolume> {
    let device = default_device(&enumerator().ok()?, input)?;
    unsafe { device.Activate(CLSCTX_ALL, None).ok() }
}

/// The program a process runs, as a path.
fn program(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut text = [0u16; 1024];
        let mut len = text.len() as u32;
        let path = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(text.as_mut_ptr()), &mut len).ok().map(|_| String::from_utf16_lossy(&text[..len as usize]));
        let _ = CloseHandle(process);
        path
    }
}

/// The name an app is shown with (its file description), kept: a panel asks twice a second.
fn display_name(path: &str) -> String {
    static NAMES: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    names.get_or_insert_with(HashMap::new).entry(path.to_owned()).or_insert_with(|| macify_winshell::apps::name(path)).clone()
}

/// The sessions of the output, each with the program it belongs to ("" for the system sounds).
fn sessions(device: &IMMDevice) -> Vec<(String, IAudioSessionControl)> {
    let mut out = Vec::new();
    unsafe {
        let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { return out };
        let Ok(all) = manager.GetSessionEnumerator() else { return out };
        for index in 0..all.GetCount().unwrap_or(0) {
            let Ok(session) = all.GetSession(index) else { continue };
            if session.GetState().is_ok_and(|state| state == AudioSessionStateExpired) {
                continue;
            }
            let Ok(full) = session.cast::<IAudioSessionControl2>() else { continue };
            let key = if full.IsSystemSoundsSession() == S_OK {
                String::new()
            } else {
                match full.GetProcessId().ok().filter(|&pid| pid != 0).and_then(program) {
                    Some(path) => path,
                    None => continue,
                }
            };
            out.push((key, session));
        }
    }
    out
}

/// What plays now first, then by name; the system sounds last.
pub fn sort_apps(apps: &mut [App]) {
    apps.sort_by_cached_key(|app| (app.key.is_empty(), !app.active, app.name.to_lowercase()));
}

fn apps(device: &IMMDevice) -> Vec<App> {
    let mut out: Vec<App> = Vec::new();
    for (key, session) in sessions(device) {
        let volume = session.cast::<ISimpleAudioVolume>().ok();
        let level = volume.as_ref().and_then(|v| unsafe { v.GetMasterVolume().ok() }).unwrap_or(1.0);
        let muted = volume.as_ref().and_then(|v| unsafe { v.GetMute().ok() }).is_some_and(|m| m.as_bool());
        let peak = session.cast::<IAudioMeterInformation>().ok().and_then(|m| unsafe { m.GetPeakValue().ok() }).unwrap_or(0.0);
        let active = unsafe { session.GetState() }.is_ok_and(|state| state == AudioSessionStateActive);
        // a program with several sessions (a browser's tabs) is one row
        if let Some(app) = out.iter_mut().find(|app| app.key.eq_ignore_ascii_case(&key)) {
            app.peak = app.peak.max(peak);
            app.active |= active;
            app.muted &= muted;
            continue;
        }
        let name = if key.is_empty() { "System Sounds".to_owned() } else { display_name(&key) };
        out.push(App { key, name, volume: level, muted, peak, active });
    }
    sort_apps(&mut out);
    out
}

/// Only the devices and which are used (Settings).
pub fn devices() -> (Vec<Device>, Vec<Device>) {
    com();
    let Ok(enumerator) = enumerator() else { return Default::default() };
    (list(&enumerator, false), list(&enumerator, true))
}

/// Everything the Sound panel shows.
pub fn state() -> State {
    com();
    let Ok(enumerator) = enumerator() else { return State::default() };
    let mut state = State { outputs: list(&enumerator, false), inputs: list(&enumerator, true), ..State::default() };
    if let Some(output) = default_device(&enumerator, false) {
        unsafe {
            if let Ok(volume) = output.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                state.volume = volume.GetMasterVolumeLevelScalar().ok();
                state.muted = volume.GetMute().is_ok_and(|m| m.as_bool());
            }
            if let Ok(meter) = output.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None) {
                state.peak = meter.GetPeakValue().unwrap_or(0.0);
            }
        }
        state.apps = apps(&output);
    }
    if let Some(volume) = endpoint(true) {
        unsafe {
            state.mic_volume = volume.GetMasterVolumeLevelScalar().ok();
            state.mic_muted = volume.GetMute().is_ok_and(|m| m.as_bool());
        }
    }
    state
}

/// Make a device the default output (or microphone) for every role: what plays now moves to it.
pub fn set_default(id: &str) -> Result<()> {
    com();
    unsafe {
        let policy: policy::IPolicyConfig = CoCreateInstance(&POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)?;
        let id = HSTRING::from(id);
        for role in [eConsole, eMultimedia, eCommunications] {
            policy::set_default(&policy, PCWSTR(id.as_ptr()), role)?;
        }
    }
    Ok(())
}

/// The level of the output (or microphone); raising it also unmutes.
pub fn set_volume(level: f32, input: bool) {
    com();
    if let Some(volume) = endpoint(input) {
        unsafe {
            let _ = volume.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null());
            if level > 0.0 {
                let _ = volume.SetMute(false, std::ptr::null());
            }
        }
    }
}

pub fn set_mute(muted: bool, input: bool) {
    com();
    if let Some(volume) = endpoint(input) {
        let _ = unsafe { volume.SetMute(muted, std::ptr::null()) };
    }
}

/// Every session of the program `key`.
fn each_session(key: &str, act: impl Fn(&ISimpleAudioVolume)) {
    com();
    let Some(output) = enumerator().ok().and_then(|enumerator| default_device(&enumerator, false)) else { return };
    for (_, session) in sessions(&output).into_iter().filter(|(own, _)| own.eq_ignore_ascii_case(key)) {
        if let Ok(volume) = session.cast::<ISimpleAudioVolume>() {
            act(&volume);
        }
    }
}

pub fn set_app_volume(key: &str, level: f32) {
    each_session(key, |volume| unsafe {
        let _ = volume.SetMasterVolume(level.clamp(0.0, 1.0), std::ptr::null());
        if level > 0.0 {
            let _ = volume.SetMute(false, std::ptr::null());
        }
    });
}

pub fn set_app_mute(key: &str, muted: bool) {
    each_session(key, |volume| unsafe {
        let _ = volume.SetMute(muted, std::ptr::null());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_is_known_by_its_name() {
        assert_eq!(kind_of("Headphones (Realtek)", false), Kind::Headphones);
        assert_eq!(kind_of("Наушники (USB Audio)", false), Kind::Headphones);
        assert_eq!(kind_of("LG TV (NVIDIA High Definition Audio)", false), Kind::Display);
        assert_eq!(kind_of("Speakers (Realtek)", false), Kind::Speaker);
        assert_eq!(kind_of("Wireless Controller", false), Kind::Controller);
        assert_eq!(kind_of("Headset Microphone", true), Kind::Microphone);
    }

    #[test]
    fn playing_apps_come_first_and_the_system_sounds_last() {
        let app = |key: &str, name: &str, active| App { key: key.into(), name: name.into(), volume: 1.0, muted: false, peak: 0.0, active };
        let mut apps = vec![app("", "System Sounds", true), app("b", "beta", false), app("z", "Zeta", true), app("a", "alpha", false)];
        sort_apps(&mut apps);
        assert_eq!(apps.iter().map(|app| app.name.as_str()).collect::<Vec<_>>(), ["Zeta", "alpha", "beta", "System Sounds"]);
    }

    /// Reading the sound system of this machine: no level or device is changed.
    #[test]
    fn this_machine_has_a_readable_sound_system() {
        let state = state();
        assert!(state.outputs.iter().filter(|device| device.default).count() <= 1);
        assert!(state.volume.is_none_or(|volume| (0.0..=1.0).contains(&volume)));
    }
}
