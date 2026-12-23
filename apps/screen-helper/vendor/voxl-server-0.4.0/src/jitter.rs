//! Viewer microphone playout: a NetEQ-style jitter buffer between the network and the computer's
//! virtual microphone, and the lock-free ring the real-time output callback reads.
//!
//! CDXC:RemoteScreen 2026-12-22 WHY: a phone's microphone packets come over a WebSocket (TCP), so
//! none are lost or reordered, but Wi-Fi retransmissions, the Easy Connect relay and a busy WebView
//! hold them back and then deliver them in a burst. The old queue started after 20-40 ms, cut every
//! backlog above 100 ms down to 40 ms and went silent whenever it ran dry; in a real trial it threw
//! away 3026 ms of 40.6 s of speech in 62 holes. Do not bring back a fixed buffer with a hard trim.
//! Instead, as WebRTC's NetEQ does (modules/audio_coding/neteq: packet_arrival_history,
//! underrun_optimizer, decision_logic, accelerate):
//! - the target delay is learned: each packet's delay relative to the fastest packet of the last
//!   2 s of audio (so slow clock drift cancels), the largest per 500 ms into a histogram of 20 ms
//!   buckets with forget factor 0.983, target = its 0.95 quantile;
//! - a backlog above the target is played slightly faster by removing part of a pause or one pitch
//!   period where the voice repeats (NetEQ's accelerate), never by cutting speech;
//! - a real gap is filled with the decoder's own concealment (Opus PLC), and playback resumes once
//!   half the target is buffered again so it does not run dry at once.
//! Nothing here allocates or locks on the real-time thread: the playout thread keeps [`RtRing`]
//! about 20 ms ahead and the output callback only copies from it.

use std::cell::UnsafeCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// Sample rate of every buffer here (mono).
pub const RATE: usize = 48_000;
const PER_MS: usize = RATE / 1000;

/// Audio the playout thread keeps queued in [`RtRing`] ahead of the output callback.
pub const RING_TARGET: usize = 20 * PER_MS;
/// Output granularity of the playout thread. Opus concealment needs multiples of 2.5 ms.
pub const TICK: usize = 5 * PER_MS;

const RING_CAPACITY: usize = 8192;
const RING_MASK: usize = RING_CAPACITY - 1;

/// What the output callback played since the last [`RtRing::take_meter`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Meter {
    /// Root mean square of the samples handed to the device, `0.0..=1.0`.
    pub rms: f32,
    /// Largest absolute sample handed to the device, `0.0..=1.0`.
    pub peak: f32,
    /// Samples handed to the device (audio and silence).
    pub samples: u64,
    /// Samples the callback had to fill with silence while audio was expected.
    pub starved: u64,
}

/// Single-producer, single-consumer ring of mono `i16` samples. The playout thread pushes, the
/// device's real-time callback pops; neither side locks or allocates.
pub struct RtRing {
    buf: Box<[UnsafeCell<i16>]>,
    read: AtomicUsize,
    write: AtomicUsize,
    /// Set by the producer while a talker's audio is flowing, so an empty ring counts as starved.
    flowing: AtomicBool,
    /// Samples the device took (audio and silence): its own clock ([`RtRing::handed`]).
    handed: AtomicU64,
    /// What was queued before this write position is not played ([`RtRing::discard_queued`]).
    discard_to: AtomicUsize,
    meter_sq: AtomicU64,
    meter_n: AtomicU64,
    meter_peak: AtomicU32,
    meter_starved: AtomicU64,
}

// SAFETY: the producer only writes slots in [write, read + CAPACITY) and publishes them with a
// Release store of `write`; the consumer only reads slots in [read, write) after an Acquire load of
// `write` and hands them back with a Release store of `read`. The two sides never touch the same
// slot at the same time, and only one thread plays each side.
unsafe impl Sync for RtRing {}

impl Default for RtRing {
    fn default() -> Self {
        Self::new()
    }
}

impl RtRing {
    pub fn new() -> Self {
        Self {
            buf: (0..RING_CAPACITY).map(|_| UnsafeCell::new(0)).collect(),
            read: AtomicUsize::new(0),
            write: AtomicUsize::new(0),
            flowing: AtomicBool::new(false),
            handed: AtomicU64::new(0),
            discard_to: AtomicUsize::new(0),
            meter_sq: AtomicU64::new(0),
            meter_n: AtomicU64::new(0),
            meter_peak: AtomicU32::new(0),
            meter_starved: AtomicU64::new(0),
        }
    }

    /// Samples queued for the output callback; what [`RtRing::discard_queued`] dropped does not
    /// count, so the producer refills at once.
    pub fn len(&self) -> usize {
        // The discard position first: it never lies past a `write` loaded after it.
        let discard = self.discard_to.load(Ordering::Acquire);
        let write = self.write.load(Ordering::Acquire);
        let read = self.read.load(Ordering::Acquire);
        write.wrapping_sub(Self::played_from(read, write, discard))
    }

    /// Where the consumer goes on: `read`, or past what the producer dropped.
    fn played_from(read: usize, write: usize, discard: usize) -> usize {
        if discard.wrapping_sub(read) <= write.wrapping_sub(read) {
            discard
        } else {
            read
        }
    }

    /// Producer: appends as many samples as fit and returns how many were taken.
    pub fn push(&self, samples: &[i16]) -> usize {
        let write = self.write.load(Ordering::Relaxed);
        let read = self.read.load(Ordering::Acquire);
        let free = RING_CAPACITY - write.wrapping_sub(read);
        let n = samples.len().min(free);
        for (i, &s) in samples[..n].iter().enumerate() {
            // SAFETY: slot `write + i` lies in the producer's free region (see `Sync` above).
            unsafe { *self.buf[write.wrapping_add(i) & RING_MASK].get() = s };
        }
        self.write.store(write.wrapping_add(n), Ordering::Release);
        n
    }

    /// Producer: whether an empty ring now means a hole (a talker's audio is flowing).
    pub fn set_flowing(&self, on: bool) {
        self.flowing.store(on, Ordering::Release);
    }

    /// Producer: what is queued now is not played; the device takes silence until the next push.
    pub fn discard_queued(&self) {
        self.discard_to
            .store(self.write.load(Ordering::Relaxed), Ordering::Release);
    }

    /// Samples the device has taken so far, audio and silence: the device's own clock.
    pub fn handed(&self) -> u64 {
        self.handed.load(Ordering::Acquire)
    }

    /// Consumer (real-time): fills `out` with the next samples as `f32`, silence when empty.
    pub fn pop_f32(&self, out: &mut [f32]) {
        const SCALE: f32 = 1.0 / 32768.0;
        self.pop_with(out.len(), |i, s| out[i] = s as f32 * SCALE);
    }

    /// Consumer (real-time): fills `out` with the next samples, silence when empty.
    pub fn pop_i16(&self, out: &mut [i16]) {
        let len = out.len();
        self.pop_with(len, |i, s| out[i] = s);
    }

