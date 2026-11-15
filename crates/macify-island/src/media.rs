//! Now Playing via the Windows System Media Transport Controls (SMTC):
//! polls the current session, emits `media` / `art`, and executes `media_cmd` / `media_seek`.

use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::json;
use tauri::{AppHandle, Emitter};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Media::MediaPlaybackAutoRepeatMode as Repeat;
use windows::Storage::Streams::{Buffer, InputStreamOptions};

use crate::state::State;

fn manager() -> windows::core::Result<Manager> {
    Manager::RequestAsync()?.join()
}

fn current_session() -> Option<Session> {
    manager().ok()?.GetCurrentSession().ok()
}

/// The session manager for a worker that asks again and again. It follows the media service by itself, so it is
/// requested once (a round trip to the service) rather than every 400 ms, and now and then anew in case it ever
/// stops answering.
struct Sessions {
    manager: Option<Manager>,
    requested: Instant,
}

impl Sessions {
    fn new() -> Self {
        Self { manager: manager().ok(), requested: Instant::now() }
    }

    fn current(&mut self) -> Option<Session> {
        if self.manager.is_none() || self.requested.elapsed() > Duration::from_secs(60) {
            self.manager = manager().ok();
            self.requested = Instant::now();
        }
        self.manager.as_ref()?.GetCurrentSession().ok()
    }
}

/// "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify" / "chrome.exe" -> "Spotify" / "Chrome".
fn pretty_app(aumid: &str) -> String {
    let id = aumid.rsplit('!').next().unwrap_or(aumid);
    let id = id.trim_end_matches(".exe").trim_end_matches(".EXE");
    let id = id.rsplit(['\\', '/']).next().unwrap_or(id);
    let name = match id.to_lowercase().as_str() {
        "msedge" => "Edge".to_string(),
        "chrome" => "Chrome".to_string(),
        "applemusic" | "applemusicwin" => "Apple Music".to_string(),
        "zunemusic" | "microsoft.zunemusic" => "Media Player".to_string(),
        other => {
            let mut c = other.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    };
    name
}

/// 100 ns ticks since 1601 (Windows `DateTime`) for "now".
fn now_ticks() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let unix = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() / 100).unwrap_or(0) as i64;
    unix + 116_444_736_000_000_000
}

#[derive(Clone, PartialEq, Default)]
struct Snapshot {
    present: bool,
    title: String,
    artist: String,
    app: String,
    duration: f64,
    position: f64,
    playing: bool,
    can_shuffle: bool,
    can_repeat: bool,
    shuffle: bool,
    repeat: i32,
    has_thumb: bool,
}

fn snapshot(session: &Session) -> windows::core::Result<Snapshot> {
    let props = session.TryGetMediaPropertiesAsync()?.join()?;
    let timeline = session.GetTimelineProperties()?;
    let info = session.GetPlaybackInfo()?;
    let controls = info.Controls()?;

    let playing = info.PlaybackStatus()? == Status::Playing;
    let end = timeline.EndTime()?.Duration as f64 / 1e7;
    let start = timeline.StartTime()?.Duration as f64 / 1e7;
    let mut position = timeline.Position()?.Duration as f64 / 1e7 - start;
    if playing {
        // The timeline is a snapshot taken at LastUpdatedTime: extrapolate to now.
        let age = (now_ticks() - timeline.LastUpdatedTime()?.UniversalTime) as f64 / 1e7;
        if (0.0..30.0).contains(&age) {
            position += age;
        }
    }
    let duration = (end - start).max(0.0);

    Ok(Snapshot {
        present: true,
        title: props.Title()?.to_string(),
        artist: props.Artist()?.to_string(),
        app: pretty_app(&session.SourceAppUserModelId()?.to_string()),
        duration,
        position: position.clamp(0.0, if duration > 0.0 { duration } else { f64::MAX }),
        playing,
        can_shuffle: controls.IsShuffleEnabled().unwrap_or(false),
        can_repeat: controls.IsRepeatEnabled().unwrap_or(false),
        shuffle: info.IsShuffleActive().ok().and_then(|v| v.Value().ok()).unwrap_or(false),
        repeat: info.AutoRepeatMode().ok().and_then(|v| v.Value().ok()).map(|m| m.0).unwrap_or(0),
        has_thumb: props.Thumbnail().is_ok(),
    })
}

/// Read the session thumbnail, downscale it to a PNG data URL and pick an accent colour.
fn fetch_art(session: &Session) -> Option<(String, [u8; 3])> {
    let props = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let stream = props.Thumbnail().ok()?.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()? as u32;
    if size == 0 || size > 16 * 1024 * 1024 {
        return None;
    }
    let buffer = Buffer::Create(size).ok()?;
    let buffer = stream.ReadAsync(&buffer, size, InputStreamOptions::None).ok()?.join().ok()?;
    let reader = windows::Storage::Streams::DataReader::FromBuffer(&buffer).ok()?;
    let mut bytes = vec![0u8; buffer.Length().ok()? as usize];
    reader.ReadBytes(&mut bytes).ok()?;

    let img = image::load_from_memory(&bytes).ok()?.thumbnail(320, 320).to_rgb8();
    Some((png_data_url(&img)?, accent_of(&img)))
}

