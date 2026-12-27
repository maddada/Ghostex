//! Shared state between media producers (video/audio/cursor/clipboard) and websocket clients.

use bytes::Bytes;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Sustained weak-link duration before raising a viewer's `weak_link` flag.
/// Ghostex: the largest text (with its formatting) and picture the shared clipboard takes.
pub const MAX_COPIED_TEXT: usize = 5 << 20;
pub const MAX_COPIED_PICTURE: usize = 15 << 20;

pub const WEAK_LINK_ONSET_HOLD: Duration = Duration::from_millis(1500);
/// Sustained clear-link duration before clearing a viewer's `weak_link` flag.
pub const WEAK_LINK_CLEAR_HOLD: Duration = Duration::from_secs(3);
/// Starting bitrate cap (kbit/s) for each viewer's rate controller.
pub const START_KBPS: f64 = 8000.0;
/// Ghostex: the target (kbit/s) from which a connection counts as roomy ([`ClientLinkCtl::roomy`]).
const ROOMY_KBPS: f64 = 10_000.0;
/// Adaptive bitrate floor under sustained congestion (e.g. throttled cellular links).
pub const CELLULAR_FLOOR_KBPS: f64 = 350.0;
/// Rate (kbit/s) at or below which a viewer's link is narrow: both the rate controller's target and
/// what the link has shown it carries.
pub const NARROW_LINK_KBPS: f64 = 2200.0;
/// Rate (kbit/s) that ends narrow-link state, reached by the target through real traffic or shown
/// by the link itself.
pub const CLEAR_LINK_KBPS: f64 = 2500.0;
/// Baseline expiry for `DelayEst` when the path is uncongested (resists >10 s standing queues).
const BASE_DELAY_EXPIRY_SECS: u64 = 30;
/// How long a delivery-rate sample counts toward what the link carries.
const CAPACITY_WINDOW: Duration = Duration::from_secs(10);
/// How far back what the stream sent counts toward asking a viewer's link for its target (WebRTC's
/// application-limited region detector budgets the same half second).
const ASKING_WINDOW: Duration = Duration::from_millis(500);
/// Bytes behind a hold from which it asks the link for real work: TCP's initial window (RFC 6928),
/// what any sender may put on a path before its first answer.
const INITIAL_WINDOW_BYTES: u64 = 14_600;

pub enum Out {
    Bin(Bytes),
    /// Sound, sent with `Client::send_audio`.
    Audio(Bytes),
    Text(String),
    /// The `hello`, after which the picture starts over.
    Hello(String),
    /// Ghostex: the picture moves to the direct route, or back (`direct`).
    Direct(Option<crate::direct::Handle>),
}

pub struct Inflight {
    pub id: u32,
    pub sent: Instant,
    pub bytes: usize,
    /// [`Delivery`] as this frame went out, for the rate sample its ack gives.
    pub delivered_before: u64,
    pub delivered_at_send: Instant,
    pub flight_started: Instant,
    /// This viewer's link was not setting the stream's pace when this frame went out
    /// ([`Delivery::link_paced`]), so its sample can only raise what the link has shown.
    pub app_limited: bool,
    /// A small sharpening pass ([`Client::note_pass_sent`]).
    pub fills: bool,
}

#[cfg(test)]
impl Inflight {
    /// A frame sent on an empty link with nothing delivered before it.
    pub fn new(id: u32, sent: Instant, bytes: usize) -> Self {
        Inflight {
            id,
            sent,
            bytes,
            delivered_before: 0,
            delivered_at_send: sent,
            flight_started: sent,
            app_limited: true,
            fills: false,
        }
    }
}

/// What a viewer's link has shown it carries, from the acks of the frames sent to it.
///
/// CDXC:RemoteScreen 2026-12-22 WHY: measured as TCP and QUIC measure delivery rate for BBR
/// (draft-cheng-iccrg-delivery-rate-estimation), timed at the moments the phone had the data. A
/// sample is the link's only when the link held the stream back during it and around it, with
/// traffic behind the hold ([`Delivery::link_paced`]); any other sample can only raise the
/// estimate, as BBR treats application-limited samples (draft-ietf-ccwg-bbr §5.5.4). Snapping to the
/// bytes acked per half second, or counting any sample a hold touched, took a still screen's trickle
/// and a phone radio that waits for the next 102.4 ms beacon for the link: "Slow link" for whole
/// sessions on 12–29 ms home Wi-Fi.
pub struct Delivery {
    /// Bytes acknowledged since the viewer connected.
    pub delivered: u64,
    /// When the phone had the latest acked frame (its ack's arrival less the decode time it
    /// reported), or when a frame went out on an empty link.
    pub delivered_at: Instant,
    /// When flow control started holding a frame back for this viewer, while it still does.
    pub held_since: Option<Instant>,
    /// The last time flow control held a frame back for this viewer.
    pub held_back_at: Option<Instant>,
    /// Earlier spells of holding frames back, within the last [`ASKING_WINDOW`].
    held: VecDeque<(Instant, Instant)>,
    /// When the first frame of the current flight went out.
    pub flight_started: Instant,
    /// Frames sent in the last [`ASKING_WINDOW`]: (when, bytes).
    sent: VecDeque<(Instant, usize)>,
    /// The last small sharpening pass to arrive was slow ([`Delivery::pass_shows_link`]).
    slow_pass: bool,
    /// Samples that count: (when, kbit/s).
    samples: VecDeque<(Instant, f64)>,
    /// What the link has shown it carries (kbit/s), 0 until the first sample.
    pub capacity_kbps: f64,
    /// A paced sample of at least [`ASKING_WINDOW`] has shown the link carries no more than
    /// [`NARROW_LINK_KBPS`], and nothing since has shown more. The way back up to
    /// [`CLEAR_LINK_KBPS`] is the controller's to keep ([`ClientLinkCtl`]): a link that settled in
    /// between would otherwise turn narrow again at any one cut of the target, however much later.
    pub narrow_shown: bool,
}

impl Delivery {
    pub fn new(now: Instant) -> Self {
        Delivery {
            delivered: 0,
            delivered_at: now,
            held_since: None,
            held_back_at: None,
            held: VecDeque::new(),
            flight_started: now,
            sent: VecDeque::new(),
            slow_pass: false,
            samples: VecDeque::new(),
            capacity_kbps: 0.0,
            narrow_shown: false,
        }
    }

    /// The stream sent this viewer `bytes`.
    pub fn note_sent(&mut self, now: Instant, bytes: usize) {
        self.sent_kbps(now);
        self.sent.push_back((now, bytes));
    }

    /// What the stream has sent this viewer in the last [`ASKING_WINDOW`] (kbit/s).
    pub fn sent_kbps(&mut self, now: Instant) -> f64 {
        while self
            .sent
            .front()
            .is_some_and(|s| now.saturating_duration_since(s.0) > ASKING_WINDOW)
        {
            self.sent.pop_front();
        }
        let bytes: usize = self.sent.iter().map(|s| s.1).sum();
        bytes as f64 * 8.0 / ASKING_WINDOW.as_secs_f64() / 1000.0
    }

    /// Ends the current spell of holding frames back (a frame went out, or the link delivered all
    /// it was given).
    pub fn end_hold(&mut self, now: Instant) {
        if let Some(from) = self.held_since.take() {
            self.held.push_back((from, now));
        }
    }

    /// Whether a small sharpening pass shows what the link carries: `bytes` arrived in the `interval`
    /// it was on its way, slowly, and it went out after another one that did (`again`).
    fn pass_shows_link(&mut self, bytes: u64, interval: Duration, again: bool) -> bool {
        self.slow_pass = interval >= ASKING_WINDOW && bytes >= INITIAL_WINDOW_BYTES;
        self.slow_pass && again
    }

    /// Forgets what flow control held back.
    fn forget_holds(&mut self) {
        self.held_since = None;
        self.held.clear();
    }

    /// Everything the stream wanted to send is out.
    fn asks_no_more(&mut self) {
        self.sent.clear();
        self.forget_holds();
    }