    fn pop_with(&self, len: usize, mut put: impl FnMut(usize, i16)) {
        // The discard position first: it never lies past a `write` loaded after it.
        let discard = self.discard_to.load(Ordering::Acquire);
        let write = self.write.load(Ordering::Acquire);
        let read = Self::played_from(self.read.load(Ordering::Relaxed), write, discard);
        self.handed.fetch_add(len as u64, Ordering::Release);
        let n = write.wrapping_sub(read).min(len);
        let mut sq: u64 = 0;
        let mut peak: u32 = 0;
        for i in 0..n {
            // SAFETY: slot `read + i` was published by the producer and not yet released.
            let s = unsafe { *self.buf[read.wrapping_add(i) & RING_MASK].get() };
            put(i, s);
            let a = (s as i32).unsigned_abs();
            sq += u64::from(a * a);
            peak = peak.max(a);
        }
        for i in n..len {
            put(i, 0);
        }
        self.read.store(read.wrapping_add(n), Ordering::Release);
        self.meter_sq.fetch_add(sq, Ordering::Relaxed);
        self.meter_n.fetch_add(len as u64, Ordering::Relaxed);
        self.meter_peak.fetch_max(peak, Ordering::Relaxed);
        if n < len && self.flowing.load(Ordering::Acquire) {
            self.meter_starved
                .fetch_add((len - n) as u64, Ordering::Relaxed);
        }
    }

    /// Producer side: what the output callback played since the last call.
    pub fn take_meter(&self) -> Meter {
        let sq = self.meter_sq.swap(0, Ordering::Relaxed);
        let n = self.meter_n.swap(0, Ordering::Relaxed);
        let peak = self.meter_peak.swap(0, Ordering::Relaxed);
        let starved = self.meter_starved.swap(0, Ordering::Relaxed);
        let rms = if n > 0 {
            ((sq as f64 / n as f64).sqrt() / 32768.0) as f32
        } else {
            0.0
        };
        Meter {
            rms,
            peak: peak.min(32768) as f32 / 32768.0,
            samples: n,
            starved,
        }
    }
}

const BUCKETS: usize = 100;
const BUCKET_MS: f64 = 20.0;
const ARRIVAL_WINDOW_MS: f64 = 2000.0;
const INTERVAL_MS: f64 = 500.0;
const FORGET_FACTOR: f64 = 0.983;
const START_FORGET_WEIGHT: f64 = 2.0;
/// Two 20 ms packets: below this every packet boundary would risk a hole.
pub const MIN_TARGET_MS: u32 = 40;
/// Above this a stall is concealed instead of waited for (it is rare by then).
pub const MAX_TARGET_MS: u32 = 400;
/// Before anything is learned: home Wi-Fi through a relay.
pub const START_TARGET_MS: u32 = 80;

/// How the target is learned and how fast a backlog is worked down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    /// Quantile of the 500 ms delay maxima the target covers (NetEQ: 0.95).
    pub quantile: f64,
    /// 20 ms buckets added above the quantile's bucket.
    pub margin_buckets: usize,
    /// Speech played between two pitch-period removals while above the target (0: one per 30 ms
    /// block, as NetEQ's accelerate).
    pub speech_cooldown: usize,
}

/// The tuning in use (chosen in `tests::tuning_matrix`, research-voice.md).
pub const TUNING: Tuning = Tuning {
    quantile: 0.95,
    margin_buckets: 0,
    speech_cooldown: 0,
};

/// NetEQ's delay manager: learns how much to buffer from packet arrival times.
#[derive(Clone, Debug)]
struct DelayManager {
    tuning: Tuning,
    /// Sliding minimum of `arrival - media` over the last 2 s of media, as (media ms, delay ms).
    window: VecDeque<(f64, f64)>,
    interval_start: Option<f64>,
    interval_max: f64,
    buckets: [f64; BUCKETS],
    adds: u32,
    target_ms: u32,
}

impl DelayManager {
    fn new(tuning: Tuning) -> Self {
        Self {
            tuning,
            window: VecDeque::new(),
            interval_start: None,
            interval_max: 0.0,
            buckets: [0.0; BUCKETS],
            adds: 0,
            target_ms: START_TARGET_MS,
        }
    }

    /// A new talk spurt restarts the media clock; what was learned about the link stays.
    fn restart_stream(&mut self) {
        self.window.clear();
        self.interval_start = None;
        self.interval_max = 0.0;
    }

    fn on_packet(&mut self, arrival_ms: f64, media_ms: f64) {
        let delay = arrival_ms - media_ms;
        while self.window.back().is_some_and(|&(_, d)| d >= delay) {
            self.window.pop_back();
        }
        self.window.push_back((media_ms, delay));
        while self
            .window
            .front()
            .is_some_and(|&(m, _)| m < media_ms - ARRIVAL_WINDOW_MS)
        {
            self.window.pop_front();
        }
        let fastest = self.window.front().map_or(delay, |&(_, d)| d);
        let relative = (delay - fastest).max(0.0);
        match self.interval_start {
            Some(start) if arrival_ms - start <= INTERVAL_MS => {
                self.interval_max = self.interval_max.max(relative);
            }
            Some(_) => {
                self.add(self.interval_max);
                self.interval_start = Some(arrival_ms);
                self.interval_max = relative;
            }
            None => {
                self.interval_start = Some(arrival_ms);
                self.interval_max = relative;
            }
        }
    }

    fn add(&mut self, relative_ms: f64) {
        let index = (relative_ms / BUCKET_MS) as usize;
        if index >= BUCKETS {
            // NetEQ registers at most 2 s; a longer stall says nothing about normal jitter.
            return;
        }
        self.adds = self.adds.saturating_add(1);
        let forget =
            (1.0 - START_FORGET_WEIGHT / (f64::from(self.adds) + 1.0)).clamp(0.0, FORGET_FACTOR);
        for bucket in &mut self.buckets {
            *bucket *= forget;
        }
        self.buckets[index] += 1.0 - forget;
        let total: f64 = self.buckets.iter().sum();
        let mut acc = 0.0;
        let mut quantile = BUCKETS - 1;
        for (i, bucket) in self.buckets.iter().enumerate() {
            acc += bucket;
            if acc >= self.tuning.quantile * total {
                quantile = i;
                break;
            }
        }
        // The quantile bucket's upper edge (NetEQ), plus any margin buckets.
        let learned = (((quantile + 1 + self.tuning.margin_buckets) as f64 * BUCKET_MS) as u32)
            .clamp(MIN_TARGET_MS, MAX_TARGET_MS);
        // A few calm seconds at the start say little about a Wi-Fi link: do not go below the
        // starting guess until 5 s (10 intervals) have been measured.
        self.target_ms = if self.adds < 10 {
            learned.max(START_TARGET_MS)
        } else {
            learned
        };
    }
}

const BLOCK: usize = 30 * PER_MS;
const STRETCH_AT: usize = 15 * PER_MS;
const MIN_LAG: usize = 120; // 2.5 ms, 400 Hz
const MAX_LAG: usize = 600; // 12.5 ms, 80 Hz
const CORR_LEN: usize = 5 * PER_MS;
const CORRELATION_THRESHOLD: f64 = 0.9;
const LOW_ENERGY_XFADE: usize = 120;
const MAX_PAUSE_REMOVAL: usize = 15 * PER_MS;
/// A backlog this large means a long stall; only here is audio thrown away.
const SAFETY_CAP_MS: u32 = 1000;
/// While playback waits for a reader ([`Playout::hold`]) and until that backlog is caught up: the
/// longest hold, a pre-roll and the target fit.
const HOLD_CAP_MS: u32 = 4000;
/// Concealment fades to silence after this long and playback waits for half the target.
const MAX_CONCEAL: usize = 100 * PER_MS;
const MERGE_FADE: usize = 120;
const QUIET_FLOOR: f64 = 330.0; // ≈ −40 dBFS

