//! Dictate's recordings: every dictation's audio, kept on this computer with what became of it
//! (transcribed text, a failure and its reason, or dismissed), so a dictation is never lost to a
//! refused key, an empty account, a dropped connection or a restart.
//!
//! A client records to a file of its own first and uploads it here in pieces once the reader
//! stops (`/api/saveDictationRecording`); only then is it transcribed (`transcribe.rs`). The
//! client keeps its copy until this store answers that the whole file arrived. Each recording is
//! `<id>.json` beside its audio, in `<gxserver state>/voice-agent/dictations/`: the uploaded
//! `<id>.wav` (about 2.9 MB a minute) while it is being transcribed, then `<id>.m4a` (AAC at
//! 32 kbit/s, about 240 KB a minute) where macOS's `afconvert` or `ffmpeg` can make it
//! ([`compress_kept`]). Recordings are kept for 60 days by
//! default (or until the user deletes them earlier).
//!
//! CDXC:VoiceMode 2026-10-20 DECISION:
//! User: "i want that we never lose what the user was trying to transcribe please, if dictation fails we need to say so and allow the user to transcribe what we had recorded so far (we need to keep that voice recording basically)" and "we can't fail the dictation due to any issues with api or connection. please fully separate recording the audio from sending it to the api and getting transcription, they are not related". Recording and transcribing are two steps; a cancelled or dismissed recording is kept ("even if he cancels it we need to save so user can hover over the voice button and click Transcribe previous"), and every recording is listed in Settings > Voice's Dictation history.
//! CDXC:VoiceMode 2026-12-16 DECISION (Q1712):
//! User: "keep recordings for 60 days by default not indefinite", and compress Linux/Windows WAV
//! recordings via `ffmpeg` when available (matching macOS `afconvert` 32 kbit/s AAC `.m4a`).
//! CDXC:VoiceMode 2026-10-20 SEE-ALSO:
//! `transcribe.rs` (xAI's batch speech-to-text), `recordings_http.rs` (the API), the desktop's `apps/desktop/src/app/voice_agent/recorder.rs` and `dictation.rs`, the phone's `src/voice/dictation.ts` and `GhostexVoiceRecorder.kt`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::paths::GxserverPaths;

/// What became of a recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Status {
    /// Uploaded; nobody asked for its text yet.
    Recorded,
    Transcribing,
    /// A recording an older gxserver left `polishing` (AI polish, removed: `speech/cleanup.rs`)
    /// already holds its cleaned text, so it reads as transcribed.
    #[serde(alias = "polishing")]
    Transcribed,
    Failed,
    /// Cancelled while recording or while transcribing; Recover transcribes it.
    Dismissed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Problem {
    pub(super) code: String,
    /// The sentence clients show: what went wrong and what to do, in plain words.
    pub(super) message: String,
    /// The provider whose key the transcription used (`xai`, `openai`), so a client's Check key
    /// opens that key's field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) provider: Option<String>,
    /// The provider's own words, when it gave a reason (shown on hover, never instead of `message`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) detail: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Recording {
    pub(super) id: String,
    /// Milliseconds since the epoch when the reader pressed Dictate.
    pub(super) created_at: i64,
    pub(super) duration_ms: u64,
    /// `desktop` or `phone`.
    pub(super) client: String,
    /// The audio's file name in the folder.
    pub(super) audio_file: String,
    pub(super) audio_bytes: u64,
    pub(super) status: Status,
    #[serde(default)]
    pub(super) text: Option<String>,
    #[serde(default)]
    pub(super) error: Option<Problem>,
    /// The recognizer's language hint the client sent ("en"), reused by Transcribe again.
    #[serde(default)]
    pub(super) language: Option<String>,
    /// What made the text: `{engine, label}` (`speech/dictate.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) engine: Option<Value>,
    /// What Hey Ghostex made of it: `{text, note, pictures: [{number, path}], sentTo?}`, so Past
    /// recordings shows the circled parts and can send it again. `sentTo` is the chat's title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) request: Option<Value>,
    pub(super) updated_at: i64,
}

