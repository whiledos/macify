//! The Sound panel: what the Volume icon of the menu bar opens. The level of the output, which output and which
//! microphone Windows uses (switched like the Sound settings of Windows do, for every role), the level of the
//! microphone, and a level for every app that plays sound. An app's level is Windows' own per-app level: a share of
//! the output's level, so 100 % plays as loud as the output is set and 50 % half as loud.

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use macify_core::log;
use serde::Serialize;
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use windows::{
    Win32::{
        Foundation::{CloseHandle, PROPERTYKEY, S_OK},
        Media::Audio::{Endpoints::{IAudioEndpointVolume, IAudioMeterInformation}, *},
        System::{
            Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, STGM_READ},
            Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
        },
    },
    core::{GUID, HSTRING, Interface, PCWSTR, PWSTR, Result},
};

const LABEL: &str = "sound";
const WIDTH: f64 = 340.0;
/// How long the page's exit animation runs before the window hides (sound.css `panel-out`).
const LEAVE_MS: u64 = 170;

// ---- Windows' audio policy: the interface its Sound settings use to pick the default device -----------------------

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
use policy::IPolicyConfig;

const POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

// ---- what the page gets ----------------------------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    id: String,
    name: String,
    default: bool,
    /// "speaker", "headphones", "display", "controller" or "microphone": the symbol of the row.
    kind: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct App {
    /// The program's path ("" for the system sounds): what the level is set by.
    key: String,
    name: String,
    /// The share of the output's level, 0 .. 1.
    volume: f32,
    muted: bool,
    /// What it plays right now, 0 .. 1 (scaled by its level, like Windows' own meters).
    peak: f32,
    active: bool,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct State {
    outputs: Vec<Device>,
    inputs: Vec<Device>,
    volume: Option<f32>,
    muted: bool,
    peak: f32,
    mic_volume: Option<f32>,
    mic_muted: bool,
    apps: Vec<App>,
}

// ---- Core Audio ------------------------------------------------------------------------------------------------------

fn com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

fn devices() -> Result<IMMDeviceEnumerator> {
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
    unsafe {
        device.OpenPropertyStore(STGM_READ).and_then(|store| store.GetValue(&key)).map(|value| value.to_string()).unwrap_or_default()
    }
}

/// The symbol for a device, from its name.
fn kind_of(name: &str, input: bool) -> &'static str {
    let n = name.to_lowercase();
    if input {
        "microphone"
    } else if ["headphone", "headset", "earbuds", "buds", "airpods", "наушники", "навушники"].iter().any(|k| n.contains(k)) {
        "headphones"
    } else if ["display", "monitor", "hdmi", "displayport", " tv", "nvidia high definition"].iter().any(|k| n.contains(k)) {
        "display"
    } else if ["controller", "gamepad", "xbox", "dualsense", "dualshock"].iter().any(|k| n.contains(k)) {
        "controller"
    } else {
        "speaker"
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
    let device = default_device(&devices().ok()?, input)?;
    unsafe { device.Activate(CLSCTX_ALL, None).ok() }
}

/// The program a process runs, as a path.
fn program(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut text = [0u16; 1024];
        let mut len = text.len() as u32;
        let path = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(text.as_mut_ptr()), &mut len)
            .ok()
            .map(|_| String::from_utf16_lossy(&text[..len as usize]));
        let _ = CloseHandle(process);
        path
    }
}

/// The name an app is shown with (its file description), kept: the panel asks twice a second.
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
    // what plays now first, then by name; the system sounds last
    out.sort_by(|a, b| (a.key.is_empty(), !a.active, a.name.to_lowercase()).cmp(&(b.key.is_empty(), !b.active, b.name.to_lowercase())));
    out
}