/// Removes `len` samples at `at`, cross-fading the `xfade` samples before `at` with the `xfade`
/// samples before `at + len`.
fn splice_out(x: &[i16], at: usize, len: usize, xfade: usize, out: &mut Vec<i16>) {
    out.extend_from_slice(&x[..at - xfade]);
    for i in 0..xfade {
        let w = (i + 1) as f64 / (xfade + 1) as f64;
        let a = f64::from(x[at - xfade + i]);
        let b = f64::from(x[at + len - xfade + i]);
        out.push((a * (1.0 - w) + b * w).round() as i16);
    }
    out.extend_from_slice(&x[at + len..]);
}

fn rms(x: &[i16]) -> f64 {
    if x.is_empty() {
        return 0.0;
    }
    (x.iter().map(|&s| f64::from(s) * f64::from(s)).sum::<f64>() / x.len() as f64).sqrt()
}

/// NetEQ's accelerate on one 30 ms block: drop one pitch period where the voice repeats.
fn remove_pitch_period(x: &[i16], out: &mut Vec<i16>) -> Option<usize> {
    debug_assert_eq!(x.len(), BLOCK);
    let a = &x[STRETCH_AT - CORR_LEN..STRETCH_AT];
    let energy_a: f64 = a.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    if energy_a <= 0.0 {
        return None;
    }
    let mut best = (0.0, 0);
    for lag in MIN_LAG..=MAX_LAG {
        let b = &x[STRETCH_AT - CORR_LEN + lag..STRETCH_AT + lag];
        let mut cross = 0.0;
        let mut energy_b = 0.0;
        for (&p, &q) in a.iter().zip(b) {
            cross += f64::from(p) * f64::from(q);
            energy_b += f64::from(q) * f64::from(q);
        }
        if energy_b > 0.0 {
            let c = cross / (energy_a * energy_b).sqrt();
            if c > best.0 {
                best = (c, lag);
            }
        }
    }
    let (correlation, lag) = best;
    if correlation < CORRELATION_THRESHOLD {
        return None;
    }
    // Like NetEQ: the period before 15 ms is cross-faded into the period after it, which is
    // then skipped, so the block comes out one period shorter without a seam.
    splice_out(x, STRETCH_AT, lag, lag, out);
    Some(lag)
}

/// Counters for the helper's `/stats` and its log line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayoutStats {
    pub packets: u64,
    /// Samples of real audio handed on.
    pub played: u64,
    /// Samples made up by concealment while a packet was late.
    pub concealed: u64,
    /// Samples removed by playing a backlog faster (pauses and pitch periods).
    pub sped_up: u64,
    /// Samples thrown away above [`SAFETY_CAP_MS`] (should stay 0).
    pub dropped: u64,
    /// Times playback ran dry in the middle of a talk spurt.
    pub underruns: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// No talker, nothing left to play.
    Idle,
    /// A spurt started: waiting until the target is buffered.
    Buffering,
    Playing,
    /// A packet is late: concealing.
    Concealing,
}

/// When each part of a run of samples arrived (ms on [`Playout::push`]'s clock), oldest first, as
/// (arrival, samples).
#[derive(Clone, Debug, Default)]
struct Arrivals(VecDeque<(f64, usize)>);

impl Arrivals {
    fn add(&mut self, at: f64, n: usize) {
        if n == 0 {
            return;
        }
        match self.0.back_mut() {
            Some(back) if back.0 == at => back.1 += n,
            _ => self.0.push_back((at, n)),
        }
    }

    fn append(&mut self, other: Arrivals) {
        for (at, n) in other.0 {
            self.add(at, n);
        }
    }

    /// When the first sample arrived.
    fn first(&self) -> Option<f64> {
        self.0.front().map(|&(at, _)| at)
    }

    /// Takes the runs of the first `n` samples off the front.
    fn take(&mut self, mut n: usize) -> Arrivals {
        let mut out = Arrivals::default();
        while n > 0 {
            let Some(front) = self.0.front_mut() else {
                break;
            };
            if front.1 <= n {
                n -= front.1;
                out.0.extend(self.0.pop_front());
            } else {
                front.1 -= n;
                out.0.push_back((front.0, n));
                n = 0;
            }
        }
        out
    }
}

/// What the playout thread does each tick.
pub enum Tick {
    /// Hand these samples to the ring.
    Audio,
    /// Nothing to play; leave the ring as it is.
    Idle,
}

/// The jitter buffer: decoded audio in, a steady 48 kHz stream out.
pub struct Playout {
    pending: VecDeque<i16>,
    stage: VecDeque<i16>,
    delay: DelayManager,
    state: State,
    /// The talker let go: play what is left, then stop without concealing.
    ending: bool,
    media_samples: u64,
    /// Media before this sample is pre-roll the phone kept from before the press: it arrives all
    /// at once and must not count as network delay.
    stats_from: u64,
    stream_start_ms: Option<f64>,
    speech_cooldown: usize,
    concealed_run: usize,
    /// The last concealment came from our own PCM repeat, not the decoder, so the resumed audio
    /// is faded in (the Opus decoder already joins its concealment to the next packet itself).
    raw_concealment: bool,
    fade_in: usize,
    history: Vec<i16>,
    speech_rms: f64,
    scratch: Vec<i16>,
    /// Source samples taken out of `pending` (played or sped up), for measuring the delay.
    source_taken: u64,
    /// Nothing is played: nobody reads the virtual microphone yet (see [`Playout::hold`]).
    held: bool,
    /// When each part of `pending` arrived ([`Playout::drop_older_than`]).
    pending_at: Arrivals,
    /// When the audio in `stage` arrived; a part played faster counts as arrived with its first
    /// sample.
    stage_at: Arrivals,
    /// What was handed on since an app that stays last heard it, oldest first, with when it
    /// arrived: it goes back to wait when that app goes ([`Playout::hold`],
    /// [`Playout::heard_until`]).
    played: VecDeque<i16>,
    played_at: Arrivals,
    /// When `played` was handed to the device, on the device's own clock, as (time, samples)
    /// ([`Playout::handed_on`]).
    handed: VecDeque<(u64, usize)>,
    /// Samples at the end of `played` handed on since the last [`Playout::handed_on`].
    unstamped: usize,
    /// When the last audio arrived, for a part played faster without a record of its own.
    last_arrival_ms: f64,
    /// Above this much waiting audio the excess is dropped: [`SAFETY_CAP_MS`], or [`HOLD_CAP_MS`]
    /// while held and until what waited is caught up.
    cap_ms: u32,
    pub stats: PlayoutStats,
}

impl Default for Playout {
    fn default() -> Self {
        Self::new()
    }
}

impl Playout {
    pub fn new() -> Self {
        Self::with_tuning(TUNING)
    }