impl Recording {
    /// What clients get. `path` is the audio on this computer, for the desktop's Play and Download.
    pub(super) fn to_client(&self, paths: &GxserverPaths) -> Value {
        let path = folder(paths).join(&self.audio_file);
        json!({
            "id": self.id,
            "createdAt": self.created_at,
            "durationMs": self.duration_ms,
            "client": self.client,
            "status": self.status,
            "text": self.text,
            "engine": self.engine,
            "request": self.request,
            "error": self.error,
            "format": audio_format(&self.audio_file),
            "bytes": self.audio_bytes,
            "path": path.to_string_lossy(),
            // The file is there now: clients say "your recording is safe" only then.
            "audioKept": self.has_audio(paths),
            "waitingForHex": super::hex_waiting::is_waiting(&self.id),
            "updatedAt": self.updated_at,
        })
    }

    /// Whether the audio file is there, asked of the disk rather than the record.
    fn has_audio(&self, paths: &GxserverPaths) -> bool {
        fs::metadata(folder(paths).join(&self.audio_file))
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
    }

    /// Whether Transcribe previous may pick it: it has no text yet and nothing is transcribing it.
    pub(super) fn awaiting_text(&self) -> bool {
        matches!(
            self.status,
            Status::Recorded | Status::Failed | Status::Dismissed
        )
    }
}

fn audio_format(file: &str) -> &'static str {
    if file.ends_with(".m4a") {
        "m4a"
    } else {
        "wav"
    }
}

pub(super) fn folder(paths: &GxserverPaths) -> PathBuf {
    paths.root_dir.join("voice-agent").join("dictations")
}

/// Serializes every write to the folder (uploads, status changes, deletes).
fn lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Bumped by a dismiss, so a transcription that finishes after the reader cancelled it is not saved
/// over the dismissal.
fn generations() -> std::sync::MutexGuard<'static, HashMap<String, u64>> {
    static GENERATIONS: std::sync::OnceLock<Mutex<HashMap<String, u64>>> =
        std::sync::OnceLock::new();
    GENERATIONS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn generation(id: &str) -> u64 {
    generations().get(id).copied().unwrap_or(0)
}

fn bump_generation(id: &str) {
    *generations().entry(id.to_string()).or_insert(0) += 1;
}

pub(super) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Client-made ids: letters, digits, `-` and `_`, at most 64.
pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn record_path(paths: &GxserverPaths, id: &str) -> PathBuf {
    folder(paths).join(format!("{id}.json"))
}

fn part_path(paths: &GxserverPaths, id: &str) -> PathBuf {
    folder(paths).join(format!("{id}.wav.part"))
}

pub(super) fn read(paths: &GxserverPaths, id: &str) -> Option<Recording> {
    if !valid_id(id) {
        return None;
    }
    fs::read_to_string(record_path(paths, id))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
}

/// Writes the record through a temporary file, so a crash never leaves half a record.
fn write(paths: &GxserverPaths, recording: &Recording) -> Result<(), String> {
    let path = record_path(paths, &recording.id);
    let temp = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(recording).map_err(|error| error.to_string())?;
    fs::create_dir_all(folder(paths))
        .and_then(|_| fs::write(&temp, text))
        .and_then(|_| fs::rename(&temp, &path))
        .map_err(|error| format!("Couldn't save the recording's details: {error}"))
}

/// Every recording, newest first.
pub(super) fn list(paths: &GxserverPaths) -> Vec<Recording> {
    let Ok(entries) = fs::read_dir(folder(paths)) else {
        return Vec::new();
    };
    let mut recordings: Vec<Recording> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| fs::read_to_string(path).ok())
        .filter_map(|text| serde_json::from_str::<Recording>(&text).ok())
        .collect();
    recordings.sort_by_key(|recording| std::cmp::Reverse(recording.created_at));
    recordings
}

/// The newest recording that has no text yet: what Transcribe previous transcribes.
pub(super) fn latest_awaiting_text(paths: &GxserverPaths) -> Option<Recording> {
    list(paths).into_iter().find(Recording::awaiting_text)
}

/// Changes a recording's status (and text or error) under the folder lock.
pub(super) fn update(
    paths: &GxserverPaths,
    id: &str,
    change: impl FnOnce(&mut Recording),
) -> Result<Recording, String> {
    let _guard = lock();
    let mut recording =
        read(paths, id).ok_or_else(|| "That recording no longer exists.".to_string())?;
    change(&mut recording);
    recording.updated_at = now_ms();
    write(paths, &recording)?;
    Ok(recording)
}

