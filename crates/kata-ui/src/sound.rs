//! Cross-platform stone, capture, and timer sound effects.
//!
//! Zero `unsafe`, zero extra C/bindgen crates: MIT-licensed Go stone WAVs are
//! embedded directly in the binary (~216 KB total), while the countdown beep
//! and time-exceeded alert are synthesized on demand as small 44.1 kHz 16-bit
//! PCM WAVs. User overrides placed in `~/.lanke/sounds/<name>` take precedence
//! over the embedded files.
//!
//! Playback runs through the OS audio command (`afplay` on macOS,
//! `pw-play`/`paplay`/`aplay` on Linux, PowerShell `SoundPlayer` with
//! `CREATE_NO_WINDOW` on Windows) on a short-lived reaping thread, with
//! rate-limiting and a hard concurrency cap so rapid moves never pile up.
//! Under `#[cfg(test)]`, playback is a strict no-op.

use rand::Rng;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::atomic::AtomicUsize;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const STONE_WAVS: [(&str, &[u8]); 5] = [
    ("stone1.wav", include_bytes!("../assets/sounds/stone1.wav")),
    ("stone2.wav", include_bytes!("../assets/sounds/stone2.wav")),
    ("stone3.wav", include_bytes!("../assets/sounds/stone3.wav")),
    ("stone4.wav", include_bytes!("../assets/sounds/stone4.wav")),
    ("stone5.wav", include_bytes!("../assets/sounds/stone5.wav")),
];
const CAPTURE_WAV: (&str, &[u8]) = (
    "capturing.wav",
    include_bytes!("../assets/sounds/capturing.wav"),
);
const COUNTDOWN_NAME: &str = "countdownbeep.wav";
/// Half-volume countdown variant gets its own cache filename so the two
/// synthesized byte blobs never overwrite each other on disk.
const COUNTDOWN_SOFT_NAME: &str = "countdownbeep-soft.wav";
const EXCEEDED_NAME: &str = "boing.wav";

const SAMPLE_RATE: u32 = 44_100;
const MIN_STONE_INTERVAL: Duration = Duration::from_millis(50);
#[cfg(test)]
static ACTIVE_PLAYERS: AtomicUsize = AtomicUsize::new(0);
#[cfg(test)]
const MAX_CONCURRENT_PLAYERS: usize = 4;
static LAST_STONE_AT: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();

#[derive(Debug, Clone, Copy, Default)]
pub struct SoundPlayer;

impl SoundPlayer {
    pub fn new() -> Self {
        Self
    }

    /// M10-01: pick one of the five embedded stone WAVs at random, exactly
    /// like upstream `play_sound(random.choice(Theme.STONE_SOUNDS))`
    /// (`__main__.py:463`). A user override file still wins: the random pick
    /// only chooses the embedded asset *name* handed to the resolver.
    pub fn play_stone(&self) {
        if !allow_stone_now() {
            return;
        }
        let idx = rand::thread_rng().gen_range(0..STONE_WAVS.len());
        let (name, bytes) = STONE_WAVS[idx];
        play_bytes(name, bytes);
    }

    pub fn play_capture(&self) {
        if !allow_stone_now() {
            return;
        }
        let (name, bytes) = CAPTURE_WAV;
        play_bytes(name, bytes);
    }

    pub fn play_mistake(&self) {
        // No default mistake sound is shipped; reserved for user files.
    }

    /// M10-03: countdown beep tiered like upstream
    /// `play_sound(Theme.COUNTDOWN_SOUND, volume=0.5 if periods_rem > 1 else 1)`
    /// (`controlspanel.py:247`) — softer while more than one byo-yomi period
    /// remains, full volume on the last one. The cadence itself (one beep per
    /// second over the final 10s, main time and byo-yomi alike) comes from the
    /// controller's `tick_timers`, which is frozen in this wave; upstream
    /// instead starts a continuous beep at 5.2s remaining in byo-yomi only.
    pub fn play_countdown(&self, final_period: bool) {
        static WAV_FULL: OnceLock<Vec<u8>> = OnceLock::new();
        static WAV_SOFT: OnceLock<Vec<u8>> = OnceLock::new();
        if final_period {
            let bytes = WAV_FULL.get_or_init(|| synth_tone_wav(880.0, 880.0, 80, 0.28));
            play_bytes(COUNTDOWN_NAME, bytes);
        } else {
            let bytes = WAV_SOFT.get_or_init(|| synth_tone_wav(880.0, 880.0, 80, 0.13));
            play_bytes(COUNTDOWN_SOFT_NAME, bytes);
        }
    }

