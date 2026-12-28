//! Hex hears a recording while it is being made: each piece a client sends while recording
//! (`/api/saveDictationRecording` without `done`) goes on to Hex's live transcription
//! (`/streams`, Hex's docs/streams.md), so the words so far can be shown (`partialText`) and a long
//! recording has its text a moment after Stop instead of after a transcription of the whole file.
//!
//! One thread per recording talks to Hex; saving a piece only hands it over. Nothing here can fail a
//! dictation: the recording is saved first, and whenever there is no live text to use (an older Hex,
//! another model or language held there, a piece that went missing) the finished file is transcribed
//! as before (`transcribe.rs`).
//!
//! CDXC:Dictate 2026-12-22 WHY: Hex runs a clip of up to 30 seconds on the model its own dictation holds, in 0.1 to 0.3 s on the user's Linux PC, but a longer one on a second copy it loads for that request: 40 s of speech took 2.4 s and 100 s took 3 to 8 s, against 0.25 s to finish the live transcription. Short recordings still take the whole-file text, whose punctuation is a little better: the live one is cut into parts at pauses, every 4 to 10 s, and Hex leaves out the full stop at a cut (about eight in 100 s of speech). It does start a part with a capital when it hears a new sentence, so [`joined`] puts most of them back. That holds for English only (German nouns have capitals too), so other languages keep the whole-file text at any length.
//! CDXC:Dictate 2026-12-22 SEE-ALSO: hex.rs (the one-request transcription and the discovery file), recordings_http.rs (hands the pieces over), the phone's src/voice/dictation.ts (sends them while recording and shows `partialText`).

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::hex::{self, Client, HexModel};
use super::wav::{self, To16k};

/// A first piece this big was not sent while recording: the client uploads a finished file.
const MAX_FIRST_PIECE: usize = 384 * 1024;
/// A recording at least this long takes the live text (see the WHY above).
const LIVE_TEXT_FROM: Duration = Duration::from_secs(20);
/// Hex ends a stream it hears nothing from for 10 s.
const HEARTBEAT: Duration = Duration::from_secs(3);
/// A client that stopped sending without a last piece is gone.
const ABANDONED: Duration = Duration::from_secs(90);
/// Another recording this quiet gives up Hex's one live stream to a new recording.
const YIELDS_AFTER: Duration = Duration::from_secs(5);
/// How long the pieces wait for a Hex that opens as the microphone is pressed.
const OPEN_WAIT: Duration = Duration::from_secs(15);
const OPEN_POLL: Duration = Duration::from_millis(250);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// Hex answers a finish within a second of the last audio; after this the file is transcribed.
const FINISH_TIMEOUT: Duration = Duration::from_secs(10);
/// Hex refuses more than 256 KiB of audio in one request.
const MAX_REQUEST: usize = 128 * 1024;
/// Written along: what is longer than this is split at a pause, and at [`PART_AT_MOST`] without one.
/// Hex writes up to 30 s at once on the model it holds.
const PART_ENDS_FROM: usize = 12 * PCM_SECOND;
const PART_AT_MOST: usize = 25 * PCM_SECOND;
/// The last words are written together with this much before them (see [`write_along`]).
const BEFORE_LAST: usize = 4 * PCM_SECOND;
const PCM_SECOND: usize = 2 * wav::RATE_16K as usize;
/// What stays of noise before the next word (`without_noise`).
const NOISE_KEPT: usize = 2 * PCM_SECOND;
/// This much quiet is a pause.
const PAUSE: usize = PCM_SECOND * 2 / 5;
/// A piece whose loudest 20 ms stay below this (of 32,768) has no voice in it.
const QUIET: f64 = 120.0;
const WRITE_TIMEOUT: Duration = Duration::from_secs(20);
/// Speech enough to make Hex load a model it does not hold yet.
const WARM_UP_BYTES: usize = 48_000;

enum Job {
    Audio(Vec<u8>),
    /// No more audio: answers the live text, or `None` to have the file transcribed. `use_text` is
    /// false when only Hex's readiness is waited for.
    Finish {
        use_text: bool,
        answer: Sender<Option<LiveText>>,
    },
    Cancel,
}

/// What a finished stream heard, and in which language (`auto` when Hex detects it).
struct LiveText {
    parts: Vec<String>,
    language: String,
}