/// Marks a recording dismissed and stops a transcription in flight from saving over it. Text that
/// arrived just before the reader cancelled is kept, so Recover answers at once.
pub(super) fn dismiss(paths: &GxserverPaths, id: &str) -> Result<Recording, String> {
    bump_generation(id);
    update(paths, id, |recording| recording.status = Status::Dismissed)
}

/// Keeps what Hey Ghostex made of a recording; `sent_to` alone says where that went.
pub(super) fn note_request(
    paths: &GxserverPaths,
    id: &str,
    request: Option<Value>,
    sent_to: Option<&str>,
) -> Result<Recording, String> {
    update(paths, id, |recording| {
        if let Some(request) = request {
            recording.request = Some(request);
        }
        if let (Some(request), Some(sent_to)) = (recording.request.as_mut(), sent_to) {
            request["sentTo"] = json!(sent_to);
        }
    })
}

pub(super) fn delete(paths: &GxserverPaths, id: &str) -> Result<(), String> {
    let _guard = lock();
    bump_generation(id);
    // A recording given up before its last piece (Hey Ghostex, woken by mistake) has only these.
    let unfinished = fs::remove_file(part_path(paths, id)).is_ok();
    let Some(recording) = read(paths, id) else {
        return if unfinished {
            Ok(())
        } else {
            Err("That recording no longer exists.".to_string())
        };
    };
    let _ = fs::remove_file(folder(paths).join(&recording.audio_file));
    fs::remove_file(record_path(paths, id))
        .map_err(|error| format!("Couldn't delete the recording: {error}"))
}

/// One piece of an upload.
pub(super) struct Piece<'a> {
    pub(super) id: &'a str,
    pub(super) offset: u64,
    pub(super) bytes: &'a [u8],
    /// The last piece: the file is complete and becomes a recording.
    pub(super) done: Option<Finished>,
}

/// What the client knows about a finished recording.
pub(super) struct Finished {
    pub(super) created_at: i64,
    pub(super) duration_ms: u64,
    pub(super) client: String,
    pub(super) dismissed: bool,
    pub(super) language: Option<String>,
}

/// What an upload step answers.
pub(super) enum Saved {
    /// The bytes so far, so a client that lost an answer resumes at the right offset.
    Partial(u64),
    Complete(Recording),
}

/// Writes one piece at its offset (pieces may be resent) and, after the last one, turns the file
/// into a recording. A recording that already exists answers itself, so a resent last piece after
/// a lost answer is harmless; one whose audio is gone takes the client's copy again.
pub(super) fn save_piece(paths: &GxserverPaths, piece: Piece<'_>) -> Result<Saved, String> {
    let _guard = lock();
    if let Some(existing) = read(paths, piece.id).filter(|existing| existing.has_audio(paths)) {
        return Ok(Saved::Complete(existing));
    }
    let part = part_path(paths, piece.id);
    let failed = |error: std::io::Error| format!("Couldn't save the recording: {error}");
    fs::create_dir_all(folder(paths)).map_err(failed)?;
    let mut file = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&part)
        .map_err(failed)?;
    let length = file.metadata().map_err(failed)?.len();
    if piece.offset > length {
        // A piece went missing: the client resends from what is here.
        return Ok(Saved::Partial(length));
    }
    file.seek(SeekFrom::Start(piece.offset)).map_err(failed)?;
    file.write_all(piece.bytes).map_err(failed)?;
    let end = piece.offset + piece.bytes.len() as u64;
    file.set_len(end).map_err(failed)?;
    file.sync_all().map_err(failed)?;
    drop(file);
    let Some(finished) = piece.done else {
        return Ok(Saved::Partial(end));
    };
    repair_wav_header(&part).map_err(failed)?;
    let wav = folder(paths).join(format!("{}.wav", piece.id));
    fs::rename(&part, &wav).map_err(failed)?;
    // No file means nothing was kept: the client hears so and keeps its own copy.
    let audio_bytes = fs::metadata(&wav).map_err(failed)?.len();
    let now = now_ms();
    let recording = Recording {
        id: piece.id.to_string(),
        created_at: if finished.created_at > 0 {
            finished.created_at
        } else {
            now
        },
        duration_ms: finished.duration_ms.max(wav_duration_ms(end)),
        client: finished.client,
        audio_file: format!("{}.wav", piece.id),
        audio_bytes,
        status: if finished.dismissed {
            Status::Dismissed
        } else {
            Status::Recorded
        },
        text: None,
        error: None,
        language: finished.language,
        engine: None,
        request: None,
        updated_at: now,
    };
    write(paths, &recording)?;
    Ok(Saved::Complete(recording))
}

