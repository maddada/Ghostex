//! The microphone that waits for the name: one thread, open while Hey Ghostex is on and not paused.
//!
//! What it hears lives in memory only, a few seconds of it, and is overwritten until the listener
//! (packages/hey-ghostex) hears the name. Then the thread holds on to the sound while gxserver has
//! Hex check it, and either forgets it ([`Listening::back`]) or writes it on into a recording
//! ([`Listening::record`]), so nothing said right after the name is lost.

use std::collections::VecDeque;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedSender;
use ghostex_hey_ghostex::{Heard, Listener, To16k};

use super::early::Early;
use crate::app::voice_agent::{
    audio::{VoiceAudio, in_conversation},
    microphones, recorder,
};

/// The microphone's samples a second (`VoiceAudio`).
const RATE: usize = 24_000;
/// Kept from before the name was heard: the name itself.
const BEFORE: usize = RATE * 22 / 10;
/// The longest a check may take before the held sound is given up.
const HOLD_AT_MOST: usize = RATE * 20;
/// Between two tries to open a microphone that wouldn't start.
const RETRY: Duration = Duration::from_secs(10);
/// Earbuds that change their profile stop the microphone; it opens again after this.
const REOPEN: Duration = Duration::from_millis(400);
/// Setup: the name was said once when nothing like it was heard for this long.
const TRY_OVER: Duration = Duration::from_millis(600);
/// A voice after this much quiet may be about to say the name.
const QUIET_FIRST: Duration = Duration::from_millis(1500);
/// Nobody speaks when nothing was heard for this long.
const SPOKE: Duration = Duration::from_secs(2);
/// The mouse is followed again this long after it couldn't be, or was forgotten.
const FOLLOW_AGAIN: Duration = Duration::from_secs(1);
/// Saying the name, and the listener hearing it.
const NAME: usize = RATE * 13 / 10;
/// Hex is awake this long after its last words.
const AWAKE: Duration = Duration::from_secs(12);
/// The root mean square of a voice, of 32,768 (about -44 dB).
const VOICE: f32 = 200.0;

pub(super) enum Event {
    /// Somebody began to speak after a quiet while.
    Voice,
    /// The listener heard the name; Hex checks its sound.
    Name {
        heard: Heard,
        /// When the first sound of a recording was heard.
        began: Instant,
        /// What was drawn since.
        early: Option<Early>,
    },
    /// The microphone opened, or why it didn't.
    Microphone(Result<(), String>),
    /// What the user just said while setup measures the voice.
    Try(Heard),
}

enum Input {
    /// And when the microphone gave it.
    Sound(Vec<i16>, Instant),
    /// The sound devices changed and the microphone stopped.
    Changed,
    Record(Sender<Vec<i16>>),
    Back,
    Measure,
    Stop,
}

enum Mode {
    Waiting,
    /// The name was heard and is being checked.
    Holding(Vec<i16>),
    Recording(Sender<Vec<i16>>),
}

pub(super) struct Listening {
    input: Sender<Input>,
}

impl Listening {
    pub(super) fn start(threshold: f32, events: UnboundedSender<Event>) -> Self {
        let (input, inputs) = channel();
        let to_thread = input.clone();
        let _ = std::thread::Builder::new()
            .name("ghostex-hey-ghostex".into())
            .spawn(move || run(threshold, to_thread, inputs, events));
        Self { input }
    }

    /// Writes what was held since the name, and everything from now on, to `recording`.
    pub(super) fn record(&self, recording: Sender<Vec<i16>>) {
        let _ = self.input.send(Input::Record(recording));
    }

    /// Forgets what was held and waits for the name again.
    pub(super) fn back(&self) {
        let _ = self.input.send(Input::Back);
    }

    /// Setup asks the user to say the name: every try's score is told, whatever the threshold.
    pub(super) fn measure(&self) {
        let _ = self.input.send(Input::Measure);
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        let _ = self.input.send(Input::Stop);
    }
}

/// Tells when a sample was heard. A busy computer hands sound over late but never early, so of the
/// last pieces the earliest is right.
#[derive(Default)]
struct Clock {
    /// Samples so far, and when each piece that ended there was given.
    heard: usize,
    pieces: VecDeque<(usize, Instant)>,
}

impl Clock {
    fn tick(&mut self, samples: usize, given: Instant) {
        self.heard += samples;
        self.pieces.push_back((self.heard, given));
        while self
            .pieces
            .front()
            .is_some_and(|(end, _)| end + BEFORE < self.heard)
        {
            self.pieces.pop_front();
        }
    }

    /// When the last `samples` samples began.
    fn began(&self, samples: usize) -> Instant {
        let from = self.heard.saturating_sub(samples);
        self.pieces
            .iter()
            .filter(|(end, _)| *end > from)
            .filter_map(|(end, given)| {
                let since = end.saturating_sub(from) as f64 / RATE as f64;
                given.checked_sub(Duration::from_secs_f64(since))
            })
            .min()
            .unwrap_or_else(Instant::now)
    }
}

/// The microphone to listen with: Dictate's, when one was picked. Otherwise the computer's own, and
/// not a Bluetooth headset's, whose open microphone makes music sound like a phone call.
fn microphone() -> Option<String> {
    if let Some(chosen) = microphones::chosen() {
        return Some(chosen);
    }
    let (names, default) = microphones::input_names();
    let built_in = |name: &&String| {
        let name = name.to_lowercase();
        name.contains("macbook") || name.contains("imac") || name.contains("built-in")
    };
    if cfg!(target_os = "macos") {
        return names.iter().find(built_in).cloned();
    }
    let headset = |name: &String| {
        let name = name.to_lowercase();
        ["bluez", "bluetooth", "hands-free", "airpods"]
            .iter()
            .any(|word| name.contains(word))
    };
    default
        .filter(headset)
        .and_then(|_| names.iter().find(|name| !headset(name)).cloned())
}