    /// Whether this viewer's link sets the stream's pace: flow control has held its frames back for
    /// at least half of the last [`ASKING_WINDOW`], with traffic behind the hold. That is the stream
    /// sending at least [`CELLULAR_FLOOR_KBPS`], the least the controller ever sends, or
    /// [`INITIAL_WINDOW_BYTES`] or more `in_flight`: what is on the way or, as a frame goes out, that
    /// frame if it is larger, for the hold kept it back. The two are not added up, or the small
    /// changes that pile up behind a nap would pass for traffic. With less, a fast link sits idle
    /// and a hold only measures how late the phone answers: a phone's radio naps between sparse
    /// messages and wakes at a 102.4 ms beacon, or two or three, and a nap ends whatever the link
    /// carries.
    pub fn link_paced(&mut self, now: Instant, in_flight: u64) -> bool {
        let start = now.checked_sub(ASKING_WINDOW).unwrap_or(now);
        while self.held.front().is_some_and(|h| h.1 <= start) {
            self.held.pop_front();
        }
        let current = self.held_since.map(|from| (from, now));
        let held: Duration = self
            .held
            .iter()
            .copied()
            .chain(current)
            .map(|(from, to)| to.saturating_duration_since(from.max(start)))
            .sum();
        held * 2 >= ASKING_WINDOW
            && (self.sent_kbps(now) >= CELLULAR_FLOOR_KBPS || in_flight >= INITIAL_WINDOW_BYTES)
    }

    /// Adds one delivery-rate sample, taken over `interval`. One taken while flow control held
    /// frames back (the link was the limit) always counts and lowers the estimate once older ones
    /// age out; one taken while the stream had less to send counts only when it shows more than the
    /// estimate. With no sample in the window the estimate stays, so a still screen keeps what the
    /// link last showed. A paced sample of at least [`ASKING_WINDOW`] under [`NARROW_LINK_KBPS`]
    /// stands for itself: no nap lasts that long (three beacons are 307 ms), and higher samples of
    /// the last [`CAPACITY_WINDOW`] tell what the link carried before, not now.
    pub fn add_sample(&mut self, now: Instant, kbps: f64, link_limited: bool, interval: Duration) {
        if !kbps.is_finite() || kbps <= 0.0 {
            return;
        }
        while self
            .samples
            .front()
            .is_some_and(|s| now.saturating_duration_since(s.0) > CAPACITY_WINDOW)
        {
            self.samples.pop_front();
        }
        if link_limited && interval >= ASKING_WINDOW && kbps <= NARROW_LINK_KBPS {
            self.samples.clear();
            self.narrow_shown = true;
        }
        if link_limited || kbps > self.capacity_kbps {
            self.samples.push_back((now, kbps));
        }
        if let Some(max) = self.samples.iter().map(|s| s.1).reduce(f64::max) {
            self.capacity_kbps = max;
        }
        if self.capacity_kbps > NARROW_LINK_KBPS {
            self.narrow_shown = false;
        }
    }
}

/// When the stream asked a viewer's link for more than it carries ([`Client::asks_link`]), as far
/// back as a ping still on its way can have gone out.
#[derive(Default)]
pub struct Asking {
    /// Spells of asking, oldest first; the current one has no end yet.
    spells: VecDeque<(Instant, Option<Instant>)>,
    /// Round trips (ms) of the last three pings answered in the current spell that went out while
    /// the stream asked.
    rtts: VecDeque<u32>,
}

impl Asking {
    /// Whether the stream asks the link for more right now.
    pub fn now(&self) -> bool {
        self.spells.back().is_some_and(|s| s.1.is_none())
    }

    /// Whether the stream was asking when something sent at `t` went out.
    pub fn at(&self, t: Instant) -> bool {
        self.spells
            .iter()
            .rev()
            .find(|s| s.0 < t)
            .is_some_and(|s| s.1.is_none_or(|end| t <= end))
    }

    /// Notes whether the stream asks at `now`; true when a new spell of asking begins.
    fn note(&mut self, asking: bool, now: Instant) -> bool {
        if asking == self.now() {
            return false;
        }
        if !asking {
            if let Some(s) = self.spells.back_mut() {
                s.1 = Some(now);
            }
            return false;
        }
        // A ping answered now went out within the 30 s of round trips `note_ping_rtt` keeps.
        while self.spells.front().is_some_and(|s| {
            s.1.is_some_and(|end| now.saturating_duration_since(end).as_secs() > 30)
        }) {
            self.spells.pop_front();
        }
        self.spells.push_back((now, None));
        self.rtts.clear();
        true
    }
}

pub struct Client {
    pub id: u64,
    pub tx: mpsc::UnboundedSender<Out>,
    pub video: AtomicBool,
    /// What sound this viewer asked for (`audio_out::OFF`, `OPUS` or `PCM`).
    pub audio: AtomicU8,
    /// Sound frames queued and not on the socket yet.
    pub audio_queued: AtomicU32,
    pub inflight: Mutex<VecDeque<Inflight>>,
    /// The lowest ping round trip (ms) of the last 30 s: the baseline this viewer's queues are
    /// measured from.
    pub min_rtt_ms: AtomicU32,
    /// Recent link RTT (ms), median of the last 3 pings (reacts within ~1 s without decoder noise).
    pub recent_rtt_ms: AtomicU32,
    /// The lowest of the last 3 ping round trips (ms) ([`Client::rtt_floor_ms`]).
    pub recent_floor_ms: AtomicU32,
    /// When the stream asked this viewer's link for more than it carries.
    pub asking: Mutex<Asking>,
    /// Exponentially-weighted estimate of delivered bytes/sec, from acks: how much of the link the
    /// stream uses (still screens included, small sharpening passes not), not what the link carries
    /// ([`Client::delivery`]).
    pub delivered: Mutex<RateEst>,
    /// What this viewer's link has shown it carries.
    pub delivery: Mutex<Delivery>,
    pub needs_keyframe: AtomicBool,
    /// Has received a keyframe since (re)starting video.
    pub started: AtomicBool,
    /// Answered nothing for 4 s with frames on their way. It gets no picture, and counts for nothing
    /// the viewers share, until something comes from it ([`Client::heard`]).
    ///
    /// CDXC:RemoteScreen 2026-12-23 WHY: the socket of a phone that was killed or is in a tunnel can
    /// stay open until its lease ends. Sent a new keyframe right after each stall, it held everybody
    /// else's picture back for 4 s again and again.
    pub stalled: AtomicBool,
    /// A `/record` recorder inside the helper, not a viewer with a link of its own.
    pub recorder: AtomicBool,
    /// Viewer announced hardware HEVC (`co,hevc,...`) decode support.
    pub supports_hevc: AtomicBool,
    /// Optional client-requested capture pixel cap (`px,<maxPixels>`), 0 = no cap.
    pub max_pixels: AtomicU64,
    pub delay: Mutex<DelayEst>,
    /// Per-viewer rate controller and weak-link state driven strictly by this viewer's own
    /// pure network evidence (never mixed across viewers, never includes client decode time).
    pub link: Mutex<ClientLinkCtl>,
    /// Ghostex: this viewer's direct route.
    pub direct: Mutex<crate::direct::State>,
    pub direct_on: AtomicBool,
    /// Packets lost on it lately, in 1000.
    pub loss_permille: AtomicU32,
}

/// Per-viewer AIMD rate controller and weak-link state machine.
///
/// A viewer is on a narrow link when `target <= NARROW_LINK_KBPS` and the link itself has shown no
/// more than that: as congestion cuts the target ([`Delivery::capacity_kbps`]), or at any moment by
/// a long paced sample ([`Delivery::narrow_shown`]). It stays there across reading pauses and steady
/// sawtooth use until real traffic climbs `target` back to `CLEAR_LINK_KBPS` or the link shows it
/// carries that much.
#[derive(Clone, Copy, Debug)]
pub struct ClientLinkCtl {
    pub target: f64,
    pub ceiling: f64,
    pub ceiling_at: Instant,
    pub last_eval: Instant,
    pub last_dec: Instant,
    pub last_inc: Instant,
    pub slow_start: bool,
    pub pushed_down_by_network: bool,
    pub weak: bool,
    /// Which sign made the link weak the last time it became so (for the log).
    pub weak_reason: &'static str,
    weak_since: Option<Instant>,
    clear_since: Option<Instant>,
    /// See [`ClientLinkCtl::roomy`].
    roomy: bool,
}

impl ClientLinkCtl {
    pub fn new(now: Instant) -> Self {
        let past = now - Duration::from_secs(10);
        ClientLinkCtl {
            target: START_KBPS,
            ceiling: f64::MAX,
            ceiling_at: past,
            last_eval: past,
            last_dec: past,
            last_inc: past,
            slow_start: true,
            pushed_down_by_network: false,
            weak: false,
            weak_reason: "",
            weak_since: None,
            clear_since: None,
            roomy: false,
        }
    }