fn png_data_url(img: &image::RgbImage) -> Option<String> {
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).ok()?;
    Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png)))
}

/// Saturation-weighted average colour, brightened so it reads on black.
fn accent_of(img: &image::RgbImage) -> [u8; 3] {
    let (mut r, mut g, mut b, mut wsum) = (0f64, 0f64, 0f64, 0f64);
    for p in img.pixels().step_by(7) {
        let (pr, pg, pb) = (p[0] as f64, p[1] as f64, p[2] as f64);
        let max = pr.max(pg).max(pb);
        let min = pr.min(pg).min(pb);
        let sat = if max > 0.0 { (max - min) / max } else { 0.0 };
        let w = sat * sat + 0.02;
        r += pr * w;
        g += pg * w;
        b += pb * w;
        wsum += w;
    }
    if wsum == 0.0 {
        return [255, 255, 255];
    }
    let (mut r, mut g, mut b) = (r / wsum, g / wsum, b / wsum);
    let max = r.max(g).max(b).max(1.0);
    let lift = (190.0 / max).max(1.0).min(2.5);
    r = (r * lift).min(255.0);
    g = (g * lift).min(255.0);
    b = (b * lift).min(255.0);
    [r as u8, g as u8, b as u8]
}

pub fn spawn(app: AppHandle, st: State) {
    thread::Builder::new()
        .name("islet-media".into())
        .spawn(move || run(app, st))
        .expect("spawn media thread");
}

fn run(app: AppHandle, st: State) {
    crate::audio::com_init();
    let mut sessions = Sessions::new();
    let mut last = Snapshot::default();
    let mut last_emit = Instant::now() - Duration::from_secs(10);
    let mut art_key = String::new();

    loop {
        thread::sleep(Duration::from_millis(400));
        if !st.ready.load(Ordering::Relaxed) {
            continue;
        }

        let snap = sessions.current().and_then(|s| snapshot(&s).ok().map(|snap| (s, snap)));
        let Some((session, snap)) = snap else {
            if last.present {
                last = Snapshot::default();
                art_key.clear();
                let _ = app.emit("media", json!({ "present": false }));
                let _ = app.emit("art", json!({ "url": null }));
            }
            continue;
        };

        // Anything but the position changed, or the position drifted: tell the UI.
        let mut shape = snap.clone();
        shape.position = last.position;
        let mut prev_shape = last.clone();
        prev_shape.position = last.position;
        let changed = shape != prev_shape || !last.present;
        if changed || last_emit.elapsed() > Duration::from_millis(1500) {
            let art_id = if snap.has_thumb { Some(format!("{}\u{1}{}", snap.title, snap.artist)) } else { None };
            let _ = app.emit(
                "media",
                json!({
                    "present": true,
                    "title": snap.title,
                    "artist": snap.artist,
                    "app": snap.app,
                    "duration": snap.duration,
                    "position": snap.position,
                    "playing": snap.playing,
                    "canShuffle": snap.can_shuffle,
                    "canRepeat": snap.can_repeat,
                    "shuffle": snap.shuffle,
                    "repeat": snap.repeat,
                    "artId": art_id,
                }),
            );
            last_emit = Instant::now();

            let key = art_id.unwrap_or_default();
            if key != art_key {
                art_key = key;
                match fetch_art(&session) {
                    Some((url, accent)) => {
                        let _ = app.emit("art", json!({ "url": url, "accent": accent }));
                    }
                    None => {
                        let _ = app.emit("art", json!({ "url": null }));
                    }
                }
            }
        }
        last = snap;
    }
}

/// `media_cmd`: toggle | next | prev | shuffle | repeat
pub fn command(cmd: &str) {
    let Some(s) = current_session() else { return };
    match cmd {
        "toggle" => {
            let _ = s.TryTogglePlayPauseAsync();
        }
        "next" => {
            let _ = s.TrySkipNextAsync();
        }
        "prev" => {
            let _ = s.TrySkipPreviousAsync();
        }
        "shuffle" => {
            let now = s
                .GetPlaybackInfo()
                .ok()
                .and_then(|i| i.IsShuffleActive().ok())
                .and_then(|v| v.Value().ok())
                .unwrap_or(false);
            let _ = s.TryChangeShuffleActiveAsync(!now);
        }
        "repeat" => {
            let now = s
                .GetPlaybackInfo()
                .ok()
                .and_then(|i| i.AutoRepeatMode().ok())
                .and_then(|v| v.Value().ok())
                .unwrap_or(Repeat::None);
            // none -> list ("repeat all") -> track ("repeat one") -> none
            let next = match now {
                Repeat::None => Repeat::List,
                Repeat::List => Repeat::Track,
                _ => Repeat::None,
            };
            let _ = s.TryChangeAutoRepeatModeAsync(next);
        }
        _ => {}
    }
}

/// `media_seek`: position in seconds.
pub fn seek(position: f64) {
    if let Some(s) = current_session() {
        let _ = s.TryChangePlaybackPositionAsync((position.max(0.0) * 1e7) as i64);
    }
}
