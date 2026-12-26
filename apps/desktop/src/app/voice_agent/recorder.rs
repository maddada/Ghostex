//! Dictate's first step: the microphone written to a WAV file as it is captured, so nothing said is
//! lost to a crash, a refused key, an empty account, no network or a gxserver restart. Then the
//! upload of a finished file to this computer's gxserver, which keeps it (`/api/saveDictationRecording`,
//! server/src/voice_agent/recordings.rs). This app's copy is deleted only once gxserver answers
//! that the whole file arrived; a recording it never confirmed is sent again on the next Dictate.
//! While it records, what was written since also goes on to gxserver ([`send_while_recording`]), as
//! on the phone: Hex hears it at once, so its words so far show in the pill and a long recording's
//! text is there a moment after Stop. The upload after Stop sends only what gxserver is missing.
//!
//! Files: `<Ghostex state>/dictation-recordings/<id>.wav` (24 kHz mono PCM16, about 2.9 MB a
//! minute) and `<id>.json` (when it started, whether it was dismissed).
//!
//! CDXC:VoiceMode 2026-10-20 SEE-ALSO: the user's decision on recording first and transcribing second is in `server/src/voice_agent/recordings.rs`; the phone's twin is `GhostexVoiceRecorder.kt` in the phone app.

use std::fs;
use std::io::{BufWriter, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value, json};

use super::audio::{AudioStartError, MICROPHONE_KEPT_STOPPING, VoiceAudio};
use super::conversation::MAX_AUDIO_RESTARTS;
use super::level_meter::{LevelMeter, SharedLevel};

const SAMPLE_RATE: u32 = 24_000;
/// Raw bytes per upload piece: under the 1 MiB JSON limit once base64 grows it by a third.
const PIECE_BYTES: usize = 512 * 1024;
/// While its words are waited for: gxserver takes a bigger first piece for a finished recording
/// (`MAX_FIRST_PIECE` in server/src/voice_agent/speech/hex_live.rs).
const LIVE_PIECE_BYTES: usize = 256 * 1024;
/// How often the file's header is brought up to date while recording.
const HEADER_EVERY: Duration = Duration::from_secs(2);
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(30);
/// While it records, a piece starts at most this often (the phone's `SEND_WHILE_RECORDING_MS`).
const SEND_WHILE_RECORDING: Duration = Duration::from_millis(750);
/// When the voice stops and its words are waited for, pieces follow this fast until they are there.
///
/// CDXC:HeyGhostex 2026-12-26 WHY: gxserver answers a piece with the words it has by then, so a word came with the piece after its own: "over" was on the card 1 to 2 seconds after it was spoken. Sending this fast all the time would have Hex write without a break while somebody talks.
const SEND_AT_PAUSE: Duration = Duration::from_millis(150);
/// Hex isn't there, or this slow anyway.
const MOST_AT_PAUSE: Duration = Duration::from_secs(5);
/// How often the sender listens for the end of the voice.
const LISTEN_EVERY: Duration = Duration::from_millis(40);
/// Quiet for this long is a pause, or the end.
const PAUSE: Duration = Duration::from_millis(60);
/// Below this the microphone hears silence (Dictate's `QUIET_LEVEL`).
const QUIET_LEVEL: f32 = 0.25;
/// What was heard is in the file this soon, where the sender reads it.
const FLUSH_EVERY: Duration = Duration::from_millis(40);
/// Stop waits for the piece on its way, so one that hangs must not hold it for long.
const LIVE_PIECE_TIMEOUT: Duration = Duration::from_secs(5);
/// gxserver restarting (an update, `start-server`) closes its port for about two seconds.
const RESTART_WAIT: Duration = Duration::from_secs(8);