    /// Ghostex: whether the connection carries enough for 60 moving frames a second to look as
    /// good as 30. Either the target says so: measured on fast scrolled 4K text with the `screen`
    /// preset, 60 frames match what `superfast` gave at 30 from about 8 Mbit/s and beat it above.
    /// Or the picture is easy: frames of the size the last big ones had (`frame_bits`) fit under
    /// the target 60 times a second. The target climbs only while the content presses against it,
    /// so an easy page would otherwise stay at 30 on the fastest connection. Any congestion ends
    /// it for two seconds, and a slow link never has room.
    pub fn roomy(&mut self, frame_bits: u64, now: Instant) -> bool {
        let enough = if self.roomy { START_KBPS } else { ROOMY_KBPS };
        // Frames get smaller at 60 a second, as less moves between them, so this does not flip
        // back and forth.
        let easy = frame_bits as f64 * 60.0 / 1000.0 <= self.target;
        self.roomy = !self.weak
            && (easy || self.target >= enough)
            && now.saturating_duration_since(self.last_dec) >= Duration::from_secs(2);
        self.roomy
    }

    /// Updates this viewer's rate controller and weak-link state from its own pure-network
    /// observations: `round_trip_ms` is what an answer takes on an empty link
    /// ([`Client::round_trip`]), `loss_permille` how many packets the direct route loses,
    /// `delivered_kbps` how much the stream uses, `capacity_kbps` what the link has shown it carries
    /// (0 when unknown), `narrow_shown` that a long paced sample put it under the narrow line
    /// ([`Delivery::narrow_shown`]), `asking` whether the stream asks this viewer's link for more than
    /// it carries ([`Client::asks_link`]). Returns `(target_kbps, weak_link)`.
    ///
    /// CDXC:RemoteScreen 2026-12-23 WHY: being far away does not make a link slow. A round trip of
    /// 120 ms or more used to, whatever the link carried: a viewer 130 ms away on 40 Mbit/s was
    /// treated as slow while things moved, one at 110 ms was not. What the link carries and its
    /// queues find a slow one as soon there as nearby.
    ///
    /// CDXC:RemoteScreen 2026-12-23 WHY: a link measured under the narrow line by a paced sample of
    /// half a second or more is narrow at once, whether the stream asks at that moment or not. A
    /// link that dropped to 1.2 Mbit/s mid-session showed it with each window switch (400 KB took
    /// 2.7 s), but the ack came just as the stream stopped asking, so no queue counted and the link
    /// was never called slow in 16 of 20 simulated sessions.
    ///
    /// CDXC:RemoteScreen 2026-12-22 WHY: a queue counts (cuts the target, makes the link slow) only
    /// while the stream asks the link for more than it carries. An iPhone on home Wi-Fi had pings
    /// 80–89 ms and frames 30–120 ms behind on a nearly still screen, now and then, on a 12 ms link
    /// that carried 16 Mbit/s: a phone's radio naps when little comes for it and wakes at the next
    /// 102.4 ms beacon (Li et al., CoNEXT 2016: adaptive power save inflates idle round trips by over
    /// 100 ms and not under steady traffic), so those delays are the phone sleeping, and a smaller
    /// target would not shorten them. Under load the radio stays awake and a delay is the link's
    /// again. The same goes for packets lost on the direct route: the viewer reports them only while
    /// there is something to lose, so the last report of a scroll would go on cutting the target of a
    /// still screen.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        started: bool,
        max_kbps: f64,
        min_kbps: f64,
        recent_rtt_ms: u32,
        round_trip_ms: f64,
        ping_queue_ms: f64,
        net_queue_ms: f64,
        net_age_ms: f64,
        loss_permille: u32,
        delivered_kbps: f64,
        capacity_kbps: f64,
        narrow_shown: bool,
        asking: bool,
        now: Instant,
    ) -> (f64, bool) {
        let (ping_queue_ms, net_queue_ms, net_age_ms, loss_permille) = if asking {
            (ping_queue_ms, net_queue_ms, net_age_ms, loss_permille)
        } else {
            (0.0, 0.0, 0.0, 0)
        };
        let known_capacity = capacity_kbps.is_finite() && capacity_kbps > 0.0;
        let max = if max_kbps > 0.0 { max_kbps } else { START_KBPS };
        if self.target > max {
            self.target = max;
        }

        let link_q = net_queue_ms.max(ping_queue_ms);
        // Ghostex: on the direct route losing a few packets is normal, one in ten is a full link.
        let congested = link_q > 25.0 || net_age_ms > round_trip_ms + 65.0 || loss_permille > 100;
        let severe = link_q > 60.0 || net_age_ms > round_trip_ms + 140.0;
        let clear = link_q <= 15.0 && loss_permille <= 50;

        if started && now.saturating_duration_since(self.last_eval) >= Duration::from_millis(100) {
            self.last_eval = now;
            let dec_cooldown = if severe {
                Duration::from_millis(200)
            } else {
                Duration::from_millis(300)
            };
            // Below the usual floor only on a link that has shown it carries less than it.
            let floor = if known_capacity && capacity_kbps < min_kbps {
                min_kbps.min(CELLULAR_FLOOR_KBPS)
            } else {
                min_kbps.min(max)
            };
            if congested && now.saturating_duration_since(self.last_dec) >= dec_cooldown {
                // On a single isolated blip (`repeated_congestion == false`), take only a gentle
                // multiplicative step (`0.80–0.85x`). Once congestion repeats within 2 s (a genuine
                // bottleneck), snap ceiling/target to what the link has shown it carries.
                let repeated_congestion = self.pushed_down_by_network
                    || (!self.slow_start
                        && now.saturating_duration_since(self.last_dec) <= Duration::from_secs(2));
                let factor = if severe { 0.80 } else { 0.85 };
                let mut t = self.target * factor;
                if known_capacity
                    && (capacity_kbps >= self.target * 0.45 || (severe && repeated_congestion))
                {
                    self.ceiling = capacity_kbps;
                    self.ceiling_at = now;
                    t = t.min(capacity_kbps * factor);
                }
                self.target = t.max(floor);
                self.last_dec = now;
                self.slow_start = false;
                if self.target <= NARROW_LINK_KBPS
                    && known_capacity
                    && capacity_kbps <= NARROW_LINK_KBPS
                {
                    self.pushed_down_by_network = true;
                }
            } else if self.slow_start
                && !congested
                && clear
                && now.saturating_duration_since(self.last_inc) >= Duration::from_millis(250)
            {
                if delivered_kbps >= self.target * 0.5 {
                    self.target = (self.target * 1.5).min(max);
                    self.last_inc = now;
                }
            } else if !congested
                && clear
                && now.saturating_duration_since(self.last_dec) >= Duration::from_secs(1)
                && delivered_kbps >= self.target * 0.5
            {
                // Probe upward from the last good rate only while real traffic uses the cap.
                if now.saturating_duration_since(self.ceiling_at) >= Duration::from_secs(15) {
                    self.ceiling = f64::MAX;
                }
                if self.target < self.ceiling * 0.9
                    && now.saturating_duration_since(self.last_inc) >= Duration::from_millis(200)
                {
                    self.target = (self.target * 1.06 + 100.0)
                        .min(self.ceiling * 0.9)
                        .min(max);
                    self.last_inc = now;
                } else if self.target >= self.ceiling * 0.9
                    && now.saturating_duration_since(self.last_inc) >= Duration::from_millis(1000)
                {
                    self.target = (self.target * 1.02).min(max);
                    self.last_inc = now;
                }
            }
            if narrow_shown && self.target <= NARROW_LINK_KBPS {
                self.pushed_down_by_network = true;
            }
            if self.pushed_down_by_network
                && (self.target >= CLEAR_LINK_KBPS || capacity_kbps >= CLEAR_LINK_KBPS)
            {
                self.pushed_down_by_network = false;
            }
        }

        let narrow = self.pushed_down_by_network;
        let raw_reason = if narrow {
            Some("narrow link")
        } else if ping_queue_ms >= 50.0 {
            Some("pings 50 ms or more behind")
        } else if net_queue_ms >= 50.0 && recent_rtt_ms >= 25 {
            Some("frames 50 ms or more behind")
        } else {
            None
        };
        let raw_clear = !narrow && ping_queue_ms < 25.0 && net_queue_ms < 20.0;

        if let Some(reason) = raw_reason {
            self.clear_since = None;
            let since = *self.weak_since.get_or_insert(now);
            if !self.weak && now.saturating_duration_since(since) >= WEAK_LINK_ONSET_HOLD {
                self.weak = true;
                self.weak_reason = reason;
            }
        } else if raw_clear {
            self.weak_since = None;
            let since = *self.clear_since.get_or_insert(now);
            if self.weak && now.saturating_duration_since(since) >= WEAK_LINK_CLEAR_HOLD {
                self.weak = false;
            }
        } else {
            self.weak_since = None;
        }
        (self.target, self.weak)
    }
}

