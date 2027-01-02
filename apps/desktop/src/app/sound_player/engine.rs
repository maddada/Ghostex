//! Plays one sound on this computer's speakers: a thread of its own decodes the file with rodio
//! (WAV, MP3, M4A, AAC, FLAC, Ogg Vorbis) or `opus.rs` and hears Pause, Resume and Seek. Dropping
//! an [`Engine`] stops it.
//!
//! SEE-ALSO: the web build's twin, `engine_web.rs`.

use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use ghostex_gx_protocol::sound_file;
use rodio::Source;

use super::{EngineState, SoundData, SoundFailure};

/// A paused sound gives the speakers back after this: an open output keeps some computers awake.
const LET_GO_AFTER: Duration = Duration::from_secs(10);
const LOOK_EVERY: Duration = Duration::from_millis(50);
const NO_SEEK: u64 = u64::MAX;

struct Shared {
    stop: AtomicBool,
    paused: AtomicBool,
    seek_ms: AtomicU64,
    position_ms: AtomicU64,
    state: Mutex<EngineState>,
    changed: Condvar,
}

impl Shared {
    fn set(&self, state: EngineState) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = state;
    }

    fn rest(&self) {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let _ = self.changed.wait_timeout(state, LOOK_EVERY);
    }
}

pub(super) struct Engine(Arc<Shared>);

impl Engine {
    pub(super) fn start(data: SoundData, at: Duration) -> Result<Self, SoundFailure> {
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            seek_ms: AtomicU64::new(NO_SEEK),
            position_ms: AtomicU64::new(at.as_millis() as u64),
            state: Mutex::new(EngineState::Opening),
            changed: Condvar::new(),
        });
        let thread = shared.clone();
        std::thread::Builder::new()
            .name("ghostex-sound-player".to_string())
            .spawn(move || {
                let end = match play(&data, &thread) {
                    Ok(()) => EngineState::Ended,
                    Err(failure) => EngineState::Failed(failure),
                };
                thread.set(end);
            })
            .map_err(|_| SoundFailure::NoSpeakers)?;
        Ok(Self(shared))
    }

    pub(super) fn state(&self) -> EngineState {
        self.0
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(super) fn position(&self) -> Duration {
        let wanted = self.0.seek_ms.load(Ordering::SeqCst);
        Duration::from_millis(if wanted == NO_SEEK {
            self.0.position_ms.load(Ordering::SeqCst)
        } else {
            wanted
        })
    }

    pub(super) fn set_paused(&self, paused: bool) {
        self.0.paused.store(paused, Ordering::SeqCst);
        self.0.changed.notify_all();
    }

    pub(super) fn seek(&self, to: Duration) {
        self.0
            .seek_ms
            .store(to.as_millis() as u64, Ordering::SeqCst);
        self.0.changed.notify_all();
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::SeqCst);
        self.0.changed.notify_all();
    }
}

fn play(data: &SoundData, shared: &Shared) -> Result<(), SoundFailure> {
    loop {
        let source = open(data)?;
        let length = source.total_duration();
        let mut device =
            rodio::DeviceSinkBuilder::open_default_sink().map_err(|_| SoundFailure::NoSpeakers)?;
        device.log_on_drop(false);
        let player = rodio::Player::connect_new(device.mixer());
        player.pause();
        player.append(source);
        let start = shared.position_ms.load(Ordering::SeqCst);
        if start > 0 {
            let _ = player.try_seek(Duration::from_millis(start));
        }
        shared.set(EngineState::Playing { length });
        let mut paused_at: Option<Instant> = None;
        loop {
            if shared.stop.load(Ordering::SeqCst) {
                return Ok(());
            }
            let wanted = shared.seek_ms.swap(NO_SEEK, Ordering::SeqCst);
            if wanted != NO_SEEK {
                shared.position_ms.store(wanted, Ordering::SeqCst);
                let _ = player.try_seek(Duration::from_millis(wanted));
            }
            if player.empty() {
                return Ok(());
            }
            if shared.paused.load(Ordering::SeqCst) {
                player.pause();
                if paused_at.get_or_insert_with(Instant::now).elapsed() > LET_GO_AFTER {
                    break;
                }
            } else {
                paused_at = None;
                player.play();
            }
            shared
                .position_ms
                .store(player.get_pos().as_millis() as u64, Ordering::SeqCst);
            shared.rest();
        }
        // Paused for a while: the speakers are free until Resume, which opens the sound again here.
        drop(player);
        drop(device);
        while shared.paused.load(Ordering::SeqCst) {
            if shared.stop.load(Ordering::SeqCst) {
                return Ok(());
            }
            shared.rest();
            let wanted = shared.seek_ms.swap(NO_SEEK, Ordering::SeqCst);
            if wanted != NO_SEEK {
                shared.position_ms.store(wanted, Ordering::SeqCst);
            }
        }
    }
}

fn open(data: &SoundData) -> Result<Box<dyn Source + Send>, SoundFailure> {
    let bytes: Arc<[u8]> = match data {
        SoundData::File(path) => {
            let size = std::fs::metadata(path)
                .ok()
                .filter(|it| it.is_file())
                .ok_or(SoundFailure::Gone)?
                .len();
            if size > sound_file::MAX_SOUND_BYTES {
                return Err(SoundFailure::TooLarge);
            }
            std::fs::read(path).map_err(|_| SoundFailure::Gone)?.into()
        }
        SoundData::Bytes(bytes) => bytes.clone(),
    };
    if sound_file::sniff(&bytes) == Some("opus") {
        return super::opus::OpusSound::open(&bytes)
            .map(|sound| Box::new(sound) as Box<dyn Source + Send>)
            .ok_or(SoundFailure::Unreadable);
    }
    // The header's own length first: a decoder can't tell it for a bare AAC or a cut MP3.
    let length = sound_file::length(&mut Cursor::new(&bytes[..]));
    let size = bytes.len() as u64;
    let decoder = rodio::Decoder::builder()
        .with_data(Cursor::new(bytes))
        .with_byte_len(size)
        .with_seekable(true)
        .build()
        .map_err(|_| SoundFailure::Unreadable)?;
    Ok(Box::new(KnownLength { decoder, length }))
}

/// A decoder with the length its file's header gives.
struct KnownLength<S> {
    decoder: S,
    length: Option<Duration>,
}

impl<S: Source> Iterator for KnownLength<S> {
    type Item = rodio::Sample;

    fn next(&mut self) -> Option<Self::Item> {
        self.decoder.next()
    }
}

impl<S: Source> Source for KnownLength<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.decoder.current_span_len()
    }

    fn channels(&self) -> rodio::ChannelCount {
        self.decoder.channels()
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        self.decoder.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.length.or_else(|| self.decoder.total_duration())
    }

    fn try_seek(&mut self, to: Duration) -> Result<(), rodio::source::SeekError> {
        self.decoder.try_seek(to)
    }
}