/// 24 kHz mono PCM16 after a 44-byte header.
fn wav_duration_ms(file_bytes: u64) -> u64 {
    file_bytes.saturating_sub(44) / 48
}

/// Writes the RIFF and data sizes from the file's real length: a client that crashed mid-recording
/// never got to write them.
fn repair_wav_header(path: &Path) -> std::io::Result<()> {
    let mut file = fs::OpenOptions::new().read(true).write(true).open(path)?;
    let length = file.metadata()?.len();
    if length < 44 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "the recording is empty",
        ));
    }
    let data = (length - 44).min(u32::MAX as u64) as u32;
    file.seek(SeekFrom::Start(4))?;
    file.write_all(&(data + 36).to_le_bytes())?;
    file.seek(SeekFrom::Start(40))?;
    file.write_all(&data.to_le_bytes())?;
    file.sync_all()
}

/// Recordings older than 60 days are pruned by the daily storage cleanup sweep (Q1712, 2026-12-16).
const RECORDING_MAX_AGE: Duration = Duration::from_secs(60 * crate::storage_cleanup::DAY.as_secs());
/// Abandoned `.wav.part` uploads and orphaned audio files older than 7 days are removed.
const ORPHAN_MAX_AGE: Duration = Duration::from_secs(7 * crate::storage_cleanup::DAY.as_secs());
const AUDIO_CONVERT_TIMEOUT: Duration = Duration::from_secs(60);
const KNOWN_FFMPEG_LOCATIONS: &[&str] = &[
    "/opt/homebrew/bin/ffmpeg",
    "/usr/local/bin/ffmpeg",
    "/usr/bin/ffmpeg",
    "/run/current-system/sw/bin/ffmpeg",
];

/// Finds an `ffmpeg` binary (`GHOSTEX_FFMPEG`, `PATH`, or common install directories), cached once
/// per gxserver process.
pub(super) fn find_ffmpeg() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            let mut candidates = Vec::new();
            if let Some(path) = std::env::var_os("GHOSTEX_FFMPEG").filter(|p| !p.is_empty()) {
                candidates.push(PathBuf::from(path));
            }
            let name = if cfg!(windows) {
                "ffmpeg.exe"
            } else {
                "ffmpeg"
            };
            if let Some(path) = std::env::var_os("PATH") {
                for dir in std::env::split_paths(&path) {
                    candidates.push(dir.join(name));
                }
            }
            candidates.extend(KNOWN_FFMPEG_LOCATIONS.iter().map(PathBuf::from));
            candidates.into_iter().find(|path| path.is_file())
        })
        .as_deref()
}