    pub fn with_tuning(tuning: Tuning) -> Self {
        Self {
            pending: VecDeque::new(),
            stage: VecDeque::new(),
            delay: DelayManager::new(tuning),
            state: State::Idle,
            ending: false,
            media_samples: 0,
            stats_from: 0,
            stream_start_ms: None,
            speech_cooldown: 0,
            concealed_run: 0,
            raw_concealment: false,
            fade_in: 0,
            history: Vec::with_capacity(BLOCK),
            speech_rms: 0.0,
            scratch: Vec::with_capacity(BLOCK),
            source_taken: 0,
            held: false,
            pending_at: Arrivals::default(),
            stage_at: Arrivals::default(),
            played: VecDeque::new(),
            played_at: Arrivals::default(),
            handed: VecDeque::new(),
            unstamped: 0,
            last_arrival_ms: 0.0,
            cap_ms: SAFETY_CAP_MS,
            stats: PlayoutStats::default(),
        }
    }

    /// Plays nothing until [`Playout::release_hold`]: what arrives meanwhile waits (up to
    /// [`HOLD_CAP_MS`]), so the first words reach an app that is still opening the microphone.
    /// What was handed on but not yet heard by an app that stays goes back in front of it, as if it
    /// had never been played, and each part keeps when it arrived, so the caller can drop what
    /// waited too long ([`Playout::drop_older_than`]).
    pub fn hold(&mut self) {
        if !self.played.is_empty() || !self.stage.is_empty() {
            let back = self.played.len() + self.stage.len();
            let mut waiting = std::mem::take(&mut self.played);
            waiting.extend(self.stage.drain(..));
            waiting.extend(self.pending.drain(..));
            self.pending = waiting;
            let mut at = std::mem::take(&mut self.played_at);
            at.append(std::mem::take(&mut self.stage_at));
            at.append(std::mem::take(&mut self.pending_at));
            self.pending_at = at;
            self.handed.clear();
            self.unstamped = 0;
            self.source_taken = self.source_taken.saturating_sub(back as u64);
            if self.state == State::Idle {
                // The talk spurt had ended: what goes back is played out, then it stops.
                self.state = State::Buffering;
                self.ending = true;
            }
        }
        self.held = true;
        self.cap_ms = HOLD_CAP_MS;
    }

    /// Whether any audio waits to be played (held or not).
    pub fn waiting(&self) -> bool {
        !self.pending.is_empty() || !self.stage.is_empty()
    }

    /// Plays what waited, slightly faster while the talker goes on, never cut; the usual cap is
    /// back once the backlog is well under it.
    pub fn release_hold(&mut self) {
        self.held = false;
        self.restore_cap();
    }

    /// While held, drops the waiting audio that arrived before `cutoff_ms` (on `push`'s clock),
    /// oldest first, and returns how many samples went; younger audio stays, in order.
    pub fn drop_older_than(&mut self, cutoff_ms: f64) -> usize {
        // A hold has put everything staged back in front of `pending`.
        debug_assert!(self.stage.is_empty() || !self.held);
        let mut gone = 0;
        while let Some(&(at, n)) = self.pending_at.0.front() {
            if at >= cutoff_ms {
                break;
            }
            let n = n.min(self.pending.len());
            self.pending.drain(..n);
            self.source_taken += n as u64;
            gone += n;
            self.pending_at.0.pop_front();
        }
        gone
    }

    /// The samples just handed on were taken by the device's ring when the device's own clock
    /// ([`RtRing::handed`]) said `device_time`.
    pub fn handed_on(&mut self, device_time: u64) {
        if self.unstamped > 0 {
            self.handed.push_back((device_time, self.unstamped));
            self.unstamped = 0;
        }
    }

    /// An app that stays heard everything handed on by `device_time`: it no longer goes back.
    pub fn heard_until(&mut self, device_time: u64) {
        let mut heard = 0;
        while let Some(&(at, n)) = self.handed.front() {
            if at > device_time {
                break;
            }
            heard += n;
            self.handed.pop_front();
        }
        self.played.drain(..heard.min(self.played.len()));
        let _ = self.played_at.take(heard);
    }

    /// Of what was handed on only the last `keep` samples can still go back: where the system
    /// cannot say who reads, what the device ring still holds ([`RtRing::len`]).
    pub fn forget_all_but(&mut self, keep: usize) {
        let mut over = self.played.len().saturating_sub(keep);
        self.played.drain(..over);
        let _ = self.played_at.take(over);
        while over > 0 {
            let Some(front) = self.handed.front_mut() else {
                self.unstamped = self.unstamped.saturating_sub(over);
                break;
            };
            if front.1 <= over {
                over -= front.1;
                self.handed.pop_front();
            } else {
                front.1 -= over;
                over = 0;
            }
        }
    }

    /// Whether something was handed on that no app that stays has heard yet.
    pub fn unheard(&self) -> bool {
        !self.played.is_empty()
    }

    /// How much was handed on that no app that stays has heard yet, in ms.
    pub fn unheard_ms(&self) -> u32 {
        (self.played.len() / PER_MS) as u32
    }

    /// `samples` (taken from the stage) were handed on; what was not heard can go back
    /// ([`Playout::hold`]), each part with when it arrived. Never more than [`HOLD_CAP_MS`] is
    /// kept: older audio could not be played again anyway.
    fn hand_on(&mut self, samples: &[i16]) {
        if samples.is_empty() {
            return;
        }
        let at = self.stage_at.take(samples.len());
        self.played.extend(samples);
        self.played_at.append(at);
        self.unstamped += samples.len();
        self.forget_all_but(HOLD_CAP_MS as usize * PER_MS);
    }

    /// The usual cap is back once what waited is caught up to half of it: a device that stops
    /// taking sound just then is noticed only a moment later, and that must cut nothing.
    fn restore_cap(&mut self) {
        let waiting = self.pending.len() + self.stage.len();
        let caught_up = waiting <= SAFETY_CAP_MS as usize * PER_MS / 2;
        if !self.held && self.cap_ms > SAFETY_CAP_MS && caught_up {
            self.cap_ms = SAFETY_CAP_MS;
        }
    }

    /// Whether playback waits ([`Playout::hold`]).
    pub fn held(&self) -> bool {
        self.held
    }

    /// The source sample about to reach the device, given what the device ring still holds.
    #[cfg(test)]
    fn source_playing(&self, ring_len: usize) -> f64 {
        self.source_taken as f64 - self.stage.len() as f64 - ring_len as f64
    }

    #[cfg(test)]
    fn playing(&self) -> bool {
        self.state == State::Playing
    }

    /// The learned target delay.
    pub fn target_ms(&self) -> u32 {
        self.delay.target_ms
    }

    /// Audio waiting to be played, in ms.
    pub fn buffered_ms(&self) -> u32 {
        ((self.pending.len() + self.stage.len()) / PER_MS) as u32
    }

    /// Whether anything is still to be played (or a spurt is waiting for audio).
    pub fn busy(&self) -> bool {
        self.state != State::Idle || !self.pending.is_empty() || !self.stage.is_empty()
    }

    /// A talk spurt starts. `preroll_ms` of the first audio was captured before the press.
    pub fn start_spurt(&mut self, preroll_ms: u32) {
        self.ending = false;
        self.delay.restart_stream();
        self.media_samples = 0;
        self.stats_from = u64::from(preroll_ms) * PER_MS as u64;
        self.stream_start_ms = None;
        if self.state == State::Idle {
            self.state = State::Buffering;
        }
    }

