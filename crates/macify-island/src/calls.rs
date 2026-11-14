//! Calls and privacy indicators.
//!
//! * A call is "a known communication app has an active capture (microphone) audio session".
//! * Any other app using the microphone becomes a `micUsers` entry (recording indicator).
//! * Camera use is read from the CapabilityAccessManager consent store in the registry.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use serde_json::json;
use tauri::{AppHandle, Emitter};
use windows::core::{Interface, BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::audio;
use crate::state::{now_ms, State};

/// (executable stem, call id, display name). `id` selects the colour / subtitle in the UI.
const CALL_APPS: &[(&str, &str, &str)] = &[
    ("discord", "discord", "Discord"),
    ("vesktop", "discord", "Discord"),
    ("legcord", "discord", "Discord"),
    ("armcord", "discord", "Discord"),
    ("telegram", "telegram", "Telegram"),
    ("ayugram", "telegram", "Telegram"),
    ("unigram", "telegram", "Telegram"),
    ("whatsapp", "whatsapp", "WhatsApp"),
    ("ms-teams", "teams", "Teams"),
    ("msteams", "teams", "Teams"),
    ("teams", "teams", "Teams"),
    ("zoom", "zoom", "Zoom"),
    ("cpthost", "zoom", "Zoom"),
    ("skype", "skype", "Skype"),
    ("slack", "slack", "Slack"),
    ("signal", "signal", "Signal"),
    ("viber", "viber", "Viber"),
    ("element", "element", "Element"),
    ("ts3client", "teamspeak", "TeamSpeak"),
    ("mumble", "mumble", "Mumble"),
    ("guilded", "guilded", "Guilded"),
    ("webex", "webex", "Webex"),
    ("ciscocollabhost", "webex", "Webex"),
    ("facetime", "facetime", "FaceTime"),
    ("steamwebhelper", "steam", "Steam"),
    ("chrome", "browser", "Chrome"),
    ("msedge", "browser", "Edge"),
    ("firefox", "browser", "Firefox"),
    ("brave", "browser", "Brave"),
    ("opera", "browser", "Opera"),
    ("vivaldi", "browser", "Vivaldi"),
    ("arc", "browser", "Arc"),
    ("zen", "browser", "Zen"),
];

struct MicSession {
    pid: u32,
    stem: String,
    muted: bool,
}

fn exe_stem(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(handle);
        if !ok {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let file = path.rsplit(['\\', '/']).next()?;
        Some(file.trim_end_matches(".exe").trim_end_matches(".EXE").to_lowercase())
    }
}

/// Every active capture endpoint. Apps such as Discord open the *communications* device or a
/// non-default microphone, so looking only at the default capture device misses them.
fn capture_devices() -> Vec<IMMDevice> {
    let mut out = Vec::new();
    unsafe {
        let Ok(enumerator) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else {
            return out;
        };
        if let Ok(list) = enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) {
            for i in 0..list.GetCount().unwrap_or(0) {
                if let Ok(dev) = list.Item(i) {
                    out.push(dev);
                }
            }
        }
    }
    out
}

