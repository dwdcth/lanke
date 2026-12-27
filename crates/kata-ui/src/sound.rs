//! Sound effects. Clean no-op unless the `audio` feature is enabled; with
//! `audio`, KaTrain-style wav files are looked up in `~/.katrain/sounds/`
//! (stone1..5 / capturing / countdownbeep / boing) and played through rodio.

#[cfg(not(feature = "audio"))]
#[derive(Debug, Clone, Copy, Default)]
pub struct SoundPlayer;

#[cfg(not(feature = "audio"))]
impl SoundPlayer {
    pub fn new() -> Self {
        Self
    }
    pub fn play_stone(&self) {}
    pub fn play_capture(&self) {}
    pub fn play_mistake(&self) {}
    pub fn play_countdown(&self) {}
    pub fn play_time_exceeded(&self) {}
}

#[cfg(feature = "audio")]
pub mod backend {
    //! rodio-backed player: files come from the KaTrain sound directory when
    //! present; everything missing is silently skipped. One shared output
    //! stream lives in a global for the process lifetime (no per-sound
    //! `mem::forget` leaks).
    use std::io::BufReader;
    use std::path::PathBuf;
    use std::sync::{Mutex, OnceLock};

    fn sound_dir() -> PathBuf {
        std::env::temp_dir().join("kata-ui-audio")
    }

    fn enabled() -> bool {
        static ENABLED: OnceLock<bool> = OnceLock::new();
        *ENABLED.get_or_init(|| sound_dir().join("stone1.wav").exists())
    }

    /// The process-wide audio device: created once, kept alive forever.
    /// `Mutex` is required for sync access; the stream itself is `Send`.
    fn with_device(f: impl FnOnce(&rodio::OutputStreamHandle)) {
        static DEVICE: OnceLock<Mutex<Option<(rodio::OutputStream, rodio::OutputStreamHandle)>>> =
            OnceLock::new();
        let cell = DEVICE.get_or_init(|| {
            Mutex::new(
                rodio::OutputStream::try_default()
                    .ok()
                    .map(|(stream, handle)| (stream, handle)),
            )
        });
        let Ok(guard) = cell.lock() else {
            return;
        };
        let Some((_, handle)) = guard.as_ref() else {
            return;
        };
        f(handle);
    }

    fn play(name: &str) {
        if !enabled() {
            return;
        }
        let path = sound_dir().join(name);
        let Ok(file) = std::fs::File::open(&path) else {
            return;
        };
        // The device lock is held while the sink attaches, so the shared
        // stream outlives every sound without any `mem::forget`.
        with_device(|handle| {
            if let Ok(source) = rodio::Decoder::new(BufReader::new(file))
                && let Ok(sink) = rodio::Sink::try_new(handle)
            {
                sink.append(source);
                sink.detach();
            }
        });
    }

    #[derive(Debug, Clone, Copy, Default)]
    pub struct SoundPlayer;

    impl SoundPlayer {
        pub fn new() -> Self {
            Self
        }
        pub fn play_stone(&self) {
            play("stone1.wav");
        }
        pub fn play_capture(&self) {
            play("capturing.wav");
        }
        pub fn play_mistake(&self) {
            // KaTrain ships no default mistake sound; reserved for user files.
        }
        pub fn play_countdown(&self) {
            play("countdownbeep.wav");
        }
        pub fn play_time_exceeded(&self) {
            play("boing.wav");
        }
    }
}

#[cfg(feature = "audio")]
pub use backend::SoundPlayer;