    /// The talker let go (or stopped): what already arrived is still played, nothing is concealed.
    pub fn end_spurt(&mut self) {
        self.ending = true;
    }

    /// Drops everything at once (the computer turned the microphone off).
    pub fn reset(&mut self) {
        self.pending.clear();
        self.stage.clear();
        self.pending_at = Arrivals::default();
        self.stage_at = Arrivals::default();
        self.forget_all_but(0);
        self.state = State::Idle;
        self.ending = false;
        self.concealed_run = 0;
        self.fade_in = 0;
        self.history.clear();
        self.held = false;
        self.cap_ms = SAFETY_CAP_MS;
    }

    /// Decoded audio of one packet arrived at `arrival_ms` (any monotonic clock in ms).
    pub fn push(&mut self, arrival_ms: f64, samples: &[i16]) {
        if samples.is_empty() {
            return;
        }
        self.stats.packets += 1;
        let start = *self.stream_start_ms.get_or_insert(arrival_ms);
        let end = self.media_samples + samples.len() as u64;
        if end > self.stats_from {
            // Arrival measured against the end of this packet's audio, relative to the stream.
            let media_ms = end as f64 / PER_MS as f64;
            self.delay.on_packet(arrival_ms - start, media_ms);
        }
        self.media_samples = end;
        self.pending.extend(samples);
        self.pending_at.add(arrival_ms, samples.len());
        self.last_arrival_ms = arrival_ms;
        if self.state == State::Idle {
            self.state = State::Buffering;
        }
        self.restore_cap();
        let cap = (self.cap_ms as usize) * PER_MS;
        if self.pending.len() > cap {
            let keep = (self.delay.target_ms as usize) * PER_MS;
            let over = self.pending.len() - keep;
            self.pending.drain(..over);
            let _ = self.pending_at.take(over);
            self.source_taken += over as u64;
            self.stats.dropped += over as u64;
        }
    }

    /// Produces the next [`TICK`] samples into `out`. `conceal` fills a buffer with the decoder's
    /// concealment for a late packet and returns `false` when it has none (raw PCM).
    pub fn tick(
        &mut self,
        out: &mut [i16; TICK],
        conceal: &mut dyn FnMut(&mut [i16]) -> bool,
    ) -> Tick {
        if self.held {
            return Tick::Idle;
        }
        self.restore_cap();
        match self.state {
            State::Idle => return Tick::Idle,
            State::Buffering => {
                let start = self.delay.target_ms as usize * PER_MS;
                let available = self.pending.len() + self.stage.len();
                if available >= start || (self.ending && available > 0) {
                    self.state = State::Playing;
                } else if self.ending {
                    self.state = State::Idle;
                    return Tick::Idle;
                } else {
                    return Tick::Idle;
                }
            }
            State::Concealing => {
                let available = self.pending.len() + self.stage.len();
                let resume = if self.concealed_run < 20 * PER_MS {
                    TICK
                } else {
                    (self.delay.target_ms as usize * PER_MS / 2).max(TICK)
                };
                if available >= resume || (self.ending && available > 0) {
                    self.state = State::Playing;
                    self.fade_in = if self.raw_concealment { MERGE_FADE } else { 0 };
                    self.concealed_run = 0;
                } else if self.ending {
                    self.finish();
                    return Tick::Idle;
                } else {
                    self.conceal(out, conceal);
                    return Tick::Audio;
                }
            }
            State::Playing => {}
        }
        self.refill_stage();
        if self.stage.len() < TICK {
            if self.ending {
                // Hand on the last few samples, faded, then stop.
                let n = self.stage.len();
                for (i, slot) in out.iter_mut().enumerate() {
                    *slot = if i < n {
                        let s = self.stage.pop_front().unwrap_or(0);
                        let w = 1.0 - i as f64 / n.max(1) as f64;
                        (f64::from(s) * w) as i16
                    } else {
                        0
                    };
                }
                self.stats.played += n as u64;
                self.hand_on(&out[..n]);
                self.finish();
                return Tick::Audio;
            }
            self.stats.underruns += 1;
            self.state = State::Concealing;
            self.concealed_run = 0;
            // Play what is left, then conceal the rest of the tick.
            let n = self.stage.len();
            for slot in out.iter_mut().take(n) {
                *slot = self.stage.pop_front().unwrap_or(0);
            }
            self.stats.played += n as u64;
            self.remember(&out[..n]);
            self.hand_on(&out[..n]);
            let mut rest = [0i16; TICK];
            self.conceal(&mut rest, conceal);
            out[n..].copy_from_slice(&rest[..TICK - n]);
            return Tick::Audio;
        }
        for (i, slot) in out.iter_mut().enumerate() {
            let mut s = self.stage.pop_front().unwrap_or(0);
            if self.fade_in > 0 {
                let w =
                    (MERGE_FADE - self.fade_in + i.min(self.fade_in)) as f64 / MERGE_FADE as f64;
                s = (f64::from(s) * w.min(1.0)) as i16;
            }
            *slot = s;
        }
        self.fade_in = self.fade_in.saturating_sub(TICK);
        self.stats.played += TICK as u64;
        self.speech_cooldown = self.speech_cooldown.saturating_sub(TICK);
        self.remember(&out[..]);
        self.hand_on(&out[..]);
        Tick::Audio
    }

    fn finish(&mut self) {
        self.state = State::Idle;
        self.ending = false;
        self.concealed_run = 0;
        self.history.clear();
    }

    fn remember(&mut self, played: &[i16]) {
        self.history.extend_from_slice(played);
        if self.history.len() > BLOCK {
            let over = self.history.len() - BLOCK;
            self.history.drain(..over);
        }
    }

    fn conceal(&mut self, out: &mut [i16], conceal: &mut dyn FnMut(&mut [i16]) -> bool) {
        let len = out.len();
        if self.concealed_run >= MAX_CONCEAL {
            out.fill(0);
            self.raw_concealment = true;
        } else if conceal(out) {
            self.raw_concealment = false;
        } else {
            self.raw_concealment = true;
            // Raw PCM has no decoder to ask: repeat the last 10 ms, fading out over 60 ms.
            let period = 10 * PER_MS;
            if self.history.len() >= period {
                let base = self.history.len() - period;
                for (i, slot) in out.iter_mut().enumerate() {
                    let t = self.concealed_run + i;
                    let gain = (1.0 - t as f64 / (60 * PER_MS) as f64).max(0.0);
                    *slot = (f64::from(self.history[base + t % period]) * gain) as i16;
                }
            } else {
                out.fill(0);
            }
        }
        self.concealed_run += len;
        self.stats.concealed += len as u64;
    }