fn debug_log(line: &str) {
    if std::env::var_os("ISLET_DEBUG").is_some() {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("islet_calls.log")) {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Capture sessions of all microphones. A session counts when it is active, or — for known
/// call apps — merely open: Discord pauses its capture stream under push-to-talk / while muted.
fn mic_sessions(devices: &[IMMDevice]) -> Vec<MicSession> {
    let mut out: Vec<MicSession> = Vec::new();
    for capture in devices {
        out.extend(device_sessions(capture));
    }
    out.sort_by_key(|s| s.pid);
    out.dedup_by_key(|s| s.pid);
    out
}

fn device_sessions(capture: &IMMDevice) -> Vec<MicSession> {
    let mut out = Vec::new();
    unsafe {
        let Ok(mgr) = capture.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { return out };
        let Ok(list) = mgr.GetSessionEnumerator() else { return out };
        for i in 0..list.GetCount().unwrap_or(0) {
            let Ok(ctl) = list.GetSession(i) else { continue };
            let state = ctl.GetState().ok();
            let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else { continue };
            if ctl2.IsSystemSoundsSession() == windows::Win32::Foundation::S_OK {
                continue;
            }
            let Ok(pid) = ctl2.GetProcessId() else { continue };
            let Some(stem) = exe_stem(pid) else { continue };
            debug_log(&format!("session pid={pid} stem={stem} state={:?}", state.map(|s| s.0)));
            let is_call_app = call_app(&stem).map(|(id, _)| id != "browser").unwrap_or(false);
            let open = state == Some(AudioSessionStateActive) || (is_call_app && state == Some(AudioSessionStateInactive));
            if !open {
                continue;
            }
            let muted = ctl
                .cast::<ISimpleAudioVolume>()
                .ok()
                .and_then(|v| v.GetMute().ok())
                .map(|m| m.as_bool())
                .unwrap_or(false);
            out.push(MicSession { pid, stem, muted });
        }
    }
    out
}

fn call_app(stem: &str) -> Option<(&'static str, &'static str)> {
    CALL_APPS.iter().find(|(s, _, _)| stem.contains(s)).map(|(_, id, name)| (*id, *name))
}

fn pretty(stem: &str) -> String {
    let mut c = stem.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

// ---- app icons (cached, extracted through a short PowerShell script) --------------------------

const ICON_SCRIPT: &str = include_str!("icon_extract.ps1");

fn icon_cache() -> &'static Mutex<HashMap<String, Option<String>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn icon_for(stem: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    if let Some(hit) = icon_cache().lock().unwrap().get(stem) {
        return hit.clone();
    }
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", ICON_SCRIPT])
        .env("ISLET_ICON_EXE", format!("{stem}.exe"))
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| s.len() > 64)
        .map(|b64| format!("data:image/png;base64,{b64}"));
    icon_cache().lock().unwrap().insert(stem.to_string(), out.clone());
    out
}

// ---- camera usage ----------------------------------------------------------------------------

fn camera_users() -> Vec<String> {
    use winreg::{enums::*, RegKey};
    let base = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam";
    let mut users = Vec::new();
    let Ok(root) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(base) else { return users };
    let mut scan = |parent: &RegKey| {
        for name in parent.enum_keys().flatten() {
            let Ok(key) = parent.open_subkey(&name) else { continue };
            let start: u64 = key.get_value("LastUsedTimeStart").unwrap_or(0);
            let stop: u64 = key.get_value("LastUsedTimeStop").unwrap_or(0);
            if start > 0 && stop == 0 {
                // Non-packaged apps are stored as "C:#Program Files#App#app.exe".
                let leaf = name.rsplit('#').next().unwrap_or(&name).trim_end_matches(".exe");
                users.push(pretty(leaf));
            }
        }
    };
    scan(&root);
    if let Ok(np) = root.open_subkey("NonPackaged") {
        scan(&np);
    }
    users.sort();
    users.dedup();
    users
}

// ---- focus the call app ---------------------------------------------------------------------------

static FOCUS_PID: OnceLock<Mutex<u32>> = OnceLock::new();
static FOCUS_STEM: OnceLock<Mutex<String>> = OnceLock::new();

/// `call_focus`: bring the call app's main window to the front.
pub fn focus() {
    let stem = FOCUS_STEM.get().map(|s| s.lock().unwrap().clone()).unwrap_or_default();
    if stem.is_empty() {
        return;
    }
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            let want = &*(lparam.0 as *const String);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            // Our own windows belong to other threads; asking them for a title could block.
            if pid == std::process::id() || !IsWindowVisible(hwnd).as_bool() || GetWindowTextLengthW(hwnd) == 0 {
                return BOOL(1);
            }
            if exe_stem(pid).map(|s| s == *want).unwrap_or(false) {
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                let _ = SetForegroundWindow(hwnd);
                return BOOL(0);
            }
            BOOL(1)
        }
    }
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&stem as *const String as isize));
    }
}

