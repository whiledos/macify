//! Short interface sounds, made here instead of shipped as files: a ding for a notification, a crumple for
//! the emptied Trash, a shutter for a screenshot, a pop for an alert. They are small 16-bit mono waves kept
//! in memory and played at once without blocking; a new sound cuts the one before it.

use std::sync::OnceLock;

use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::core::PCWSTR;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    Ding,
    Trash,
    Shutter,
    Pop,
}

const RATE: u32 = 44_100;

/// A tiny deterministic noise source (so the same sound is the same every time).
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / (1u32 << 23) as f32 - 1.0
    }
}

fn wave(seconds: f32, mut sample: impl FnMut(f32) -> f32) -> Vec<u8> {
    let count = (seconds * RATE as f32) as usize;
    let mut pcm = Vec::with_capacity(count * 2);
    for i in 0..count {
        let t = i as f32 / RATE as f32;
        // a few milliseconds of fade at both ends, so nothing clicks
        let edge = (i as f32 / 120.0).min(1.0) * ((count - i) as f32 / 240.0).min(1.0);
        let value = (sample(t) * edge).clamp(-1.0, 1.0);
        pcm.extend_from_slice(&((value * 30_000.0) as i16).to_le_bytes());
    }
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(&pcm);
    out
}

fn tone(t: f32, hz: f32) -> f32 {
    // a soft bell: the note and a quieter octave above it
    (std::f32::consts::TAU * hz * t).sin() + 0.35 * (std::f32::consts::TAU * hz * 2.0 * t).sin()
}

/// The bytes of a sound's WAV file.
pub fn render(sound: Sound) -> Vec<u8> {
    match sound {
        Sound::Ding => wave(0.55, |t| {
            let first = (-t * 9.0).exp() * tone(t, 988.0);
            let second = if t > 0.11 { (-(t - 0.11) * 7.0).exp() * tone(t - 0.11, 1319.0) } else { 0.0 };
            0.28 * (first + second)
        }),
        Sound::Trash => {
            let mut noise = Noise(7);
            let mut low = 0.0f32;
            wave(0.6, |t| {
                // crumpling paper: rustling noise in short bursts, softened, dying away
                low += 0.35 * (noise.next() - low);
                let bursts = 0.55 + 0.45 * (t * 38.0).sin().abs();
                0.9 * low * bursts * (-t * 5.0).exp()
            })
        }
        Sound::Shutter => {
            let mut noise = Noise(31);
            wave(0.22, |t| {
                let click = |at: f32, width: f32| if t >= at { (-(t - at) / width).exp() } else { 0.0 };
                let body = (std::f32::consts::TAU * 180.0 * t).sin() * click(0.0, 0.02);
                0.5 * (noise.next() * (click(0.0, 0.006) + 0.8 * click(0.07, 0.008)) + 0.6 * body)
            })
        }
        Sound::Pop => wave(0.14, |t| {
            let hz = 760.0 - 2600.0 * t;
            0.3 * (std::f32::consts::TAU * hz * t).sin() * (-t * 22.0).exp()
        }),
    }
}

fn cached(sound: Sound) -> &'static [u8] {
    static DING: OnceLock<Vec<u8>> = OnceLock::new();
    static TRASH: OnceLock<Vec<u8>> = OnceLock::new();
    static SHUTTER: OnceLock<Vec<u8>> = OnceLock::new();
    static POP: OnceLock<Vec<u8>> = OnceLock::new();
    match sound {
        Sound::Ding => DING.get_or_init(|| render(Sound::Ding)),
        Sound::Trash => TRASH.get_or_init(|| render(Sound::Trash)),
        Sound::Shutter => SHUTTER.get_or_init(|| render(Sound::Shutter)),
        Sound::Pop => POP.get_or_init(|| render(Sound::Pop)),
    }
}

/// Play `sound` now, unless the user turned interface sounds off.
pub fn play(sound: Sound) {
    if !macify_core::settings::get().general.interface_sounds {
        return;
    }
    if !start(sound) {
        macify_core::log::warn(format!("could not play {sound:?}: {}", std::io::Error::last_os_error()));
    }
}

fn start(sound: Sound) -> bool {
    let wave = cached(sound);
    unsafe { PlaySoundW(PCWSTR(wave.as_ptr() as *const u16), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT) }.as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "makes a sound; needs an output device"]
    fn the_ding_is_accepted_by_windows() {
        assert!(start(Sound::Ding), "{}", std::io::Error::last_os_error());
        std::thread::sleep(std::time::Duration::from_secs(1));
    }

    #[test]
    fn every_sound_is_a_valid_short_wave_file() {
        for sound in [Sound::Ding, Sound::Trash, Sound::Shutter, Sound::Pop] {
            let bytes = render(sound);
            assert_eq!(&bytes[..4], b"RIFF");
            assert_eq!(&bytes[8..12], b"WAVE");
            let data = u32::from_le_bytes(bytes[40..44].try_into().unwrap()) as usize;
            assert_eq!(bytes.len(), 44 + data);
            assert!((4_000..60_000).contains(&data), "{sound:?} is {data} bytes");
            assert!(bytes[44..].chunks_exact(2).any(|s| i16::from_le_bytes([s[0], s[1]]).abs() > 1_000), "{sound:?} is silent");
        }
    }
}
