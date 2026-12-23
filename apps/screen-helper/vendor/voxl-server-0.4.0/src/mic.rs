//! Microphone: Opus packets (or raw PCM) from a viewer -> a FIFO that PipeWire/PulseAudio reads
//! as the computer's microphone (`module-pipe-source`), on macOS the Ghostex Microphone HAL
//! internal sink (or a fallback loopback device), and on Windows a virtual audio cable's render
//! endpoint. One viewer holds the microphone at a time; a viewer that starts speaking takes it
//! over.
//!
//! Host permission is enforced by [`allowed`] (`--ghostex-mic=` and `mic on`/`mic off` on stdin
//! in `ghostex-screen`, mirroring `audio_out`): viewers cannot turn the microphone on while the
//! host gate is closed.
//!
//! Both Push-to-Talk (`ptt`) and continuous (`live`) modes are supported. Audio goes through the
//! NetEQ-style jitter buffer in [`crate::jitter`]: releasing the talk button plays out what already
//! arrived instead of cutting it, and the OS sink stays warm afterwards (for [`PTT_WARM_IDLE`], or
//! as long as the viewer keeps its Voice panel open with `ma,1`) so the next press starts at once.
//!
//! While a viewer holds or arms the microphone it is told what the computer actually receives:
//! `{"t":"micLevel"}` (level of the samples handed to the device, measured in the output callback)
//! every 50 ms, and `{"t":"micListeners"}` (which apps record from the virtual microphone, and the
//! computer's default input) when it changes.

use crate::hub::{Hub, Out};
use crate::jitter::{Playout, RtRing, Tick, RING_TARGET, TICK};
use bytes::Bytes;
use parking_lot::{Condvar, Mutex};
use std::collections::BTreeSet;
use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MicMode {
    Live,
    Ptt,
}

impl MicMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Ptt => "ptt",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "live" => Some(Self::Live),
            "ptt" => Some(Self::Ptt),
            _ => None,
        }
    }
}

pub enum MicMsg {
    Start {
        client_id: u64,
        mode: MicMode,
        /// How much of the first audio the viewer captured before the press (its pre-roll).
        preroll_ms: u32,
    },
    /// Push-to-talk button released: play out what arrived, keep the sink warm for the next press.
    PttRelease(u64),
    /// The viewer opened (`true`) or left (`false`) its microphone panel: keep the sink running so
    /// a press plays at once, and report level and listeners meanwhile (`ma,1` / `ma,0`).
    Arm(u64, bool),
    Opus(u64, Bytes),
    Pcm(u64, Bytes),
    /// The viewer stopped talking (`mi,0`, Keep on off, or an interruption): its panel stays.
    Stop(u64),
    /// The viewer's socket closed: it stops, and its panel is gone with it.
    Gone(u64),
    /// Host toggled microphone permission (`mic on` / `mic off`).
    HostGate(bool),
    /// Host updated the preferred sink device name/UID or Linux FIFO path at runtime.
    SetSink(Option<String>),
}

// On Windows, build.rs links the static Opus from vcpkg (a #[link] would ask for a DLL).
#[cfg_attr(not(windows), link(name = "opus"))]
extern "C" {
    fn opus_decoder_create(fs: i32, channels: c_int, error: *mut c_int) -> *mut c_void;
    fn opus_decoder_destroy(st: *mut c_void);
    fn opus_decode(
        st: *mut c_void,
        data: *const u8,
        len: i32,
        pcm: *mut i16,
        frame_size: c_int,
        decode_fec: c_int,
    ) -> c_int;
}

pub const RATE: i32 = 48000;
/// 20 ms: standard Opus VoIP packet length.
pub const FRAME: usize = 960;
/// 10 ms: low-latency output cadence for FIFO / WASAPI / AudioQueue fallback.
pub const SUBFRAME: usize = 480;
/// How long a PTT sink stays open outputting silence after release for instant next-press attack
/// (for viewers that do not arm the microphone with `ma,1`).
pub const PTT_WARM_IDLE: Duration = Duration::from_secs(10);
/// How often the playout thread tops up the device ring while audio flows.
const PUMP_EVERY: Duration = Duration::from_millis(5);
/// How often a viewer holding or arming the microphone hears the computer's level.
const LEVEL_EVERY: Duration = Duration::from_millis(50);
/// How often the apps recording from the virtual microphone are looked up while armed.
const LISTENERS_EVERY: Duration = Duration::from_secs(1);
/// The longest a word waits for an app to read the virtual microphone, counted from when it
/// reached the computer (the helper cannot see the phone's clock; a word normally arrives tens of
/// ms after it was said, ~0.3 s on a capture's first press).
///
/// CDXC:RemoteScreen 2026-12-22 WHY: the computer's input switches to Ghostex Microphone on the press, and an app that follows the default input opens it only some time later: Skydive (through ScreenCaptureKit's replayd) took 2.2 s, so its first words went to nobody. While nobody reads, each word waits this long from its own arrival, also after the finger is lifted and across the next press, whose words queue behind it; whatever gets older is dropped word by word, so nothing older is ever played to an app that opens later (a finished press's stale words never lead the next press). A reader in time hears everything once and in order, caught up by playing slightly faster (jitter.rs); with nobody, the last word's limit gives the input back. Replaces the count from the press's start, whose new press dropped what the last one held: "Send", let go and a second press 1 s later lost "Send" although Skydive opened at 2.2 s.
const HOLD_LIMIT: Duration = Duration::from_millis(2500);
/// The viewer's link this long without a word: gxserver gives the computer its input back, and
/// takes it again with the next word, after which an app that follows the input needs its time
/// again, so the words wait once more ([`HOLD_LIMIT`]).
/// SEE-ALSO: server/src/remote_screen/proxy.rs (`INPUT_RELEASE_AFTER`).
const LINK_SILENCE: Duration = Duration::from_secs(3);
/// An app that has read the virtual microphone this long stays: what it was played counts as heard
/// ([`HEARD_AFTER`]). Until then what it was played can go back to wait.
///
/// CDXC:RemoteScreen 2026-12-22 WHY: a real trial lost short sentences: a dictation app opened Ghostex Microphone for ~15 ms right after the default input changed (getting its engine ready), the hold ended for it after 238 to 326 ms, and the words went on to nobody, while Skydive opens at ~2.2 s. Words count as heard only by an app that stays: when an app goes before this, everything it was played and everything waiting goes back to wait as if it had never come, each word with its own age ([`HOLD_LIMIT`]), the way a message broker requeues a delivery nobody acknowledged when its consumer goes. An app that stays hears at once, with no wait to prove itself, and nothing twice; the computer gets its input back only once the last word was heard ([`HEARD_AFTER`]). No app names: Core Audio says only whether Ghostex Microphone is read. 500 ms is well above the passing reads seen (15 ms in that trial, 125 to 160 ms five times otherwise) and well under what an app that listens reads (Skydive through ScreenCaptureKit: 2.7 to 4.2 s per capture); it is also how long after it opened an app's last word can keep the input switched.
const READER_STAYS: Duration = Duration::from_millis(500);
/// How long after a word was handed to the device an app that stays has surely read it: the
/// device ring (20 ms), then Ghostex Microphone's reserve behind its writer and the app's own
/// buffer, ~90 ms together for an app that reads 2048 frames at a time (`ring.c`, `startReserve`).
/// The computer gets its input back only then: an app that follows the default input stops
/// reading when it goes back.
const HEARD_AFTER: Duration = Duration::from_millis(150);
/// The device stands still once it took nothing for this long although it was wanted
/// ([`DeviceClock`]). One that runs never pauses nearly as long: Ghostex Microphone's sink takes
/// sound every 5.3 ms (23441 times at loads of 56, 115 and 499, the longest pause 5.4 ms), another
/// loopback device every 10 ms.
const DEVICE_STANDS: Duration = Duration::from_millis(100);
/// It runs again once it took this much: a take or two can still come after Core Audio went away.
const DEVICE_RUNS: Duration = Duration::from_millis(30);

/// `d` in samples of [`RATE`].
fn samples_of(d: Duration) -> u64 {
    d.as_millis() as u64 * (RATE / 1000) as u64
}

/// Whether an app reads the virtual microphone now; `None` where the system cannot tell. On a Mac
/// only [`watch_readers`] asks this way, on a thread of its own ([`ReaderWatch`]).
#[cfg_attr(all(target_os = "macos", not(test)), allow(dead_code))]
fn reader_present() -> Option<bool> {
    #[cfg(target_os = "macos")]
    {
        crate::mac::mic::virtual_mic_is_read()
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// How often [`watch_readers`] asks while an answer can change what is played (words wait, or an app
/// began to read less than [`READER_STAYS`] ago); otherwise, while the device runs,
/// [`READERS_IDLE_EVERY`]: an app that goes later is still noticed before its last words count as
/// heard ([`HEARD_AFTER`]).
#[cfg(target_os = "macos")]
const READERS_EVERY: Duration = Duration::from_millis(5);
#[cfg(target_os = "macos")]
const READERS_IDLE_EVERY: Duration = Duration::from_millis(50);
/// The answer in [`ReaderWatch::answer`]'s top two bits.
const ANSWER_SHIFT: u32 = 62;

/// Whether an app reads the virtual microphone as [`watch_readers`] last heard it from Core Audio,
/// packed with when that was on the device's own clock ([`RtRing::handed`]) so the two never
/// disagree: the top two bits say 0 (not asked since the device last ran), 1 (nobody), 2 (an
/// app) or 3 (the system cannot tell), the rest is the device time.
///
/// CDXC:RemoteScreen 2026-12-22 WHY: Core Audio usually answers in 0.2 ms, but now and then in about 100 ms (4686 questions in 30 s: p99.9 33 ms, ~97 ms three times, 127 ms once), longer than the 20 ms the device ring is fed ahead. Asked on the playout thread at every pump, it left ~70 ms holes inside words in 2 of 12 runs with real readers; the playout thread only reads this, and the list of apps that record from the virtual microphone is asked here too.
#[derive(Default)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct ReaderWatch {
    answer: AtomicU64,
    /// The playout thread needs a fresh answer every 5 ms now ([`READERS_EVERY`]).
    urgent: AtomicBool,
    /// The apps recording from the virtual microphone and the default input ([`probe_listeners`]),
    /// asked here too every [`LISTENERS_EVERY`] while a viewer's Voice panel is open, since that
    /// list takes Core Audio as long to answer; `listed` counts the lists.
    listeners: Mutex<Option<Listeners>>,
    listed: AtomicU64,
    /// A viewer's Voice panel is open: the list is wanted.
    listeners_wanted: AtomicBool,
    /// A panel just opened: the list is wanted at once.
    listeners_now: AtomicBool,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
impl ReaderWatch {
    fn store(&self, answer: Option<bool>, device_time: u64) {
        let code: u64 = match answer {
            Some(false) => 1,
            Some(true) => 2,
            None => 3,
        };
        let time = device_time & ((1 << ANSWER_SHIFT) - 1);
        self.answer
            .store(code << ANSWER_SHIFT | time, Ordering::Release);
    }

    /// The last answer and when it was asked, on the device's own clock.
    fn load(&self) -> (Answer, u64) {
        let packed = self.answer.load(Ordering::Acquire);
        let time = packed & ((1 << ANSWER_SHIFT) - 1);
        let answer = match packed >> ANSWER_SHIFT {
            1 => Answer::Nobody,
            2 => Answer::Reads,
            3 => Answer::CannotTell,
            _ => Answer::NotYet,
        };
        (answer, time)
    }
}

/// Whether an app reads the virtual microphone, as far as the playout thread knows.
///
/// CDXC:RemoteScreen 2026-12-22 WHY: a computer without Ghostex Microphone (another loopback device as the sink) cannot say who reads, and words wait for nobody there: they play at once, also when that is the first answer of a press or comes in the middle of a hold, or every word waited 2.5 s and was dropped. That holds only while the device takes sound: with Core Audio away the words wait ([`DeviceClock`]). "Not asked yet" is the few milliseconds before the first answer of a press made while the device was idle: the words wait for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Nobody,
    Reads,
    /// The system cannot tell (no Ghostex Microphone, or Core Audio away).
    CannotTell,
    /// Not asked since the device last ran, or too early to say: what waits goes on waiting and
    /// what plays goes on playing.
    NotYet,
}

impl From<Option<bool>> for Answer {
    fn from(answer: Option<bool>) -> Self {
        match answer {
            Some(false) => Answer::Nobody,
            Some(true) => Answer::Reads,
            None => Answer::CannotTell,
        }
    }
}

/// Whether the device takes sound, seen on its own clock ([`RtRing::handed`]): only then can an
/// answer let words play.
///
/// CDXC:RemoteScreen 2026-12-23 WHY: while Core Audio restarts the device takes nothing, and words played to it only pile up. Above the playout's 1 s cap they were cut (47 of 75 words in the checks' one-second gap), an app that read first afterwards heard others 4.3 s late, and the input stayed switched when Core Audio never returned. So the words wait then, each until its own limit ([`HOLD_LIMIT`]), which saves the last 2.5 s before an app reads again. The clock decides, not the answer: in two real restarts (macOS 27.3) a question to Core Audio did not fail but hung for 2.2 and 3.1 s, so the last answer, "an app reads", stays all that time.
#[derive(Default)]
struct DeviceClock {
    /// The clock when it was last seen to move, and when that was ([`MicThread::now_ms`]).
    handed: u64,
    moved_ms: f64,
    /// It has not moved for [`DEVICE_STANDS`].
    stands: bool,
    /// The clock when the device last stood still, or when the system could no longer say who
    /// reads: the device has to take [`DEVICE_RUNS`] more before words play again.
    runs_from: Option<u64>,
    /// The last answer said who reads.
    told: bool,
}

impl DeviceClock {
    /// What `answer`, asked at `at` on the device's clock, means for the words now that the clock
    /// says `handed`: nobody reads from a device that stands still, and an answer from before it
    /// ran again says nothing yet. A device that is not `wanted` does not stand still, it is off.
    fn judge(&mut self, answer: Answer, at: u64, handed: u64, wanted: bool, now_ms: f64) -> Answer {
        if handed != self.handed || !wanted {
            self.handed = handed;
            self.moved_ms = now_ms;
        }
        self.stands = now_ms - self.moved_ms >= DEVICE_STANDS.as_secs_f64() * 1000.0;
        if self.stands || (self.told && answer == Answer::CannotTell) {
            self.runs_from = Some(handed);
        }
        self.told = matches!(answer, Answer::Nobody | Answer::Reads);
        if self.stands {
            return Answer::Nobody;
        }
        // That an app reads is known from when it was asked; that nobody can tell is so now.
        let known_at = if answer == Answer::Reads { at } else { handed };
        let runs = self
            .runs_from
            .is_none_or(|from| known_at >= from + samples_of(DEVICE_RUNS));
        match answer {
            Answer::Reads | Answer::CannotTell if !runs => Answer::NotYet,
            _ => answer,
        }
    }
}

/// Asks once who reads the virtual microphone and keeps the answer with the device time from
/// before the question, so a slow answer never counts its own wait as time an app read.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn ask_once(watch: &ReaderWatch, ring: &RtRing, ask: impl FnOnce() -> Option<bool>) {
    let asked_at = ring.handed();
    let answer = ask();
    watch.store(answer, asked_at);
}