pub fn spawn(app: AppHandle, st: State) {
    thread::Builder::new()
        .name("islet-calls".into())
        .spawn(move || run(app, st))
        .expect("spawn calls thread");
}

fn run(app: AppHandle, st: State) {
    audio::com_init();
    let mut tick: u64 = 0;

    let mut capture = audio::default_endpoint(eCapture).ok();
    let mut capture_meter: Option<IAudioMeterInformation> = capture.as_ref().and_then(|d| audio::endpoint_meter(d).ok());
    let mut render_meter: Option<IAudioMeterInformation> =
        audio::default_endpoint(eRender).ok().and_then(|d| audio::endpoint_meter(&d).ok());

    let mut sessions: Vec<MicSession> = Vec::new();
    let mut call_since: i64 = 0;
    let mut call_id = String::new();
    let mut last_call = String::new();
    let mut last_privacy = String::new();

    loop {
        thread::sleep(Duration::from_millis(50));
        tick += 1;
        if !st.ready.load(Ordering::Relaxed) {
            continue;
        }

        // Re-resolve the default devices and sessions every ~0.5 s.
        if tick % 10 == 1 {
            capture = audio::default_endpoint(eCapture).ok();
            capture_meter = capture.as_ref().and_then(|d| audio::endpoint_meter(d).ok());
            render_meter = audio::default_endpoint(eRender).ok().and_then(|d| audio::endpoint_meter(&d).ok());
            sessions = mic_sessions(&capture_devices());

            let show_calls = macify_core::settings::island().show_calls;
            let call = if show_calls { sessions.iter().find_map(|s| call_app(&s.stem).map(|a| (s, a))) } else { None };
            let mic_users: Vec<String> = sessions
                .iter()
                .filter(|s| call.map(|(c, _)| c.pid != s.pid).unwrap_or(true))
                .map(|s| call_app(&s.stem).map(|(_, n)| n.to_string()).unwrap_or_else(|| pretty(&s.stem)))
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect();

            let payload = match call {
                Some((s, (id, name))) => {
                    if call_id != id {
                        call_id = id.to_string();
                        call_since = now_ms();
                    }
                    *FOCUS_STEM.get_or_init(Default::default).lock().unwrap() = s.stem.clone();
                    let _ = FOCUS_PID.get_or_init(Default::default);
                    json!({
                        "active": true, "id": id, "app": name, "since": call_since,
                        "icon": icon_for(&s.stem),
                        "micMuted": s.muted || audio::is_muted(eCapture),
                        "soundMuted": audio::is_muted(eRender),
                        "systemMicMuted": audio::is_muted(eCapture),
                        "micUsers": mic_users, "micSince": call_since, "canMute": true,
                    })
                }
                None => {
                    call_id.clear();
                    json!({
                        "active": false, "micMuted": false,
                        "systemMicMuted": audio::is_muted(eCapture),
                        "micUsers": mic_users, "micSince": now_ms(),
                    })
                }
            };
            let key = payload.to_string().replace(&now_ms().to_string(), "");
            if key != last_call || tick % 100 == 1 {
                last_call = key;
                let _ = app.emit("call", payload);
            }
        }

        // Camera users (every ~2 s).
        if tick % 40 == 5 {
            let cams = camera_users();
            let key = cams.join("|");
            if key != last_privacy {
                last_privacy = key;
                let _ = app.emit("privacy", json!({ "camera": cams }));
            }
        }

        // Voice levels (every 50 ms while a call / mic user exists).
        if !sessions.is_empty() {
            let outgoing = capture_meter.as_ref().and_then(|m| unsafe { m.GetPeakValue().ok() }).unwrap_or(0.0);
            let incoming = render_meter.as_ref().and_then(|m| unsafe { m.GetPeakValue().ok() }).unwrap_or(0.0);
            if !call_id.is_empty() {
                let _ = app.emit("calllevel", json!({ "incoming": incoming, "outgoing": outgoing }));
            } else {
                let _ = app.emit("miclevel", outgoing);
            }
        }
    }
}