/// Send->ack delay tracking:
/// - `base_ms` / `queue_ms` tracks total send->ack excess (network + client decode).
/// - `net_base_ms` / `net_queue_ms` subtracts client-reported decode time (`a,<id>,<decodeMs>`)
///   so slow client video decoding is never misclassified as network congestion.
/// - Both decay smoothly toward 0 while the stream is idle (`inflight == 0`), so a one-off
///   spike or codec switch never stays latched after motion stops.
/// - `net_queue_ms` starts at 0 each time the stream begins to ask the link for more, and takes
///   only frames that went out while it asked ([`Asking::at`]).
///
/// CDXC:RemoteScreen 2026-12-22 WHY: acks of frames that had waited for a napping phone radio
/// while the stream asked for nothing kept `net_queue_ms` high, and it was judged the moment the
/// stream asked again, so a planned restart's keyframe or a window switch cut the target at once.
pub struct DelayEst {
    pub base_ms: f64,
    pub base_at: Instant,
    pub queue_ms: f64,
    pub net_base_ms: f64,
    pub net_base_at: Instant,
    pub net_queue_ms: f64,
    pub has_net_sample: bool,
    pub client_decode_ms: f64,
    pub last_ack_at: Instant,
}

impl DelayEst {
    pub fn new(now: Instant) -> Self {
        DelayEst {
            base_ms: f64::MAX,
            base_at: now,
            queue_ms: 0.0,
            net_base_ms: f64::MAX,
            net_base_at: now,
            net_queue_ms: 0.0,
            has_net_sample: false,
            client_decode_ms: 0.0,
            last_ack_at: now,
        }
    }

    fn decay_idle(raw: f64, last_ack_at: Instant, now: Instant, inflight: usize) -> f64 {
        if !raw.is_finite() || raw <= 0.0 {
            return 0.0;
        }
        if inflight > 0 {
            return raw;
        }
        let idle_s = now.saturating_duration_since(last_ack_at).as_secs_f64();
        if idle_s < 1.0 {
            raw
        } else if idle_s >= 5.0 {
            0.0
        } else {
            raw * 0.5_f64.powf(idle_s - 1.0)
        }
    }

    pub fn effective_queue_ms(&self, now: Instant, inflight: usize) -> f64 {
        Self::decay_idle(self.queue_ms, self.last_ack_at, now, inflight)
    }

    pub fn effective_client_decode_ms(&self, now: Instant, inflight: usize) -> f64 {
        Self::decay_idle(self.client_decode_ms, self.last_ack_at, now, inflight)
    }

    pub fn effective_net_queue_ms(
        &self,
        now: Instant,
        inflight: usize,
        fallback_ping_queue_ms: f64,
    ) -> f64 {
        if self.has_net_sample {
            Self::decay_idle(self.net_queue_ms, self.last_ack_at, now, inflight)
        } else {
            fallback_ping_queue_ms.max(0.0)
        }
    }
}

pub struct RateEst {
    pub window_start: Instant,
    pub bytes: usize,
    pub rate_bps: f64,
}

impl Client {
    pub fn send(&self, m: Out) {
        let _ = self.tx.send(m);
    }

    /// A viewer that gets the picture now, as opposed to a recording or a viewer that has stalled.
    fn watches(&self) -> bool {
        self.video.load(Ordering::Relaxed)
            && !self.recorder.load(Ordering::Relaxed)
            && !self.stalled.load(Ordering::Relaxed)
    }

    /// Something came from the viewer. Returns whether it had stalled: it then gets a whole picture
    /// again, for which the caller wakes the capture thread.
    pub fn heard(&self) -> bool {
        let back = self.stalled.swap(false, Ordering::Relaxed);
        if back {
            self.needs_keyframe.store(true, Ordering::Relaxed);
        }
        back
    }

    /// Queues one sound frame, or drops it while the connection is too slow for the ones before it,
    /// so sound cannot pile up in front of the picture and the messages.
    pub fn send_audio(&self, frame: Bytes) {
        if self.audio_queued.load(Ordering::Relaxed) >= crate::audio_out::MAX_QUEUED {
            return;
        }
        self.audio_queued.fetch_add(1, Ordering::Relaxed);
        self.send(Out::Audio(frame));
    }

    /// Pure-network excess RTT (ms) derived from WebSocket ping/pong (never includes video decode):
    /// how far even the quickest of the last three pings was behind the baseline. 0 while the picture
    /// is on the direct route: pings stay on the WebSocket, where a lost packet holds them up, and say
    /// nothing about the way the picture takes.
    pub fn ping_queue_ms(&self) -> f64 {
        if self.direct_on.load(Ordering::Relaxed) {
            return 0.0;
        }
        let recent = self.rtt_floor_ms();
        let min = self.min_rtt_ms.load(Ordering::Relaxed);
        if recent == 0 || min == 0 {
            0.0
        } else {
            recent.saturating_sub(min) as f64
        }
    }

    /// Best current link RTT (ms): recent median ping RTT, falling back to min RTT.
    pub fn current_rtt_ms(&self) -> u32 {
        let recent = self.recent_rtt_ms.load(Ordering::Relaxed);
        if recent > 0 {
            recent
        } else {
            self.min_rtt_ms.load(Ordering::Relaxed)
        }
    }

    /// The quickest of the last three ping round trips (ms): what the link's queue adds to every
    /// ping ([`Client::ping_queue_ms`]). While the stream asks the link for more, only pings that
    /// went out while it asked and came back since it began count, and until the first of them
    /// the baseline stands. Without any ping (a caller that sets the round trip itself) it is
    /// [`Client::current_rtt_ms`].
    pub fn rtt_floor_ms(&self) -> u32 {
        let asking = self.asking.lock();
        if asking.now() {
            return match (
                asking.rtts.iter().min(),
                self.min_rtt_ms.load(Ordering::Relaxed),
            ) {
                (Some(&floor), _) => floor,
                (None, 0) => self.current_rtt_ms(),
                (None, min) => min,
            };
        }
        drop(asking);
        match self.recent_floor_ms.load(Ordering::Relaxed) {
            0 => self.current_rtt_ms(),
            floor => floor,
        }
    }

    /// Keeps the viewer's ping round trips (`po,<sent>` answers, one ping every 500 ms; `sent_at`
    /// is when this one went out): the lowest of the last 30 s as the baseline, the median of the
    /// last three as the round trip the phone shows, and the lowest of the last three
    /// ([`Client::rtt_floor_ms`]) as what the link's queue adds.
    ///
    /// CDXC:RemoteScreen 2026-12-22 WHY: the link's queue is judged by the quickest of the last
    /// three pings, and while the stream asks it for more, only by pings that went out while it
    /// asked. A queue delays every ping; a phone's radio napping between messages delays only those
    /// that came while it slept, and under steady traffic it stays awake. With the median of the
    /// last three, two pings that had waited for the radio just before a scroll counted as a queue
    /// once the stream got busy and cut the target, and so did a ping sent while the stream asked
    /// for nothing and answered just after it began to ask. A ping that went out in an earlier
    /// spell of asking still counts: on a 0.5 Mbit/s link the opening keeps pings 4–7 s on the way
    /// while the stream pauses between its first pictures, and counting only pings of the current
    /// spell found that link 4 s later. LEDBAT takes a minimum over a few recent delays for the same
    /// reason (RFC 6817 §2.4.2: robust to large delay peaks, still sensitive to persistent
    /// congestion).
    pub fn note_ping_rtt(&self, rtts: &mut VecDeque<u32>, rtt: u32, sent_at: Instant) {
        rtts.push_back(rtt);
        // Keep 30 s of 500 ms pings so standing congestion (>10 s) does not erase the
        // uncongested baseline propagation RTT.
        if rtts.len() > 60 {
            rtts.pop_front();
        }
        if let Some(min) = rtts.iter().min() {
            self.min_rtt_ms.store(*min, Ordering::Relaxed);
        }
        let mut recent: Vec<u32> = rtts.iter().rev().take(3).copied().collect();
        recent.sort_unstable();
        self.recent_rtt_ms
            .store(recent[recent.len() / 2], Ordering::Relaxed);
        let floor = rtts.iter().rev().take(3).copied().min().unwrap_or(rtt);
        self.recent_floor_ms.store(floor, Ordering::Relaxed);
        let mut asking = self.asking.lock();
        if asking.now() && asking.at(sent_at) {
            asking.rtts.push_back(rtt);
            if asking.rtts.len() > 3 {
                asking.rtts.pop_front();
            }
        }
    }