fn read_state() -> State {
    com();
    let Ok(enumerator) = devices() else { return State::default() };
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

// ---- commands --------------------------------------------------------------------------------------------------------

#[tauri::command]
pub async fn sound_state() -> State {
    tauri::async_runtime::spawn_blocking(read_state).await.unwrap_or_default()
}

/// Make a device the default output (or microphone) for every role: what plays now moves to it.
#[tauri::command]
pub async fn sound_set_default(id: String) -> std::result::Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        com();
        unsafe {
            let policy: IPolicyConfig = CoCreateInstance(&POLICY_CONFIG_CLIENT, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
            let id = HSTRING::from(id);
            for role in [eConsole, eMultimedia, eCommunications] {
                policy::set_default(&policy, PCWSTR(id.as_ptr()), role).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn sound_set_volume(level: f32, input: bool) {
    let _ = tauri::async_runtime::spawn_blocking(move || {
        com();
        if let Some(volume) = endpoint(input) {
            unsafe {
                let _ = volume.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null());
                if level > 0.0 {
                    let _ = volume.SetMute(false, std::ptr::null());
                }
            }
        }
    })
    .await;
}

#[tauri::command]
pub async fn sound_set_mute(muted: bool, input: bool) {
    let _ = tauri::async_runtime::spawn_blocking(move || {
        com();
        if let Some(volume) = endpoint(input) {
            let _ = unsafe { volume.SetMute(muted, std::ptr::null()) };
        }
    })
    .await;
}

/// Set an app's level (a share of the output's) or mute it: every session of that program.
fn each_session(key: &str, act: impl Fn(&ISimpleAudioVolume)) {
    com();
    let Some(output) = devices().ok().and_then(|enumerator| default_device(&enumerator, false)) else { return };
    for (_, session) in sessions(&output).into_iter().filter(|(own, _)| own.eq_ignore_ascii_case(key)) {
        if let Ok(volume) = session.cast::<ISimpleAudioVolume>() {
            act(&volume);
        }
    }
}

#[tauri::command]
pub async fn sound_set_app_volume(key: String, level: f32) {
    let _ = tauri::async_runtime::spawn_blocking(move || {
        each_session(&key, |volume| unsafe {
            let _ = volume.SetMasterVolume(level.clamp(0.0, 1.0), std::ptr::null());
            if level > 0.0 {
                let _ = volume.SetMute(false, std::ptr::null());
            }
        })
    })
    .await;
}

#[tauri::command]
pub async fn sound_set_app_mute(key: String, muted: bool) {
    let _ = tauri::async_runtime::spawn_blocking(move || each_session(&key, |volume| unsafe {
        let _ = volume.SetMute(muted, std::ptr::null());
    }))
    .await;
}

/// The page fits the window to what it shows.
#[tauri::command]
pub fn sound_fit(window: tauri::WebviewWindow, height: f64) {
    if height.is_finite() {
        let _ = window.set_size(LogicalSize::new(WIDTH, height.clamp(120.0, 900.0)));
    }
}

#[tauri::command]
pub fn sound_hide(app: AppHandle) {
    leave(&app);
}

#[tauri::command]
pub fn sound_settings(app: AppHandle) {
    leave(&app);
    macify_winshell::apps::open("ms-settings:sound");
}

fn leave(app: &AppHandle) {
    let _ = app.emit_to(LABEL, "sound:leave", ());
    let later = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(LEAVE_MS));
        if let Some(window) = later.get_webview_window(LABEL) {
            let _ = window.hide();
        }
    });
}

/// Under the Volume icon: its right edge at `x`, its top at `y` (screen pixels).
fn place(window: &tauri::WebviewWindow, x: i32, y: i32) {
    let scale = window.scale_factor().unwrap_or(1.0);
    let wide = (WIDTH * scale) as i32;
    let left = window
        .primary_monitor()
        .ok()
        .flatten()
        .map_or(x - wide, |monitor| (x - wide).clamp(monitor.position().x + 4, monitor.position().x + monitor.size().width as i32 - wide - 4));
    let _ = window.set_position(PhysicalPosition::new(left, y));
}

/// Show the Sound panel at the Volume icon; the same call again hides it.
pub fn toggle(app: &AppHandle, x: i32, y: i32) {
    let app = app.clone();
    std::thread::spawn(move || {
        if let Some(window) = app.get_webview_window(LABEL) {
            if window.is_visible().unwrap_or(false) {
                leave(&app);
                return;
            }
            place(&window, x, y);
            let _ = app.emit_to(LABEL, "sound:show", ());
            std::thread::sleep(Duration::from_millis(30));
            let _ = window.show();
            let _ = window.set_focus();
            return;
        }
        let built = WebviewWindowBuilder::new(&app, LABEL, WebviewUrl::App("sound/index.html".into()))
            .title("Sound")
            .inner_size(WIDTH, 420.0)
            .transparent(true)
            .decorations(false)
            .shadow(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .visible(false)
            .focused(true)
            .build();
        match built {
            Ok(window) => {
                place(&window, x, y);
                let _ = window.show();
                let _ = window.set_focus();
                let handle = app.clone();
                window.on_window_event(move |event| {
                    if let WindowEvent::Focused(false) = event {
                        leave(&handle);
                    }
                });
            }
            Err(error) => log::error(format!("could not open the Sound panel: {error}")),
        }
    });
}