    /// Moves audio from `pending` to `stage`, playing a backlog above the target faster.
    fn refill_stage(&mut self) {
        while self.stage.len() < TICK && !self.pending.is_empty() {
            let backlog_ms = ((self.pending.len() + self.stage.len()) / PER_MS) as u32;
            let target = self.delay.target_ms;
            let high = target + 20;
            if backlog_ms > high && self.pending.len() >= BLOCK && !self.ending {
                let excess = (backlog_ms - target) as usize * PER_MS;
                let fast = backlog_ms > high * 4;
                self.scratch.clear();
                let block: Vec<i16> = self.pending.drain(..BLOCK).collect();
                let at = self.pending_at.take(BLOCK);
                self.source_taken += BLOCK as u64;
                let level = rms(&block);
                let quiet = level < QUIET_FLOOR.max(0.08 * self.speech_rms);
                if !quiet {
                    self.speech_rms = if self.speech_rms == 0.0 {
                        level
                    } else {
                        0.95 * self.speech_rms + 0.05 * level
                    };
                }
                let removed = if quiet {
                    let len = excess.min(MAX_PAUSE_REMOVAL).max(LOW_ENERGY_XFADE);
                    splice_out(
                        &block,
                        STRETCH_AT,
                        len.min(BLOCK - STRETCH_AT),
                        LOW_ENERGY_XFADE,
                        &mut self.scratch,
                    );
                    Some(len.min(BLOCK - STRETCH_AT))
                } else if fast || self.speech_cooldown == 0 {
                    let r = remove_pitch_period(&block, &mut self.scratch);
                    if r.is_some() && !fast {
                        self.speech_cooldown = self.delay.tuning.speech_cooldown;
                    }
                    r
                } else {
                    None
                };
                match removed {
                    Some(n) => {
                        self.stats.sped_up += n as u64;
                        self.stage.extend(self.scratch.iter().copied());
                        let first = at.first().unwrap_or(self.last_arrival_ms);
                        self.stage_at.add(first, self.scratch.len());
                    }
                    None => {
                        self.stage.extend(block);
                        self.stage_at.append(at);
                    }
                }
            } else {
                let n = self.pending.len().min(10 * PER_MS);
                self.stage.extend(self.pending.drain(..n));
                self.stage_at.append(self.pending_at.take(n));
                self.source_taken += n as u64;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A link: base delay 15 ms plus `jitter_ms` (uniform, ±half), and `stalls_per_s` stalls that
    /// hold everything back for `stall_min_ms`..`stall_min_ms + stall_span_ms` and then release
    /// it at once (a Wi-Fi retransmission or a busy WebView behind TCP).
    #[derive(Clone, Copy)]
    struct Link {
        stalls_per_s: f64,
        stall_min_ms: f64,
        stall_span_ms: f64,
        jitter_ms: f64,
    }

    /// Calibrated so the old queue loses what a real trial lost (see the legacy test).
    const BURSTY: Link = Link {
        stalls_per_s: 1.2,
        stall_min_ms: 60.0,
        stall_span_ms: 190.0,
        jitter_ms: 6.0,
    };

    /// Ordinary home Wi-Fi through a relay: some jitter, a short stall now and then.
    const HOME_WIFI: Link = Link {
        stalls_per_s: 0.15,
        stall_min_ms: 30.0,
        stall_span_ms: 90.0,
        jitter_ms: 16.0,
    };

    /// 20 ms packets over `link`, in send order. Returns (arrival ms, packet index).
    fn trace_on(seconds: f64, link: Link, seed: u64) -> Vec<(f64, usize)> {
        let mut state = seed.max(1);
        let mut rand = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        let packets = (seconds * 50.0) as usize;
        let mut out = Vec::with_capacity(packets);
        let mut stall_until = 0.0f64;
        let mut latest = 0.0f64;
        for k in 0..packets {
            let sent = k as f64 * 20.0 + 20.0;
            if rand() < link.stalls_per_s / 50.0 {
                stall_until =
                    stall_until.max(sent + link.stall_min_ms + link.stall_span_ms * rand());
            }
            let mut arrival = sent + 15.0 + (rand() - 0.5) * link.jitter_ms;
            if arrival < stall_until {
                arrival = stall_until;
            }
            // TCP delivers in order: a packet never overtakes an earlier one.
            latest = latest.max(arrival);
            out.push((latest, k));
        }
        out
    }

    /// The bursty link with `stalls_per_s` stalls a second.
    fn trace(seconds: f64, stalls_per_s: f64, seed: u64) -> Vec<(f64, usize)> {
        trace_on(
            seconds,
            Link {
                stalls_per_s,
                ..BURSTY
            },
            seed,
        )
    }

    /// The queue the helper used before this one (`mic.rs` `Queue`): start after one packet + 10 ms,
    /// cut a backlog above 100 ms down to 40 ms, silence when dry. Kept here only to show, on the
    /// same link, what the user heard. Returns (ms of speech thrown away, holes).
    fn simulate_legacy(arrivals: &[(f64, usize)]) -> (f64, u64) {
        let mut samples: VecDeque<i16> = VecDeque::new();
        let mut playing = false;
        let mut dropped = 0usize;
        let mut underruns = 0u64;
        let audio = voice(arrivals.len() * 960);
        let end_ms = arrivals.last().map_or(0.0, |a| a.0) + 200.0;
        let mut next = 0;
        let mut device_ms = 0.0;
        let mut t = 0.0;
        while t < end_ms {
            while next < arrivals.len() && arrivals[next].0 <= t {
                let k = arrivals[next].1;
                samples.extend(&audio[k * 960..(k + 1) * 960]);
                if samples.len() > 4800 {
                    let over = samples.len() - 1920;
                    samples.drain(..over);
                    dropped += over;
                }
                next += 1;
            }
            while device_ms <= t {
                let prefill = (960 + 480usize).clamp(960, 1920);
                if !playing && samples.len() >= prefill {
                    playing = true;
                }
                if playing {
                    let n = samples.len().min(256);
                    samples.drain(..n);
                    if n < 256 && next < arrivals.len() {
                        playing = false;
                        underruns += 1;
                    }
                }
                device_ms += 256.0 * 1000.0 / RATE as f64;
            }
            t += 1.0;
        }
        (dropped as f64 / PER_MS as f64, underruns)
    }

    /// Speech-like test signal: 200 Hz voice with a 3 Hz syllable envelope and short pauses.
    fn voice(n: usize) -> Vec<i16> {
        (0..n)
            .map(|i| {
                let t = i as f64 / RATE as f64;
                let syllable = (std::f64::consts::PI * 3.0 * t).sin().abs();
                let pause = if (t * 1.5).fract() > 0.8 { 0.0 } else { 1.0 };
                (8000.0 * syllable * pause * (2.0 * std::f64::consts::PI * 200.0 * t).sin()) as i16
            })
            .collect()
    }

    struct SimResult {
        stats: PlayoutStats,
        starved_ms: f64,
        /// Learned target at the end.
        mean_latency_ms: f64,
        /// When each hole started, in ms.
        holes_at: Vec<f64>,
        /// Capture of a sample to the device playing it, over the whole run.
        latency_mean_ms: f64,
        latency_p95_ms: f64,
        /// Longest stretch without real audio once playback started (concealed or silent).
        longest_hole_ms: f64,
    }

    fn simulate(arrivals: &[(f64, usize)]) -> SimResult {
        simulate_with(arrivals, TUNING)
    }

    /// Drives `Playout` with `arrivals`, ticks it every 5 ms like the playout thread, and drains
    /// the ring in 256-frame device cycles like the HAL output callback.
    fn simulate_with(arrivals: &[(f64, usize)], tuning: Tuning) -> SimResult {
        let ring = RtRing::new();
        let mut playout = Playout::with_tuning(tuning);
        let mut latencies: Vec<f64> = Vec::new();
        let mut started = false;
        let mut hole_ms = 0.0f64;
        let mut longest_hole_ms = 0.0f64;
        let audio = voice(arrivals.len() * 960);
        let end_ms = arrivals.iter().map(|a| a.0).fold(0.0, f64::max) + 1500.0;
        let mut next_packet = 0;
        let mut order: Vec<(f64, usize)> = arrivals.to_vec();
        order.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        playout.start_spurt(0);
        let mut ended = false;
        let mut device_ms = 0.0;
        let mut out = [0i16; TICK];
        let mut frame = [0f32; 256];
        let mut starved = 0u64;
        let mut holes_at = Vec::new();
        let mut t = 0.0;
        while t < end_ms {
            while next_packet < order.len() && order[next_packet].0 <= t {
                let k = order[next_packet].1;
                playout.push(order[next_packet].0, &audio[k * 960..(k + 1) * 960]);
                next_packet += 1;
            }
            if next_packet == order.len() && !ended {
                playout.end_spurt();
                ring.set_flowing(false);
                ended = true;
            }
            while ring.len() < RING_TARGET {
                let before = playout.stats.underruns;
                match playout.tick(&mut out, &mut |_| false) {
                    Tick::Audio => {
                        ring.set_flowing(!ended);
                        ring.push(&out);
                    }
                    Tick::Idle => break,
                }
                if playout.stats.underruns > before {
                    holes_at.push(t);
                }
            }
            while device_ms <= t {
                ring.pop_f32(&mut frame);
                starved += ring.take_meter().starved;
                device_ms += 256.0 * 1000.0 / RATE as f64;
            }
            if playout.playing() {
                started = true;
                hole_ms = 0.0;
                let source = playout.source_playing(ring.len());
                if source > 0.0 {
                    latencies.push(t - source / PER_MS as f64);
                }
            } else if started && !ended {
                hole_ms += 1.0;
                longest_hole_ms = longest_hole_ms.max(hole_ms);
            }
            t += 1.0;
        }
        let stats = playout.stats;
        let mean_latency_ms = playout.target_ms() as f64;
        latencies.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let latency_mean_ms = latencies.iter().sum::<f64>() / latencies.len().max(1) as f64;
        let latency_p95_ms = latencies
            .get(latencies.len() * 95 / 100)
            .copied()
            .unwrap_or(0.0);
        SimResult {
            stats,
            starved_ms: starved as f64 / PER_MS as f64,
            mean_latency_ms,
            holes_at,
            latency_mean_ms,
            latency_p95_ms,
            longest_hole_ms,
        }
    }

    /// The tuning comparison: NetEQ's own 0.95 quantile and a
    /// faster way down after a burst against 0.99 + one bucket, on the bursty link and on home
    /// Wi-Fi. Prints the table (`cargo test tuning_matrix -- --nocapture`) and checks that the
    /// tuning in use loses no speech and leaves no hole a speech model would take for a pause.
    #[test]
    fn tuning_matrix() {
        let tunings = [
            (
                "NetEQ 0.95, gentle down",
                Tuning {
                    quantile: 0.95,
                    margin_buckets: 0,
                    speech_cooldown: 100 * PER_MS,
                },
            ),
            (
                "NetEQ 0.95, fast down",
                Tuning {
                    quantile: 0.95,
                    margin_buckets: 0,
                    speech_cooldown: 0,
                },
            ),
            (
                "0.99 + 1 bucket, gentle down",
                Tuning {
                    quantile: 0.99,
                    margin_buckets: 1,
                    speech_cooldown: 100 * PER_MS,
                },
            ),
            (
                "0.99 + 1 bucket, fast down",
                Tuning {
                    quantile: 0.99,
                    margin_buckets: 1,
                    speech_cooldown: 0,
                },
            ),
        ];
        let links = [("bursty", BURSTY), ("home Wi-Fi", HOME_WIFI)];
        eprintln!("| link | tuning | dropped | holes/min | longest hole | concealed | delay mean | delay p95 | target |");
        eprintln!("|---|---|---|---|---|---|---|---|---|");
        for (link_name, link) in links {
            for (name, tuning) in tunings {
                let (
                    mut dropped,
                    mut holes,
                    mut longest,
                    mut concealed,
                    mut mean,
                    mut p95,
                    mut target,
                ) = (0.0, 0u64, 0.0f64, 0.0, 0.0, 0.0f64, 0.0);
                let seeds = [3u64, 11, 29, 47, 83];
                for seed in seeds {
                    let r = simulate_with(&trace_on(60.0, link, seed), tuning);
                    dropped += ms(r.stats.dropped);
                    holes += r.stats.underruns;
                    longest = longest.max(r.longest_hole_ms);
                    concealed += ms(r.stats.concealed);
                    mean += r.latency_mean_ms;
                    p95 = p95.max(r.latency_p95_ms);
                    target += r.mean_latency_ms;
                }
                let n = seeds.len() as f64;
                eprintln!(
                    "| {link_name} | {name} | {:.0} ms | {:.1} | {:.0} ms | {:.0} ms | {:.0} ms | {:.0} ms | {:.0} ms |",
                    dropped / n,
                    holes as f64 / n,
                    longest,
                    concealed / n,
                    mean / n,
                    p95,
                    target / n
                );
                if tuning == TUNING {
                    assert_eq!(dropped, 0.0, "{link_name}: {name} dropped speech");
                    // Voice assistants end a turn after ~500 ms of silence: no hole may come near.
                    assert!(
                        longest < 300.0,
                        "{link_name}: {name} longest hole {longest} ms"
                    );
                }
            }
        }
    }

    fn ms(samples: u64) -> f64 {
        samples as f64 / PER_MS as f64
    }

    /// The failing check, kept: on the same bursty link the old queue throws speech away and
    /// leaves holes, the way a real trial did (3026 ms of 40.6 s in 62 holes).
    #[test]
    fn legacy_queue_loses_speech_on_the_same_link() {
        let arrivals = trace(40.6, 1.2, 3);
        let (dropped_ms, holes) = simulate_legacy(&arrivals);
        let new = simulate(&arrivals).stats;
        eprintln!(
            "40.6 s, 1.2 stalls/s: old queue {dropped_ms:.0} ms dropped, {holes} holes; \
             playout {} ms dropped, {} holes, {:.0} ms concealed, {:.0} ms sped up",
            ms(new.dropped),
            new.underruns,
            ms(new.concealed),
            ms(new.sped_up)
        );
        assert!(
            dropped_ms > 1000.0 && holes > 20,
            "{dropped_ms} ms, {holes} holes"
        );
        assert_eq!(new.dropped, 0);
    }

    #[test]
    fn steady_link_plays_everything_without_holes() {
        let result = simulate(&trace(60.0, 0.0, 7));
        assert_eq!(result.stats.dropped, 0);
        assert_eq!(result.stats.underruns, 0, "{:?}", result.stats);
        assert!(result.starved_ms < 1.0, "starved {} ms", result.starved_ms);
        assert!(
            result.mean_latency_ms <= 60.0,
            "target {}",
            result.mean_latency_ms
        );
    }

    /// A real trial lost 3026 ms of 40.6 s in 62 holes with the old queue. On a link with
    /// stalls as frequent, nothing is thrown away and the holes are rare and concealed.
    #[test]
    fn bursty_link_keeps_all_speech() {
        for seed in [3, 11, 29] {
            let result = simulate(&trace(60.0, 1.2, seed));
            let s = result.stats;
            assert_eq!(s.dropped, 0, "seed {seed}: {s:?}");
            // NetEQ's 0.95 quantile keeps the delay low and accepts a short concealed hole for
            // the longest stalls (the tuning matrix below compares it with 0.99): about one in
            // six seconds here, against more than one a second with the old queue, and never
            // long enough for a voice assistant to take it for the end of a sentence (~500 ms).
            eprintln!(
                "seed {seed}: holes at {:?} ms, longest {:.0} ms, {:.0} ms concealed, {:.0} ms sped up, target {} ms",
                result.holes_at,
                result.longest_hole_ms,
                ms(s.concealed),
                ms(s.sped_up),
                result.mean_latency_ms
            );
            assert!(
                s.underruns <= 12 && result.longest_hole_ms < 300.0,
                "seed {seed}: holes at {:?}, longest {} ms, target {} ms",
                result.holes_at,
                result.longest_hole_ms,
                result.mean_latency_ms
            );
            assert!(
                result.starved_ms < 5.0,
                "seed {seed}: starved {} ms",
                result.starved_ms
            );
            // A backlog is played faster, never cut: well under 10 % of the speech.
            assert!(ms(s.sped_up) < 0.1 * 60_000.0, "seed {seed}: {s:?}");
        }
    }

    #[test]
    fn release_plays_out_the_tail() {
        let mut playout = Playout::new();
        let ring = RtRing::new();
        playout.start_spurt(0);
        let audio = voice(10 * 960);
        for (k, chunk) in audio.chunks(960).enumerate() {
            playout.push(k as f64 * 20.0, chunk);
        }
        playout.end_spurt();
        let mut out = [0i16; TICK];
        let mut handed = 0;
        while let Tick::Audio = playout.tick(&mut out, &mut |_| false) {
            ring.push(&out);
            handed += TICK;
            assert!(handed < 20 * 960, "never stops");
        }
        // Everything that arrived before the release is played, not faded away.
        assert!(
            playout.stats.played as usize >= audio.len() - TICK,
            "{:?}",
            playout.stats
        );
        assert!(!playout.busy());
    }

    /// Nobody reads the virtual microphone yet (an app is still opening it after the press): the
    /// first 2.4 s are held, nothing is dropped, and once a reader is there the backlog is played
    /// slightly faster while the talker goes on, never cut; afterwards the 1 s cap is back.
    #[test]
    fn held_speech_waits_for_a_reader_without_losing_a_word() {
        let mut playout = Playout::new();
        let ring = RtRing::new();
        playout.start_spurt(0);
        playout.hold();
        let packets = (2.4 + 16.0) as usize * 50 / 1;
        let audio = voice(packets * 960);
        let release_at = 2400.0;
        let mut out = [0i16; TICK];
        let mut sink = [0i16; TICK];
        let mut next = 0usize;
        let mut backlog_at_release = 0u32;
        let mut backlog_12s_later = 0u32;
        let mut t = 0.0f64;
        while next < packets || playout.busy() {
            while next < packets && next as f64 * 20.0 + 20.0 <= t {
                playout.push(t, &audio[next * 960..(next + 1) * 960]);
                next += 1;
            }
            if t >= release_at && playout.held() {
                backlog_at_release = playout.buffered_ms();
                playout.release_hold();
                assert_eq!(playout.stats.dropped, 0, "held speech was dropped");
            }
            if (t - (release_at + 12_000.0)).abs() < 2.5 {
                backlog_12s_later = playout.buffered_ms();
            }
            if next == packets && !playout.held() {
                playout.end_spurt();
            }
            if ring.len() < RING_TARGET {
                if let Tick::Audio = playout.tick(&mut out, &mut |_| false) {
                    ring.push(&out);
                }
            }
            ring.pop_i16(&mut sink);
            t += 5.0;
            assert!(t < 60_000.0, "never ends");
        }
        let s = playout.stats;
        eprintln!(
            "held {backlog_at_release} ms; 12 s later {backlog_12s_later} ms; sped up {} ms, dropped {} ms",
            ms(s.sped_up),
            ms(s.dropped)
        );
        assert_eq!(s.dropped, 0, "{s:?}");
        assert!(
            backlog_at_release >= 2300,
            "held only {backlog_at_release} ms"
        );
        // Everything that arrived is played or sped up, nothing lost.
        assert!(
            (s.played + s.sped_up) as usize + TICK >= audio.len(),
            "{s:?}"
        );
        assert!(
            backlog_12s_later < backlog_at_release / 2,
            "backlog {backlog_at_release} ms at release, {backlog_12s_later} ms 12 s later"
        );
        // Caught up, the normal cap protects again: a 1.5 s burst is cut back to the target.
        playout.start_spurt(0);
        for chunk in voice(75 * 960).chunks(960) {
            playout.push(t, chunk);
        }
        assert!(
            playout.stats.dropped > 0,
            "the 1 s safety cap did not come back"
        );
    }

    #[test]
    fn preroll_burst_does_not_raise_the_target() {
        let mut playout = Playout::new();
        playout.start_spurt(160);
        let audio = voice(60 * 960);
        // 160 ms of pre-roll arrives at once at t = 0, then one packet every 20 ms.
        for (k, chunk) in audio.chunks(960).enumerate() {
            let arrival = if k < 8 { 0.0 } else { (k - 7) as f64 * 20.0 };
            playout.push(arrival, chunk);
        }
        assert!(
            playout.target_ms() <= START_TARGET_MS,
            "target {}",
            playout.target_ms()
        );
    }

    #[test]
    fn ring_meters_what_the_device_received() {
        let ring = RtRing::new();
        ring.push(&[16384i16; 480]);
        let mut frame = [0f32; 480];
        ring.pop_f32(&mut frame);
        let meter = ring.take_meter();
        assert!((meter.rms - 0.5).abs() < 0.001, "{meter:?}");
        assert!((meter.peak - 0.5).abs() < 0.001, "{meter:?}");
        assert_eq!(meter.samples, 480);
        assert_eq!(meter.starved, 0);
        ring.set_flowing(true);
        ring.pop_f32(&mut frame);
        assert_eq!(ring.take_meter().starved, 480);
    }

    #[test]
    fn pitch_period_removal_keeps_the_waveform_continuous() {
        let block = voice(BLOCK);
        let mut out = Vec::new();
        let removed = remove_pitch_period(&block, &mut out).expect("periodic voice repeats");
        assert_eq!(out.len(), BLOCK - removed);
        let max_step = out
            .windows(2)
            .map(|w| (i32::from(w[1]) - i32::from(w[0])).abs())
            .max()
            .unwrap();
        let orig_step = block
            .windows(2)
            .map(|w| (i32::from(w[1]) - i32::from(w[0])).abs())
            .max()
            .unwrap();
        assert!(
            max_step <= orig_step * 2,
            "click: {max_step} vs {orig_step}"
        );
    }
}