/// Asks Core Audio who reads the virtual microphone while the device runs ([`ReaderWatch`]).
#[cfg(target_os = "macos")]
fn watch_readers(watch: Arc<ReaderWatch>, ring: Arc<RtRing>, control: Arc<SinkControl>) {
    let mut listed_at: Option<Instant> = None;
    loop {
        if !control.want_io() {
            watch.answer.store(0, Ordering::Release);
            control.wait_while_idle(Duration::from_secs(1));
            continue;
        }
        ask_once(&watch, &ring, crate::mac::mic::virtual_mic_is_read);
        if watch.listeners_wanted.load(Ordering::Acquire)
            && (watch.listeners_now.swap(false, Ordering::AcqRel)
                || listed_at.is_none_or(|at| at.elapsed() >= LISTENERS_EVERY))
        {
            let list = probe_listeners();
            *watch.listeners.lock() = Some(list);
            watch.listed.fetch_add(1, Ordering::Release);
            listed_at = Some(Instant::now());
        }
        std::thread::sleep(if watch.urgent.load(Ordering::Acquire) {
            READERS_EVERY
        } else {
            READERS_IDLE_EVERY
        });
    }
}

/// Where the playout thread learns whether an app reads the virtual microphone.
enum ReaderSource {
    /// Asked on the spot: a stand-in in tests, or a system that cannot tell.
    #[cfg_attr(all(target_os = "macos", not(test)), allow(dead_code))]
    Ask(fn() -> Option<bool>),
    /// Kept fresh by [`watch_readers`] on a thread of its own.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Watched(Arc<ReaderWatch>),
}

/// Whether the host lets viewers send microphone audio (`voxl::allow_mic`). Defaults to `false`.
static ALLOWED: AtomicBool = AtomicBool::new(false);
/// [`ALLOWED`] is one switch for the whole test process: tests that need it open hold this to
/// read for as long as they run, and a test that closes it holds it to write, so the two never
/// overlap (a microphone test lost words while a server test closed the gate under it).
#[cfg(test)]
pub(crate) static TEST_GATE: parking_lot::RwLock<()> = parking_lot::RwLock::new(());
/// Whether the embedder explicitly set the mic gate before `voxl::run`.
static GATE_EXPLICIT: AtomicBool = AtomicBool::new(false);

pub fn allowed() -> bool {
    ALLOWED.load(Ordering::Acquire)
}

pub fn set_allowed(on: bool) -> bool {
    GATE_EXPLICIT.store(true, Ordering::Release);
    ALLOWED.swap(on, Ordering::AcqRel) != on
}

/// Used by standalone `voxl --microphone-enabled=true` when no embedder called `allow_mic`.
pub(crate) fn set_default_allowed_if_unset(on: bool) {
    if !GATE_EXPLICIT.load(Ordering::Acquire) {
        ALLOWED.store(on, Ordering::Release);
    }
}

/// Shared state snapshot exposed via `/stats` so gxserver and the host bar can show live mic state.
#[derive(Clone, Debug, Default)]
pub struct MicSnapshot {
    pub allowed: bool,
    pub device_ready: bool,
    pub device_name: Option<String>,
    /// True only while audio is actively streaming (live, or PTT pressed — not PTT idle).
    pub active: bool,
    /// True while a viewer holds the mic (including PTT armed between bursts, or a Voice panel
    /// kept open with `ma,1`).
    pub armed: bool,
    pub mode: Option<MicMode>,
    pub client_id: Option<u64>,
    pub queued_ms: u32,
    /// Speech thrown away (only above the jitter buffer's 1 s safety cap).
    pub dropped_ms: u64,
    /// Times playback ran dry in the middle of speech.
    pub underruns: u64,
    pub packets: u64,
    /// Audio made up by concealment while packets were late.
    pub concealed_ms: u64,
    /// Audio removed by playing a backlog slightly faster (pauses and pitch periods).
    pub sped_up_ms: u64,
    /// The jitter buffer's learned target delay.
    pub target_ms: u32,
}

static SNAPSHOT: Mutex<Option<MicSnapshot>> = Mutex::new(None);

pub fn snapshot() -> MicSnapshot {
    SNAPSHOT.lock().clone().unwrap_or_else(|| MicSnapshot {
        allowed: allowed(),
        ..Default::default()
    })
}

pub fn snapshot_json() -> serde_json::Value {
    let s = snapshot();
    serde_json::json!({
        "allowed": s.allowed,
        "deviceReady": s.device_ready,
        "deviceName": s.device_name,
        "active": s.active,
        "armed": s.armed,
        "mode": s.mode.map(MicMode::as_str),
        "clientId": s.client_id,
        "queuedMs": s.queued_ms,
        "droppedMs": s.dropped_ms,
        "underruns": s.underruns,
        "packets": s.packets,
        "concealedMs": s.concealed_ms,
        "spedUpMs": s.sped_up_ms,
        "targetMs": s.target_ms,
    })
}

fn update_snapshot(update: impl FnOnce(&mut MicSnapshot)) {
    let mut guard = SNAPSHOT.lock();
    let s = guard.get_or_insert_with(|| MicSnapshot {
        allowed: allowed(),
        ..Default::default()
    });
    update(s);
}

/// Shared coordination between the playout thread and the platform output sink thread.
pub struct SinkControl {
    want_io: AtomicBool,
    device_ready: AtomicBool,
    preferred: Mutex<Option<String>>,
    device_name: Mutex<Option<String>>,
    /// Monotonic generation bumped when the preferred sink changes so a running sink re-opens.
    sink_gen: AtomicU64,
    wake_mu: Mutex<u64>,
    wake_cv: Condvar,
}

impl SinkControl {
    pub fn new(preferred: Option<String>) -> Self {
        Self {
            want_io: AtomicBool::new(false),
            device_ready: AtomicBool::new(false),
            preferred: Mutex::new(preferred),
            device_name: Mutex::new(None),
            sink_gen: AtomicU64::new(1),
            wake_mu: Mutex::new(0),
            wake_cv: Condvar::new(),
        }
    }

    pub fn want_io(&self) -> bool {
        self.want_io.load(Ordering::Acquire)
    }

    pub fn set_want_io(&self, on: bool) {
        if self.want_io.swap(on, Ordering::AcqRel) != on {
            self.notify();
        }
    }

    pub fn preferred(&self) -> Option<String> {
        self.preferred.lock().clone()
    }

    pub fn set_preferred(&self, preferred: Option<String>) {
        *self.preferred.lock() = preferred;
        self.sink_gen.fetch_add(1, Ordering::AcqRel);
        self.notify();
    }

    pub fn sink_generation(&self) -> u64 {
        self.sink_gen.load(Ordering::Acquire)
    }

    pub fn set_device_status(&self, ready: bool, name: Option<String>) {
        self.device_ready.store(ready, Ordering::Release);
        *self.device_name.lock() = name.clone();
        update_snapshot(|s| {
            s.device_ready = ready;
            s.device_name = name;
        });
    }

    pub fn device_ready(&self) -> bool {
        self.device_ready.load(Ordering::Acquire)
    }

    pub fn notify(&self) {
        let mut seq = self.wake_mu.lock();
        *seq = seq.wrapping_add(1);
        self.wake_cv.notify_all();
    }

    /// Sleeps until `want_io` becomes true or `timeout` elapses.
    pub fn wait_while_idle(&self, timeout: Duration) {
        let mut seq = self.wake_mu.lock();
        if self.want_io() {
            return;
        }
        self.wake_cv.wait_for(&mut seq, timeout);
    }
}

/// Logs a warning about the virtual microphone unless the same one was logged in the last ten
/// minutes: a device that keeps refusing is tried several times a second for as long as a viewer's
/// Voice panel is open.
#[cfg(not(target_os = "linux"))]
pub(crate) fn warn_rarely(what: String) {
    static SAID: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());
    let mut said = SAID.lock();
    said.retain(|(_, at)| at.elapsed() < Duration::from_secs(600));
    if said.iter().all(|(text, _)| *text != what) {
        log::warn!("microphone: {what}");
        said.push((what, Instant::now()));
    }
}

/// Probes whether the current platform has a usable virtual microphone sink.
pub fn probe_device(preferred: Option<&str>) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        crate::mac::mic::find_device(preferred).map(|s| s.display_name().to_string())
    }
    #[cfg(windows)]
    {
        crate::win::mic::find_device(preferred).map(|(name, _)| name)
    }
    #[cfg(target_os = "linux")]
    {
        // The file alone says nothing: it can outlive the PipeWire or PulseAudio that read from it.
        let path = preferred.unwrap_or("/tmp/voxl-mic.fifo");
        let read = std::ffi::CString::new(path).is_ok_and(|path| open_fifo(&path).is_some());
        read.then(|| format!("PipeWire FIFO ({path})"))
    }
}

/// Apps recording from the virtual microphone right now and the computer's default input, where
/// the system says so (macOS 14 and later).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listeners {
    pub apps: Vec<String>,
    /// Some app records from the virtual microphone (also known when the names are not).
    pub any: Option<bool>,
    pub default_input: Option<String>,
    pub default_is_virtual_mic: Option<bool>,
    /// Apps recording from another input right now, as (app, input): they will not hear the
    /// viewer until they pick the virtual microphone themselves.
    pub elsewhere: Vec<(String, String)>,
}

fn probe_listeners() -> Listeners {
    #[cfg(target_os = "macos")]
    {
        crate::mac::mic::listeners()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Listeners::default()
    }
}