    pub fn effective_queue_ms(&self, now: Instant) -> f64 {
        let inflight = self.inflight.lock().len();
        self.delay.lock().effective_queue_ms(now, inflight)
    }

    pub fn effective_net_queue_ms(&self, now: Instant) -> f64 {
        let inflight = self.inflight.lock().len();
        let ping_q = self.ping_queue_ms();
        self.delay
            .lock()
            .effective_net_queue_ms(now, inflight, ping_q)
    }

    pub fn effective_client_decode_ms(&self, now: Instant) -> f64 {
        let inflight = self.inflight.lock().len();
        self.delay.lock().effective_client_decode_ms(now, inflight)
    }

    pub fn is_weak_link(&self) -> bool {
        self.link.lock().weak
    }

    /// What this viewer's link has shown it carries (kbit/s), 0 when unknown.
    pub fn capacity_kbps(&self) -> f64 {
        self.delivery.lock().capacity_kbps
    }

    /// Puts a frame sent to this viewer in flight, with what its ack's rate sample needs.
    pub fn note_frame_sent(&self, id: u32, bytes: usize, now: Instant) {
        self.put_in_flight(id, bytes, false, now);
    }

    /// The same for a small sharpening pass, which fills what the changes leave of a tight link: it
    /// goes out only when nothing else waits, so from here on the stream asks for nothing.
    ///
    /// CDXC:RemoteScreen 2026-12-23 WHY: these passes send at the target for seconds, and on a slow
    /// link each is 100 ms or more on its way for its size alone. Counted as the stream asking for
    /// more than the link carries, that was a queue, and every pass cut the target: on a simulated
    /// 1.2 Mbit/s link 7 to 13 times a minute, down to the 350 kbit/s floor. Nor do they raise it:
    /// their delays are not judged, so nothing would stop the climb. What the link carries is
    /// measured only with a pass that takes [`ASKING_WINDOW`] or more after another that did: a phone
    /// radio's nap is shorter (counting all passes tripled the false "Slow link" on fast home Wi-Fi),
    /// and a link that hangs for a moment holds up only what is on its way just then.
    pub fn note_pass_sent(&self, id: u32, bytes: usize, now: Instant) {
        self.put_in_flight(id, bytes, true, now);
    }

    fn put_in_flight(&self, id: u32, bytes: usize, fills: bool, now: Instant) {
        let mut q = self.inflight.lock();
        let mut d = self.delivery.lock();
        if q.is_empty() {
            d.delivered_at = now;
            d.flight_started = now;
        }
        let asked = q.iter().filter(|f| !f.fills).map(|f| f.bytes as u64);
        let asked = asked.sum::<u64>().max(bytes as u64);
        let link_paced = if fills {
            d.asks_no_more();
            d.slow_pass
        } else {
            let paced = d.link_paced(now, asked);
            d.end_hold(now);
            d.note_sent(now, bytes);
            paced
        };
        q.push_back(Inflight {
            id,
            sent: now,
            bytes,
            delivered_before: d.delivered,
            delivered_at_send: d.delivered_at,
            flight_started: d.flight_started,
            app_limited: !link_paced,
            fills,
        });
    }

    /// Flow control held a frame back for this viewer: its link, not the screen, sets the pace. Behind
    /// small sharpening passes alone it waits for the stream's own filling, not for the link.
    pub fn note_held_back(&self, now: Instant) {
        let q = self.inflight.lock();
        if !q.is_empty() && q.iter().all(|f| f.fills) {
            return;
        }
        drop(q);
        let mut d = self.delivery.lock();
        d.held_since.get_or_insert(now);
        d.held_back_at = Some(now);
    }

    /// Forgets the frames in flight (a new stream, a stalled viewer, video off and on) and what flow
    /// control held back behind them: their acks no longer come, nothing is held back on an empty
    /// link, and that wait says nothing about the pace of the keyframe that goes out next.
    pub fn clear_inflight(&self) {
        let mut q = self.inflight.lock();
        q.clear();
        self.delivery.lock().forget_holds();
    }

    /// Whether the stream asks this viewer's link for more than it carries: the link holds it back
    /// ([`Delivery::link_paced`]), or the stream sent at least half its target in the last half
    /// second, the use the target itself only rises on. Small sharpening passes ask for nothing.
    pub fn asks_link(&self, target_kbps: f64, now: Instant) -> bool {
        let (in_flight, _) = self.asked_in_flight(now);
        let mut d = self.delivery.lock();
        d.link_paced(now, in_flight) || d.sent_kbps(now) >= target_kbps * 0.5
    }

    /// Runs this viewer's rate controller and weak-link state machine from its own network
    /// measurements, and logs each change of its judgement with what it saw. Returns
    /// `(target_kbps, weak_link)`.
    pub fn update_link_and_rate(&self, max_kbps: f64, min_kbps: f64, now: Instant) -> (f64, bool) {
        let started = self.started.load(Ordering::Relaxed);
        let target_kbps = self.link.lock().target;
        let asking = self.asks_link(target_kbps, now);
        if self.asking.lock().note(asking, now) {
            // A new spell of asking measures the frames' queue and the losses afresh.
            self.delay.lock().net_queue_ms = 0.0;
            self.loss_permille.store(0, Ordering::Relaxed);
        }
        let recent_rtt_ms = self.rtt_floor_ms();
        let min_rtt_ms = self.min_rtt_ms.load(Ordering::Relaxed);
        let ping_queue_ms = self.ping_queue_ms();
        let loss_permille = self.loss_permille.load(Ordering::Relaxed);
        let net_queue_ms = self.effective_net_queue_ms(now);
        let (_, age) = self.asked_in_flight(now);
        let dec_ms = self.effective_client_decode_ms(now);
        let net_age_ms = (age as f64 - dec_ms).max(0.0);
        let delivered_kbps = self.delivered.lock().rate_bps / 1000.0;
        let (capacity_kbps, narrow_shown) = {
            let d = self.delivery.lock();
            (d.capacity_kbps, d.narrow_shown)
        };
        let mut link = self.link.lock();
        let (was_weak, was_narrow) = (link.weak, link.pushed_down_by_network);
        let result = link.update(
            started,
            max_kbps,
            min_kbps,
            recent_rtt_ms,
            self.round_trip(),
            ping_queue_ms,
            net_queue_ms,
            net_age_ms,
            loss_permille,
            delivered_kbps,
            capacity_kbps,
            narrow_shown,
            asking,
            now,
        );
        let (weak, narrow, reason) = (link.weak, link.pushed_down_by_network, link.weak_reason);
        drop(link);
        // CDXC:RemoteScreen 2026-12-22 WHY: a phone showed "Slow link" for whole sessions and
        // nothing on the computer said why. Each change of the judgement is logged with what the
        // controller saw, in the helper's log (`ghostex logs --file remote-screen-helper.log`).
        if weak != was_weak || narrow != was_narrow {
            let what = match (weak != was_weak, weak, narrow != was_narrow, narrow) {
                (true, true, _, _) => format!("link slow ({reason})"),
                (true, false, _, _) => "link fine again".to_string(),
                (false, _, true, true) => "link narrow".to_string(),
                _ => "link no longer narrow".to_string(),
            };
            log::info!(
                "client {}: {what}{}: carries {:.0} kbit/s, uses {:.0}{}, target {:.0}, round trip {} ms (lowest {}), pings {:.0} ms and frames {:.0} ms behind, oldest frame {:.0} ms",
                self.id,
                if self.direct_on.load(Ordering::Relaxed) {
                    format!(" on the direct route, {loss_permille} of 1000 packets lost")
                } else {
                    String::new()
                },
                capacity_kbps,
                delivered_kbps,
                if asking { " and asks for more" } else { "" },
                result.0,
                recent_rtt_ms,
                min_rtt_ms,
                ping_queue_ms,
                net_queue_ms,
                net_age_ms
            );
        }
        result
    }