/// Recordings still being made, which the unsent sweep must leave alone.
fn active_ids() -> std::sync::MutexGuard<'static, std::collections::HashSet<String>> {
    static ACTIVE: std::sync::OnceLock<Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    ACTIVE
        .get_or_init(|| Mutex::new(std::collections::HashSet::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether anything is being recorded right now.
pub(crate) fn recording_now() -> bool {
    !active_ids().is_empty()
}

/// Tells Read aloud whether Dictate's microphone is recording (`setDictating`), so a reply is not
/// read aloud into the recording.
fn report_microphone() {
    let recording = !active_ids().is_empty();
    crate::app::gx_chat::read_aloud_dictating(recording);
}

/// This app's own recordings folder.
fn folder() -> PathBuf {
    ghostex_paths::GhostexPaths::resolve()
        .state_dir
        .join("dictation-recordings")
}

/// A finished recording on this computer, waiting for gxserver to take it.
#[derive(Clone, Debug)]
pub(crate) struct LocalRecording {
    pub(crate) id: String,
    pub(crate) path: PathBuf,
    pub(crate) created_at: i64,
    pub(crate) duration_ms: u64,
    pub(crate) dismissed: bool,
    /// How much of the file gxserver took while it was being recorded.
    sent: usize,
}

impl LocalRecording {
    fn sidecar(&self) -> PathBuf {
        self.path.with_extension("json")
    }

    fn write_sidecar(&self) {
        let _ = fs::write(
            self.sidecar(),
            json!({"createdAt": self.created_at, "dismissed": self.dismissed}).to_string(),
        );
    }

    /// Marks it dismissed (the reader cancelled), so an upload after a crash keeps that.
    pub(crate) fn dismiss(&mut self) {
        self.dismissed = true;
        self.write_sidecar();
    }

    pub(crate) fn forget(&self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_file(self.sidecar());
    }
}

/// The words so far, and up to where in the recording they go (Hey Ghostex's only).
#[derive(Clone, Default)]
pub(crate) struct LiveWords {
    pub(crate) text: String,
    pub(crate) until: Duration,
}

/// Why the microphone did not start.
pub(crate) type StartError = AudioStartError;

/// A recording in progress. [`ActiveRecording::finish`] closes the file; dropping it without that
/// still leaves a valid file behind (the next upload sweep repairs and sends it).
pub(crate) struct ActiveRecording {
    recording: LocalRecording,
    started: Instant,
    stopped: Arc<AtomicBool>,
    running: Arc<Mutex<Option<VoiceAudio>>>,
    writer: Option<std::thread::JoinHandle<u64>>,
    /// The microphone failed after it started (the error, once).
    failure: Arc<Mutex<Option<AudioStartError>>>,
    /// The microphone gives only silence (a warning; the recording goes on).
    silent: Arc<AtomicBool>,
    /// How loud the microphone is now, for the pill's waveform (`level_meter.rs`).
    level: SharedLevel,
    /// Sends the recording on while it is made; answers how much of it gxserver took.
    sender: Option<std::thread::JoinHandle<usize>>,
    /// The words so far, when gxserver's engine hears the recording while it is made (Hex).
    heard: Arc<Mutex<LiveWords>>,
}

impl ActiveRecording {
    /// Creates the file and its writer thread, which writes what the answered sender is given.
    fn create() -> Result<(Self, std::sync::mpsc::Sender<Vec<i16>>), StartError> {
        let created_at = chrono::Utc::now().timestamp_millis();
        let id = format!(
            "d{created_at}-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        );
        let dir = folder();
        fs::create_dir_all(&dir).map_err(|error| {
            AudioStartError::Failed(format!("Couldn't create the recordings folder: {error}"))
        })?;
        let path = dir.join(format!("{id}.wav"));
        let mut file = fs::File::create(&path).map_err(|error| {
            AudioStartError::Failed(format!("Couldn't create the recording file: {error}"))
        })?;
        file.write_all(&wav_header(0)).map_err(|error| {
            AudioStartError::Failed(format!("Couldn't write the recording file: {error}"))
        })?;
        let recording = LocalRecording {
            id,
            path,
            created_at,
            duration_ms: 0,
            dismissed: false,
            sent: 0,
        };
        recording.write_sidecar();
        active_ids().insert(recording.id.clone());
        report_microphone();

        let (sender, receiver) = std::sync::mpsc::channel::<Vec<i16>>();
        let stopped = Arc::new(AtomicBool::new(false));
        let level = SharedLevel::default();
        let writer = {
            let stopped = stopped.clone();
            let meter = LevelMeter::new(level.clone());
            std::thread::Builder::new()
                .name("ghostex-dictation-writer".into())
                .spawn(move || write_samples(file, receiver, stopped, meter))
                .ok()
        };
        let active = Self {
            recording,
            started: Instant::now(),
            stopped,
            running: Arc::new(Mutex::new(None)),
            writer,
            failure: Arc::new(Mutex::new(None)),
            silent: Arc::new(AtomicBool::new(false)),
            level,
            sender: None,
            heard: Arc::default(),
        };
        Ok((active, sender))
    }

    /// Starts sending what is written on to gxserver. `live_words` asks for the words so far
    /// whatever Dictate's engine is.
    fn send_on(&mut self, live_words: bool) {
        self.sender = std::thread::Builder::new()
            .name("ghostex-dictation-sender".into())
            .spawn({
                let recording = self.recording.clone();
                let stopped = self.stopped.clone();
                let heard = self.heard.clone();
                let mut voice = live_words.then(|| Voice::new(self.level.clone()));
                move || send_while_recording(&recording, &stopped, &heard, &mut voice)
            })
            .ok();
    }

    /// A recording of what the answered sender is given, with its words as they are spoken: Hey
    /// Ghostex's microphone is open already (app/hey_ghostex/listening.rs).
    pub(crate) fn start_fed() -> Result<(Self, std::sync::mpsc::Sender<Vec<i16>>), StartError> {
        let (mut active, sender) = Self::create()?;
        active.send_on(true);
        Ok((active, sender))
    }

    /// Opens the microphone and starts writing. Blocks while macOS asks for microphone access the
    /// first time, so call it off the main thread.
    pub(crate) fn start() -> Result<Self, StartError> {
        Self::open(false)
    }

    /// [`Self::start`] with the words as they are spoken, whatever Dictate's engine is.
    pub(crate) fn start_live() -> Result<Self, StartError> {
        Self::open(true)
    }

    fn open(live_words: bool) -> Result<Self, StartError> {
        let (mut active, sender) = Self::create()?;
        let running = active.running.clone();
        let stopped = active.stopped.clone();
        let failure = active.failure.clone();
        let silent = active.silent.clone();
        // The first start is waited for, so a refused microphone is reported at once; restarts
        // (Bluetooth earbuds switching profile stop the engine) happen on the same thread.
        let (first, first_result) = std::sync::mpsc::channel::<Result<(), AudioStartError>>();
        {
            let running = running.clone();
            let stopped = stopped.clone();
            let failure = failure.clone();
            let silent = silent.clone();
            let _ = std::thread::Builder::new()
                .name("ghostex-dictation-microphone".into())
                .spawn(move || {
                    let (restart, restart_requested) = std::sync::mpsc::channel::<()>();
                    for attempt in 0..=MAX_AUDIO_RESTARTS {
                        let capture_sender = sender.clone();
                        let restart = restart.clone();
                        let silent = silent.clone();
                        // Settings › Dictation's microphone, read at each (re)start.
                        let started = VoiceAudio::start_with_microphone(
                            false,
                            false,
                            super::microphones::chosen(),
                            Box::new(move |samples| {
                                let _ = capture_sender.send(samples.to_vec());
                            }),
                            Box::new(move || {
                                let _ = restart.send(());
                            }),
                            Box::new(move || silent.store(true, Ordering::SeqCst)),
                        );
                        match started {
                            Ok(audio) => {
                                let Ok(mut slot) = running.lock() else {
                                    return;
                                };
                                if stopped.load(Ordering::SeqCst) {
                                    return;
                                }
                                *slot = Some(audio);
                                drop(slot);
                                if attempt == 0 {
                                    let _ = first.send(Ok(()));
                                }
                            }
                            Err(error) => {
                                if attempt == 0 {
                                    let _ = first.send(Err(error));
                                } else if let Ok(mut failure) = failure.lock() {
                                    *failure = Some(error);
                                }
                                return;
                            }
                        }
                        loop {
                            match restart_requested.recv_timeout(Duration::from_millis(200)) {
                                Ok(()) => break,
                                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                                    if !stopped.load(Ordering::SeqCst) => {}
                                Err(_) => return,
                            }
                        }
                        if let Ok(mut slot) = running.lock() {
                            slot.take();
                        }
                        if stopped.load(Ordering::SeqCst) {
                            return;
                        }
                    }
                    // Restarted as often as it may be and stopped again: the recording ends here,
                    // and what it has is transcribed.
                    if let Ok(mut failure) = failure.lock() {
                        *failure = Some(AudioStartError::Failed(
                            MICROPHONE_KEPT_STOPPING.to_string(),
                        ));
                    }
                });
        }
        match first_result.recv() {
            Ok(Ok(())) => {
                active.send_on(live_words);
                Ok(active)
            }
            Ok(Err(error)) => {
                // Nothing was recorded: leave no empty file behind.
                let recording = active.recording.clone();
                drop(active.finish());
                recording.forget();
                Err(error)
            }
            Err(_) => Err(AudioStartError::Failed(
                "The microphone could not start.".to_string(),
            )),
        }
    }

    pub(crate) fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    /// How loud the microphone is now, 0 to 1.
    pub(crate) fn level(&self) -> f32 {
        self.level.get()
    }

    /// The words so far; empty when gxserver's engine transcribes only finished recordings.
    pub(crate) fn heard(&self) -> String {
        self.live_words().text
    }

    pub(crate) fn live_words(&self) -> LiveWords {
        self.heard
            .lock()
            .map(|heard| heard.clone())
            .unwrap_or_default()
    }

    /// How much sound is written down by now.
    pub(crate) fn sound(&self) -> Duration {
        sound_in(&self.recording.path)
    }

    /// The file it is written to, for [`read_sound`].
    pub(crate) fn path(&self) -> &Path {
        &self.recording.path
    }

    /// Whether the microphone gives only silence, once (the recording goes on).
    pub(crate) fn take_silent(&self) -> bool {
        self.silent.swap(false, Ordering::SeqCst)
    }

    /// A microphone failure after the start (the device went away), once.
    pub(crate) fn take_failure(&self) -> Option<AudioStartError> {
        self.failure
            .lock()
            .ok()
            .and_then(|mut failure| failure.take())
    }

    /// Stops the microphone and closes the file. Blocks briefly while the writer drains.
    pub(crate) fn finish(mut self) -> LocalRecording {
        self.stopped.store(true, Ordering::SeqCst);
        if let Ok(mut slot) = self.running.lock() {
            slot.take();
        }
        let data_bytes = self
            .writer
            .take()
            .and_then(|writer| writer.join().ok())
            .unwrap_or(0);
        self.recording.duration_ms = data_bytes / 48;
        if let Some(sender) = self.sender.take() {
            sender.thread().unpark();
            self.recording.sent = sender.join().unwrap_or(0);
        }
        active_ids().remove(&self.recording.id);
        report_microphone();
        self.recording.clone()
    }
}

impl Drop for ActiveRecording {
    fn drop(&mut self) {
        active_ids().remove(&self.recording.id);
        report_microphone();
        self.stopped.store(true, Ordering::SeqCst);
        if let Ok(mut slot) = self.running.lock() {
            slot.take();
        }
    }
}

/// The 44-byte header of a 24 kHz mono PCM16 WAV holding `data_bytes`.
fn wav_header(data_bytes: u32) -> [u8; 44] {
    let mut header = [0u8; 44];
    header[0..4].copy_from_slice(b"RIFF");
    header[4..8].copy_from_slice(&(36 + data_bytes).to_le_bytes());
    header[8..12].copy_from_slice(b"WAVE");
    header[12..16].copy_from_slice(b"fmt ");
    header[16..20].copy_from_slice(&16u32.to_le_bytes());
    header[20..22].copy_from_slice(&1u16.to_le_bytes());
    header[22..24].copy_from_slice(&1u16.to_le_bytes());
    header[24..28].copy_from_slice(&SAMPLE_RATE.to_le_bytes());
    header[28..32].copy_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    header[32..34].copy_from_slice(&2u16.to_le_bytes());
    header[34..36].copy_from_slice(&16u16.to_le_bytes());
    header[36..40].copy_from_slice(b"data");
    header[40..44].copy_from_slice(&data_bytes.to_le_bytes());
    header
}

/// How much sound the recording at `path` holds.
fn sound_in(path: &Path) -> Duration {
    let bytes = fs::metadata(path).map_or(0, |file| file.len());
    let sound = bytes.saturating_sub(wav_header(0).len() as u64);
    Duration::from_millis(sound * 1000 / u64::from(SAMPLE_RATE * 2))
}

/// The writer thread: appends samples, keeps the header current every couple of seconds, feeds
/// the pill's level meter, and answers how many audio bytes were written once the microphone stops.
fn write_samples(
    file: fs::File,
    receiver: std::sync::mpsc::Receiver<Vec<i16>>,
    stopped: Arc<AtomicBool>,
    mut meter: LevelMeter,
) -> u64 {
    let mut out = BufWriter::new(file);
    let mut written: u64 = 0;
    let mut last_header = Instant::now();
    let mut last_flush = Instant::now();
    loop {
        match receiver.recv_timeout(Duration::from_millis(100)) {
            Ok(samples) => {
                meter.push(&samples);
                let bytes: Vec<u8> = samples
                    .iter()
                    .flat_map(|sample| sample.to_le_bytes())
                    .collect();
                if out.write_all(&bytes).is_ok() {
                    written += bytes.len() as u64;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if stopped.load(Ordering::SeqCst) {
            // What the audio thread already queued still belongs to the recording.
            while let Ok(samples) = receiver.try_recv() {
                let bytes: Vec<u8> = samples
                    .iter()
                    .flat_map(|sample| sample.to_le_bytes())
                    .collect();
                if out.write_all(&bytes).is_ok() {
                    written += bytes.len() as u64;
                }
            }
            break;
        }
        if last_flush.elapsed() >= FLUSH_EVERY {
            last_flush = Instant::now();
            let _ = out.flush();
        }
        if last_header.elapsed() >= HEADER_EVERY {
            last_header = Instant::now();
            let _ = rewrite_header(&mut out, written);
        }
    }
    let _ = rewrite_header(&mut out, written);
    written
}

fn rewrite_header(out: &mut BufWriter<fs::File>, written: u64) -> std::io::Result<()> {
    out.flush()?;
    let file = out.get_mut();
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&wav_header(written.min(u32::MAX as u64 - 36) as u32))?;
    file.seek(SeekFrom::End(0))?;
    file.sync_data()
}

/// Where the voice is whose words are waited for.
struct Voice {
    level: SharedLevel,
    /// When it was last heard, and up to where in the sound.
    last: Option<(Instant, Duration)>,
}

impl Voice {
    fn new(level: SharedLevel) -> Self {
        Self { level, last: None }
    }

    /// Whether somebody just stopped speaking and the last words aren't written yet.
    fn waits(&mut self, recording: &LocalRecording, heard: &Mutex<LiveWords>) -> bool {
        if self.level.get() >= QUIET_LEVEL {
            self.last = Some((Instant::now(), sound_in(&recording.path)));
            return false;
        }
        let Some((at, end)) = self.last else {
            return false;
        };
        (PAUSE..MOST_AT_PAUSE).contains(&at.elapsed())
            && heard.lock().is_ok_and(|heard| heard.until < end)
    }
}

/// The sender thread: every [`SEND_WHILE_RECORDING`] hands gxserver what the writer wrote since, as
/// an unfinished piece, and keeps `heard` at the words it answers with. A piece that fails ends this
/// and nothing else: the upload after Stop goes on from what gxserver took, which this answers.
fn send_while_recording(
    recording: &LocalRecording,
    stopped: &AtomicBool,
    heard: &Mutex<LiveWords>,
    voice: &mut Option<Voice>,
) -> usize {
    let live_words = voice.is_some();
    let mut sent = 0;
    let mut began = Instant::now();
    loop {
        while !stopped.load(Ordering::SeqCst) {
            let since = began.elapsed();
            let waits = voice
                .as_mut()
                .is_some_and(|voice| voice.waits(recording, heard));
            if since >= SEND_WHILE_RECORDING || (waits && since >= SEND_AT_PAUSE) {
                break;
            }
            let wait = SEND_WHILE_RECORDING - since;
            std::thread::park_timeout(if live_words {
                wait.min(LISTEN_EVERY)
            } else {
                wait
            });
        }
        if stopped.load(Ordering::SeqCst) {
            return sent;
        }
        began = Instant::now();
        let most = if live_words {
            LIVE_PIECE_BYTES
        } else {
            PIECE_BYTES
        };
        let Ok(chunk) = read_from(&recording.path, sent, most) else {
            return sent;
        };
        if chunk.is_empty() {
            continue;
        }
        let answer = rpc_waiting(
            "saveDictationRecording",
            json!({
                "id": recording.id,
                "offset": sent,
                "chunk": base64::engine::general_purpose::STANDARD.encode(&chunk),
                "done": false,
                "liveWords": live_words,
            }),
            LIVE_PIECE_TIMEOUT,
            Duration::ZERO,
        );
        let answer = match answer {
            Ok(answer) => answer,
            // Hey Ghostex waits for "over" in the words, so a busy computer must not end them.
            Err(_) if live_words => continue,
            Err(_) => return sent,
        };
        let Some(received) = answer["received"].as_u64() else {
            return sent;
        };
        sent = received as usize;
        if let Ok(mut heard) = heard.lock() {
            if let Some(words) = answer["partialText"].as_str() {
                heard.text = words.to_string();
            }
            if let Some(until) = answer["partialMs"].as_u64() {
                heard.until = Duration::from_millis(until);
            }
        }
    }
}

/// The samples of the recording at `path` between two moments of it.
pub(crate) fn read_sound(
    path: &Path,
    from: Duration,
    until: Duration,
) -> std::io::Result<Vec<i16>> {
    let sample = |at: Duration| at.as_millis() as usize * SAMPLE_RATE as usize / 1000;
    let bytes = read_from(
        path,
        wav_header(0).len() + sample(from) * 2,
        (sample(until) - sample(from)) * 2,
    )?;
    Ok(bytes
        .chunks_exact(2)
        .map(|sample| i16::from_le_bytes([sample[0], sample[1]]))
        .collect())
}

/// Up to `most` bytes of `path` from byte `offset` on.
fn read_from(path: &Path, offset: usize, most: usize) -> std::io::Result<Vec<u8>> {
    let mut file = fs::File::open(path)?;
    file.seek(SeekFrom::Start(offset as u64))?;
    let mut chunk = Vec::new();
    file.take(most as u64).read_to_end(&mut chunk)?;
    Ok(chunk)
}

/// What gxserver answered for a recording it took.
pub(crate) type Dictation = Value;

/// Calls this computer's gxserver (`/api/<method>`), waiting out a restart.
pub(crate) fn rpc(method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
    rpc_waiting(method, params, timeout, RESTART_WAIT)
}

/// [`rpc`] that waits `restart_wait` for a restarting gxserver (zero: a press that must not stall).
pub(crate) fn rpc_waiting(
    method: &str,
    params: Value,
    timeout: Duration,
    restart_wait: Duration,
) -> Result<Value, String> {
    let (status, body) = crate::app::helpers::gxserver_post_typed_operation_across_restart(
        &format!("/api/{method}"),
        &params,
        timeout,
        restart_wait,
    )?;
    let mut envelope: Value = serde_json::from_str(&body)
        .map_err(|_| "Ghostex's service returned an answer it couldn't read.".to_string())?;
    if envelope["ok"] == false || !(200..300).contains(&status) {
        return Err(envelope["message"]
            .as_str()
            .or(envelope["error"]["message"].as_str())
            .map(str::to_string)
            .unwrap_or_else(|| format!("Ghostex's service answered HTTP {status}.")));
    }
    Ok(envelope["result"].take())
}

/// Sends a finished recording to gxserver in pieces and deletes this app's copy once gxserver has
/// it. Answers the recording as gxserver keeps it. Blocking.
pub(crate) fn upload(
    recording: &LocalRecording,
    language: Option<&str>,
) -> Result<Dictation, String> {
    let bytes = fs::read(&recording.path)
        .map_err(|error| format!("Couldn't read the recording: {error}"))?;
    let mut offset = recording.sent.min(bytes.len());
    loop {
        let end = (offset + PIECE_BYTES).min(bytes.len());
        let done = end == bytes.len();
        let answer = rpc(
            "saveDictationRecording",
            json!({
                "id": recording.id,
                "offset": offset,
                "chunk": base64::engine::general_purpose::STANDARD.encode(&bytes[offset..end]),
                "done": done,
                "createdAt": recording.created_at,
                "durationMs": recording.duration_ms,
                "client": "desktop",
                "dismissed": recording.dismissed,
                "language": language,
            }),
            UPLOAD_TIMEOUT,
        )?;
        if answer["dictation"].is_object() {
            // The only copy left is the one gxserver says it has.
            if answer["dictation"]["audioKept"].as_bool() == Some(false) {
                return Err("Ghostex's service didn't keep the recording's audio.".to_string());
            }
            recording.forget();
            return Ok(answer["dictation"].clone());
        }
        let received = answer["received"].as_u64().unwrap_or(end as u64) as usize;
        if done && received >= bytes.len() {
            return Err("Ghostex's service didn't confirm the recording.".to_string());
        }
        offset = received.min(bytes.len());
    }
}

/// Recordings this app made that gxserver never confirmed (it was down, or the app quit while
/// uploading), oldest first. A file a crash left without a header size is still valid: gxserver
/// sizes it from its length.
pub(crate) fn unsent() -> Vec<LocalRecording> {
    let Ok(entries) = fs::read_dir(folder()) else {
        return Vec::new();
    };
    let mut recordings: Vec<LocalRecording> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "wav"))
        .filter(|path| {
            path.file_stem()
                .is_none_or(|id| !active_ids().contains(id.to_string_lossy().as_ref()))
        })
        .filter_map(|path| local_recording(&path))
        .collect();
    recordings.sort_by_key(|recording| recording.created_at);
    recordings
}

fn local_recording(path: &Path) -> Option<LocalRecording> {
    let id = path.file_stem()?.to_string_lossy().into_owned();
    let sidecar: Value = fs::read_to_string(path.with_extension("json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    let length = fs::metadata(path).ok()?.len();
    if length <= 44 {
        // The microphone never delivered anything.
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(path.with_extension("json"));
        return None;
    }
    Some(LocalRecording {
        id,
        path: path.to_path_buf(),
        created_at: sidecar["createdAt"].as_i64().unwrap_or(0),
        duration_ms: (length - 44) / 48,
        // A recording that was never stopped (the app quit) has nobody waiting for its text.
        dismissed: sidecar["dismissed"].as_bool().unwrap_or(true),
        sent: 0,
    })
}

/// Sends every unconfirmed recording (blocking). Answers how many gxserver took.
pub(crate) fn send_unsent() -> usize {
    unsent()
        .iter()
        .filter(|recording| upload(recording, None).is_ok())
        .count()
}
