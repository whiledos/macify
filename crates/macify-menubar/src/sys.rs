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
        Graphics::Gdi::HMONITOR,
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
    /// Only one Control Center can be open. Its HMONITOR identifies the requested reading.
    monitor: isize,
    /// What is playing, if anything is.
    pub media: Option<Media>,
}

pub enum Command {
    Wifi(bool),
    Bluetooth(bool),
    Brightness(isize, f32),
}

static SNAPSHOT: Mutex<Snapshot> = Mutex::new(Snapshot { wifi: None, bluetooth: None, brightness: None, monitor: 0, media: None });
static QUEUE: Mutex<Vec<Command>> = Mutex::new(Vec::new());
static STARTED: OnceLock<()> = OnceLock::new();

/// Start the worker (once).
pub fn start() {
    if STARTED.set(()).is_ok() {
        let _ = std::thread::Builder::new().name("macify-system".into()).spawn(run);
    }
}

impl Snapshot {
    fn select(&mut self, monitor: isize) {
        if self.monitor != monitor {
            self.monitor = monitor;
            self.brightness = None;
        }
    }

    fn record(&mut self, monitor: isize, level: Option<f32>) {
        // The panel can reopen on another screen during a slow DDC/CI call.
        if self.monitor == monitor {
            self.brightness = level;
        }
    }
}

pub fn snapshot(monitor: isize) -> Snapshot {
    start();
    SNAPSHOT.lock().map(|mut s| {
        s.select(monitor);
        s.clone()
    }).unwrap_or_default()
}

fn enqueue(queue: &mut Vec<Command>, command: Command) {
    // Keep the last slider position on each monitor, even when switching displays quickly.
    if let Command::Brightness(monitor, _) = command {
        queue.retain(|c| !matches!(c, Command::Brightness(other, _) if *other == monitor));
    }
    queue.push(command);
}

pub fn command(command: Command) {
    start();
    if let Ok(mut queue) = QUEUE.lock() {
        enqueue(&mut queue, command);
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

/// If the requested display went away, do not fall back to a different display.
fn with_monitor<T>(target: isize, work: impl FnOnce(&PHYSICAL_MONITOR) -> Option<T>) -> Option<T> {
    unsafe {
        let monitor = HMONITOR(target as _);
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

fn read_brightness(target: isize) -> Option<f32> {
    with_monitor(target, |monitor| unsafe {
        let (mut least, mut now, mut most) = (0u32, 0u32, 0u32);
        if GetMonitorBrightness(monitor.hPhysicalMonitor, &mut least, &mut now, &mut most) == 0 || most <= least {
            return None;
        }
        Some((now.saturating_sub(least)) as f32 / (most - least) as f32)
    })
}

fn set_brightness(target: isize, level: f32) -> Option<f32> {
    with_monitor(target, |monitor| unsafe {
        let (mut least, mut now, mut most) = (0u32, 0u32, 0u32);
        if GetMonitorBrightness(monitor.hPhysicalMonitor, &mut least, &mut now, &mut most) == 0 || most <= least {
            return None;
        }
        let value = least + (level.clamp(0.0, 1.0) * (most - least) as f32).round() as u32;
        if SetMonitorBrightness(monitor.hPhysicalMonitor, value) == 0 {
            return None;
        }
        Some((value - least) as f32 / (most - least) as f32)
    })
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
    let (mut radios_at, mut media_at, mut brightness_at) = (long_ago, long_ago, long_ago);
    let mut last_monitor = 0;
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
                Command::Brightness(target, level) => {
                    let actual = set_brightness(target, level);
                    update(|s| s.record(target, actual));
                    last_monitor = target;
                    brightness_at = Instant::now();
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
        let target = SNAPSHOT.lock().map(|s| s.monitor).unwrap_or(0);
        if target != 0 && (target != last_monitor || brightness_at.elapsed() >= Duration::from_secs(5)) {
            last_monitor = target;
            brightness_at = Instant::now();
            let level = read_brightness(target);
            update(|s| s.record(target, level));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_brightness_read_cannot_move_the_other_displays_slider() {
        let mut snap = Snapshot::default();
        snap.select(1);
        snap.record(1, Some(0.8));
        snap.select(2);
        assert_eq!(snap.brightness, None);
        snap.record(2, Some(0.3));
        snap.record(1, Some(0.8));
        assert_eq!(snap.brightness, Some(0.3));
    }

    #[test]
    fn dragging_a_slider_only_supersedes_writes_to_the_same_display() {
        let mut commands = Vec::new();
        enqueue(&mut commands, Command::Brightness(1, 0.1));
        enqueue(&mut commands, Command::Brightness(2, 0.5));
        enqueue(&mut commands, Command::Brightness(1, 0.8));
        assert!(matches!(commands.as_slice(), [Command::Brightness(2, 0.5), Command::Brightness(1, 0.8)]));
    }
}