    /// One delivery-rate sample from an ack: the bytes delivered since `p` went out, over the time
    /// they were in flight (draft-cheng-iccrg-delivery-rate-estimation §3.3). Both ends of that time
    /// are when the phone had the data: an ack's arrival less the decode time the phone reports with
    /// it, which `web/src/worker.ts` counts from the frame's last part. Taking only this frame's
    /// decode out of an interval that starts at an earlier ack would leave that ack's own decode in,
    /// and the link would look faster than it is. The sample is the link's only when flow control
    /// held a frame back during it and `p` went out while the link was holding the stream back
    /// ([`Inflight::app_limited`]); `drained` says the ack left nothing of this viewer's in flight.
    ///
    /// On the direct route the time a frame waited for lost packets stays in: its bytes count whole, so
    /// the time until all of them were there does too. A link too small for the stream loses much of a
    /// picture and brings it by repairs, and without that time it would look faster than it is. Packets
    /// lost at random reach one frame in a hundred, which the highest sample of the window outweighs.
    fn note_delivery(
        &self,
        p: &Inflight,
        acked: usize,
        client_decode_ms: Option<f64>,
        drained: bool,
        now: Instant,
    ) {
        let mut d = self.delivery.lock();
        d.delivered += acked as u64;
        // No decode is longer than the frame's whole trip (QUIC bounds its peers' ack delay the
        // same way, RFC 9002 §5.3).
        let decode = client_decode_ms
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|v| Duration::from_secs_f64(v.min(3_600_000.0) / 1000.0))
            .unwrap_or_default()
            .min(now.saturating_duration_since(p.sent));
        let had_it = (now - decode).max(d.delivered_at);
        let ack_elapsed = had_it.saturating_duration_since(p.delivered_at_send);
        let send_elapsed = p.sent.saturating_duration_since(p.flight_started);
        let interval = ack_elapsed.max(send_elapsed);
        let interval_ms = interval.as_secs_f64() * 1000.0;
        d.delivered_at = had_it;
        d.flight_started = p.sent;
        if interval_ms >= 1.0 {
            let bytes = d.delivered.saturating_sub(p.delivered_before);
            let kbps = bytes as f64 * 8.0 / interval_ms;
            let link_limited = if p.fills {
                d.pass_shows_link(bytes, interval, !p.app_limited)
            } else {
                let held_during = d.held_back_at.is_some_and(|t| t >= p.delivered_at_send);
                held_during && !p.app_limited
            };
            d.add_sample(now, kbps, link_limited, interval);
        }
        if drained {
            // The link has delivered all it was given: nothing waits for it any more.
            d.end_hold(now);
        }
    }

    /// The viewer has shown frame `id`. `client_decode_ms`: how long its decoder took, `None` when it
    /// does not say. `held_ms`: how long the frame waited for lost packets (direct route only), which
    /// says nothing about how full the connection is.
    pub fn on_ack(&self, id: u32, client_decode_ms: Option<f64>, held_ms: f64) {
        self.on_ack_at(id, client_decode_ms, held_ms, Instant::now());
    }

    /// [`Client::on_ack`] at a given time (tests drive a simulated link with it).
    pub fn on_ack_at(&self, id: u32, client_decode_ms: Option<f64>, held_ms: f64, now: Instant) {
        let mut q = self.inflight.lock();
        let (mut acked, mut filled) = (0, 0);
        let mut sample = None;
        let mut newest = None;
        while let Some(f) = q.front() {
            if wrapping_le(f.id, id) {
                acked += f.bytes;
                filled += if f.fills { f.bytes } else { 0 };
                if f.id == id {
                    let ms = now.saturating_duration_since(f.sent).as_secs_f64() * 1000.0;
                    sample = Some(((ms - held_ms.max(0.0)).max(0.0), f.sent, f.fills));
                }
                newest = q.pop_front();
            } else {
                break;
            }
        }
        // Still under the in-flight lock, so no frame goes out between the ack and its sample.
        if let Some(p) = newest {
            self.note_delivery(&p, acked, client_decode_ms, q.is_empty(), now);
        }
        drop(q);
        if let Some((ms, sent, fills)) = sample {
            let asked = !fills && self.asking.lock().at(sent);
            let mut e = self.delay.lock();
            e.last_ack_at = now;
            let raw_qd = if e.base_ms.is_finite() {
                (ms - e.base_ms).max(0.0)
            } else {
                0.0
            };
            if ms < e.base_ms
                || (now.saturating_duration_since(e.base_at).as_secs() >= BASE_DELAY_EXPIRY_SECS
                    && raw_qd < 25.0)
            {
                e.base_ms = ms;
                e.base_at = now;
            }
            let qd = (ms - e.base_ms).max(0.0);
            e.queue_ms = e.queue_ms * 0.7 + qd * 0.3;

            if let Some(raw_dec) = client_decode_ms.filter(|v| v.is_finite() && *v >= 0.0) {
                // Bound reported decode time by observed send->ack elapsed time so a bogus or
                // stale number cannot zero out real network transit delay.
                let dec_ms = raw_dec.min(ms);
                e.client_decode_ms = if e.has_net_sample {
                    e.client_decode_ms * 0.7 + dec_ms * 0.3
                } else {
                    dec_ms
                };
                let net_ms = (ms - dec_ms).max(0.0);
                let prev_net_qd = if e.has_net_sample {
                    (net_ms - e.net_base_ms).max(0.0)
                } else {
                    0.0
                };
                // Refresh baseline upward only when uncongested so >10 s standing queues never
                // absorb congested RTT into `net_base_ms`.
                if !e.has_net_sample
                    || net_ms < e.net_base_ms
                    || (now.saturating_duration_since(e.net_base_at).as_secs()
                        >= BASE_DELAY_EXPIRY_SECS
                        && prev_net_qd < 25.0)
                {
                    e.net_base_ms = net_ms;
                    e.net_base_at = now;
                }
                let net_qd = (net_ms - e.net_base_ms).max(0.0);
                if asked {
                    e.net_queue_ms = if e.has_net_sample {
                        e.net_queue_ms * 0.7 + net_qd * 0.3
                    } else {
                        net_qd
                    };
                }
                e.has_net_sample = true;
            }
        }
        let mut d = self.delivered.lock();
        d.bytes += acked - filled;
        let el = now.saturating_duration_since(d.window_start).as_secs_f64();
        if el >= 0.5 {
            let r = d.bytes as f64 * 8.0 / el;
            d.rate_bps = if d.rate_bps == 0.0 {
                r
            } else {
                d.rate_bps * 0.6 + r * 0.4
            };
            d.bytes = 0;
            d.window_start = now;
        }
    }

    /// Bytes in flight and age (ms) of the oldest of them, small sharpening passes left out.
    fn asked_in_flight(&self, now: Instant) -> (u64, u128) {
        let q = self.inflight.lock();
        let mut asked = q.iter().filter(|f| !f.fills).peekable();
        let age = asked
            .peek()
            .map_or(0, |f| now.saturating_duration_since(f.sent).as_millis());
        (asked.map(|f| f.bytes as u64).sum(), age)
    }

    /// The picture takes another way from here on: this viewer starts over, as a new one does, for how
    /// full the last way was and what it carried say nothing about this one. Only a link that was
    /// narrow keeps its target: it may have been its lost packets or the link itself, and a whole
    /// picture sized for a new viewer's 8 Mbit/s would stall the second kind. The first is back up
    /// after about a second of traffic.
    pub fn new_path(&self) {
        let now = Instant::now();
        self.clear_inflight();
        *self.delay.lock() = DelayEst::new(now);
        *self.delivery.lock() = Delivery::new(now);
        *self.asking.lock() = Asking::default();
        self.loss_permille.store(0, Ordering::Relaxed);
        let mut link = self.link.lock();
        let mut fresh = ClientLinkCtl::new(now);
        if link.pushed_down_by_network {
            fresh.target = link.target;
        }
        *link = fresh;
    }

    /// Smallest round trip (ms), with the time one more takes on the direct route, where a lost
    /// packet is sent again.
    pub fn round_trip(&self) -> f64 {
        let rtt = match self.min_rtt_ms.load(Ordering::Relaxed) {
            0 => 40,
            r => r,
        } as f64;
        if self.direct_on.load(Ordering::Relaxed) {
            rtt * 2.0 + 20.0
        } else {
            rtt
        }
    }

    /// Frames in flight and age of the oldest unacknowledged one.
    pub fn backlog(&self) -> (usize, u128) {
        self.backlog_at(Instant::now())
    }

    /// [`Client::backlog`] at a given time.
    pub fn backlog_at(&self, now: Instant) -> (usize, u128) {
        let q = self.inflight.lock();
        (
            q.len(),
            q.front()
                .map(|f| now.saturating_duration_since(f.sent).as_millis())
                .unwrap_or(0),
        )
    }
}