fn run_with_timeout(mut cmd: Command, limit: Duration) -> bool {
    let Ok(mut child) = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// Replaces recording `id`'s WAV by an AAC `.m4a` (about a twelfth of the size) where macOS's
/// `afconvert` or `ffmpeg` exists; the WAV stays when neither does, when converting fails, and
/// while the recording is being transcribed (unless `by_its_transcription`, which reads the file
/// only afterwards). Answers the recording as it now is. Blocking.
///
/// CDXC:Dictate 2026-12-22 WHY: This ran while the last piece was saved, so every dictation waited for it and then again for turning the AAC back into a WAV for Hex or Superwhisper: 0.3 s for 5 s of speech, 1 s for a minute, on the user's Linux PC. The engines get the WAV as it was recorded, and the file shrinks after its text is back.
pub(super) fn compress_kept(
    paths: &GxserverPaths,
    id: &str,
    by_its_transcription: bool,
) -> Option<Recording> {
    let recording = read(paths, id)?;
    let may_shrink = |recording: &Recording| {
        recording.audio_file.ends_with(".wav")
            && (by_its_transcription || recording.status != Status::Transcribing)
    };
    if !may_shrink(&recording) {
        return Some(recording);
    }
    let wav = folder(paths).join(&recording.audio_file);
    // A name of its own: the same recording may be converted twice at once.
    let made = folder(paths).join(format!(
        "{id}.{}.new.m4a",
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    ));
    let converted = encode_m4a(&wav, &made);
    let _guard = lock();
    let current = read(paths, id);
    let bytes = fs::metadata(&made).map_or(0, |meta| meta.len());
    match current {
        Some(mut current)
            if converted
                && bytes > 0
                && current.audio_file == recording.audio_file
                && may_shrink(&current) =>
        {
            let kept = format!("{id}.m4a");
            if fs::rename(&made, folder(paths).join(&kept)).is_err() {
                let _ = fs::remove_file(&made);
                return Some(current);
            }
            current.audio_file = kept;
            current.audio_bytes = bytes;
            if write(paths, &current).is_ok() {
                let _ = fs::remove_file(&wav);
            }
            read(paths, id)
        }
        current => {
            let _ = fs::remove_file(&made);
            current
        }
    }
}

/// Recordings of the last days still kept as WAV (nobody asked for their text, or gxserver stopped
/// before it shrank them).
fn compress_leftovers(paths: &GxserverPaths) {
    if !Path::new(AFCONVERT).is_file() && find_ffmpeg().is_none() {
        return;
    }
    let now = now_ms();
    let settled = LEFTOVER_MIN_AGE.as_millis() as i64;
    let recent = LEFTOVER_MAX_AGE.as_millis() as i64;
    for recording in list(paths) {
        let age = now - recording.created_at;
        if recording.audio_file.ends_with(".wav") && age > settled && age < recent {
            compress_kept(paths, &recording.id, false);
        }
    }
}

const AFCONVERT: &str = "/usr/bin/afconvert";
/// A younger one may still be asked for its text.
const LEFTOVER_MIN_AGE: Duration = Duration::from_secs(60 * 60);
/// The cleanup runs daily; older WAVs are from before recordings were compressed on this computer.
const LEFTOVER_MAX_AGE: Duration = Duration::from_secs(3 * crate::storage_cleanup::DAY.as_secs());

fn encode_m4a(wav: &Path, m4a: &Path) -> bool {
    let afconvert = Path::new(AFCONVERT);
    if afconvert.is_file() {
        let mut cmd = Command::new(afconvert);
        cmd.args(["-f", "m4af", "-d", "aac", "-b", "32000"])
            .arg(wav)
            .arg(m4a);
        run_with_timeout(cmd, AUDIO_CONVERT_TIMEOUT)
    } else if let Some(ffmpeg) = find_ffmpeg() {
        let mut cmd = crate::platform::process::background_command(ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(wav)
            .args([
                "-vn",
                "-c:a",
                "aac",
                "-b:a",
                "32k",
                "-movflags",
                "+faststart",
            ])
            .arg(m4a);
        run_with_timeout(cmd, AUDIO_CONVERT_TIMEOUT)
    } else {
        false
    }
}

/// Decodes an `.m4a` recording to a temporary 16 kHz mono PCM WAV beside it, using macOS's
/// `afconvert` when present and `ffmpeg` otherwise (used by Hex and Superwhisper).
pub(super) fn decode_m4a_to_wav(path: &Path) -> Result<PathBuf, String> {
    let wav = path.with_extension(format!("{}.16k.wav", uuid::Uuid::new_v4().simple()));
    let afconvert = Path::new(AFCONVERT);
    let ok = if afconvert.is_file() {
        let mut cmd = Command::new(afconvert);
        cmd.args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"])
            .arg(path)
            .arg(&wav);
        run_with_timeout(cmd, AUDIO_CONVERT_TIMEOUT)
    } else if let Some(ffmpeg) = find_ffmpeg() {
        let mut cmd = crate::platform::process::background_command(ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(path)
            .args(["-vn", "-ar", "16000", "-ac", "1", "-c:a", "pcm_s16le"])
            .arg(&wav);
        run_with_timeout(cmd, AUDIO_CONVERT_TIMEOUT)
    } else {
        return Err(
            "This recording is AAC (.m4a), which requires afconvert or ffmpeg to decode."
                .to_string(),
        );
    };
    if ok && fs::metadata(&wav).is_ok_and(|meta| meta.len() >= 44) {
        Ok(wav)
    } else {
        let _ = fs::remove_file(&wav);
        Err("Couldn't decode the recording.".to_string())
    }
}

/// Prunes dictation recordings older than [`RECORDING_MAX_AGE`] (60 days), plus stale `.wav.part`
/// uploads and orphaned audio files older than 7 days, and shrinks recent recordings still kept as
/// WAV.
pub(crate) fn prune_old_recordings(
    paths: &GxserverPaths,
    now: SystemTime,
) -> crate::storage_cleanup::Tally {
    let tally = prune(paths, now);
    compress_leftovers(paths);
    tally
}

fn prune(paths: &GxserverPaths, now: SystemTime) -> crate::storage_cleanup::Tally {
    use crate::storage_cleanup::{is_older, remove_file, Since, Tally};
    let _guard = lock();
    let dir = folder(paths);
    let mut tally = Tally::default();
    let Ok(entries) = fs::read_dir(&dir) else {
        return tally;
    };
    let now_epoch_ms = now
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or_else(now_ms);
    let cutoff_ms = now_epoch_ms.saturating_sub(RECORDING_MAX_AGE.as_millis() as i64);
    let mut kept_audio_files: HashSet<String> = HashSet::new();
    let mut all_paths: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let parsed = fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str::<Recording>(&text).ok());
            match parsed {
                Some(recording) => {
                    let expired = recording.status != Status::Transcribing
                        && if recording.created_at > 0 {
                            recording.created_at < cutoff_ms
                        } else {
                            is_older(&meta, Since::Modified, RECORDING_MAX_AGE, now)
                        };
                    if expired {
                        bump_generation(&recording.id);
                        if !recording.audio_file.is_empty() {
                            let audio_path = dir.join(&recording.audio_file);
                            if let Ok(audio_meta) = fs::symlink_metadata(&audio_path) {
                                if audio_meta.is_file() {
                                    remove_file(&audio_path, &audio_meta, &mut tally);
                                }
                            }
                        }
                        remove_file(&path, &meta, &mut tally);
                    } else if !recording.audio_file.is_empty() {
                        kept_audio_files.insert(recording.audio_file);
                    }
                }
                None => {
                    if is_older(&meta, Since::Modified, RECORDING_MAX_AGE, now) {
                        remove_file(&path, &meta, &mut tally);
                    }
                }
            }
        } else {
            all_paths.push(path);
        }
    }
    for path in all_paths {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let is_orphan_part = name.ends_with(".wav.part") || name.ends_with(".tmp");
        let is_orphan_audio =
            (name.ends_with(".wav") || name.ends_with(".m4a")) && !kept_audio_files.contains(name);
        if (is_orphan_part || is_orphan_audio)
            && is_older(&meta, Since::Modified, ORPHAN_MAX_AGE, now)
        {
            remove_file(&path, &meta, &mut tally);
        }
    }
    tally
}