/// A finished English text from its parts, with the full stops Hex leaves out where it cut (see the
/// WHY above).
pub(super) fn joined(parts: &[String]) -> String {
    let mut text = String::new();
    for part in parts.iter().map(|part| part.trim()) {
        let Some(first) = part.chars().next() else {
            continue;
        };
        if text.ends_with(char::is_alphanumeric) && first.is_uppercase() {
            text.push('.');
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(part);
    }
    text
}

struct Session {
    jobs: Sender<Job>,
    heard: Arc<Mutex<Heard>>,
    /// By [`write_along`], whose last words are Hex's transcription of the sound itself.
    written_along: bool,
    /// Bytes of the file handed over so far.
    next: u64,
    last_piece: Instant,
}

/// The words so far: finished parts by number, and Hex's current guess at the part after them.
#[derive(Default)]
pub(super) struct Heard {
    parts: BTreeMap<u64, String>,
    guess: Option<(u64, String)>,
    /// Up to where in the recording the words go, when it is written along.
    until: Duration,
}

impl Heard {
    /// Takes one event of `GET /streams/{id}/events`.
    pub(super) fn take(&mut self, event: &Value) {
        let Some(part) = event["segment"].as_u64() else {
            return;
        };
        match event["type"].as_str() {
            Some("partial") if !self.parts.contains_key(&part) => {
                let said = format!(
                    "{}{}",
                    event["stable"].as_str().unwrap_or_default(),
                    event["tentative"].as_str().unwrap_or_default()
                );
                self.guess = Some((part, said));
            }
            Some("segment") => {
                self.parts
                    .insert(part, event["text"].as_str().unwrap_or_default().to_string());
                if self.guess.as_ref().is_some_and(|(guess, _)| *guess <= part) {
                    self.guess = None;
                }
            }
            _ => {}
        }
    }

    pub(super) fn text(&self) -> String {
        self.parts
            .values()
            .map(String::as_str)
            .chain(self.guess.as_ref().map(|(_, said)| said.as_str()))
            .map(str::trim)
            .filter(|said| !said.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn sessions() -> MutexGuard<'static, HashMap<String, Session>> {
    static SESSIONS: OnceLock<Mutex<HashMap<String, Session>>> = OnceLock::new();
    SESSIONS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn lock(heard: &Mutex<Heard>) -> MutexGuard<'_, Heard> {
    heard
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What a live transcription starts with: where Hex's discovery file is (`hex::discovery_file`) and
/// Dictate's Hex model and language, when set.
pub(crate) struct Start {
    pub(crate) discovery: PathBuf,
    pub(crate) model: Option<String>,
    pub(crate) language: Option<String>,
    /// Somebody waits for the words so far ([`write_along`]).
    pub(crate) words_needed: bool,
}

/// Hands over a saved piece of recording `id`. The first one starts a live transcription with what
/// `start` answers (`None`: Dictate's engine is not Hex). Answers the words so far.
pub(crate) fn piece(
    id: &str,
    offset: u64,
    bytes: &[u8],
    done: bool,
    start: impl FnOnce() -> Option<Start>,
) -> Option<String> {
    let mut all = sessions();
    if let Some(session) = all.get_mut(id) {
        let end = offset + bytes.len() as u64;
        if offset > session.next {
            // A piece went missing: the file is whole on disk, this is not.
            let _ = session.jobs.send(Job::Cancel);
            all.remove(id);
            return None;
        }
        if end > session.next {
            let fresh = bytes[(session.next - offset) as usize..].to_vec();
            session.next = end;
            session.last_piece = Instant::now();
            if session.jobs.send(Job::Audio(fresh)).is_err() {
                // Hex has no live transcription for this one.
                all.remove(id);
                return None;
            }
        }
        let text = lock(&session.heard).text();
        return (!text.is_empty()).then_some(text);
    }
    if offset != 0 || done || !(wav::HEADER_BYTES..=MAX_FIRST_PIECE).contains(&bytes.len()) {
        return None;
    }
    let rate = wav::mono_pcm16_rate(bytes).filter(|rate| wav::converts(*rate))?;
    let start = start()?;
    all.retain(|_, other| {
        let quiet = other.last_piece.elapsed() > YIELDS_AFTER;
        if quiet {
            let _ = other.jobs.send(Job::Cancel);
        }
        !quiet
    });
    let (jobs, waiting) = mpsc::channel();
    let written_along = start.words_needed;
    let heard = Arc::new(Mutex::new(Heard::default()));
    let _ = jobs.send(Job::Audio(bytes[wav::HEADER_BYTES..].to_vec()));
    let spawned = std::thread::Builder::new()
        .name("ghostex-hex-live".into())
        .spawn({
            let heard = heard.clone();
            let id = id.to_string();
            move || {
                transcribe_live(&start, rate, &waiting, &heard);
                drop(waiting);
                // A finished one is already gone; one that ended early makes room.
                forget_ended(&id, &heard);
            }
        });
    if spawned.is_ok() {
        all.insert(
            id.to_string(),
            Session {
                jobs,
                heard,
                written_along,
                next: bytes.len() as u64,
                last_piece: Instant::now(),
            },
        );
    }
    None
}

fn forget_ended(id: &str, heard: &Arc<Mutex<Heard>>) {
    let mut all = sessions();
    if all
        .get(id)
        .is_some_and(|session| Arc::ptr_eq(&session.heard, heard))
    {
        all.remove(id);
    }
}

/// Up to where in recording `id` its words so far go: what was said later is still to come.
pub(crate) fn heard_until(id: &str) -> Option<Duration> {
    let all = sessions();
    let session = all.get(id).filter(|session| session.written_along)?;
    let until = lock(&session.heard).until;
    Some(until)
}

/// The recording was dismissed or deleted: Hex stops hearing it.
pub(crate) fn cancel(id: &str) {
    if let Some(session) = sessions().remove(id) {
        let _ = session.jobs.send(Job::Cancel);
    }
}

/// The live text of recording `id`, whose file has `file_bytes` bytes and lasts `length`; `None`
/// when the file is to be transcribed. Blocking: Hex has finished with the recording's live audio
/// (and with loading its model) when this answers, so the next request is not refused as busy.
pub(crate) fn finish(
    id: &str,
    file_bytes: u64,
    length: Duration,
    language: Option<&str>,
) -> Option<String> {
    let session = sessions().remove(id)?;
    let use_text =
        (session.written_along || length >= LIVE_TEXT_FROM) && session.next == file_bytes;
    let (answer, answered) = mpsc::channel();
    session.jobs.send(Job::Finish { use_text, answer }).ok()?;
    let live = answered
        .recv_timeout(FINISH_TIMEOUT + REQUEST_TIMEOUT)
        .ok()??;
    let english = match live.language.as_str() {
        "en" => language.is_none_or(|wanted| wanted == "en"),
        "auto" => language == Some("en"),
        _ => false,
    };
    let text = joined(&live.parts);
    (english && !text.is_empty()).then_some(text)
}

/// The thread: waits for Hex, then streams the audio to it until the recording ends.
fn transcribe_live(start: &Start, rate: u32, jobs: &Receiver<Job>, heard: &Arc<Mutex<Heard>>) {
    let Some((client, model, language)) = wait_for_hex(start) else {
        return;
    };
    let mut converter = To16k::new(rate);
    if start.words_needed {
        let write = |pcm: &[u8]| {
            let wav = wav::with_header(pcm);
            client
                .transcribe(&model, language.as_deref(), &wav, WRITE_TIMEOUT)
                .ok()
        };
        let only_english = matches!(model.languages.as_slice(), [one] if one == "en");
        let language = if only_english {
            Some("en")
        } else {
            language.as_deref()
        };
        write_along(write, language.unwrap_or("auto"), converter, jobs, heard);
        return;
    }
    match Stream::create(&client, &model, language.as_deref()) {
        Some(stream) => {
            stream.follow(heard.clone());
            stream.run(converter, jobs);
        }
        None => warm_up(&client, &model, language.as_deref(), &mut converter, jobs),
    }
}

/// Has the last words written again with every piece, for as long as somebody speaks.
///
/// CDXC:HeyGhostex 2026-12-24 WHY: Hex's live transcription answers "engine-unavailable" on Linux and
/// Windows while its own shortcut is taken by another app or its dictation is off, and without a
/// strong graphics card it gives no words before a pause (1.5 s late), so "over" was heard late or
/// never. Its transcription of a whole sound works everywhere and takes 0.2 to 0.4 s for a sentence,
/// on the processor too. It often hears nothing in one short word on its own, so an "over" said after
/// a pause was lost: the last words always go with the sentence before them, without the silence
/// between.
///
/// CDXC:HeyGhostex 2026-12-28 WHY: in a room that is never silent the same sentence was written again and again with ever more noise behind it, which took longer each time, so a message went out 10 seconds late. Noise that brought no word goes the way of the silence ([`without_noise`]).
fn write_along(
    write: impl Fn(&[u8]) -> Option<String>,
    language: &str,
    mut converter: To16k,
    jobs: &Receiver<Job>,
    heard: &Mutex<Heard>,
) {
    let mut part: Vec<u8> = Vec::new();
    // The silent piece before a voice: it may hold the beginning of a word.
    let mut before: Vec<u8> = Vec::new();
    // Where somebody spoke on after a pause.
    let mut pauses: Vec<usize> = Vec::new();
    let mut number = 0;
    let mut taken = 0;
    // The piece after the last voice is written too: it may hold the end of a word.
    let mut due = 0;
    let mut spoke = false;
    // The guess has everything there is.
    let mut written = false;
    // How much of the part was there when its last word was written.
    let mut settled = 0;
    loop {
        let mut next = jobs.recv_timeout(ABANDONED);
        loop {
            match next {
                Ok(Job::Audio(audio)) => {
                    let fresh = converter.push(&audio);
                    taken += fresh.len();
                    if loudness(&fresh) >= QUIET {
                        if due == 0 && !part.is_empty() {
                            pauses.push(part.len());
                        }
                        part.append(&mut before);
                        part.extend(fresh);
                        (due, spoke, written) = (2, true, false);
                    } else if due > 0 {
                        part.extend(fresh);
                        written = false;
                    } else {
                        before = fresh;
                    }
                }
                Ok(Job::Finish { use_text, answer }) => {
                    let guess = lock(heard).guess.clone();
                    let last = match guess {
                        _ if !use_text => None,
                        Some((_, text)) if written => Some(text),
                        _ if part.is_empty() => Some(String::new()),
                        _ => write(&part),
                    };
                    let text = last.map(|last| LiveText {
                        parts: lock(heard).parts.values().cloned().chain([last]).collect(),
                        language: language.to_string(),
                    });
                    let _ = answer.send(text);
                    return;
                }
                Ok(Job::Cancel) | Err(_) => return,
            }
            match jobs.try_recv() {
                Ok(job) => next = Ok(job),
                Err(_) => break,
            }
        }
        let until = Duration::from_millis((taken * 1000 / PCM_SECOND) as u64);
        if due == 0 {
            lock(heard).until = until;
            continue;
        }
        due -= 1;
        let end = (part.len() > PART_ENDS_FROM)
            .then(|| {
                let latest = part.len() - BEFORE_LAST;
                // Behind the last word there may be noise only, and the next one needs its sentence.
                let last = settled.min(part.len()).saturating_sub(BEFORE_LAST);
                let pause = pauses.iter().copied().rfind(|at| *at <= last);
                pause.or_else(|| {
                    (part.len() >= PART_AT_MOST)
                        .then(|| quietest(&part[..latest], PART_ENDS_FROM - BEFORE_LAST))
                })
            })
            .flatten();
        let ended = match end.map(|end| (end, write(&part[..end]))) {
            Some((end, Some(text))) => Some((end, text)),
            Some((_, None)) => {
                due = due.max(1);
                continue;
            }
            None => None,
        };
        let from = ended.as_ref().map_or(0, |(end, _)| *end);
        // Hex gave no answer: once more with the next piece, or the last words would stay lost.
        let Some(text) = write(&part[from..]) else {
            due = due.max(1);
            continue;
        };
        let mut heard = lock(heard);
        heard.until = until;
        if let Some((end, text)) = ended {
            part.drain(..end);
            pauses.retain(|at| *at > end);
            pauses.iter_mut().for_each(|at| *at -= end);
            heard.parts.insert(number, text);
            number += 1;
        } else if !spoke
            && heard
                .guess
                .as_ref()
                .is_some_and(|(_, last)| count(last) > count(&text))
        {
            // Silence takes no words away.
            written = true;
            continue;
        }
        let last = heard.guess.as_ref().filter(|(of, _)| *of == number);
        if last.is_none_or(|(_, last)| !same_words(last, &text)) {
            settled = part.len();
        }
        without_noise(&mut part, settled, &mut pauses);
        heard.guess = Some((number, text));
        (spoke, written) = (false, true);
    }
}

/// Takes out of `part` what came after its last word and brought none, as a pause. A little stays at
/// both ends: the end of that word, and the beginning of one that isn't written yet.
pub(super) fn without_noise(part: &mut Vec<u8>, settled: usize, pauses: &mut Vec<usize>) {
    let from = settled + NOISE_KEPT / 2;
    let to = part.len().saturating_sub(NOISE_KEPT);
    if to < from + NOISE_KEPT {
        return;
    }
    part.drain(from..to);
    pauses.retain(|at| *at < from);
    pauses.push(from);
}

/// Whether both say the same: in noise Hex adds and drops full stops and capitals.
fn same_words(one: &str, other: &str) -> bool {
    let letters = |text: &str| -> String {
        let text = text.chars().filter(|char| char.is_alphanumeric());
        text.flat_map(char::to_lowercase).collect()
    };
    letters(one) == letters(other)
}

fn count(text: &str) -> usize {
    text.split_whitespace().count()
}

/// Where `pcm` is quietest from byte `from` on: the middle of a [`PAUSE`], for a room too loud to
/// ever be quiet.
fn quietest(pcm: &[u8], from: usize) -> usize {
    let step = PAUSE / 4;
    (from..pcm.len().saturating_sub(PAUSE))
        .step_by(step)
        .min_by(|a, b| {
            let loud = |at: &usize| loudness(&pcm[*at..*at + PAUSE]);
            loud(a).total_cmp(&loud(b))
        })
        .map_or(pcm.len(), |at| at + PAUSE / 2)
}

/// The root mean square of the loudest 20 ms of 16 kHz sound.
fn loudness(pcm: &[u8]) -> f64 {
    pcm.chunks(PCM_SECOND / 50)
        .map(|chunk| {
            let samples = chunk.chunks_exact(2);
            let count = samples.len().max(1) as f64;
            let sum: f64 = samples
                .map(|sample| f64::from(i16::from_le_bytes([sample[0], sample[1]])).powi(2))
                .sum();
            (sum / count).sqrt()
        })
        .fold(0.0, f64::max)
}

/// The running Hex and the model and language Dictate uses, once Hex answers.
fn wait_for_hex(start: &Start) -> Option<(Client, HexModel, Option<String>)> {
    let deadline = Instant::now() + OPEN_WAIT;
    let client = loop {
        if let Some(client) = running(&start.discovery) {
            break client;
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(OPEN_POLL);
    };
    let models = client.models().ok()?;
    let model = hex::chosen_model(&models, start.model.as_deref())
        .ok()?
        .clone();
    let language = match start.language.as_deref() {
        // Hex's own choice: its stream names the language it uses.
        None => None,
        wanted => model.language_for(wanted).ok()?,
    };
    Some((client, model, language))
}

fn running(discovery: &Path) -> Option<Client> {
    let client = Client::new(&hex::running_discovery_at(discovery).ok()?);
    client.health().ok()?;
    Some(client)
}

/// Hex has no live transcription to give (an older Hex, or its model isn't loaded): it gets the
/// recording's first words as an ordinary request instead, so a model that takes seconds to load is
/// loaded by the time the recording ends. Its answer is not used.
fn warm_up(
    client: &Client,
    model: &HexModel,
    language: Option<&str>,
    converter: &mut To16k,
    jobs: &Receiver<Job>,
) {
    let mut pcm = Vec::new();
    while pcm.len() < WARM_UP_BYTES {
        match jobs.recv_timeout(ABANDONED) {
            Ok(Job::Audio(audio)) => pcm.extend(converter.push(&audio)),
            // Over before it was worth it: the file itself loads the model.
            _ => return,
        }
    }
    let _ = client.transcribe(
        model,
        language,
        &wav::with_header(&pcm),
        Duration::from_secs(60),
    );
}

/// One live transcription in Hex.
struct Stream<'a> {
    client: &'a Client,
    id: u64,
    owner: String,
    language: String,
}

impl<'a> Stream<'a> {
    fn create(client: &'a Client, model: &HexModel, language: Option<&str>) -> Option<Self> {
        let mut request =
            json!({"sampleFormat": "s16le", "sampleRate": wav::RATE_16K, "model": model.id});
        if let Some(language) = language {
            request["language"] = json!(language);
        }
        let body = request.to_string();
        // A stream Ghostex just cancelled may still be the one Hex allows at a time.
        for _ in 0..4 {
            let (status, answer) = client.post(
                "/streams",
                &[("content-type", "application/json")],
                body.as_bytes(),
                REQUEST_TIMEOUT,
            )?;
            let answer: Value = serde_json::from_str(&answer).unwrap_or(Value::Null);
            match (status, answer["code"].as_str()) {
                (201, _) => {
                    let only_english = matches!(model.languages.as_slice(), [one] if one == "en");
                    let used = answer["language"].as_str().unwrap_or_default();
                    return Some(Stream {
                        client,
                        id: answer["id"].as_u64()?,
                        owner: answer["ownerToken"].as_str()?.to_string(),
                        language: if only_english { "en" } else { used }.to_string(),
                    });
                }
                (409, Some("stream-busy")) => std::thread::sleep(OPEN_POLL),
                _ => return None,
            }
        }
        None
    }

    fn post(&self, action: &str, body: &[u8], timeout: Duration) -> Option<(u16, String)> {
        self.client.post(
            &format!("/streams/{}/{action}", self.id),
            &[
                ("x-hex-stream-token", self.owner.as_str()),
                ("content-type", "application/octet-stream"),
            ],
            body,
            timeout,
        )
    }

    /// Keeps `heard` up to date from the stream's events, until Hex ends them.
    fn follow(&self, heard: Arc<Mutex<Heard>>) {
        let Some(events) = self
            .client
            .events(&format!("/streams/{}/events", self.id), &self.owner)
        else {
            return;
        };
        let _ = std::thread::Builder::new()
            .name("ghostex-hex-live-text".into())
            .spawn(move || {
                for line in BufReader::new(events).lines() {
                    let Ok(line) = line else { return };
                    let Some(data) = line.strip_prefix("data:") else {
                        continue;
                    };
                    if let Ok(event) = serde_json::from_str(data.trim()) {
                        lock(&heard).take(&event);
                    }
                }
            });
    }

    /// Feeds the recording's audio until it ends one way or another.
    fn run(&self, mut converter: To16k, jobs: &Receiver<Job>) {
        let mut last_audio = Instant::now();
        loop {
            match jobs.recv_timeout(HEARTBEAT) {
                Ok(Job::Audio(audio)) => {
                    last_audio = Instant::now();
                    if !self.hear(&converter.push(&audio)) {
                        break;
                    }
                }
                Ok(Job::Finish { use_text, answer }) => {
                    let text = (use_text && self.hear(&converter.finish()))
                        .then(|| self.finish())
                        .flatten();
                    if text.is_none() {
                        self.cancel();
                    }
                    let _ = answer.send(text);
                    return;
                }
                Err(RecvTimeoutError::Timeout) if last_audio.elapsed() < ABANDONED => {
                    if !accepted(self.post("heartbeat", &[], REQUEST_TIMEOUT)) {
                        break;
                    }
                }
                Ok(Job::Cancel) | Err(_) => break,
            }
        }
        self.cancel();
    }

    fn hear(&self, pcm: &[u8]) -> bool {
        pcm.chunks(MAX_REQUEST)
            .all(|part| accepted(self.post("audio", part, REQUEST_TIMEOUT)))
    }

    fn finish(&self) -> Option<LiveText> {
        let (status, body) = self.post("finish", &[], FINISH_TIMEOUT)?;
        if status != 200 {
            return None;
        }
        let answer: Value = serde_json::from_str(&body).ok()?;
        Some(LiveText {
            parts: answer["segments"]
                .as_array()?
                .iter()
                .filter_map(|part| Some(part["text"].as_str()?.to_string()))
                .collect(),
            language: self.language.clone(),
        })
    }

    fn cancel(&self) {
        let _ = self.post("cancel", &[], REQUEST_TIMEOUT);
    }
}

fn accepted(answer: Option<(u16, String)>) -> bool {
    answer.is_some_and(|(status, _)| status == 204)
}