/// A non-blocking, close-on-exec pipe for waking a thread that polls file descriptors
/// (`pipe2` with those flags, which macOS lacks).
#[cfg(unix)]
pub fn wake_pipe() -> nix::Result<(std::os::fd::OwnedFd, std::os::fd::OwnedFd)> {
    use nix::fcntl::{fcntl, FcntlArg, FdFlag, OFlag};
    let (r, w) = nix::unistd::pipe()?;
    for fd in [&r, &w] {
        fcntl(fd, FcntlArg::F_SETFL(OFlag::O_NONBLOCK))?;
        fcntl(fd, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC))?;
    }
    Ok((r, w))
}

/// Something `wait_any` can wait for: a file descriptor on Unix, a handle on Windows.
#[cfg(unix)]
pub type Waitable<'a> = std::os::fd::BorrowedFd<'a>;
#[cfg(windows)]
pub type Waitable<'a> = std::os::windows::io::BorrowedHandle<'a>;

/// Wakes a thread blocked in `wait_any`: a pipe on Unix, an event on Windows.
pub struct Wake {
    #[cfg(unix)]
    r: std::os::fd::OwnedFd,
    #[cfg(unix)]
    w: std::os::fd::OwnedFd,
    #[cfg(windows)]
    event: std::os::windows::io::OwnedHandle,
}

impl Wake {
    #[cfg(unix)]
    pub fn new() -> std::io::Result<Self> {
        let (r, w) = wake_pipe()?;
        Ok(Wake { r, w })
    }

    #[cfg(windows)]
    pub fn new() -> std::io::Result<Self> {
        use std::os::windows::io::FromRawHandle;
        // Manual reset: signalled until drained, however many wakes came in between.
        let h = unsafe { windows::Win32::System::Threading::CreateEventW(None, true, false, None) }
            .map_err(std::io::Error::other)?;
        Ok(Wake {
            event: unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(h.0) },
        })
    }

    pub fn signal(&self) {
        #[cfg(unix)]
        let _ = nix::unistd::write(&self.w, &[1u8]);
        #[cfg(windows)]
        unsafe {
            use std::os::windows::io::AsRawHandle;
            let _ = windows::Win32::System::Threading::SetEvent(
                windows::Win32::Foundation::HANDLE(self.event.as_raw_handle()),
            );
        }
    }

    pub fn drain(&self) {
        #[cfg(unix)]
        {
            let mut buf = [0u8; 64];
            while matches!(nix::unistd::read(&self.r, &mut buf), Ok(n) if n > 0) {}
        }
        #[cfg(windows)]
        unsafe {
            use std::os::windows::io::AsRawHandle;
            let _ = windows::Win32::System::Threading::ResetEvent(
                windows::Win32::Foundation::HANDLE(self.event.as_raw_handle()),
            );
        }
    }

    pub fn waitable(&self) -> Waitable<'_> {
        #[cfg(unix)]
        return std::os::fd::AsFd::as_fd(&self.r);
        #[cfg(windows)]
        return std::os::windows::io::AsHandle::as_handle(&self.event);
    }
}

/// Blocks until one of `w` is ready or `timeout_ms` passes (negative: no timeout).
pub fn wait_any(w: &[Waitable], timeout_ms: i32) {
    #[cfg(unix)]
    {
        use nix::poll::{poll, PollFd, PollFlags, PollTimeout};
        let mut p: Vec<PollFd> = w
            .iter()
            .map(|&fd| PollFd::new(fd, PollFlags::POLLIN))
            .collect();
        let _ = poll(
            &mut p,
            PollTimeout::try_from(timeout_ms).unwrap_or(PollTimeout::NONE),
        );
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        let hs: Vec<HANDLE> = w.iter().map(|h| HANDLE(h.as_raw_handle())).collect();
        let ms = if timeout_ms < 0 {
            windows::Win32::System::Threading::INFINITE
        } else {
            timeout_ms as u32
        };
        unsafe { windows::Win32::System::Threading::WaitForMultipleObjects(&hs, false, ms) };
    }
}

fn wrapping_le(a: u32, b: u32) -> bool {
    b.wrapping_sub(a) < 0x8000_0000
}

#[derive(Default)]
pub struct Stats {
    pub captured: AtomicU64,
    pub encoded: AtomicU64,
    pub bytes: AtomicU64,
    pub encode_us: AtomicU64,
    pub grab_us: AtomicU64,
    pub convert_us: AtomicU64,
    pub flow_blocked: AtomicU64,
    /// Ghostex: about how many bits a frame takes while big areas move.
    pub big_frame_bits: AtomicU64,
    pub paintovers: AtomicU64,
    pub keyframes: AtomicU64,
    pub refines: AtomicU64,
    pub damage_wait_us: AtomicU64,
    pub send_lat_us: AtomicU64,
}

#[cfg(target_os = "macos")]
pub type PlatformDisplayRequest = crate::mac::DisplayRequest;
#[cfg(target_os = "linux")]
pub type PlatformDisplayRequest = crate::linux::DisplayRequest;

pub struct Hub {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub display_req: Mutex<Option<PlatformDisplayRequest>>,
    /// Connections older than this may no longer inject input after a display switch.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub input_floor: AtomicU64,
    pub clients: Mutex<Vec<Arc<Client>>>,
    pub next_id: AtomicU64,
    pub stats: Stats,
    pub width: AtomicU32,
    pub height: AtomicU32,
    /// Encoded stripes as (y, height).
    pub stripes: Mutex<Vec<(u32, u32)>>,
    /// Adaptive bitrate cap applied by the encoder (kbit/s).
    pub target_kbps: AtomicU32,
    /// Last cursor message, replayed to new clients.
    pub cursor: Mutex<Option<Bytes>>,
    /// Wakes the capture thread (acks, joins, keyframe requests).
    pub waker: Wake,
    pub input: Mutex<Option<std::sync::mpsc::Sender<crate::input::InputEvent>>>,
    /// Ghostex: what the viewers were told of last, so that a program that copies the same thing
    /// twice is heard once. Nothing once a viewer copied, whose copy is newer.
    last_clipboard: Mutex<Option<u64>>,
    /// Desktop size a client asked for (dynamic resolution), applied by the video thread.
    pub resize_req: Mutex<Option<(u32, u32)>>,
    /// Set when a viewer lowers or clears its capture pixel cap (`px,<maxPixels>`), triggering
    /// a seamless capture pipeline rebuild at the new scale.
    pub pixel_cap_rebuild: AtomicBool,
    /// Largest desktop size (Some when dynamic resolution is on).
    pub resize_max: Mutex<Option<(u32, u32)>>,
    /// Server settings sent in every `hello` besides the geometry (audio, files, ...).
    pub hello_extra: Mutex<serde_json::Map<String, serde_json::Value>>,
    /// Screenshot requests, answered by the capture thread with the current screen.
    pub snapshots: Mutex<Vec<tokio::sync::oneshot::Sender<Arc<crate::record::Snapshot>>>>,
    /// Number of active `/record` MP4 recorders requiring H.264 (`avcC`) output.
    pub active_recorders: AtomicU32,
    /// When each part of the screen last changed (`/wait`).
    pub activity: crate::wait::Activity,
    /// When the stream last sent a big change (a quarter of the picture or more), the motion a
    /// weak link's lower bitrate shows on.
    pub big_motion_at: Mutex<Option<Instant>>,
}

impl Hub {
    pub fn new() -> Arc<Self> {
        Arc::new(Hub {
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            display_req: Mutex::new(None),
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            input_floor: AtomicU64::new(0),
            clients: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(1),
            stats: Stats::default(),
            width: AtomicU32::new(0),
            height: AtomicU32::new(0),
            target_kbps: AtomicU32::new(0),
            stripes: Mutex::new(Vec::new()),
            cursor: Mutex::new(None),
            waker: Wake::new().expect("wake"),
            input: Mutex::new(None),
            last_clipboard: Mutex::new(None),
            resize_req: Mutex::new(None),
            pixel_cap_rebuild: AtomicBool::new(false),
            resize_max: Mutex::new(None),
            hello_extra: Mutex::new(serde_json::Map::new()),
            snapshots: Mutex::new(Vec::new()),
            active_recorders: AtomicU32::new(0),
            activity: Default::default(),
            big_motion_at: Mutex::new(None),
        })
    }

    pub fn wake(&self) {
        self.waker.signal();
    }

    pub fn drain_wake(&self) {
        self.waker.drain();
    }

