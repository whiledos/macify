//! What Control Center shows and changes of the system, kept off the compositor thread. One worker thread
//! reads the radios (Wi-Fi, Bluetooth), the music that is playing and the monitor's brightness, and carries
//! out changes (a radio on or off, a new brightness) one at a time. The panel only reads the last snapshot.

use std::{
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use windows::{
    Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState},
    Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager as Manager, GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    },
    Win32::{
        Devices::Display::{
            DestroyPhysicalMonitors, GetMonitorBrightness, GetNumberOfPhysicalMonitorsFromHMONITOR, GetPhysicalMonitorsFromHMONITOR,
            PHYSICAL_MONITOR, SetMonitorBrightness,
        },
        Foundation::POINT,
        Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint},
        System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize},
    },
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// `None` when there is no such radio (or it cannot be read), else whether it is on.
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    /// 0..1 when the monitor takes brightness commands (DDC/CI), else `None`.
    pub brightness: Option<f32>,
    /// What is playing, if anything is.
    pub media: Option<Media>,
}

pub enum Command {
    Wifi(bool),
    Bluetooth(bool),
    Brightness(f32),
}

static SNAPSHOT: Mutex<Snapshot> = Mutex::new(Snapshot { wifi: None, bluetooth: None, brightness: None, media: None });
static QUEUE: Mutex<Vec<Command>> = Mutex::new(Vec::new());
static STARTED: OnceLock<()> = OnceLock::new();

/// Start the worker (once).
pub fn start() {
    if STARTED.set(()).is_ok() {
        let _ = std::thread::Builder::new().name("macify-system".into()).spawn(run);
    }
}

pub fn snapshot() -> Snapshot {
    start();
    SNAPSHOT.lock().map(|s| s.clone()).unwrap_or_default()
}

pub fn command(command: Command) {
    start();
    if let Ok(mut queue) = QUEUE.lock() {
        // only the last brightness matters while the slider is dragged
        if matches!(command, Command::Brightness(_)) {
            queue.retain(|c| !matches!(c, Command::Brightness(_)));
        }
        queue.push(command);
    }
}

fn radios() -> Vec<Radio> {
    Radio::GetRadiosAsync().ok().and_then(|operation| operation.join().ok()).map(|list| list.into_iter().collect()).unwrap_or_default()
}

fn radio_state(kind: RadioKind) -> Option<bool> {
    radios().into_iter().find(|radio| radio.Kind().is_ok_and(|k| k == kind)).and_then(|radio| radio.State().ok()).map(|state| state == RadioState::On)
}

fn set_radio(kind: RadioKind, on: bool) {
    if Radio::RequestAccessAsync().ok().and_then(|operation| operation.join().ok()) != Some(RadioAccessStatus::Allowed) {
        return;
    }
    if let Some(radio) = radios().into_iter().find(|radio| radio.Kind().is_ok_and(|k| k == kind)) {
        let _ = radio.SetStateAsync(if on { RadioState::On } else { RadioState::Off }).and_then(|operation| operation.join());
    }
}

fn read_media() -> Option<Media> {
    let session = Manager::RequestAsync().ok()?.join().ok()?.GetCurrentSession().ok()?;
    let properties = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let title = properties.Title().ok()?.to_string();
    let artist = properties.Artist().map(|a| a.to_string()).unwrap_or_default();
    if title.trim().is_empty() && artist.trim().is_empty() {
        return None;
    }
    let playing = session.GetPlaybackInfo().and_then(|info| info.PlaybackStatus()).is_ok_and(|status| status == Status::Playing);
    Some(Media { title, artist, playing })
}

/// The primary monitor's physical monitors, for DDC/CI brightness.
fn with_monitor<T>(work: impl FnOnce(&PHYSICAL_MONITOR) -> Option<T>) -> Option<T> {
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut count = 0u32;
        GetNumberOfPhysicalMonitorsFromHMONITOR(monitor, &mut count).ok()?;
        if count == 0 {
            return None;
        }
        let mut list = vec![PHYSICAL_MONITOR::default(); count as usize];
        GetPhysicalMonitorsFromHMONITOR(monitor, &mut list).ok()?;
        let result = work(&list[0]);
        let _ = DestroyPhysicalMonitors(&list);
        result
    }
}

fn read_brightness() -> Option<f32> {
    with_monitor(|monitor| unsafe {
        let (mut least, mut now, mut most) = (0u32, 0u32, 0u32);
        if GetMonitorBrightness(monitor.hPhysicalMonitor, &mut least, &mut now, &mut most) == 0 || most <= least {
            return None;
        }
        Some((now.saturating_sub(least)) as f32 / (most - least) as f32)
    })
}

fn set_brightness(level: f32) {
    let _ = with_monitor(|monitor| unsafe {
        let (mut least, mut now, mut most) = (0u32, 0u32, 0u32);
        if GetMonitorBrightness(monitor.hPhysicalMonitor, &mut least, &mut now, &mut most) == 0 || most <= least {
            return None;
        }
        let value = least + (level.clamp(0.0, 1.0) * (most - least) as f32).round() as u32;
        SetMonitorBrightness(monitor.hPhysicalMonitor, value);
        Some(())
    });
}

fn update(change: impl FnOnce(&mut Snapshot)) {
    if let Ok(mut snapshot) = SNAPSHOT.lock() {
        change(&mut snapshot);
    }
}

fn run() {
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let long_ago = Instant::now() - Duration::from_secs(60);
    let (mut radios_at, mut media_at, mut brightness_at, mut touched) = (long_ago, long_ago, long_ago, long_ago);
    loop {
        let commands: Vec<Command> = QUEUE.lock().map(|mut queue| std::mem::take(&mut *queue)).unwrap_or_default();
        for command in commands {
            match command {
                Command::Wifi(on) => {
                    set_radio(RadioKind::WiFi, on);
                    radios_at = long_ago;
                }
                Command::Bluetooth(on) => {
                    set_radio(RadioKind::Bluetooth, on);
                    radios_at = long_ago;
                }
                Command::Brightness(level) => {
                    set_brightness(level);
                    touched = Instant::now();
                }
            }
        }
        if radios_at.elapsed() >= Duration::from_secs(2) {
            radios_at = Instant::now();
            let (wifi, bluetooth) = (radio_state(RadioKind::WiFi), radio_state(RadioKind::Bluetooth));
            update(|s| {
                s.wifi = wifi;
                s.bluetooth = bluetooth;
            });
        }
        if media_at.elapsed() >= Duration::from_secs(1) {
            media_at = Instant::now();
            let media = read_media();
            update(|s| s.media = media);
        }
        // reading the brightness is slow on some monitors: now and then, and not right after it was set
        if brightness_at.elapsed() >= Duration::from_secs(5) && touched.elapsed() >= Duration::from_secs(2) {
            brightness_at = Instant::now();
            let level = read_brightness();
            update(|s| s.brightness = level);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