/// Runs [`recover_after_restart`] once per gxserver run, before its first recordings request.
pub(super) fn ensure_recovered(paths: &GxserverPaths) {
    static RECOVERED: std::sync::Once = std::sync::Once::new();
    RECOVERED.call_once(|| recover_after_restart(paths));
}

/// After a gxserver start: a transcription the restart interrupted is marked failed so it can be
/// tried again, and uploads left half-done by a client that never came back are dropped after a
/// week.
fn recover_after_restart(paths: &GxserverPaths) {
    for recording in list(paths) {
        if recording.status == Status::Transcribing {
            let _ = update(paths, &recording.id, |recording| {
                recording.status = Status::Failed;
                recording.error = Some(Problem {
                    code: "interrupted".to_string(),
                    message:
                        "Ghostex restarted while this was being transcribed. Transcribe again."
                            .to_string(),
                    provider: None,
                    detail: None,
                });
            });
        }
    }
    let Ok(entries) = fs::read_dir(folder(paths)) else {
        return;
    };
    let week = std::time::Duration::from_secs(7 * 24 * 3600);
    for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
        let stale = path.to_string_lossy().ends_with(".wav.part")
            && fs::metadata(&path)
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|modified| modified.elapsed().ok())
                .is_some_and(|age| age > week);
        if stale {
            let _ = fs::remove_file(path);
        }
    }
}
