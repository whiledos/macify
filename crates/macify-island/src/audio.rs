//! Core Audio (WASAPI) helpers and the output-side worker:
//! master volume / mute, the level meter that drives the waveform, and output device changes.

use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use serde_json::json;
use tauri::{AppHandle, Emitter};
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ};
use windows::core::Result;

use crate::state::State;

pub fn com_init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

/// The device enumerator. It holds no state, so a worker that looks at the devices again and again creates it once.
pub fn device_enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

pub fn default_endpoint_in(enumerator: &IMMDeviceEnumerator, flow: EDataFlow) -> Result<IMMDevice> {
    unsafe { enumerator.GetDefaultAudioEndpoint(flow, eMultimedia) }
}

pub fn default_endpoint(flow: EDataFlow) -> Result<IMMDevice> {
    default_endpoint_in(&device_enumerator()?, flow)
}

pub fn endpoint_volume(dev: &IMMDevice) -> Result<IAudioEndpointVolume> {
    unsafe { dev.Activate(CLSCTX_ALL, None) }
}

pub fn endpoint_meter(dev: &IMMDevice) -> Result<IAudioMeterInformation> {
    unsafe { dev.Activate(CLSCTX_ALL, None) }
}

pub fn friendly_name(dev: &IMMDevice) -> Option<String> {
    use windows::Win32::Foundation::PROPERTYKEY;
    // PKEY_Device_FriendlyName {a45c254e-df1c-4efd-8020-67d146a850e0}, 14
    let key = PROPERTYKEY {
        fmtid: windows::core::GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };
    unsafe {
        let store = dev.OpenPropertyStore(STGM_READ).ok()?;
        let value = store.GetValue(&key).ok()?;
        let text = value.to_string();
        (!text.is_empty()).then_some(text)
    }
}

/// Classify an output endpoint by its name, for the connect pop-up icon.
fn device_kind(name: &str) -> &'static str {
    let n = name.to_lowercase();
    if ["headphone", "headset", "earbuds", "buds", "airpods", "wh-1000", "wf-1000", "Ð½Ð°ÑƒÑˆÐ½Ð¸ÐºÐ¸"].iter().any(|k| n.contains(k)) {
        "headphones"
    } else if ["display", "monitor", "hdmi", "displayport", "tv"].iter().any(|k| n.contains(k)) {
        "display"
    } else if ["controller", "gamepad", "xbox", "dualsense", "dualshock"].iter().any(|k| n.contains(k)) {
        "controller"
    } else {
        "speaker"
    }
}

pub fn volume_json(vol: &IAudioEndpointVolume, show: bool) -> Option<serde_json::Value> {
    unsafe {
        let level = vol.GetMasterVolumeLevelScalar().ok()?;
        let muted = vol.GetMute().ok()?.as_bool();
        Some(json!({ "level": level, "muted": muted, "show": show }))
    }
}

pub fn emit_volume_snapshot(app: &AppHandle) {
    if let Some(v) = default_endpoint(eRender).and_then(|d| endpoint_volume(&d)).ok().and_then(|v| volume_json(&v, false)) {
        let _ = app.emit("volume", v);
    }
}

/// `set_volume` command: level is 0..1.
pub fn set_volume(level: f32) {
    com_init();
    if let Ok(vol) = default_endpoint(eRender).and_then(|d| endpoint_volume(&d)) {
        unsafe {
            let _ = vol.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null());
            if level > 0.0 {
                let _ = vol.SetMute(false, std::ptr::null());
            }
        }
    }
}

/// Toggle mute on the default endpoint of the given flow (render = speakers, capture = microphone).
pub fn toggle_mute(flow: EDataFlow) {
    com_init();
    if let Ok(vol) = default_endpoint(flow).and_then(|d| endpoint_volume(&d)) {
        unsafe {
            let muted = vol.GetMute().map(|m| m.as_bool()).unwrap_or(false);
            let _ = vol.SetMute(!muted, std::ptr::null());
        }
    }
}

/// Whether this endpoint is muted (false when that cannot be read).
pub fn muted(device: &IMMDevice) -> bool {
    endpoint_volume(device).ok().and_then(|v| unsafe { v.GetMute().ok() }).is_some_and(|m| m.as_bool())
}

pub fn is_muted(flow: EDataFlow) -> bool {
    default_endpoint(flow).is_ok_and(|device| muted(&device))
}

pub fn spawn(app: AppHandle, st: State) {
    thread::Builder::new()
        .name("islet-audio".into())
        .spawn(move || run(app, st))
        .expect("spawn audio thread");
}

fn run(app: AppHandle, st: State) {
    com_init();
    let mut tick: u64 = 0;
    let enumerator = device_enumerator().ok();
    let device = enumerator.as_ref().and_then(|enumerator| default_endpoint_in(enumerator, eRender).ok());
    let mut vol = device.as_ref().and_then(|d| endpoint_volume(d).ok());
    let mut meter = device.as_ref().and_then(|d| endpoint_meter(d).ok());
    let mut name = device.as_ref().and_then(friendly_name);
    let mut last_volume = String::new();
    let mut first_device = true;

    loop {
        thread::sleep(Duration::from_millis(33));
        tick += 1;
        if !st.ready.load(Ordering::Relaxed) {
            continue;
        }

        // Output device changes (re-resolve the default endpoint every ~1 s).
        if tick % 30 == 0 {
            if let Some(dev) = enumerator.as_ref().and_then(|enumerator| default_endpoint_in(enumerator, eRender).ok()) {
                let new_name = friendly_name(&dev);
                if new_name != name {
                    if !first_device {
                        if let Some(n) = &new_name {
                            let _ = app.emit("device", json!({ "kind": device_kind(n), "name": n }));
                        }
                    }
                    name = new_name.clone();
                    let _ = app.emit("output", json!({ "name": new_name }));
                    vol = endpoint_volume(&dev).ok();
                    meter = endpoint_meter(&dev).ok();
                }
                first_device = false;
            }
        }

        // Volume / mute changes made anywhere in Windows.
        if let Some(v) = vol.as_ref().and_then(|v| volume_json(v, false)) {
            let key = v.to_string();
            if key != last_volume {
                last_volume = key;
                let _ = app.emit("volume", v);
            }
        }

        // Output peak â†’ waveform.
        if st.meter.load(Ordering::Relaxed) {
            if let Some(m) = &meter {
                if let Ok(peak) = unsafe { m.GetPeakValue() } {
                    let _ = app.emit("level", peak);
                }
            }
        }
    }
}