fn open(to_thread: &Sender<Input>) -> Result<VoiceAudio, String> {
    let sound = to_thread.clone();
    let changed = to_thread.clone();
    VoiceAudio::start_with_microphone(
        false,
        false,
        microphone(),
        Box::new(move |samples| {
            let _ = sound.send(Input::Sound(samples.to_vec(), Instant::now()));
        }),
        Box::new(move || {
            let _ = changed.send(Input::Changed);
        }),
        // A room can be silent for hours.
        Box::new(|| {}),
    )
    .map_err(|error| error.message())
}

fn level(samples: &[i16]) -> f32 {
    let sum: f32 = samples.iter().map(|s| f32::from(*s).powi(2)).sum();
    (sum / samples.len().max(1) as f32).sqrt()
}

fn run(
    threshold: f32,
    to_thread: Sender<Input>,
    inputs: std::sync::mpsc::Receiver<Input>,
    events: UnboundedSender<Event>,
) {
    let mut listener = Listener::new(threshold);
    let mut to_16k = To16k::default();
    let mut before: VecDeque<i16> = VecDeque::with_capacity(BEFORE);
    let mut clock = Clock::default();
    let mut early: Option<Early> = None;
    let mut followed: Option<Instant> = None;
    let mut mode = Mode::Waiting;
    let mut measure = false;
    let mut attempt = 0.0f32;
    let mut attempted = Instant::now();
    let mut audio = None;
    let mut voice = Instant::now();
    let mut woken: Option<Instant> = None;
    let mut wait = Duration::ZERO;
    loop {
        if audio.is_none() && wait.is_zero() {
            let opened = open(&to_thread);
            wait = if opened.is_ok() {
                Duration::ZERO
            } else {
                RETRY
            };
            let _ = events.unbounded_send(Event::Microphone(
                opened.as_ref().map(|_| ()).map_err(Clone::clone),
            ));
            audio = opened.ok();
        }
        let input = match inputs.recv_timeout(if wait.is_zero() { RETRY } else { wait }) {
            Ok(input) => input,
            Err(RecvTimeoutError::Timeout) => {
                wait = Duration::ZERO;
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        match input {
            Input::Stop => return,
            Input::Changed => {
                audio = None;
                wait = REOPEN;
            }
            Input::Measure => measure = true,
            Input::Back => {
                mode = Mode::Waiting;
                listener.clear();
                before.clear();
            }
            Input::Record(recording) => {
                if let Mode::Holding(held) = std::mem::replace(&mut mode, Mode::Waiting) {
                    let _ = recording.send(held);
                }
                mode = Mode::Recording(recording);
            }
            Input::Sound(samples, given) => match &mut mode {
                Mode::Recording(recording) => {
                    if recording.send(samples).is_err() {
                        mode = Mode::Waiting;
                        listener.clear();
                        before.clear();
                    }
                }
                Mode::Holding(held) => {
                    held.extend_from_slice(&samples);
                    if held.len() > HOLD_AT_MOST {
                        mode = Mode::Waiting;
                        listener.clear();
                    }
                }
                Mode::Waiting => {
                    clock.tick(samples.len(), given);
                    // Dictation, or a call with the voice agent: those words are not for this.
                    if recorder::recording_now() || in_conversation() {
                        early = None;
                        listener.clear();
                        before.clear();
                        continue;
                    }
                    if level(&samples) >= VOICE {
                        let quiet = voice.elapsed() >= QUIET_FIRST;
                        voice = Instant::now();
                        if early.is_none()
                            && !measure
                            && followed.is_none_or(|last| last.elapsed() >= FOLLOW_AGAIN)
                        {
                            followed = Some(voice);
                            early = Early::watch();
                        }
                        if quiet && !measure && woken.is_none_or(|woken| woken.elapsed() > AWAKE) {
                            woken = Some(voice);
                            let _ = events.unbounded_send(Event::Voice);
                        }
                    } else if voice.elapsed() >= SPOKE {
                        early = None;
                    }
                    let extra = (before.len() + samples.len()).saturating_sub(BEFORE);
                    before.drain(..extra.min(before.len()));
                    before.extend(&samples);
                    let mut at_16k = Vec::with_capacity(samples.len());
                    to_16k.push(&samples, &mut at_16k);
                    let heard = listener.hear(&at_16k);
                    if measure {
                        // The best score of a try is what counts.
                        let best = listener.take_best();
                        if best > 0.05 {
                            attempt = attempt.max(best);
                            attempted = Instant::now();
                        } else if attempt > 0.0 && attempted.elapsed() >= TRY_OVER {
                            let _ = events.unbounded_send(Event::Try(Heard {
                                score: attempt,
                                sound: listener.sound(),
                            }));
                            attempt = 0.0;
                        }
                        continue;
                    }
                    if let Some(heard) = heard {
                        let began = clock.began(before.len());
                        let named = clock.began(NAME.min(before.len()));
                        mode = Mode::Holding(before.drain(..).collect());
                        let early = early.take();
                        if let Some(early) = &early {
                            early.keep_since(named);
                        }
                        let _ = events.unbounded_send(Event::Name {
                            heard,
                            began,
                            early,
                        });
                    }
                }
            },
        }
    }
}