/// Opens the FIFO without blocking (fails until PipeWire/PulseAudio has it open for reading)
/// and shrinks its pipe buffer to 4 KiB (~42 ms max), keeping audio fresh.
#[cfg(target_os = "linux")]
fn open_fifo(path: &std::ffi::CStr) -> Option<std::os::fd::OwnedFd> {
    use nix::fcntl::{fcntl, open, FcntlArg, OFlag};
    use nix::sys::stat::Mode;
    let fd = open(
        path,
        OFlag::O_WRONLY | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let _ = fcntl(&fd, FcntlArg::F_SETPIPE_SZ(4096));
    Some(fd)
}

/// How long the FIFO stays open after the last use of the microphone, for the next press.
#[cfg(target_os = "linux")]
const FIFO_IDLE: Duration = Duration::from_secs(3);

#[cfg(target_os = "linux")]
fn writer_linux(ring: Arc<RtRing>, control: Arc<SinkControl>) {
    use nix::errno::Errno;
    use nix::unistd::write;
    let mut fd: Option<std::os::fd::OwnedFd> = None;
    let mut active_path = String::new();
    let mut warned = false;
    let mut idle_since: Option<Instant> = None;
    let mut frame = vec![0i16; SUBFRAME];
    let mut next = Instant::now();
    loop {
        let path_str = control
            .preferred()
            .unwrap_or_else(|| "/tmp/voxl-mic.fifo".into());
        if path_str != active_path {
            fd = None;
            warned = false;
            active_path = path_str;
        }
        if !control.want_io() && fd.is_none() {
            control.wait_while_idle(Duration::from_millis(250));
            next = Instant::now();
            continue;
        }
        next += Duration::from_millis(10);
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else if now - next > Duration::from_millis(100) {
            next = now;
        }
        ring.pop_i16(&mut frame);
        if fd.is_none() {
            if let Ok(cpath) = std::ffi::CString::new(active_path.as_str()) {
                fd = open_fifo(&cpath);
                match fd {
                    Some(_) => {
                        log::info!("microphone: writing 10 ms frames to {active_path}");
                        control.set_device_status(true, Some(format!("PipeWire ({active_path})")));
                        warned = false;
                    }
                    None if !warned => {
                        log::warn!(
                            "microphone: cannot open {active_path} (is PipeWire/PulseAudio module-pipe-source loaded?)"
                        );
                        warned = true;
                        // The next press looks for it again.
                        control.set_device_status(false, None);
                    }
                    None => {}
                }
            }
        }
        if let Some(f) = &fd {
            let bytes =
                unsafe { std::slice::from_raw_parts(frame.as_ptr() as *const u8, SUBFRAME * 2) };
            // EAGAIN: nobody is reading right now, so the frame isn't needed.
            if matches!(write(f, bytes), Err(e) if e != Errno::EAGAIN) {
                fd = None;
            }
        }
        if control.want_io() || ring.len() > 0 {
            idle_since = None;
        } else if !allowed() || idle_since.get_or_insert(now).elapsed() >= FIFO_IDLE {
            // Nobody talks: stop writing silence 100 times a second.
            fd = None;
            idle_since = None;
        }
    }
}

/// Spawns the microphone playout thread and the platform output supervisor thread.
pub fn spawn(preferred_sink: Option<String>, hub: Arc<Hub>) -> mpsc::Sender<MicMsg> {
    let (tx, rx) = mpsc::channel::<MicMsg>();
    let ring = Arc::new(RtRing::new());
    let control = Arc::new(SinkControl::new(preferred_sink));

    // Initial probe so `hello` reflects real sink availability.
    let initial_device = probe_device(control.preferred().as_deref());
    control.set_device_status(initial_device.is_some(), initial_device);

    {
        let ring = ring.clone();
        let control = control.clone();
        let run = move || {
            #[cfg(target_os = "linux")]
            writer_linux(ring, control);
            #[cfg(target_os = "macos")]
            crate::mac::mic::run_supervisor(ring, control);
            #[cfg(windows)]
            crate::win::mic::run_supervisor(ring, control);
        };
        std::thread::Builder::new()
            .name("mic-out".into())
            .spawn(run)
            .unwrap();
    }

    #[cfg(target_os = "macos")]
    let readers = {
        let watch = Arc::new(ReaderWatch::default());
        let (asks, ring, control) = (watch.clone(), ring.clone(), control.clone());
        std::thread::Builder::new()
            .name("mic-readers".into())
            .spawn(move || watch_readers(asks, ring, control))
            .unwrap();
        ReaderSource::Watched(watch)
    };
    #[cfg(not(target_os = "macos"))]
    let readers = ReaderSource::Ask(reader_present);

    std::thread::Builder::new()
        .name("mic".into())
        .spawn(move || {
            // CDXC:RemoteScreen 2026-12-22 WHY: this thread keeps the device ring only 20 ms ahead, and at the default priority it waited for the CPU long enough to leave 17 to 85 ms holes inside words whenever the computer's load passed ~100 (real readers of Ghostex Microphone, with and without the rule for apps that come and go; none at 89 or less). It is no real-time thread (it allocates and logs, so it cannot join the device's audio workgroup, Apple's "Understanding Audio Workgroups"); at the highest ordinary class it left no hole in 18 runs at a load of 150 to 200.
            #[cfg(target_os = "macos")]
            // SAFETY: a plain request about the calling thread.
            unsafe {
                libc::pthread_set_qos_class_self_np(
                    libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE,
                    0,
                );
            }
            let mut err = 0;
            let dec = unsafe { opus_decoder_create(RATE, 1, &mut err) };
            if dec.is_null() {
                log::error!("opus decoder init failed: {err}");
                return;
            }
            let mut thread = MicThread {
                hub,
                ring,
                control,
                dec,
                playout: Playout::new(),
                owner: None,
                owner_mode: None,
                talking: false,
                armed: BTreeSet::new(),
                ptt_idle_since: None,
                since: Instant::now(),
                last_opus: false,
                epoch: Instant::now(),
                next_level: Instant::now(),
                next_listeners: Instant::now(),
                listeners: None,
                listed: 0,
                pcm: vec![0i16; 5760],
                hold_since_ms: 0.0,
                aged_out: 0,
                held_after_silence: false,
                last_packet: None,
                played_out_for: None,
                readers,
                reader_since: None,
                device: DeviceClock::default(),
            };
            thread.sync_offer();
            thread.publish_state();
            loop {
                let timeout = thread.wait_budget();
                match rx.recv_timeout(timeout) {
                    Ok(msg) => thread.handle(msg),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
                thread.pump();
                thread.report();
                thread.check_played_out();
                thread.update_io();
                thread.mark_urgency();
            }
            thread.control.set_want_io(false);
            unsafe { opus_decoder_destroy(dec) };
        })
        .unwrap();
    tx
}

struct MicThread {
    hub: Arc<Hub>,
    ring: Arc<RtRing>,
    control: Arc<SinkControl>,
    dec: *mut c_void,
    playout: Playout,
    owner: Option<u64>,
    owner_mode: Option<MicMode>,
    talking: bool,
    /// Viewers keeping their microphone panel open (`ma,1`).
    armed: BTreeSet<u64>,
    ptt_idle_since: Option<Instant>,
    since: Instant,
    /// The talker's last packet was Opus, so the decoder can conceal a late one.
    last_opus: bool,
    epoch: Instant,
    next_level: Instant,
    next_listeners: Instant,
    listeners: Option<Listeners>,
    /// How many lists [`watch_readers`] had made when this thread last took one.
    listed: u64,
    pcm: Vec<i16>,
    /// When the hold began, in ms on [`Self::now_ms`]'s clock (for the viewer's `micHold`).
    hold_since_ms: f64,
    /// Samples this hold dropped once they waited [`HOLD_LIMIT`], for its log line.
    aged_out: usize,
    /// What waits came after a silent link: frames carry no time, so words stuck in a stalled
    /// link look fresh, and the page's own stop drops them ([`MicMsg::Stop`]).
    ///
    /// CDXC:RemoteScreen 2026-12-22 WHY: a link that stalls both ways makes the page stop the press itself and show it stopped, while its frames and its stop wait in the socket; gxserver gives the input back at 3 s and takes it again with the first returning frame, so the held tail reached Skydive 4 to 6 s after it was said and a repeated command ran twice. The page's stop now drops what came after the silence; a lifted finger keeps its words, which a reader in time still hears.
    held_after_silence: bool,
    /// When the talker's last packet came, while a press goes on ([`LINK_SILENCE`]).
    last_packet: Option<Instant>,
    /// This viewer let go (or stopped): it hears `micPlayedOut` once its last word was played.
    played_out_for: Option<u64>,
    /// Whether an app reads the virtual microphone ([`ReaderSource`]; a stand-in in tests).
    readers: ReaderSource,
    /// Since when, on the device's own clock ([`RtRing::handed`]), an app reads it
    /// ([`READER_STAYS`]).
    reader_since: Option<u64>,
    /// Whether the device takes sound at all.
    device: DeviceClock,
}

impl MicThread {
    /// Whether an app reads the virtual microphone, as far as the device takes sound for it
    /// ([`DeviceClock`]), and when that was asked on the device's own clock. Never waits for Core
    /// Audio ([`ReaderWatch`]).
    fn reader(&mut self) -> (Answer, u64) {
        let (answer, at) = match &self.readers {
            ReaderSource::Ask(ask) => (ask().into(), self.ring.handed()),
            ReaderSource::Watched(watch) => watch.load(),
        };
        let (handed, wanted) = (self.ring.handed(), self.control.want_io());
        let now_ms = self.now_ms();
        let answer = self.device.judge(answer, at, handed, wanted, now_ms);
        (answer, at)
    }

    /// Tells [`watch_readers`] how often an answer is needed now, and whether the list of apps
    /// recording from the virtual microphone is.
    fn mark_urgency(&self) {
        if let ReaderSource::Watched(watch) = &self.readers {
            // An app that has read this long stays, and is asked about less often.
            let stays = self.reader_since.is_some_and(|since| {
                self.ring.handed().saturating_sub(since) >= samples_of(READER_STAYS)
            });
            let urgent = self.playout.held()
                || self.played_out_for.is_some()
                || (!stays && (self.talking || self.playout.waiting() || self.playout.unheard()));
            watch.urgent.store(urgent, Ordering::Release);
            watch
                .listeners_wanted
                .store(!self.armed.is_empty(), Ordering::Release);
        }
    }

    /// The list of apps recording from the virtual microphone when there is a new one: asked by
    /// [`watch_readers`] on a Mac, so this thread never waits for Core Audio.
    fn new_listeners(&mut self, now: Instant) -> Option<Listeners> {
        if let ReaderSource::Watched(watch) = &self.readers {
            let listed = watch.listed.load(Ordering::Acquire);
            if listed == self.listed {
                return None;
            }
            let list = watch.listeners.lock().clone();
            self.listed = listed;
            return list;
        }
        if now < self.next_listeners {
            return None;
        }
        self.next_listeners = now + LISTENERS_EVERY;
        Some(probe_listeners())
    }

    fn tell(&self, id: u64, msg: String) {
        if let Some(c) = self.hub.clients.lock().iter().find(|c| c.id == id) {
            c.send(Out::Text(msg));
        }
    }

    fn tell_mic(&self, id: u64, on: bool, mode: Option<MicMode>) {
        let msg = match mode {
            Some(m) => format!("{{\"t\":\"mic\",\"on\":{on},\"mode\":\"{}\"}}", m.as_str()),
            None => format!("{{\"t\":\"mic\",\"on\":{on}}}"),
        };
        self.tell(id, msg);
    }

    /// Viewers that hear the computer's level: the talker and every armed viewer.
    fn audience(&self) -> BTreeSet<u64> {
        let mut ids = self.armed.clone();
        ids.extend(self.owner);
        ids
    }

    fn sync_offer(&self) {
        let device = probe_device(self.control.preferred().as_deref());
        let ready = device.is_some();
        self.control.set_device_status(ready, device);
        let offered = allowed() && ready;
        let clients = self.hub.clients.lock();
        self.hub
            .hello_extra
            .lock()
            .insert("mic".into(), offered.into());
        for c in clients.iter() {
            c.send(Out::Text(format!(
                "{{\"t\":\"micOffer\",\"on\":{offered}}}"
            )));
        }
    }

    fn publish_state(&self) {
        let stats = self.playout.stats;
        let per_ms = (RATE / 1000) as u64;
        let armed = self.owner.is_some() || !self.armed.is_empty();
        let (owner, owner_mode, talking) = (self.owner, self.owner_mode, self.talking);
        let queued_ms = self.playout.buffered_ms() + (self.ring.len() as u64 / per_ms) as u32;
        let target_ms = self.playout.target_ms();
        update_snapshot(|s| {
            s.allowed = allowed();
            s.active = talking;
            s.armed = armed;
            s.mode = owner_mode;
            s.client_id = owner;
            s.queued_ms = queued_ms;
            s.dropped_ms = stats.dropped / per_ms;
            s.underruns = stats.underruns;
            s.packets = stats.packets;
            s.concealed_ms = stats.concealed / per_ms;
            s.sped_up_ms = stats.sped_up / per_ms;
            s.target_ms = target_ms;
        });
    }

    /// How long the thread may wait for the next message.
    fn wait_budget(&self) -> Duration {
        if self.playout.busy()
            || self.playout.held()
            || self.playout.unheard()
            || self.played_out_for.is_some()
        {
            return PUMP_EVERY;
        }
        if !self.armed.is_empty() || self.owner.is_some() || self.ptt_idle_since.is_some() {
            return LEVEL_EVERY.min(
                self.next_level
                    .saturating_duration_since(Instant::now())
                    .max(Duration::from_millis(1)),
            );
        }
        Duration::from_secs(60)
    }

    fn handle(&mut self, msg: MicMsg) {
        match msg {
            MicMsg::HostGate(on) => {
                if !on {
                    if let Some(prev) = self.owner.take() {
                        self.tell_mic(prev, false, None);
                    }
                    self.owner_mode = None;
                    self.talking = false;
                    self.ptt_idle_since = None;
                    self.armed.clear();
                    // The computer turned the microphone off: nothing more is played.
                    self.drop_all();
                    if let Some(id) = self.played_out_for.take() {
                        self.tell(id, r#"{"t":"micPlayedOut"}"#.into());
                    }
                    self.ring.set_flowing(false);
                }
                self.sync_offer();
                self.publish_state();
            }
            MicMsg::SetSink(sink) => {
                self.control.set_preferred(sink);
                self.sync_offer();
                self.publish_state();
            }
            MicMsg::Start {
                client_id,
                mode,
                preroll_ms,
            } => {
                if !allowed() {
                    self.tell_mic(client_id, false, None);
                    return;
                }
                // Re-probe if device wasn't ready yet (e.g. driver just installed).
                if !self.control.device_ready() {
                    self.sync_offer();
                }
                if !self.control.device_ready() {
                    self.tell_mic(client_id, false, None);
                    return;
                }
                let same_owner = self.owner == Some(client_id);
                if let Some(prev) = self.owner.filter(|&p| p != client_id) {
                    self.tell_mic(prev, false, None);
                }
                if !same_owner {
                    // Another viewer's leftover speech is not played into this one's.
                    self.drop_all();
                    self.since = Instant::now();
                } else if !self.talking {
                    // What the last press still holds stays in front of this press's words, each
                    // word with its own limit ([`HOLD_LIMIT`]); this press's end says when all is out.
                    if self.played_out_for == Some(client_id) {
                        self.played_out_for = None;
                    }
                }
                self.last_packet = None;
                // A viewer still waiting for its last word lost it to this one: it is done now.
                if let Some(prev) = self.played_out_for.take().filter(|&p| p != client_id) {
                    self.tell(prev, r#"{"t":"micPlayedOut"}"#.into());
                }
                self.owner = Some(client_id);
                self.owner_mode = Some(mode);
                self.talking = true;
                self.ptt_idle_since = None;
                self.playout.start_spurt(preroll_ms);
                if self.playout.held() {
                    // Still nobody reads: this press's words queue behind what waits.
                    self.tell(client_id, r#"{"t":"micHold","on":true}"#.into());
                } else if matches!(self.reader().0, Answer::Nobody | Answer::NotYet) {
                    self.start_hold(Some(client_id));
                    log::info!("microphone held: nobody reads the virtual microphone yet");
                }
                // While held an empty device ring is no hole.
                self.ring.set_flowing(!self.playout.held());
                self.control.set_want_io(true);
                self.tell_mic(client_id, true, Some(mode));
                self.publish_state();
                log::info!(
                    "microphone on (client {client_id}, mode {}, pre-roll {preroll_ms} ms)",
                    mode.as_str()
                );
            }
            MicMsg::PttRelease(client_id) if self.owner == Some(client_id) => {
                self.talking = false;
                self.owner_mode = Some(MicMode::Ptt);
                self.ptt_idle_since = Some(Instant::now());
                self.playout.end_spurt();
                self.ring.set_flowing(false);
                self.played_out_for = Some(client_id);
                self.end_of_press();
                self.publish_state();
                log::debug!("microphone PTT released (client {client_id}; playing out, sink warm)");
            }
            MicMsg::Arm(client_id, on) => {
                let changed = if on && allowed() {
                    self.armed.insert(client_id)
                } else {
                    self.armed.remove(&client_id)
                };
                if changed {
                    // Tell the newly armed viewer at once what the computer hears now.
                    self.listeners = None;
                    self.next_listeners = Instant::now();
                    self.next_level = Instant::now();
                    if let ReaderSource::Watched(watch) = &self.readers {
                        watch.listeners_now.store(true, Ordering::Release);
                    }
                    log::info!(
                        "microphone {} (client {client_id})",
                        if on { "armed" } else { "disarmed" }
                    );
                }
                self.publish_state();
            }
            MicMsg::Opus(id, b) if self.owner == Some(id) && self.talking && allowed() => {
                let n = unsafe {
                    opus_decode(
                        self.dec,
                        b.as_ptr(),
                        b.len() as i32,
                        self.pcm.as_mut_ptr(),
                        self.pcm.len() as c_int,
                        0,
                    )
                };
                if n > 0 {
                    self.hold_again_after_silence();
                    self.last_opus = true;
                    let arrival = self.now_ms();
                    self.playout.push(arrival, &self.pcm[..n as usize]);
                    if self.playout.stats.packets % 25 == 0 {
                        self.publish_state();
                    }
                }
            }
            MicMsg::Pcm(id, b) if self.owner == Some(id) && self.talking && allowed() => {
                let n = (b.len() / 2).min(self.pcm.len());
                for (i, d) in self.pcm[..n].iter_mut().enumerate() {
                    *d = i16::from_le_bytes([b[2 * i], b[2 * i + 1]]);
                }
                self.hold_again_after_silence();
                self.last_opus = false;
                let arrival = self.now_ms();
                self.playout.push(arrival, &self.pcm[..n]);
                if self.playout.stats.packets % 25 == 0 {
                    self.publish_state();
                }
            }
            MicMsg::Stop(id) | MicMsg::Gone(id) => {
                // Only a closed socket ends the panel; its own `ma,0` says when it closes (a stop
                // used to disarm too, and the panel went without "who hears you" until reopened).
                let armed = matches!(msg, MicMsg::Gone(_)) && self.armed.remove(&id);
                if self.owner == Some(id) {
                    self.owner = None;
                    self.owner_mode = None;
                    self.talking = false;
                    self.ptt_idle_since = None;
                    // What the viewer said before stopping is still played.
                    self.playout.end_spurt();
                    self.ring.set_flowing(false);
                    self.played_out_for = Some(id);
                    let stats = self.playout.stats;
                    let per_ms = (RATE / 1000) as u64;
                    log::info!(
                        "microphone off (client {id}, {:.1} s, {} ms dropped, {} underruns, {} ms concealed, {} ms sped up, target {} ms)",
                        self.since.elapsed().as_secs_f64(),
                        stats.dropped / per_ms,
                        stats.underruns,
                        stats.concealed / per_ms,
                        stats.sped_up / per_ms,
                        self.playout.target_ms()
                    );
                    self.playout.stats = Default::default();
                    if matches!(msg, MicMsg::Gone(_)) {
                        // A viewer that is gone leaves nothing to wait for, to play or to tell.
                        self.drop_all();
                        self.last_packet = None;
                        self.played_out_for = None;
                    } else if self.held_after_silence {
                        // The page stopped the press itself after the link went silent: what was
                        // stuck in the link is never played seconds later (a lifted finger keeps its
                        // words, `PttRelease`), and the computer gets its input back at once.
                        let dropped_ms = self.playout.buffered_ms();
                        self.last_packet = None;
                        self.playout.reset();
                        self.end_hold(Answer::Nobody);
                        log::info!("microphone: {dropped_ms} ms after a silent link dropped at the page's stop");
                    } else {
                        self.end_of_press();
                    }
                    self.publish_state();
                } else if armed {
                    self.publish_state();
                }
            }
            _ => {}
        }
    }

    /// Keeps the device ring ~20 ms ahead while there is something to play.
    fn pump(&mut self) {
        self.follow_reader();
        if self.playout.held() {
            // Nothing older than the limit is ever played: what waited that long goes first.
            let cutoff = self.now_ms() - HOLD_LIMIT.as_secs_f64() * 1000.0;
            self.aged_out += self.playout.drop_older_than(cutoff);
            let (answer, at) = self.reader();
            if answer == Answer::Reads {
                self.playout.release_hold();
                self.end_hold(answer);
                self.reader_since = Some(at);
            } else if answer == Answer::CannotTell {
                // Nobody can be asked and the device takes sound: the words play at once
                // ([`Answer`]).
                self.playout.release_hold();
                self.end_hold(answer);
            } else if !self.talking && !self.playout.waiting() {
                // The press is over and its last word passed the limit unread: the computer gets
                // its input back now (`micPlayedOut`).
                self.playout.reset();
                self.end_hold(answer);
            } else {
                return;
            }
        }
        let dec = self.dec;
        let last_opus = self.last_opus;
        let mut out = [0i16; TICK];
        while self.ring.len() < RING_TARGET {
            let mut conceal = |buf: &mut [i16]| -> bool {
                if !last_opus {
                    return false;
                }
                // Opus concealment: exactly the missing duration, a multiple of 2.5 ms.
                let n = unsafe {
                    opus_decode(
                        dec,
                        std::ptr::null(),
                        0,
                        buf.as_mut_ptr(),
                        buf.len() as c_int,
                        0,
                    )
                };
                n == buf.len() as c_int
            };
            match self.playout.tick(&mut out, &mut conceal) {
                Tick::Audio => {
                    self.ring.push(&out);
                }
                Tick::Idle => break,
            }
        }
        self.playout.handed_on(self.ring.handed());
    }

    /// Words count as heard only by an app that stays ([`READER_STAYS`]): once one has read that
    /// long, what was handed on [`HEARD_AFTER`] before an answer that it still reads is heard;
    /// when it goes, what it was played and what waits go back to wait for one that stays.
    fn follow_reader(&mut self) {
        // Asked every time, so the device's clock is followed without words too.
        let (answer, at) = self.reader();
        if self.playout.held() {
            return;
        }
        if !self.playout.unheard() && !self.playout.waiting() && !self.talking {
            self.reader_since = None;
            return;
        }
        match answer {
            Answer::CannotTell => self.playout.forget_all_but(self.ring.len()),
            Answer::Reads => {
                let since = *self.reader_since.get_or_insert(at);
                if at.saturating_sub(since) >= samples_of(READER_STAYS) {
                    self.playout
                        .heard_until(at.saturating_sub(samples_of(HEARD_AFTER)));
                }
            }
            Answer::Nobody => self.hold_for_an_app_that_stays(at),
            Answer::NotYet => {}
        }
    }

    /// The app that read the virtual microphone went before it stayed, or before it heard the
    /// end, or the device stopped taking sound: everything it was played and everything waiting
    /// waits again, each word until its limit ([`HOLD_LIMIT`]), as if it had never come.
    fn hold_for_an_app_that_stays(&mut self, device: u64) {
        let back_ms = self.playout.unheard_ms();
        let read_ms = self
            .reader_since
            .take()
            .map(|since| device.saturating_sub(since) / (RATE / 1000) as u64);
        self.start_hold(self.owner.or(self.played_out_for));
        let why = match read_ms {
            _ if self.device.stands => "the device takes no sound".to_string(),
            Some(ms) => format!("the app that read it went after {ms} ms"),
            None => "the app that read it went after ? ms".to_string(),
        };
        log::info!(
            "microphone: {why}; {back_ms} ms it was played wait again for an app that stays"
        );
    }

    /// Tells the talker and armed viewers what the computer receives.
    fn report(&mut self) {
        let audience = self.audience();
        let now = Instant::now();
        if audience.is_empty() {
            // Nobody to tell: drain the meter so the next viewer starts fresh.
            if now >= self.next_level {
                let _ = self.ring.take_meter();
                self.next_level = now + LEVEL_EVERY;
            }
            return;
        }
        if now >= self.next_level {
            self.next_level = now + LEVEL_EVERY;
            let meter = self.ring.take_meter();
            let msg = serde_json::json!({
                "t": "micLevel",
                "rms": (meter.rms * 10_000.0).round() / 10_000.0,
                "peak": (meter.peak * 1000.0).round() / 1000.0,
                "talking": self.talking,
                "bufferMs": self.playout.buffered_ms(),
                "targetMs": self.playout.target_ms(),
                "holes": self.playout.stats.underruns,
            })
            .to_string();
            for &id in &audience {
                self.tell(id, msg.clone());
            }
        }
        if self.armed.is_empty() {
            return;
        }
        if let Some(current) = self.new_listeners(now) {
            if self.listeners.as_ref() != Some(&current) {
                let elsewhere: Vec<serde_json::Value> = current
                    .elsewhere
                    .iter()
                    .map(|(app, device)| serde_json::json!({ "app": app, "device": device }))
                    .collect();
                let msg = serde_json::json!({
                    "t": "micListeners",
                    "apps": current.apps,
                    "any": current.any,
                    "defaultInput": current.default_input,
                    "defaultIsVirtualMic": current.default_is_virtual_mic,
                    "elsewhere": elsewhere,
                })
                .to_string();
                for &id in &audience {
                    self.tell(id, msg.clone());
                }
                self.listeners = Some(current);
            }
        }
    }

    /// Milliseconds on the clock the playout's arrivals are counted on.
    fn now_ms(&self) -> f64 {
        self.epoch.elapsed().as_secs_f64() * 1000.0
    }

    /// Nobody reads the virtual microphone: nothing is played, and each word waits for a reader
    /// up to [`HOLD_LIMIT`] from its arrival ([`Self::pump`]). What is still queued for the device
    /// waits too, so an app that opens next hears none of it twice.
    fn start_hold(&mut self, tell: Option<u64>) {
        self.playout.hold();
        self.hold_since_ms = self.now_ms();
        self.ring.set_flowing(false);
        self.ring.discard_queued();
        if let Some(id) = tell {
            self.tell(id, r#"{"t":"micHold","on":true}"#.into());
        }
    }

    /// The hold is over: an app reads now, nobody can be asked, or nothing held is left to wait
    /// for (`why`).
    fn end_hold(&mut self, why: Answer) {
        self.held_after_silence = false;
        self.ring.set_flowing(self.talking);
        let held_ms = (self.now_ms() - self.hold_since_ms).max(0.0).round() as u64;
        let aged_ms = std::mem::take(&mut self.aged_out) / (RATE / 1000) as usize;
        let read = why == Answer::Reads;
        if let Some(id) = self.owner.or(self.played_out_for) {
            self.tell(
                id,
                format!("{{\"t\":\"micHold\",\"on\":false,\"ms\":{held_ms},\"reader\":{read}}}"),
            );
        }
        log::info!(
            "microphone hold ended after {held_ms} ms ({}; {aged_ms} ms nobody read in time dropped)",
            match why {
                Answer::Reads => "an app reads it",
                Answer::CannotTell => "the computer cannot tell who reads it",
                _ => "nobody read it",
            }
        );
    }

    /// Nothing is left to wait for or to play (the computer's switch, another viewer, a viewer gone).
    fn drop_all(&mut self) {
        self.playout.reset();
        self.ring.discard_queued();
        self.held_after_silence = false;
        self.aged_out = 0;
        self.reader_since = None;
    }

    /// The press is over (let go, or stopped). Words still held wait for a reader, each until its
    /// limit ([`Self::pump`]). When the app that read them went before the end, what it was
    /// played and what waits go back to wait for one that stays, so nothing is played to nobody
    /// (this used to drop it).
    fn end_of_press(&mut self) {
        self.last_packet = None;
        let (answer, at) = self.reader();
        if self.playout.held() || answer != Answer::Nobody {
            return;
        }
        if self.playout.unheard() || self.playout.waiting() {
            self.hold_for_an_app_that_stays(at);
        }
    }

    /// A packet of the press arrives after [`LINK_SILENCE`] without one: gxserver gave the input
    /// back meanwhile and switches it again with this word, so an app that follows the input needs
    /// its time once more, and the words wait for it. They may also be words stuck in a stalled
    /// link, which look fresh: the page's own stop then drops them.
    fn hold_again_after_silence(&mut self) {
        let now = Instant::now();
        let silent = self
            .last_packet
            .replace(now)
            .is_some_and(|last| now.duration_since(last) >= LINK_SILENCE);
        if !silent || self.reader().0 != Answer::Nobody {
            return;
        }
        if !self.playout.held() {
            let Some(id) = self.owner else {
                return;
            };
            self.start_hold(Some(id));
            log::info!("microphone held again after a silent link: nobody reads it yet");
        }
        self.held_after_silence = true;
    }

    /// Tells the viewer that let go, once an app that stays has heard its last word (or nobody
    /// came for it in time), so the computer can give its input back at once (gxserver,
    /// `micPlayedOut`).
    fn check_played_out(&mut self) {
        let Some(id) = self.played_out_for else {
            return;
        };
        if self.playout.held()
            || self.playout.busy()
            || self.playout.unheard()
            || self.ring.len() > 0
        {
            return;
        }
        self.played_out_for = None;
        self.tell(id, r#"{"t":"micPlayedOut"}"#.into());
        log::info!("microphone played out (client {id})");
    }

    /// Keeps the device running while anything is to be played, a viewer is armed, or a PTT
    /// viewer may press again soon.
    fn update_io(&mut self) {
        if let Some(idle_at) = self.ptt_idle_since {
            if idle_at.elapsed() >= PTT_WARM_IDLE && !self.playout.busy() {
                self.ptt_idle_since = None;
                log::debug!("microphone PTT warm window expired; stopping sink IO");
            }
        }
        // Running until the last word was heard, which `micPlayedOut` waits for.
        let want = self.talking
            || self.playout.busy()
            || self.playout.unheard()
            || !self.armed.is_empty()
            || self.ptt_idle_since.is_some()
            || self.played_out_for.is_some();
        self.control.set_want_io(want);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain(playout: &mut Playout, ring: &RtRing, ticks: usize) -> usize {
        let mut out = [0i16; TICK];
        let mut produced = 0;
        for _ in 0..ticks {
            match playout.tick(&mut out, &mut |_| false) {
                Tick::Audio => {
                    ring.push(&out);
                    produced += TICK;
                }
                Tick::Idle => break,
            }
            let mut frame = [0i16; TICK];
            ring.pop_i16(&mut frame);
        }
        produced
    }

    /// 0: nobody reads the virtual microphone, 1: an app reads it.
    static READER: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

    fn test_reader() -> Option<bool> {
        Some(READER.load(Ordering::Relaxed) == 1)
    }

    thread_local! {
        /// This test's hold on [`TEST_GATE`]; it goes with the test's own thread.
        static GATE_OPEN: std::cell::RefCell<Option<parking_lot::RwLockReadGuard<'static, ()>>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Opens the host gate and keeps it open for the rest of this test ([`TEST_GATE`]).
    fn keep_gate_open() {
        GATE_OPEN.with(|gate| {
            let mut gate = gate.borrow_mut();
            if gate.is_none() {
                *gate = Some(TEST_GATE.read_recursive());
            }
        });
        set_allowed(true);
    }

    /// A microphone thread with one viewer whose messages the test reads.
    fn thread_with_viewer(
        reader: fn() -> Option<bool>,
    ) -> (MicThread, u64, tokio::sync::mpsc::UnboundedReceiver<Out>) {
        keep_gate_open();
        let hub = Hub::new();
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let id = hub.add_client(tx).id;
        let control = Arc::new(SinkControl::new(None));
        control.set_device_status(true, Some("test sink".into()));
        let thread = MicThread {
            hub,
            ring: Arc::new(RtRing::new()),
            control,
            dec: std::ptr::null_mut(),
            playout: Playout::new(),
            owner: None,
            owner_mode: None,
            talking: false,
            armed: BTreeSet::new(),
            ptt_idle_since: None,
            since: Instant::now(),
            last_opus: false,
            epoch: Instant::now(),
            next_level: Instant::now(),
            next_listeners: Instant::now(),
            listeners: None,
            listed: 0,
            pcm: vec![0i16; 5760],
            hold_since_ms: 0.0,
            aged_out: 0,
            held_after_silence: false,
            last_packet: None,
            played_out_for: None,
            readers: ReaderSource::Ask(reader),
            reader_since: None,
            device: DeviceClock::default(),
        };
        (thread, id, rx)
    }

    /// 20 ms of 16-bit PCM, loud enough to count as speech.
    fn pcm_packet() -> Bytes {
        Bytes::from(
            (0..960)
                .flat_map(|i| ((((i % 48) as i16) - 24) * 400).to_le_bytes())
                .collect::<Vec<u8>>(),
        )
    }

    fn texts(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Out>) -> Vec<String> {
        let mut out = Vec::new();
        while let Ok(m) = rx.try_recv() {
            if let Out::Text(s) = m {
                out.push(s);
            }
        }
        out
    }

    /// The computer gives its input back on `micPlayedOut`: it comes once, and only after the last
    /// word of the press has left the device ring.
    #[test]
    fn played_out_comes_once_after_the_last_word() {
        let (mut t, id, mut rx) = thread_with_viewer(|| None);
        t.handle(MicMsg::Start {
            client_id: id,
            mode: MicMode::Ptt,
            preroll_ms: 0,
        });
        for _ in 0..25 {
            t.handle(MicMsg::Pcm(id, pcm_packet()));
        }
        t.handle(MicMsg::PttRelease(id));
        let mut frame = [0i16; TICK];
        let mut seen = Vec::new();
        let mut played_out_at = None;
        for step in 0..400 {
            t.pump();
            t.check_played_out();
            for s in texts(&mut rx) {
                if s.contains("micPlayedOut") {
                    played_out_at.get_or_insert(step);
                    assert!(
                        !t.playout.busy() && t.ring.len() == 0,
                        "played out before the last word"
                    );
                }
                seen.push(s);
            }
            // The device takes 5 ms each step.
            t.ring.pop_i16(&mut frame);
        }
        let at = played_out_at.unwrap_or_else(|| panic!("no micPlayedOut: {seen:?}"));
        assert_eq!(
            seen.iter().filter(|s| s.contains("micPlayedOut")).count(),
            1
        );
        // 500 ms of speech takes at least ~90 device steps of 5 ms to play.
        assert!(at >= 90, "played out after {at} steps");
    }

    /// Nobody reads the virtual microphone at the press: nothing plays until an app does, then
    /// everything plays, and the viewer is told both times.
    #[test]
    fn a_press_waits_for_a_reader_then_plays() {
        READER.store(0, Ordering::Relaxed);
        let (mut t, id, mut rx) = thread_with_viewer(test_reader);
        t.handle(MicMsg::Start {
            client_id: id,
            mode: MicMode::Ptt,
            preroll_ms: 0,
        });
        for _ in 0..25 {
            t.handle(MicMsg::Pcm(id, pcm_packet()));
        }
        for _ in 0..40 {
            t.pump();
            assert_eq!(t.ring.len(), 0, "played while nobody reads");
        }
        READER.store(1, Ordering::Relaxed);
        t.pump();
        assert!(t.ring.len() > 0, "did not play once an app reads");
        let seen = texts(&mut rx);
        assert!(
            seen.iter()
                .any(|s| s.contains("\"micHold\"") && s.contains("\"on\":true")),
            "{seen:?}"
        );
        assert!(
            seen.iter()
                .any(|s| s.contains("\"micHold\"") && s.contains("\"reader\":true")),
            "{seen:?}"
        );
        assert_eq!(t.playout.stats.dropped, 0);
    }

    /// Two seconds said while nobody reads the virtual microphone wait for a reader, each word until
    /// the limit counted
    /// from its arrival; when it passes with nobody, they are dropped then, nothing is played late,
    /// and the last word is said to be out at once, so the computer gets its own microphone back.
    #[test]
    fn speech_nobody_heard_by_the_limit_is_dropped_then() {
        let (mut t, id, mut rx) = thread_with_viewer(|| Some(false));
        t.handle(MicMsg::Start {
            client_id: id,
            mode: MicMode::Ptt,
            preroll_ms: 0,
        });
        for _ in 0..100 {
            t.handle(MicMsg::Pcm(id, pcm_packet()));
        }
        assert!(
            t.playout.buffered_ms() >= 1500,
            "the press's words wait for a reader"
        );
        t.handle(MicMsg::PttRelease(id));
        t.pump();
        t.check_played_out();
        assert!(
            t.playout.buffered_ms() >= 1500,
            "lifting the finger does not drop them"
        );
        assert!(!texts(&mut rx).iter().any(|s| s.contains("micPlayedOut")));
        // The hold limit passes with nobody reading.
        later(&mut t, 2600);
        let mut frame = [0i16; TICK];
        let mut played_out = false;
        for _ in 0..20 {
            t.pump();
            assert_eq!(t.ring.len(), 0, "nothing is played late");
            t.check_played_out();
            played_out |= texts(&mut rx).iter().any(|s| s.contains("micPlayedOut"));
            t.ring.pop_i16(&mut frame);
        }
        assert!(!t.playout.busy(), "nothing nobody heard is left to play");
        assert!(played_out, "the last word is out at once");
    }

    static READER_SHORT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

    fn short_press_reader() -> Option<bool> {
        Some(READER_SHORT.load(Ordering::Relaxed) == 1)
    }

    /// A short sentence said before Skydive has opened the virtual microphone (it takes ~2.2 s)
    /// waits for it after the finger is lifted and is played in full
    /// once it reads; the last word is out only after that.
    #[test]
    fn a_short_sentence_waits_after_the_release_for_a_reader() {
        READER_SHORT.store(0, Ordering::Relaxed);
        let (mut t, id, mut rx) = thread_with_viewer(short_press_reader);
        t.handle(MicMsg::Start {
            client_id: id,
            mode: MicMode::Ptt,
            preroll_ms: 0,
        });
        for _ in 0..25 {
            t.handle(MicMsg::Pcm(id, pcm_packet()));
        }
        t.handle(MicMsg::PttRelease(id));
        let mut frame = [0i16; TICK];
        for _ in 0..40 {
            t.pump();
            t.check_played_out();
            assert_eq!(t.ring.len(), 0, "nothing is played while nobody reads");
            t.ring.pop_i16(&mut frame);
        }
        assert!(
            t.playout.buffered_ms() >= 450,
            "the whole 500 ms sentence still waits: {} ms",
            t.playout.buffered_ms()
        );
        assert!(!texts(&mut rx).iter().any(|s| s.contains("micPlayedOut")));
        // Skydive opens Ghostex Microphone within the limit.
        READER_SHORT.store(1, Ordering::Relaxed);
        let mut played_out_at = None;
        for step in 0..400 {
            t.pump();
            t.check_played_out();
            if texts(&mut rx).iter().any(|s| s.contains("micPlayedOut")) {
                played_out_at.get_or_insert(step);
                assert!(
                    !t.playout.busy() && t.ring.len() == 0,
                    "out before the last word"
                );
            }
            t.ring.pop_i16(&mut frame);
        }
        assert!(
            played_out_at.is_some_and(|at| at >= 60),
            "played, then out: {played_out_at:?}"
        );
        assert_eq!(t.playout.stats.dropped, 0, "every word is played");
    }

    static READER_SILENCE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(1);

    fn silence_reader() -> Option<bool> {
        Some(READER_SILENCE.load(Ordering::Relaxed) == 1)
    }

    /// After 3 s without a word gxserver gave the input back, and the next word switches it again,
    /// so an app that follows the input needs its two seconds once
    /// more: the words wait for it again, from that word.
    #[test]
    fn words_after_a_silent_link_wait_for_the_reader_again() {
        READER_SILENCE.store(1, Ordering::Relaxed);
        let (mut t, id, mut rx) = thread_with_viewer(silence_reader);
        t.handle(MicMsg::Start {
            client_id: id,
            mode: MicMode::Live,
            preroll_ms: 0,
        });
        t.handle(MicMsg::Pcm(id, pcm_packet()));
        assert!(!t.playout.held(), "an app reads: nothing waits");
        // Three silent seconds: the input went back and the app let the virtual microphone go.
        t.last_packet = Some(Instant::now() - LINK_SILENCE);
        READER_SILENCE.store(0, Ordering::Relaxed);
        let _ = texts(&mut rx);
        t.handle(MicMsg::Pcm(id, pcm_packet()));
        assert!(t.playout.held(), "the words wait for the app again");
        assert!(texts(&mut rx)
            .iter()
            .any(|s| s.contains("\"micHold\"") && s.contains("\"on\":true")));
        // A short gap is no silent link.
        READER_SILENCE.store(1, Ordering::Relaxed);
        t.pump();
        t.handle(MicMsg::Pcm(id, pcm_packet()));
        READER_SILENCE.store(0, Ordering::Relaxed);
        t.handle(MicMsg::Pcm(id, pcm_packet()));
        assert!(!t.playout.held(), "no new wait without a silent link");
    }

    /// 20 ms of 16-bit PCM at one level, to tell two presses apart at the device.
    fn level_packet(level: i16) -> Bytes {
        Bytes::from(
            (0..960)
                .flat_map(|_| level.to_le_bytes())
                .collect::<Vec<u8>>(),
        )
    }

    /// One short press of 0.5 s at `level`, a packet every 20 ms on the thread's clock, then the
    /// finger is lifted.
    fn short_press(t: &mut MicThread, id: u64, level: i16) {
        let start = t.now_ms() as u64 / 10 * 10;
        t.handle(MicMsg::Start {
            client_id: id,
            mode: MicMode::Ptt,
            preroll_ms: 0,
        });
        for word in 1..=25 {
            t.handle(MicMsg::Pcm(id, level_packet(level)));
            clock_at(t, start + 20 * word);
            t.pump();
            t.check_played_out();
        }
        t.handle(MicMsg::PttRelease(id));
    }

    /// The thread's clock moves on by `ms` (what it measures waiting words with).
    fn later(t: &mut MicThread, ms: u64) {
        t.epoch -= Duration::from_millis(ms);
    }

    /// Sets the thread's clock, however long this computer took for what came before.
    fn clock_at(t: &mut MicThread, ms: u64) {
        t.epoch = Instant::now() - Duration::from_millis(ms);
    }

    /// Pumps like the thread does for `steps` device ticks of 5 ms, sorting what reaches the
    /// device by its level: (+ samples, − samples, last + index, first − index, micPlayedOut at).
    fn device_hears(
        t: &mut MicThread,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<Out>,
        steps: usize,
    ) -> (usize, usize, usize, usize, Option<usize>) {
        let mut frame = [0i16; TICK];
        let (mut plus, mut minus, mut last_plus, mut first_minus) = (0, 0, 0, usize::MAX);
        let (mut at, mut played_out_at) = (0usize, None);
        for _ in 0..steps {
            t.pump();
            t.check_played_out();
            if texts(rx).iter().any(|s| s.contains("micPlayedOut")) {
                assert!(played_out_at.is_none(), "micPlayedOut came twice");
                assert!(
                    !t.playout.busy() && t.ring.len() == 0,
                    "out before the last word"
                );
                played_out_at = Some(at);
            }
            let n = t.ring.len().min(TICK);
            frame.fill(0);
            t.ring.pop_i16(&mut frame);
            for &s in &frame[..n] {
                if s > 1000 {
                    plus += 1;
                    last_plus = at;
                } else if s < -1000 {
                    minus += 1;
                    first_minus = first_minus.min(at);
                }
                at += 1;
            }
        }
        (plus, minus, last_plus, first_minus, played_out_at)
    }

    static READER_TWO: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

    fn two_presses_reader() -> Option<bool> {
        Some(READER_TWO.load(Ordering::Relaxed) == 1)
    }

    /// "Send" (0.5 s), the finger lifted, a second short press 1 s later, and Skydive opening
    /// Ghostex Microphone 2.2 s after the first word: both presses arrive, once, in order,
    /// and the input goes back after the last word.
    #[test]
    fn two_short_presses_reach_a_reader_that_comes_in_time() {
        READER_TWO.store(0, Ordering::Relaxed);
        let (mut t, id, mut rx) = thread_with_viewer(two_presses_reader);
        short_press(&mut t, id, 8000);
        later(&mut t, 1000);
        short_press(&mut t, id, -8000);
        later(&mut t, 200);
        let (plus, minus, ..) = device_hears(&mut t, &mut rx, 10);
        assert_eq!(
            (plus, minus),
            (0, 0),
            "nothing is played while nobody reads"
        );
        let waiting = t.playout.buffered_ms();
        assert!(waiting >= 990, "both presses wait at 2.2 s: {waiting} ms");
        READER_TWO.store(1, Ordering::Relaxed);
        let (plus, minus, last_plus, first_minus, played_out_at) =
            device_hears(&mut t, &mut rx, 600);
        let press = 25 * 960;
        assert!(
            plus > press * 3 / 4 && plus <= press,
            "the first press arrives once: {plus}"
        );
        assert!(
            minus > press * 3 / 4 && minus <= press,
            "the second press arrives once: {minus}"
        );
        assert!(last_plus < first_minus, "in the order they were said");
        assert!(
            played_out_at.is_some(),
            "the input goes back after the last word"
        );
        assert_eq!(t.playout.stats.dropped, 0);
    }

    /// The same with nobody reading: nothing is played, the words go one by one as each has waited
    /// 2.5 s since it arrived, and the last word's limit gives the input back (`micPlayedOut`).
    #[test]
    fn two_short_presses_nobody_reads_go_back_at_the_last_words_limit() {
        let (mut t, id, mut rx) = thread_with_viewer(|| Some(false));
        // The first press's words arrive from 0 to 480 ms, the second's from 1500 to 1980 ms.
        clock_at(&mut t, 0);
        short_press(&mut t, id, 8000);
        clock_at(&mut t, 1500);
        short_press(&mut t, id, -8000);
        // Moves the clock to `at_ms` after the first word and lets the thread run there; says
        // whether the input went back.
        fn at(
            t: &mut MicThread,
            rx: &mut tokio::sync::mpsc::UnboundedReceiver<Out>,
            at_ms: u64,
        ) -> bool {
            clock_at(t, at_ms);
            let (plus, minus, _, _, played_out_at) = device_hears(t, rx, 10);
            assert_eq!((plus, minus), (0, 0), "nothing is ever played");
            played_out_at.is_some()
        }
        assert!(!at(&mut t, &mut rx, 2610));
        let waiting = t.playout.buffered_ms();
        assert!(
            (600..=950).contains(&waiting),
            "the first press's oldest words went, its later ones and the second press wait: {waiting} ms"
        );
        assert!(!at(&mut t, &mut rx, 3200));
        let waiting = t.playout.buffered_ms();
        assert!(
            (480..=520).contains(&waiting),
            "only the second press waits: {waiting} ms"
        );
        assert!(!at(&mut t, &mut rx, 4470), "the last word still waits");
        assert!(
            at(&mut t, &mut rx, 4490),
            "the input goes back at the last word's limit"
        );
        assert!(!t.playout.busy());
    }

    static READER_STALL: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(1);

    fn stall_reader() -> Option<bool> {
        Some(READER_STALL.load(Ordering::Relaxed) == 1)
    }

    /// The link stalled both ways, the page stopped the press itself, gxserver gave the input back
    /// and the app let Ghostex Microphone go. The link
    /// returns: the stuck frames come, then the page's stop (`mi,0`). The app opens Ghostex
    /// Microphone again soon after: it hears none of the stopped press, and the input goes back at
    /// the stop.
    #[test]
    fn words_stuck_in_a_stalled_link_are_dropped_at_the_pages_stop() {
        READER_STALL.store(1, Ordering::Relaxed);
        let (mut t, id, mut rx) = thread_with_viewer(stall_reader);
        t.handle(MicMsg::Start {
            client_id: id,
            mode: MicMode::Ptt,
            preroll_ms: 0,
        });
        for _ in 0..10 {
            t.handle(MicMsg::Pcm(id, level_packet(8000)));
        }
        let (before, ..) = device_hears(&mut t, &mut rx, 200);
        assert!(before > 0, "heard before the stall");
        t.last_packet = Some(Instant::now() - LINK_SILENCE);
        READER_STALL.store(0, Ordering::Relaxed);
        for _ in 0..50 {
            t.handle(MicMsg::Pcm(id, level_packet(-8000)));
        }
        t.handle(MicMsg::Stop(id));
        let (_, stuck, _, _, played_out_at) = device_hears(&mut t, &mut rx, 10);
        assert!(
            played_out_at.is_some(),
            "the input goes back at the page's stop"
        );
        assert_eq!(stuck, 0);
        READER_STALL.store(1, Ordering::Relaxed);
        let (_, late, ..) = device_hears(&mut t, &mut rx, 600);
        assert_eq!(
            late, 0,
            "words of a press the page ended were played {late} samples late"
        );
    }

    static READER_LIFT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(1);

    fn lift_reader() -> Option<bool> {
        Some(READER_LIFT.load(Ordering::Relaxed) == 1)
    }

    /// The same stall ended by a lifted finger (`mi,0,ptt`): the words wait for the app, and it
    /// hears them once it opens Ghostex Microphone again in time.
    #[test]
    fn words_after_a_silent_link_a_lifted_finger_ended_still_reach_the_app() {
        READER_LIFT.store(1, Ordering::Relaxed);
        let (mut t, id, mut rx) = thread_with_viewer(lift_reader);
        t.handle(MicMsg::Start {
            client_id: id,
            mode: MicMode::Ptt,
            preroll_ms: 0,
        });
        t.handle(MicMsg::Pcm(id, level_packet(8000)));
        let _ = device_hears(&mut t, &mut rx, 50);
        t.last_packet = Some(Instant::now() - LINK_SILENCE);
        READER_LIFT.store(0, Ordering::Relaxed);
        for _ in 0..50 {
            t.handle(MicMsg::Pcm(id, level_packet(-8000)));
        }
        t.handle(MicMsg::PttRelease(id));
        READER_LIFT.store(1, Ordering::Relaxed);
        let (_, heard, _, _, played_out_at) = device_hears(&mut t, &mut rx, 600);
        assert!(
            heard > 50 * 960 * 3 / 4,
            "the lifted finger's words are heard: {heard}"
        );
        assert!(played_out_at.is_some(), "then the input goes back");
    }

    /// A viewer that is gone (its socket closed) leaves nothing to wait for or to play.
    #[test]
    fn a_gone_viewer_drops_everything_at_once() {
        let (mut t, id, _rx) = thread_with_viewer(|| Some(false));
        t.handle(MicMsg::Start {
            client_id: id,
            mode: MicMode::Ptt,
            preroll_ms: 0,
        });
        for _ in 0..25 {
            t.handle(MicMsg::Pcm(id, pcm_packet()));
        }
        t.handle(MicMsg::Gone(id));
        assert!(!t.playout.held(), "no hold is left");
        assert!(!t.playout.busy(), "nothing is left to play");
        assert_eq!(t.played_out_for, None, "nobody is left to tell");
    }

    /// A stop ends the talking, not the panel: a viewer whose panel is still open stays armed (the
    /// computer goes on telling it who hears it); its socket closing disarms it.
    #[test]
    fn a_stop_keeps_the_panel_armed_and_a_closed_socket_does_not() {
        let (mut t, id, _rx) = thread_with_viewer(|| None);
        t.handle(MicMsg::Arm(id, true));
        t.handle(MicMsg::Start {
            client_id: id,
            mode: MicMode::Live,
            preroll_ms: 0,
        });
        t.handle(MicMsg::Stop(id));
        assert!(t.armed.contains(&id), "the panel is still open");
        assert_eq!(t.owner, None);
        t.handle(MicMsg::Gone(id));
        assert!(!t.armed.contains(&id), "a closed socket has no panel");
    }

    static READER_NEXT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

    fn next_press_reader() -> Option<bool> {
        Some(READER_NEXT.load(Ordering::Relaxed) == 1)
    }

    /// A sentence nobody heard within its limit is not played ahead of the next press when Skydive
    /// opens during it;
    /// that press waits for its own reader.
    #[test]
    fn the_next_press_starts_clean_with_its_own_hold() {
        READER_NEXT.store(0, Ordering::Relaxed);
        let (mut t, id, mut rx) = thread_with_viewer(next_press_reader);
        t.handle(MicMsg::Start {
            client_id: id,
            mode: MicMode::Ptt,
            preroll_ms: 0,
        });
        for _ in 0..75 {
            t.handle(MicMsg::Pcm(id, pcm_packet()));
        }
        t.handle(MicMsg::PttRelease(id));
        // The next press comes after the sentence's limit; the device took silence all along.
        later(&mut t, 2600);
        t.ring.pop_i16(&mut [0i16; TICK]);
        t.pump();
        t.check_played_out();
        let _ = texts(&mut rx);
        t.handle(MicMsg::Start {
            client_id: id,
            mode: MicMode::Ptt,
            preroll_ms: 0,
        });
        assert!(
            texts(&mut rx)
                .iter()
                .any(|s| s.contains("\"micHold\"") && s.contains("\"on\":true")),
            "the second press is held for its own reader"
        );
        for _ in 0..25 {
            t.handle(MicMsg::Pcm(id, pcm_packet()));
        }
        let waiting = t.playout.buffered_ms();
        assert!(
            (400..=650).contains(&waiting),
            "only the second press's 500 ms wait, not the first's 1.5 s too: {waiting} ms"
        );
        READER_NEXT.store(1, Ordering::Relaxed);
        t.pump();
        assert!(t.ring.len() > 0, "it plays once an app reads");
    }

    /// The level of a press's `k`-th 20 ms word, so every word can be told apart at an app.
    fn word_level(k: usize) -> i16 {
        1000 + 100 * k as i16
    }

    /// The words an app heard, in the order it heard them, with how many samples of each: every
    /// run of one word's level at least 50 samples long (a word played twice shows up twice).
    fn words_heard(samples: &[i16]) -> Vec<(usize, usize)> {
        let mut words = Vec::new();
        let mut run = (0i16, 0usize);
        let close = |run: (i16, usize), words: &mut Vec<(usize, usize)>| {
            if run.1 >= 50 && run.0 >= 1000 && (run.0 - 1000) % 100 == 0 {
                words.push((((run.0 - 1000) / 100) as usize, run.1));
            }
        };
        for &s in samples {
            if s == run.0 {
                run.1 += 1;
            } else {
                close(run, &mut words);
                run = (s, 1);
            }
        }
        close(run, &mut words);
        words
    }

    /// The apps that read the virtual microphone around one press, in ms from the press: apps
    /// that open and go again (`passing`: opens at, reads for), and one that opens and stays.
    struct Readers {
        passing: &'static [(u64, u64)],
        staying_from: u64,
        /// The app that stays follows the default input: it stops reading this long after the
        /// computer was told the last word is out, which gives the input back.
        stops_after_played_out: Option<u64>,
    }

    /// What the app that stays heard: each word and how many samples of it.
    struct Heard {
        words: Vec<(usize, usize)>,
        first_word_at: Option<u64>,
        played_out_at: Option<u64>,
    }

    /// One step of the thread's clock and of the device.
    const STEP_MS: u64 = 5;
    /// An app hears what the device took this long before: Ghostex Microphone's own reserve
    /// behind its writer and the app's buffer.
    const APP_LATENCY_MS: u64 = 40;

    /// A press of `press_ms` (a word every 20 ms, each arriving at its end, the finger lifted after
    /// the last), with `readers` opening and closing on `flag` (read by `reader`), the thread's
    /// clock and the device moving 5 ms a step for six seconds.
    fn press_with_readers(
        reader: fn() -> Option<bool>,
        flag: &'static std::sync::atomic::AtomicU8,
        press_ms: u64,
        readers: &Readers,
    ) -> Heard {
        flag.store(0, Ordering::Relaxed);
        let (mut t, id, mut rx) = thread_with_viewer(reader);
        t.handle(MicMsg::Start {
            client_id: id,
            mode: MicMode::Ptt,
            preroll_ms: 0,
        });
        let words = (press_ms / 20) as usize;
        let (mut next, mut staying_until) = (0usize, u64::MAX);
        let mut in_flight: std::collections::VecDeque<(u64, [i16; TICK], usize)> =
            std::collections::VecDeque::new();
        let (mut heard, mut first_word_at, mut played_out_at) = (Vec::new(), None, None);
        for step in 0..(press_ms + 6000) / STEP_MS {
            let now = step * STEP_MS;
            clock_at(&mut t, now);
            while next < words && 20 * (next as u64 + 1) <= now {
                t.handle(MicMsg::Pcm(id, level_packet(word_level(next))));
                next += 1;
            }
            if now == press_ms {
                t.handle(MicMsg::PttRelease(id));
            }
            let staying = now >= readers.staying_from && now < staying_until;
            let passing = readers
                .passing
                .iter()
                .any(|&(open, reads)| now >= open && now < open + reads);
            flag.store(u8::from(staying || passing), Ordering::Relaxed);
            t.pump();
            t.check_played_out();
            if texts(&mut rx).iter().any(|s| s.contains("micPlayedOut")) {
                assert!(played_out_at.is_none(), "micPlayedOut came twice");
                played_out_at = Some(now);
                if let Some(after) = readers.stops_after_played_out {
                    staying_until = now + after;
                }
            }
            let n = t.ring.len().min(TICK);
            let mut frame = [0i16; TICK];
            t.ring.pop_i16(&mut frame);
            in_flight.push_back((now, frame, n));
            while let Some(&(taken, frame, n)) = in_flight.front() {
                if taken + APP_LATENCY_MS > now {
                    break;
                }
                in_flight.pop_front();
                if staying {
                    if first_word_at.is_none() && frame[..n].iter().any(|&s| s >= 1000) {
                        first_word_at = Some(now);
                    }
                    heard.extend_from_slice(&frame[..n]);
                }
            }
            later(&mut t, STEP_MS);
        }
        Heard {
            words: words_heard(&heard),
            first_word_at,
            played_out_at,
        }
    }

    /// Every word of the press once, in order and in full (a word played slightly faster or the
    /// last one's fade-out loses at most a quarter of it), the first one at once when the app that
    /// stays opens (no wait for proof), and the input given back afterwards.
    fn assert_heard_once(heard: &Heard, press_ms: u64, readers: &Readers) {
        let all: Vec<usize> = (0..(press_ms / 20) as usize).collect();
        let words: Vec<usize> = heard.words.iter().map(|&(word, _)| word).collect();
        assert_eq!(
            words, all,
            "press of {press_ms} ms: the app that stays heard these words (word, samples): {:?}",
            heard.words
        );
        assert!(
            heard.words.iter().all(|&(_, samples)| samples >= 600),
            "press of {press_ms} ms: a word was cut (word, samples): {:?}",
            heard.words
        );
        let opened = readers.staying_from;
        assert!(
            heard
                .first_word_at
                .is_some_and(|at| at <= opened + APP_LATENCY_MS + 2 * STEP_MS),
            "press of {press_ms} ms: the first word reached the app that stays at {:?} ms, it opened at {opened} ms",
            heard.first_word_at
        );
        assert!(
            heard.played_out_at.is_some(),
            "press of {press_ms} ms: the input goes back"
        );
    }

    static READER_PASSING: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

    fn passing_reader() -> Option<bool> {
        Some(READER_PASSING.load(Ordering::Relaxed) == 1)
    }

    /// In a real trial a dictation app opened Ghostex Microphone for ~15 ms right after the default
    /// input changed (getting its engine ready; ~130 ms at other times), the hold ended for it and
    /// the short sentence was played to nobody, while Skydive opens at ~2.2 s. A reader that comes
    /// and goes costs nothing: the app that stays hears every word once.
    #[test]
    fn a_passing_reader_costs_the_words_nothing() {
        for passing in [&[(250, 15)][..], &[(200, 130)][..]] {
            let readers = Readers {
                passing,
                staying_from: 2200,
                stops_after_played_out: None,
            };
            for press_ms in [500, 1000, 2000] {
                let heard = press_with_readers(passing_reader, &READER_PASSING, press_ms, &readers);
                assert_heard_once(&heard, press_ms, &readers);
            }
        }
    }

    static READER_STAYING: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

    fn staying_reader() -> Option<bool> {
        Some(READER_STAYING.load(Ordering::Relaxed) == 1)
    }

    /// The same presses with only the app that stays.
    #[test]
    fn a_reader_that_stays_alone_hears_every_word_once() {
        let readers = Readers {
            passing: &[],
            staying_from: 2200,
            stops_after_played_out: None,
        };
        for press_ms in [500, 1000, 2000] {
            let heard = press_with_readers(staying_reader, &READER_STAYING, press_ms, &readers);
            assert_heard_once(&heard, press_ms, &readers);
        }
    }

    static READER_TWO_PASSING: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

    fn two_passing_reader() -> Option<bool> {
        Some(READER_TWO_PASSING.load(Ordering::Relaxed) == 1)
    }

    /// Two apps come and go, one during the press and one after it for the shortest; the app that
    /// stays still hears every word once.
    #[test]
    fn two_passing_readers_cost_the_words_nothing() {
        for passing in [&[(250, 15), (800, 15)][..], &[(200, 130), (800, 130)][..]] {
            let readers = Readers {
                passing,
                staying_from: 2200,
                stops_after_played_out: None,
            };
            for press_ms in [500, 1000, 2000] {
                let heard =
                    press_with_readers(two_passing_reader, &READER_TWO_PASSING, press_ms, &readers);
                assert_heard_once(&heard, press_ms, &readers);
            }
        }
    }

    static READER_FOLLOWS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

    fn follows_reader() -> Option<bool> {
        Some(READER_FOLLOWS.load(Ordering::Relaxed) == 1)
    }

    /// Who ends first at a release: an app that stays and follows the default input stops reading
    /// 20 ms after the computer is told the last word is out (the input goes back 13 to 33 ms
    /// after it). It has heard every word by then.
    #[test]
    fn the_app_that_stays_has_every_word_before_the_input_goes_back() {
        let readers = Readers {
            passing: &[],
            staying_from: 2200,
            stops_after_played_out: Some(20),
        };
        for press_ms in [500, 1000, 2000] {
            let heard = press_with_readers(follows_reader, &READER_FOLLOWS, press_ms, &readers);
            assert_heard_once(&heard, press_ms, &readers);
        }
    }

    static READER_RIGHT_AFTER: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

    fn right_after_reader() -> Option<bool> {
        Some(READER_RIGHT_AFTER.load(Ordering::Relaxed) == 1)
    }

    /// The app that stays opens 45 ms after a passing one went, when what was queued for
    /// the device then would still reach it: it hears no word twice. (Ghostex Microphone gives an
    /// app that opens the last ~40 ms it was written, so one opening sooner than that can still
    /// hear the very end of what the passing one was played.)
    #[test]
    fn an_app_opening_soon_after_a_passing_one_hears_no_word_twice() {
        for (passing, staying_from) in [(&[(250, 15)][..], 310), (&[(200, 130)][..], 375)] {
            let readers = Readers {
                passing,
                staying_from,
                stops_after_played_out: None,
            };
            for press_ms in [500, 1000, 2000] {
                let heard =
                    press_with_readers(right_after_reader, &READER_RIGHT_AFTER, press_ms, &readers);
                assert_heard_once(&heard, press_ms, &readers);
            }
        }
    }

    /// A microphone thread with one viewer that learns who reads from a [`ReaderWatch`] the test
    /// sets, as the thread that asks Core Audio would.
    fn thread_with_watch() -> (
        MicThread,
        u64,
        tokio::sync::mpsc::UnboundedReceiver<Out>,
        Arc<ReaderWatch>,
    ) {
        let (mut t, id, rx) = thread_with_viewer(|| None);
        let watch = Arc::new(ReaderWatch::default());
        t.readers = ReaderSource::Watched(watch.clone());
        (t, id, rx, watch)
    }

    /// A computer without Ghostex Microphone (another loopback device as the sink) cannot say who
    /// reads: while that device takes sound the words play at once, as they do where nobody can be
    /// asked at all, both when that is the first answer of a press made while the device was idle
    /// and when it comes in the middle of a hold.
    #[test]
    fn a_computer_that_cannot_tell_who_reads_plays_at_once() {
        let (mut t, id, mut rx, watch) = thread_with_watch();
        t.handle(MicMsg::Start {
            client_id: id,
            mode: MicMode::Ptt,
            preroll_ms: 0,
        });
        watch.store(None, t.ring.handed());
        for _ in 0..10 {
            t.handle(MicMsg::Pcm(id, pcm_packet()));
        }
        let (plus, minus, ..) = device_hears(&mut t, &mut rx, 20);
        assert!(
            plus + minus > 0,
            "the first answer cannot tell: the words play"
        );

        let (mut t, id, mut rx, watch) = thread_with_watch();
        watch.store(Some(false), t.ring.handed());
        t.handle(MicMsg::Start {
            client_id: id,
            mode: MicMode::Ptt,
            preroll_ms: 0,
        });
        for _ in 0..10 {
            t.handle(MicMsg::Pcm(id, pcm_packet()));
        }
        let (plus, minus, ..) = device_hears(&mut t, &mut rx, 10);
        assert_eq!(plus + minus, 0, "nobody reads: the words wait");
        watch.store(None, t.ring.handed());
        let (plus, minus, ..) = device_hears(&mut t, &mut rx, 20);
        assert!(
            plus + minus > 0,
            "nobody can be asked any more: the words play"
        );
    }

    /// What became of a press: when an app heard each word (more than once when it was played
    /// again), and when the input went back.
    struct Talk {
        heard: Vec<Vec<u64>>,
        input_back_at: Option<u64>,
    }

    impl Talk {
        /// Words no app heard although one read before their limit, at `reads_at`.
        fn lost(&self, reads_at: u64) -> usize {
            let in_time = |word: usize| {
                20 * (word as u64 + 1) + HOLD_LIMIT.as_millis() as u64 > reads_at + APP_LATENCY_MS
            };
            let never = |&(word, at): &(usize, &Vec<u64>)| at.is_empty() && in_time(word);
            self.heard.iter().enumerate().filter(never).count()
        }

        /// The longest a word was heard after it arrived, in ms.
        fn latest(&self) -> u64 {
            let late =
                |(word, at): (usize, &Vec<u64>)| at.last().map(|at| at - 20 * (word as u64 + 1));
            self.heard
                .iter()
                .enumerate()
                .filter_map(late)
                .max()
                .unwrap_or(0)
        }
    }

    /// A press of `press_ms`, a word every 20 ms, while the device takes nothing during `gone`
    /// (Core Audio restarting). `says` is who reads as the computer answers it at that time
    /// (`None` while the answer hangs: the last one stays), `reads` whether an app does.
    fn talk(
        press_ms: u64,
        gone: std::ops::Range<u64>,
        says: impl Fn(u64) -> Option<Option<bool>>,
        reads: impl Fn(u64) -> bool,
    ) -> Talk {
        let (mut t, id, mut rx, watch) = thread_with_watch();
        t.handle(MicMsg::Start {
            client_id: id,
            mode: MicMode::Ptt,
            preroll_ms: 0,
        });
        let mut heard = vec![Vec::new(); (press_ms / 20) as usize];
        let (mut next, mut input_back_at) = (0usize, None);
        let mut in_flight = std::collections::VecDeque::new();
        // The level an app hears now, for how many samples and since when.
        let mut run = (0i16, 0usize, 0u64);
        for now in (0..press_ms + 6000).step_by(STEP_MS as usize) {
            clock_at(&mut t, now);
            while next < heard.len() && 20 * (next as u64 + 1) <= now {
                t.handle(MicMsg::Pcm(id, level_packet(word_level(next))));
                next += 1;
            }
            if now == press_ms {
                t.handle(MicMsg::PttRelease(id));
            }
            if let Some(answer) = says(now) {
                watch.store(answer, t.ring.handed());
            }
            t.pump();
            t.check_played_out();
            if texts(&mut rx).iter().any(|s| s.contains("micPlayedOut")) {
                assert!(input_back_at.is_none(), "micPlayedOut came twice");
                input_back_at = Some(now);
            }
            if !gone.contains(&now) {
                let n = t.ring.len().min(TICK);
                let mut frame = [0i16; TICK];
                t.ring.pop_i16(&mut frame);
                in_flight.push_back((now + APP_LATENCY_MS, frame, n));
            }
            while in_flight.front().is_some_and(|&(at, ..)| at <= now) {
                let (_, frame, n) = in_flight.pop_front().unwrap();
                let hears = if reads(now) { n } else { 0 };
                for &s in &frame[..hears] {
                    if s == run.0 {
                        run.1 += 1;
                        continue;
                    }
                    if run.1 >= 50 && run.0 >= 1000 && (run.0 - 1000) % 100 == 0 {
                        heard[((run.0 - 1000) / 100) as usize].push(run.2);
                    }
                    run = (s, 1, now);
                }
            }
            if input_back_at.is_some_and(|at| now >= at + 500) {
                break;
            }
        }
        if run.1 >= 50 && run.0 >= 1000 && (run.0 - 1000) % 100 == 0 {
            heard[((run.0 - 1000) / 100) as usize].push(run.2);
        }
        Talk {
            heard,
            input_back_at,
        }
    }

    /// Core Audio goes away while somebody talks (it restarts): the device takes nothing, and who
    /// reads is unknown or the question hangs, so the last answer stays. The words wait, each until
    /// its own limit, and none is cut or played late; the input comes back even when Core Audio
    /// never does. Where nobody can ever be asked (another loopback device), they play at once.
    #[test]
    fn words_wait_while_the_device_takes_nothing() {
        let mut wrong = Vec::new();
        let mut expect = |right: bool, what: String| {
            if !right {
                wrong.push(what);
            }
        };

        // Nobody reads yet, Core Audio is away for a second, and an app opens at 2.2 s.
        let it = talk(
            1500,
            800..1800,
            |t| {
                Some(match t {
                    800..1800 => None,
                    2200.. => Some(true),
                    _ => Some(false),
                })
            },
            |t| t >= 2200,
        );
        expect(
            it.heard.iter().all(|at| at.len() == 1) && it.input_back_at.is_some(),
            format!(
                "nobody reads yet, 1 s away: {} of {} words lost, input back at {:?}",
                it.lost(2200),
                it.heard.len(),
                it.input_back_at
            ),
        );

        // An app hears the talk (at once, or only after words waited for it, which it still catches
        // up with) when Core Audio goes away for a second, at any moment; it reads again 0.3 s after
        // Core Audio is back.
        for (opens, hangs) in [200, 1100, 2200]
            .map(|at| [(at, false), (at, true)])
            .concat()
        {
            let mut lost = Vec::new();
            for from in (opens + 100..4000).step_by(400) {
                let (back, again) = (from + 1000, from + 1300);
                let reads = |t: u64| (opens..from).contains(&t) || t >= again;
                let says = |t: u64| match (from..back + 50).contains(&t) {
                    true if hangs => None,
                    true => Some(None),
                    false => Some(Some(reads(t))),
                };
                let it = talk(5000, from..back, says, reads);
                if it.lost(again) > 0 || it.input_back_at.is_none() {
                    lost.push((from, it.lost(again)));
                }
            }
            expect(
                lost.is_empty(),
                format!(
                    "an app reads since {opens} ms, 1 s away, {}: (away from, words lost) {lost:?}",
                    if hangs {
                        "the answer hangs"
                    } else {
                        "the computer cannot tell"
                    }
                ),
            );
        }

        // Away for 3.5 s, and the first answer after it is an app that reads.
        for press_ms in [1500, 5500] {
            let it = talk(
                press_ms,
                800..4300,
                |t| {
                    Some(match t {
                        0..800 => Some(false),
                        800..4300 => None,
                        _ => Some(true),
                    })
                },
                |t| t >= 4300,
            );
            expect(
                it.latest() <= 2600 && it.lost(4400) == 0,
                format!(
                    "a press of {press_ms} ms, 3.5 s away: a word heard {} ms late, {} lost",
                    it.latest(),
                    it.lost(4400)
                ),
            );
        }

        // Core Audio never comes back, whatever the last answer was.
        let last: [fn(u64) -> Option<Option<bool>>; 3] = [
            |t| Some((t < 800).then_some(false)),
            |t| Some((t < 800).then_some(true)),
            |t| (t < 800).then_some(Some(true)),
        ];
        for (n, says) in last.into_iter().enumerate() {
            let it = talk(1500, 800..u64::MAX, says, |t| t < 800);
            expect(
                it.input_back_at.is_some_and(|at| at <= 1500 + 2500 + 50),
                format!(
                    "Core Audio never back ({n}): the input goes back at {:?}",
                    it.input_back_at
                ),
            );
        }

        // Another loopback device: nobody can ever be asked and it takes sound all along.
        let it = talk(1000, 0..0, |_| Some(None), |_| true);
        expect(
            it.heard.iter().all(|at| at.len() == 1) && it.latest() <= 150,
            format!(
                "another loopback device: {} words lost, one heard {} ms late",
                it.lost(0),
                it.latest()
            ),
        );
        // The same when Core Audio is away for a second: at most the 40 ms are lost that the device
        // had taken and no app heard yet.
        let it = talk(
            1500,
            800..1800,
            |_| Some(None),
            |t| !(800..1800).contains(&t),
        );
        expect(
            it.lost(1800) <= 2 && it.input_back_at.is_some(),
            format!(
                "another loopback device, 1 s away: {} words lost, input back at {:?}",
                it.lost(1800),
                it.input_back_at
            ),
        );

        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    /// Core Audio sometimes takes ~100 ms to answer: the answer counts from when it was asked, so
    /// its own wait is never counted as time an app read.
    #[test]
    fn a_slow_answer_does_not_count_its_wait_as_reading_time() {
        let ring = RtRing::new();
        let watch = ReaderWatch::default();
        let asked_at = ring.handed();
        ask_once(&watch, &ring, || {
            // The device takes 100 ms while the answer is on its way.
            let mut frame = [0i16; 4800];
            ring.pop_i16(&mut frame);
            Some(true)
        });
        assert_eq!(
            watch.load().1,
            asked_at,
            "the answer's time is when it was asked"
        );
    }

    /// By hand only: these cases with real readers of the real Ghostex Microphone, opened by its
    /// UID (never the default input, which nothing here changes) using an external reader tool
    /// (`VOICE_PROOF_READER`; recordings in `VOICE_PROOF_OUT`).
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "writes into the real Ghostex Microphone and reads it; run by hand"]
    fn live_passing_readers_on_ghostex_microphone() {
        use crate::mac::mic::GHOSTEX_MIC_UID;
        let reader = std::env::var("VOICE_PROOF_READER").expect("VOICE_PROOF_READER");
        let out =
            std::path::PathBuf::from(std::env::var("VOICE_PROOF_OUT").expect("VOICE_PROOF_OUT"));
        let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
            .try_init();
        let epoch_ms = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs_f64()
                * 1000.0
        };
        let sleep_until = |at: f64| {
            let wait = at - epoch_ms();
            if wait > 0.0 {
                std::thread::sleep(Duration::from_secs_f64(wait / 1000.0));
            }
        };
        assert_eq!(
            reader_present(),
            Some(false),
            "something already reads Ghostex Microphone"
        );
        set_allowed(true);
        let hub = Hub::new();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let id = hub.add_client(tx).id;
        let mic = spawn(None, hub);
        // The viewer's Voice panel is open the whole time, as when the user talks: the computer
        // lists the apps that record from the virtual microphone once a second meanwhile.
        mic.send(MicMsg::Arm(id, true)).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        const STAYING_FROM: u64 = 2200;
        // A passing app reads for 15 ms (a dictation app getting its engine ready) or 130 ms.
        let cases: [(&str, &[(u64, u64)], Option<u64>); 6] = [
            ("passing-15ms", &[(250, 15)], None),
            ("passing", &[(200, 130)], None),
            ("staying", &[], None),
            ("two-passing-15ms", &[(250, 15), (800, 15)], None),
            ("two-passing", &[(200, 130), (800, 130)], None),
            ("follows-input", &[], Some(20)),
        ];
        let mut summary = Vec::new();
        let mut listed = 0usize;
        for (name, passing, stops_after) in cases {
            for press_ms in [1000u64, 2000] {
                let tag = format!("{name}-{press_ms}");
                let t0 = epoch_ms() + 500.0;
                let stop_file = out.join(format!("{tag}.stop"));
                let staying_out = out.join(format!("{tag}-staying.f32"));
                let open_reader = |at: f64, seconds: f64, path: &std::path::Path, stop: bool| {
                    let mut cmd = std::process::Command::new(&reader);
                    cmd.args(["--uid", GHOSTEX_MIC_UID, "--open-at"])
                        .arg(format!("{at:.0}"))
                        .arg("--seconds")
                        .arg(format!("{seconds:.3}"))
                        .arg("--out")
                        .arg(path);
                    if stop {
                        cmd.arg("--stop-file").arg(&stop_file);
                    }
                    cmd.stdout(std::process::Stdio::null())
                        .spawn()
                        .expect("reader")
                };
                let mut readers: Vec<_> = passing
                    .iter()
                    .enumerate()
                    .map(|(k, &(open, reads))| {
                        let path = out.join(format!("{tag}-passing{k}.f32"));
                        open_reader(t0 + open as f64, reads as f64 / 1000.0, &path, false)
                    })
                    .collect();
                readers.push(open_reader(
                    t0 + STAYING_FROM as f64,
                    12.0,
                    &staying_out,
                    true,
                ));
                sleep_until(t0);
                mic.send(MicMsg::Start {
                    client_id: id,
                    mode: MicMode::Ptt,
                    preroll_ms: 0,
                })
                .unwrap();
                let words = (press_ms / 20) as usize;
                for k in 0..words {
                    sleep_until(t0 + 20.0 * (k + 1) as f64);
                    mic.send(MicMsg::Pcm(id, level_packet(word_level(k))))
                        .unwrap();
                }
                sleep_until(t0 + press_ms as f64);
                mic.send(MicMsg::PttRelease(id)).unwrap();
                let mut played_out_at = None;
                let mut events = Vec::new();
                while played_out_at.is_none() && epoch_ms() < t0 + press_ms as f64 + 10_000.0 {
                    match rx.try_recv() {
                        Ok(Out::Text(s)) if s.contains("micHold") || s.contains("micPlayedOut") => {
                            let at = epoch_ms() - t0;
                            if s.contains("micPlayedOut") {
                                played_out_at = Some(at);
                            }
                            events.push(format!("{at:.0} ms {s}"));
                        }
                        Ok(Out::Text(s)) if s.contains("micListeners") => listed += 1,
                        Ok(_) => {}
                        Err(_) => std::thread::sleep(Duration::from_millis(1)),
                    }
                }
                // The app that stays follows the default input, which goes back on `micPlayedOut`.
                let after = stops_after.unwrap_or(1000) as f64;
                sleep_until(t0 + played_out_at.unwrap_or(0.0) + after);
                std::fs::write(&stop_file, b"").unwrap();
                for mut r in readers {
                    let _ = r.wait();
                }
                let recording = |path: &std::path::Path| -> (Vec<i16>, serde_json::Value) {
                    let samples = std::fs::read(path)
                        .unwrap_or_default()
                        .chunks_exact(4)
                        .map(|b| {
                            (f32::from_le_bytes([b[0], b[1], b[2], b[3]]) * 32768.0).round() as i16
                        })
                        .collect();
                    let mut meta = path.as_os_str().to_owned();
                    meta.push(".json");
                    let meta = std::fs::read(meta)
                        .ok()
                        .and_then(|m| serde_json::from_slice(&m).ok())
                        .unwrap_or_default();
                    (samples, meta)
                };
                let passing_heard: Vec<usize> = (0..passing.len())
                    .map(|k| {
                        let (samples, _) = recording(&out.join(format!("{tag}-passing{k}.f32")));
                        words_heard(&samples).len()
                    })
                    .collect();
                let (samples, meta) = recording(&staying_out);
                let at = |key: &str| meta[key].as_f64().unwrap_or(0.0);
                let heard = words_heard(&samples);
                let once: Vec<usize> = heard.iter().map(|&(word, _)| word).collect();
                let all: Vec<usize> = (0..words).collect();
                let whole = heard.iter().all(|&(_, n)| n >= 600);
                // From its start call to the first word in its recording (whose first buffer came
                // `firstBufferAt`).
                let first_word = samples
                    .iter()
                    .position(|&s| s >= 1000)
                    .map(|i| (at("firstBufferAt") - at("startCalledAt") + i as f64 / 48.0).round());
                let verdict = if once == all && whole { "PASS" } else { "FAIL" };
                let line = format!(
                    "{verdict} {tag}: the app that stays (opened at {:.0} ms) heard {} of {words} words, each once and whole: {}; its first word {first_word:?} ms after it opened; the passing apps heard {passing_heard:?} words; input back at {:?} ms; heard (word, samples) {heard:?}; to the viewer {events:?}",
                    at("openedAt") - t0,
                    heard.len(),
                    once == all && whole,
                    played_out_at.map(|ms| ms.round())
                );
                eprintln!("{line}");
                summary.push(line);
                std::thread::sleep(Duration::from_millis(1500));
            }
        }
        summary.push(format!(
            "NOTE the open Voice panel was told who records {listed} times"
        ));
        std::fs::write(out.join("summary.txt"), summary.join("\n") + "\n").unwrap();
        mic.send(MicMsg::Stop(id)).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            summary
                .iter()
                .all(|line| line.starts_with("PASS") || line.starts_with("NOTE")),
            "{summary:#?}"
        );
    }

    /// Replaces `queue_prefill_and_steady_drain_have_zero_underruns` (the old queue): nothing is
    /// played until the target is buffered, then steady packets drain without a hole.
    #[test]
    fn playout_prefill_and_steady_drain_have_zero_underruns() {
        let mut playout = Playout::new();
        let ring = RtRing::new();
        playout.start_spurt(0);
        playout.push(0.0, &[1000i16; SUBFRAME]);
        let mut out = [0i16; TICK];
        assert!(matches!(playout.tick(&mut out, &mut |_| false), Tick::Idle));
        for k in 1..40 {
            playout.push(k as f64 * 10.0, &[1000i16; SUBFRAME]);
        }
        let produced = drain(&mut playout, &ring, 20);
        assert_eq!(produced, 20 * TICK);
        assert_eq!(playout.stats.underruns, 0);
        assert_eq!(playout.stats.dropped, 0);
    }

    /// Replaces `queue_caps_latency_and_fades_on_silence` (the old queue cut a backlog above
    /// 100 ms to 40 ms): a backlog is played faster instead of cut, and a release fades out.
    #[test]
    fn playout_shortens_a_backlog_without_cutting_and_fades_on_release() {
        let mut playout = Playout::new();
        let ring = RtRing::new();
        playout.start_spurt(0);
        // 400 ms arrive at once: a burst after a stall, with pauses in it.
        for k in 0..20 {
            let level = if k % 4 == 3 { 0 } else { 2000 };
            playout.push(0.0, &[level; FRAME]);
        }
        drain(&mut playout, &ring, 50);
        let stats = playout.stats;
        assert_eq!(stats.dropped, 0, "{stats:?}");
        assert!(stats.sped_up > 0, "{stats:?}");
        assert_eq!(stats.underruns, 0, "{stats:?}");
        // Every sample so far was played or is part of a shortened pause; the rest still waits.
        let waiting = u64::from(playout.buffered_ms()) * (RATE as u64 / 1000);
        let total = 20 * FRAME as u64;
        assert!(stats.played + stats.sped_up + waiting <= total, "{stats:?}");
        assert!(
            stats.played + stats.sped_up + waiting + 2 * TICK as u64 >= total,
            "{stats:?}"
        );

        let mut playout = Playout::new();
        playout.start_spurt(0);
        for k in 0..10 {
            playout.push(k as f64 * 20.0, &[2000i16; FRAME]);
        }
        playout.end_spurt();
        let mut out = [0i16; TICK];
        let mut last = [0i16; TICK];
        while let Tick::Audio = playout.tick(&mut out, &mut |_| false) {
            last = out;
        }
        // The very end fades to silence instead of stopping on a full-scale sample.
        assert!(last.iter().rev().take(10).all(|&s| s.abs() < 2000));
    }
}

/// By hand only: plays recorded speech through this module into the real Ghostex Microphone,
/// with the packets arriving on a bursty link, while an external recorder reads the microphone the
/// way an app does.
#[cfg(all(test, target_os = "macos"))]
mod live_bench {
    use super::*;

    extern "C" {
        fn opus_encoder_create(
            fs: i32,
            channels: c_int,
            application: c_int,
            error: *mut c_int,
        ) -> *mut c_void;
        fn opus_encode(
            st: *mut c_void,
            pcm: *const i16,
            frame: c_int,
            out: *mut u8,
            max: i32,
        ) -> i32;
        fn opus_encoder_destroy(st: *mut c_void);
    }
    const OPUS_APPLICATION_VOIP: c_int = 2048;

    fn host_seconds() -> f64 {
        let mut tb = libc::mach_timebase_info { numer: 0, denom: 0 };
        // SAFETY: plain system calls.
        unsafe {
            libc::mach_timebase_info(&mut tb);
            libc::mach_absolute_time() as f64 * f64::from(tb.numer) / f64::from(tb.denom) / 1e9
        }
    }

    /// Same links as `jitter::tests` (`VOICE_BENCH_LINK=home` for home Wi-Fi, otherwise the
    /// bursty link of a real trial): 20 ms packets, 15 ms base delay with jitter, stalls after which
    /// everything held back arrives at once, in order.
    fn arrivals(packets: usize, stalls: f64, seed: u64) -> Vec<f64> {
        let home = std::env::var("VOICE_BENCH_LINK").is_ok_and(|v| v == "home");
        let (stalls, stall_min, stall_span, jitter) = if home {
            (0.15, 30.0, 90.0, 16.0)
        } else {
            (stalls, 60.0, 190.0, 6.0)
        };
        let mut state = seed.max(1);
        let mut rand = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut out = Vec::with_capacity(packets);
        let (mut stall_until, mut latest) = (0.0f64, 0.0f64);
        for k in 0..packets {
            let sent = k as f64 * 20.0 + 20.0;
            if rand() < stalls / 50.0 {
                stall_until = stall_until.max(sent + stall_min + stall_span * rand());
            }
            let arrival = (sent + 15.0 + (rand() - 0.5) * jitter).max(stall_until);
            latest = latest.max(arrival);
            out.push(latest);
        }
        out
    }

    #[test]
    #[ignore = "writes into the real Ghostex Microphone; run by hand with VOICE_BENCH_WAV set"]
    fn live_bench_into_ghostex_microphone() {
        let env = |k: &str, d: f64| {
            std::env::var(k)
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(d)
        };
        let wav =
            std::fs::read(std::env::var("VOICE_BENCH_WAV").expect("VOICE_BENCH_WAV")).unwrap();
        let data = wav.windows(4).position(|w| w == b"data").expect("PCM WAV") + 8;
        let source: Vec<i16> = wav[data..]
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect();
        let total = (env("VOICE_BENCH_SECONDS", 65.0) * f64::from(RATE)) as usize;
        let audio: Vec<i16> = source.iter().cycle().take(total).copied().collect();
        let mut err = 0;
        let enc = unsafe { opus_encoder_create(RATE, 1, OPUS_APPLICATION_VOIP, &mut err) };
        assert!(!enc.is_null());
        let packets: Vec<Bytes> = audio
            .chunks_exact(FRAME)
            .map(|frame| {
                let mut out = vec![0u8; 1500];
                let n = unsafe {
                    opus_encode(enc, frame.as_ptr(), FRAME as c_int, out.as_mut_ptr(), 1500)
                };
                out.truncate(n.max(0) as usize);
                Bytes::from(out)
            })
            .collect();
        unsafe { opus_encoder_destroy(enc) };
        let schedule = arrivals(
            packets.len(),
            env("VOICE_BENCH_STALLS", 1.2),
            env("VOICE_BENCH_SEED", 3.0) as u64,
        );
        set_allowed(true);
        let tx = spawn(None, Hub::new());
        std::thread::sleep(Duration::from_millis(500));
        let first_voice = audio
            .iter()
            .position(|s| s.unsigned_abs() > 103)
            .unwrap_or(0);
        let start = Instant::now();
        let start_host = host_seconds();
        tx.send(MicMsg::Start {
            client_id: 1,
            mode: MicMode::Live,
            preroll_ms: 0,
        })
        .unwrap();
        for (packet, at) in packets.into_iter().zip(schedule) {
            let due = start + Duration::from_secs_f64(at / 1000.0);
            if let Some(wait) = due.checked_duration_since(Instant::now()) {
                std::thread::sleep(wait);
            }
            tx.send(MicMsg::Opus(1, packet)).unwrap();
        }
        std::thread::sleep(Duration::from_millis(1500));
        println!(
            "BENCH capture_start_host={start_host:.6} first_voice_host={:.6} stats={}",
            start_host + first_voice as f64 / f64::from(RATE),
            snapshot_json()
        );
        tx.send(MicMsg::Stop(1)).unwrap();
        std::thread::sleep(Duration::from_millis(300));
    }
}