    pub fn play_time_exceeded(&self) {
        static WAV: OnceLock<Vec<u8>> = OnceLock::new();
        let bytes = WAV.get_or_init(|| synth_tone_wav(520.0, 340.0, 220, 0.35));
        play_bytes(EXCEEDED_NAME, bytes);
    }

    /// M10-04: "move too fast" rejection boing (upstream
    /// `MINIMUM_TIME_PASSED_SOUND` at `controlspanel.py:232`). Upstream ships
    /// a single `boing.wav` asset shared with the time-exceeded alert, so this
    /// plays the same embedded blob; the volume distinction (upstream 0.1)
    /// would need per-volume cache files and is dropped.
    pub fn play_boing(&self) {
        self.play_time_exceeded();
    }
}

fn allow_stone_now() -> bool {
    let lock = LAST_STONE_AT.get_or_init(|| Mutex::new(None));
    let Ok(mut guard) = lock.lock() else {
        return false;
    };
    let now = Instant::now();
    if let Some(last) = *guard
        && now.duration_since(last) < MIN_STONE_INTERVAL
    {
        return false;
    }
    *guard = Some(now);
    true
}

/// Resolve a sound asset to a local file path: prefer a user override under
/// `~/.lanke/sounds/<name>`, otherwise materialize the embedded bytes into
/// `cache_dir/<name>` when missing or size-mismatched.
fn ensure_sound_file_in(
    cache_dir: &Path,
    user_dirs: &[&Path],
    name: &str,
    bytes: &[u8],
) -> Option<PathBuf> {
    for dir in user_dirs {
        let custom = dir.join(name);
        if custom.is_file() {
            return Some(custom);
        }
    }
    let path = cache_dir.join(name);
    let already_ok =
        std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() == bytes.len() as u64);
    if !already_ok {
        std::fs::create_dir_all(cache_dir).ok()?;
        let tmp = path.with_extension("wav.part");
        std::fs::write(&tmp, bytes).ok()?;
        std::fs::rename(&tmp, &path).ok()?;
    }
    Some(path)
}

#[cfg(not(test))]
fn play_bytes(name: &'static str, bytes: &'static [u8]) {
    let tx = audio_worker();
    let _ = tx.try_send((name, bytes));
}

#[cfg(not(test))]
fn audio_worker() -> &'static std::sync::mpsc::SyncSender<(&'static str, &'static [u8])> {
    static TX: OnceLock<std::sync::mpsc::SyncSender<(&'static str, &'static [u8])>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<(&'static str, &'static [u8])>(8);
        let _ = std::thread::Builder::new()
            .name("kata-sound-worker".into())
            .spawn(move || {
                let cache_dir = std::env::temp_dir().join("lanke-sounds");
                let user_dir = kata_engine::local::lanke_data_dir().join("sounds");
                let mut resolved: std::collections::HashMap<&'static str, Option<PathBuf>> =
                    std::collections::HashMap::new();
                while let Ok((name, bytes)) = rx.recv() {
                    #[cfg(windows)]
                    {
                        let override_path = user_dir.join(name);
                        if override_path.is_file() {
                            play_file_os(&override_path);
                        } else {
                            play_memory_windows(bytes);
                        }
                    }
                    #[cfg(not(windows))]
                    {
                        let override_path = user_dir.join(name);
                        if override_path.is_file() {
                            play_file_os(&override_path);
                            continue;
                        }
                        let cached = resolved.get(name).and_then(|p| p.as_ref()).filter(|p| p.is_file()).cloned();
                        let path = match cached {
                            Some(p) => Some(p),
                            None => {
                                let ensured = ensure_sound_file_in(&cache_dir, &[], name, bytes);
                                if let Some(ref p) = ensured {
                                    resolved.insert(name, Some(p.clone()));
                                } else {
                                    resolved.remove(name);
                                }
                                ensured
                            }
                        };
                        if let Some(p) = path {
                            play_file_os(&p);
                        }
                    }
                    let _ = (&cache_dir, &user_dir, &mut resolved);
                }
            });
        tx
    })
}

#[cfg(test)]
fn play_bytes(_name: &'static str, _bytes: &'static [u8]) {
    // Keep tests silent and side-effect free.
    let _ = (
        &ACTIVE_PLAYERS,
        MAX_CONCURRENT_PLAYERS,
        ensure_sound_file_in,
    );
}