    pub fn add_client(&self, tx: mpsc::UnboundedSender<Out>) -> Arc<Client> {
        let c = Arc::new(Client {
            id: self.next_id.fetch_add(1, Ordering::Relaxed),
            tx,
            video: AtomicBool::new(false),
            audio: AtomicU8::new(crate::audio_out::OFF),
            audio_queued: AtomicU32::new(0),
            inflight: Mutex::new(VecDeque::new()),
            min_rtt_ms: AtomicU32::new(0),
            recent_rtt_ms: AtomicU32::new(0),
            recent_floor_ms: AtomicU32::new(0),
            asking: Mutex::new(Asking::default()),
            delivered: Mutex::new(RateEst {
                window_start: Instant::now(),
                bytes: 0,
                rate_bps: 0.0,
            }),
            needs_keyframe: AtomicBool::new(true),
            started: AtomicBool::new(false),
            stalled: AtomicBool::new(false),
            recorder: AtomicBool::new(false),
            supports_hevc: AtomicBool::new(false),
            max_pixels: AtomicU64::new(0),
            delay: Mutex::new(DelayEst::new(Instant::now())),
            delivery: Mutex::new(Delivery::new(Instant::now())),
            link: Mutex::new(ClientLinkCtl::new(Instant::now())),
            direct: Mutex::default(),
            direct_on: AtomicBool::new(false),
            loss_permille: AtomicU32::new(0),
        });
        self.clients.lock().push(c.clone());
        c
    }

    /// Computes the shared capture pixel cap requested by active video viewers (`px,<maxPixels>`).
    ///
    /// Never lets a single slow viewer shrink the shared capture pipeline while another active
    /// viewer wants full resolution: lowers the shared cap only when every active video viewer
    /// requested a cap (including the single-viewer case), using the largest cap among them. A
    /// recording takes the picture at any size.
    pub fn desired_client_max_pixels(&self) -> Option<u64> {
        let caps: Vec<u64> = self
            .clients
            .lock()
            .iter()
            .filter(|c| c.watches())
            .map(|c| c.max_pixels.load(Ordering::Relaxed))
            .collect();
        if !caps.is_empty() && caps.iter().all(|&px| px > 0) {
            caps.into_iter().max()
        } else {
            None
        }
    }

    /// Applies `desired_client_max_pixels()` to the platform capturer and schedules a pipeline
    /// rebuild if the scale changed.
    pub fn sync_client_max_pixels(&self) {
        // A new size ends a recording, so while only recordings are left the size stays.
        if self.active_recorders.load(Ordering::Relaxed) > 0
            && !self.clients.lock().iter().any(|c| c.watches())
        {
            return;
        }
        let cap = self.desired_client_max_pixels();
        #[cfg(target_os = "macos")]
        let changed = crate::mac::set_max_pixels_cap(cap);
        #[cfg(target_os = "linux")]
        let changed = crate::linux::set_max_pixels_cap(cap);
        #[cfg(target_os = "windows")]
        let changed = crate::win::set_max_pixels_cap(cap);
        if changed {
            self.pixel_cap_rebuild.store(true, Ordering::Relaxed);
            self.wake();
        }
    }

    pub fn remove_client(&self, id: u64) {
        self.clients.lock().retain(|c| c.id != id);
        self.sync_client_max_pixels();
        self.wake();
    }

    pub fn video_clients(&self) -> Vec<Arc<Client>> {
        self.clients
            .lock()
            .iter()
            .filter(|c| c.video.load(Ordering::Relaxed) && !c.stalled.load(Ordering::Relaxed))
            .cloned()
            .collect()
    }

    /// Ghostex: text copied on this desktop, with its formatting when it has one. Both together
    /// stay within what the clipboard shares as text; formatting that is larger stays here.
    pub fn send_copied_text(&self, text: &str, html: Option<&str>) {
        if text.is_empty() {
            return;
        }
        if text.len() > MAX_COPIED_TEXT {
            return self.send_copy_too_large();
        }
        // Formatting that would make it too large stays here, and the text goes.
        let html =
            html.filter(|html| !html.is_empty() && html.len() + text.len() <= MAX_COPIED_TEXT);
        if !self.is_new_copy(&(text, html)) {
            return;
        }
        let mut message = serde_json::json!({ "t": "clip", "d": text });
        if let Some(html) = html {
            message["html"] = html.into();
        }
        let message = message.to_string();
        self.broadcast(|| Out::Text(message.clone()));
    }

    /// Ghostex: a PNG that was copied on this desktop.
    pub fn send_copied_picture(&self, png: &[u8]) {
        if png.is_empty() {
            return;
        }
        if png.len() > MAX_COPIED_PICTURE {
            return self.send_copy_too_large();
        }
        if !self.is_new_copy(&png) {
            return;
        }
        let mut message = Vec::with_capacity(1 + png.len());
        message.push(0x04);
        message.extend_from_slice(png);
        let message = Bytes::from(message);
        self.broadcast(|| Out::Bin(message.clone()));
    }

    /// Ghostex: what was copied on this desktop stays there, and the viewers say so.
    pub fn send_copy_too_large(&self) {
        *self.last_clipboard.lock() = None;
        self.broadcast(|| Out::Text(r#"{"t":"clipTooLarge"}"#.into()));
    }

    /// Ghostex: this desktop's clipboard has a viewer's copy now.
    pub fn viewer_copied(&self) {
        *self.last_clipboard.lock() = None;
    }

    fn is_new_copy(&self, copy: &impl std::hash::Hash) -> bool {
        use std::hash::Hasher;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        copy.hash(&mut hasher);
        let copy = Some(hasher.finish());
        let mut last = self.last_clipboard.lock();
        let new = *last != copy;
        *last = copy;
        new
    }

    /// Sends one client the `hello` message. Built under the client lock, as `allow_audio` sends
    /// its message, so a hello never brings back an older answer about sound.
    pub fn send_hello(&self, c: &Client) {
        let _clients = self.clients.lock();
        c.send(Out::Hello(self.hello()));
    }

    /// The `hello` message: current geometry plus the server's settings.
    fn hello(&self) -> String {
        let mut m = self.hello_extra.lock().clone();
        m.insert("t".into(), "hello".into());
        // Ghostex: takes `cf` (formatted text) and sends the `html` of a `clip`.
        m.insert("clipHtml".into(), true.into());
        if !crate::audio_out::allowed() {
            m.insert("audio".into(), false.into());
        }
        if !crate::mic::allowed() {
            m.insert("mic".into(), false.into());
        }
        m.insert("w".into(), self.width.load(Ordering::Relaxed).into());
        m.insert("h".into(), self.height.load(Ordering::Relaxed).into());
        m.insert("stripes".into(), serde_json::json!(*self.stripes.lock()));
        #[cfg(target_os = "macos")]
        if let Some(source) = crate::mac::capture_source_info() {
            m.insert("source".into(), source);
        }
        serde_json::Value::Object(m).to_string()
    }

    /// After the stream restarts (new size): every client needs the new geometry and
    /// a keyframe, and acks for the old stream's frames no longer apply.
    pub fn restart_clients(&self) {
        let clients = self.clients.lock();
        let hello = self.hello();
        for c in clients.iter() {
            c.clear_inflight();
            c.started.store(false, Ordering::Relaxed);
            c.needs_keyframe.store(true, Ordering::Relaxed);
            c.send(Out::Hello(hello.clone()));
        }
    }

    pub fn broadcast(&self, m: impl Fn() -> Out) {
        for c in self.clients.lock().iter() {
            c.send(m());
        }
    }

    /// Share the admission lock with input senders, so the barrier cannot overtake input.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub fn pause_display_input(&self, id: u32, client: u64) -> Option<PlatformDisplayRequest> {
        let mut input = self.input.lock();
        if client < self.input_floor.load(Ordering::Relaxed) {
            return None;
        }
        let sender = input.take()?;
        let (done, ready) = std::sync::mpsc::channel();
        if sender
            .send(crate::input::InputEvent::DisplayBarrier(done))
            .is_err()
        {
            *input = Some(sender);
            return None;
        }
        self.input_floor
            .store(self.next_id.load(Ordering::Relaxed), Ordering::Relaxed);
        // Retire their subscriptions too: an old client ignoring close must not
        // stall flow control for the replacement connections.
        for client in self.clients.lock().drain(..) {
            client.send(Out::Text("{\"t\":\"close\"}".into()));
        }
        Some(PlatformDisplayRequest { id, sender, ready })
    }
}