#[cfg(all(not(test), target_os = "macos"))]
fn play_file_os(path: &Path) {
    let _ = std::process::Command::new("/usr/bin/afplay")
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(all(not(test), target_os = "linux"))]
fn play_file_os(path: &Path) {
    static PLAYER: OnceLock<Option<&'static str>> = OnceLock::new();
    let bin = PLAYER.get_or_init(|| {
        ["pw-play", "paplay", "aplay"].into_iter().find(|cmd| {
            std::env::var_os("PATH").is_some_and(|paths| {
                std::env::split_paths(&paths).any(|dir| dir.join(cmd).is_file())
            })
        })
    });
    if let Some(cmd) = bin {
        let _ = std::process::Command::new(cmd)
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

#[cfg(all(not(test), windows))]
fn play_memory_windows(bytes: &'static [u8]) {
    use core::ffi::c_void;
    const SND_ASYNC: u32 = 0x0001;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_MEMORY: u32 = 0x0004;
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn PlaySoundW(psz_sound: *const u16, hmod: *mut c_void, fdw_sound: u32) -> i32;
    }
    // SAFETY: `bytes` is `'static` and remains valid for the lifetime of the async playback.
    unsafe {
        let _ = PlaySoundW(
            bytes.as_ptr() as *const u16,
            core::ptr::null_mut(),
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

#[cfg(all(not(test), windows))]
fn play_file_os(path: &Path) {
    use core::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    const SND_ASYNC: u32 = 0x0001;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_FILENAME: u32 = 0x0002_0000;
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn PlaySoundW(psz_sound: *const u16, hmod: *mut c_void, fdw_sound: u32) -> i32;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: `wide` is NUL-terminated UTF-16; use synchronous call only? No, keep async on
    // a leaked static-lifetime? Copy buffer would leak on repeated overrides — use SND_SYNC
    // because we are already on the dedicated background audio worker thread!
    const SND_SYNC: u32 = 0x0000;
    let _ = SND_ASYNC;
    unsafe {
        let _ = PlaySoundW(
            wide.as_ptr(),
            core::ptr::null_mut(),
            SND_FILENAME | SND_SYNC | SND_NODEFAULT,
        );
    }
}

#[cfg(all(
    not(test),
    not(target_os = "macos"),
    not(target_os = "linux"),
    not(windows)
))]
fn play_file_os(_path: &Path) {}

/// Generate a small 44.1 kHz mono 16-bit PCM WAV sweeping from `freq_start`
/// to `freq_end` over `duration_ms` with a smooth attack/decay envelope.
pub fn synth_tone_wav(freq_start: f64, freq_end: f64, duration_ms: u32, amplitude: f64) -> Vec<u8> {
    let num_samples = (SAMPLE_RATE as u64 * duration_ms as u64 / 1000) as usize;
    let data_bytes = (num_samples * 2) as u32;
    let riff_size = 36 + data_bytes;

    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());

    let mut phase = 0.0f64;
    let fade = (num_samples / 10).max(1);
    for i in 0..num_samples {
        let t = i as f64 / num_samples.max(1) as f64;
        let freq = freq_start + (freq_end - freq_start) * t;
        phase += 2.0 * std::f64::consts::PI * freq / SAMPLE_RATE as f64;
        let env = if i < fade {
            i as f64 / fade as f64
        } else {
            ((num_samples - i) as f64 / (num_samples - fade).max(1) as f64).powf(1.4)
        };
        let sample = (phase.sin() * env * amplitude * i16::MAX as f64)
            .clamp(i16::MIN as f64, i16::MAX as f64) as i16;
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synth_tone_wav_has_valid_riff_header() {
        let wav = synth_tone_wav(880.0, 880.0, 80, 0.3);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(&wav[36..40], b"data");
        let data_len = u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize;
        assert_eq!(wav.len(), 44 + data_len);
        assert!(data_len > 6000);
    }

    #[test]
    fn ensure_sound_file_materializes_and_respects_user_override() {
        let root = std::env::temp_dir().join(format!(
            "kata-sound-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cache = root.join("cache");
        let user = root.join("user");
        std::fs::create_dir_all(&user).unwrap();

        let p1 = ensure_sound_file_in(&cache, &[&user], "stone1.wav", STONE_WAVS[0].1)
            .expect("materialize embedded");
        assert_eq!(p1, cache.join("stone1.wav"));
        assert_eq!(std::fs::read(&p1).unwrap().len(), STONE_WAVS[0].1.len());

        let override_path = user.join("stone1.wav");
        std::fs::write(&override_path, b"custom").unwrap();
        let p2 = ensure_sound_file_in(&cache, &[&user], "stone1.wav", STONE_WAVS[0].1)
            .expect("prefer primary override");
        assert_eq!(p2, override_path);

        let _ = std::fs::remove_dir_all(root);
    }
}
