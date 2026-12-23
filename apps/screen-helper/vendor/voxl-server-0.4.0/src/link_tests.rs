//! The per-viewer link controller watching a simulated viewer: a bottleneck that delivers the
//! socket's bytes in order, a phone that decodes frames one after another, acks them and answers
//! pings at once (behind its own microphone audio on the way up), optionally with Wi-Fi power save
//! on the phone, and the stream's real bookkeeping (`Client::note_frame_sent`, `on_ack_at`,
//! `note_ping_rtt`, flow control's `note_held_back`).

use super::telemetry::{
    picture_simplified, rate_falls_short, update_clients_link_and_rate, SIMPLIFIED_HOLD,
};
use super::{motion_limit, MOTION_FPS, ROOMY_MOTION_FPS};
use crate::hub::{Client, ClientLinkCtl, Delivery, Hub, CLEAR_LINK_KBPS};
use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A frame the capture loop sends at `at_ms` (keyframes skip flow control).
#[derive(Clone, Copy)]
struct Frame {
    at_ms: u64,
    bytes: usize,
    key: bool,
}

#[derive(Clone, Copy)]
struct Link {
    /// Bottleneck rate toward the phone (bit/s) until `then_at_ms`, then `then_bps`.
    down_bps: f64,
    then_at_ms: u64,
    then_bps: f64,
    /// One-way propagation (ms).
    one_way_ms: f64,
    /// The phone's way up (bit/s), shared by its microphone, acks and ping answers.
    up_bps: f64,
    /// The phone's Wi-Fi power save, if its radio naps.
    naps: Option<Naps>,
    /// The picture is on the direct route, where every so many frames one waits this long (ms) for a
    /// lost packet, and the ones behind it wait with it.
    repairs: Option<(u32, f64)>,
}

impl Link {
    fn new(down_mbps: f64, rtt_ms: f64) -> Self {
        Link {
            down_bps: down_mbps * 1e6,
            then_at_ms: u64::MAX,
            then_bps: 0.0,
            one_way_ms: rtt_ms / 2.0,
            up_bps: 20e6,
            naps: None,
            repairs: None,
        }
    }
}

/// Wi-Fi power save on the phone (adaptive PSM): the radio stays awake for `awake_ms` after it last
/// sent or received something, then sleeps. Meanwhile the access point keeps what comes for the
/// phone and hands it over when the radio wakes to listen, at every `beacons`-th beacon (102.4 ms
/// apart); to send, the phone wakes at once. Measured on phones: one beacon interval, awake 40 to
/// 400 ms (Li et al., CoNEXT 2016), 20 to 25 ms on an iPhone, power save adding up to 300 ms (Pyles
/// et al., UbiComp 2012).
#[derive(Clone, Copy)]
struct Naps {
    beacons: u32,
    awake_ms: f64,
}

const BEACON_MS: f64 = 102.4;

struct Scenario {
    link: Link,
    frames: Vec<Frame>,
    /// While the person scrolls (`from..to` ms) the encoder sends a frame at the current target
    /// every 33 ms, as flow control lets it.
    scrolling: Vec<(u64, u64)>,
    /// While the Voice panel streams the phone's microphone (`from..to` ms): 16-bit 48 kHz PCM in
    /// 20 ms chunks, what a web view without WebCodecs audio sends.
    microphone: Option<(u64, u64)>,
    total_ms: u64,
}

/// One look at the viewer's link, every 100 ms.
#[derive(Clone, Copy, Debug)]
struct Sample {
    ms: u64,
    weak: bool,
    narrow: bool,
    target_kbps: u32,
    capacity_kbps: u32,
}

struct Trace(Vec<Sample>);

impl Trace {
    fn first_weak_ms(&self) -> Option<u64> {
        self.0.iter().find(|s| s.weak).map(|s| s.ms)
    }
    fn first_narrow_ms(&self) -> Option<u64> {
        self.0.iter().find(|s| s.narrow).map(|s| s.ms)
    }
    fn weak_at(&self, ms: u64) -> bool {
        self.at(ms).weak
    }
    fn weak_all_through(&self, from: u64, to: u64) -> bool {
        self.0
            .iter()
            .filter(|s| (from..to).contains(&s.ms))
            .all(|s| s.weak)
    }
    fn weak_anywhere_in(&self, from: u64, to: u64) -> bool {
        self.0
            .iter()
            .filter(|s| (from..to).contains(&s.ms))
            .any(|s| s.weak)
    }
    /// The last look at or before `ms`.
    fn at(&self, ms: u64) -> Sample {
        *self.0.iter().rev().find(|s| s.ms <= ms).unwrap()
    }
    fn last(&self) -> Sample {
        *self.0.last().unwrap()
    }
    fn lowest_target_in(&self, from: u64, to: u64) -> u32 {
        self.0
            .iter()
            .filter(|s| (from..to).contains(&s.ms))
            .map(|s| s.target_kbps)
            .min()
            .unwrap()
    }
}

fn run(s: &Scenario) -> Trace {
    let t0 = Instant::now();
    let at = |ms: f64| t0 + Duration::from_secs_f64(ms / 1000.0);
    let hub = Hub::new();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let c: Arc<Client> = hub.add_client(tx);
    c.video.store(true, Ordering::Relaxed);
    let link = s.link;
    c.direct_on.store(link.repairs.is_some(), Ordering::Relaxed);

    let (mut down_free, mut up_free, mut decoder_free) = (0.0f64, 0.0f64, 0.0f64);
    // Until when the phone's radio stays awake (always, without power save).
    let mut awake_until = if link.naps.is_some() { 0.0 } else { f64::MAX };
    // When all frames so far are whole.
    let mut repaired = 0.0f64;
    // Server-side arrivals: (ms, frame id, reported decode ms and wait for repairs) and (ms, ping
    // sent ms).
    let mut acks: VecDeque<(f64, u32, f64, f64)> = VecDeque::new();
    let mut pongs: VecDeque<(f64, f64)> = VecDeque::new();
    let mut rtts: VecDeque<u32> = VecDeque::new();
    let mut pending: VecDeque<Frame> = s.frames.iter().copied().collect();
    let (mut next_id, mut next_scroll_ms) = (0u32, 0u64);
    let mut samples = Vec::new();

    for ms in 0..=s.total_ms {
        let now_ms = ms as f64;
        let now = at(now_ms);
        let down_bps = if ms >= link.then_at_ms {
            link.then_bps
        } else {
            link.down_bps
        };
        // The way down: the message reaches the access point behind what is already on the link,
        // and the phone has it as soon as its radio is awake for it.
        let down = |bytes: usize, free: &mut f64, awake_until: &mut f64| -> f64 {
            let first = now_ms.max(*free) + link.one_way_ms;
            *free = now_ms.max(*free) + bytes as f64 * 8.0 / down_bps * 1000.0;
            let last = *free + link.one_way_ms;
            let Some(naps) = link.naps else {
                return last;
            };
            let woke = if first <= *awake_until {
                first
            } else {
                let wake_every = BEACON_MS * naps.beacons as f64;
                (first / wake_every).ceil() * wake_every
            };
            let had = last.max(woke);
            *awake_until = awake_until.max(had + naps.awake_ms);
            had
        };
        // The phone's way up: a message leaves at `send_ms` behind what is already going up, the
        // radio waking for it.
        let up = |send_ms: f64, bytes: usize, free: &mut f64, awake_until: &mut f64| -> f64 {
            if let Some(naps) = link.naps {
                *awake_until = awake_until.max(send_ms + naps.awake_ms);
            }
            *free = send_ms.max(*free) + bytes as f64 * 8.0 / link.up_bps * 1000.0;
            *free + link.one_way_ms
        };
        if s.microphone.is_some_and(|(a, b)| (a..b).contains(&ms)) && ms % 20 == 0 {
            // 960 samples of 16-bit PCM and the message's type byte.
            up(now_ms, 1_921, &mut up_free, &mut awake_until);
        }
        while acks.front().is_some_and(|a| a.0 <= now_ms) {
            let (_, id, decode, held) = acks.pop_front().unwrap();
            c.on_ack_at(id, Some(decode), held, now);
        }
        while pongs.front().is_some_and(|p| p.0 <= now_ms) {
            let (back, sent) = pongs.pop_front().unwrap();
            c.note_ping_rtt(&mut rtts, ((back - sent).round() as u32).max(1), at(sent));
        }
        if ms % 500 == 0 {
            let reached = down(60, &mut down_free, &mut awake_until);
            pongs.push_back((up(reached, 20, &mut up_free, &mut awake_until), now_ms));
        }
        // The capture loop's telemetry, every 500 ms or a little more (it waits up to 100 ms).
        if ms % 550 == 275 {
            down(250, &mut down_free, &mut awake_until);
        }
        let mut send = |bytes: usize, key: bool| {
            next_id = next_id.wrapping_add(1);
            if key {
                c.started.store(true, Ordering::Relaxed);
            }
            c.note_frame_sent(next_id, bytes, now);
            let came = down(bytes, &mut down_free, &mut awake_until);
            let lost = link.repairs.filter(|(every, _)| next_id % every == 0);
            repaired = repaired.max(came + lost.map_or(0.0, |(_, wait)| wait));
            let decode = if bytes > 50_000 { 18.0 } else { 4.0 };
            decoder_free = repaired.max(decoder_free) + decode;
            let back = up(decoder_free, 20, &mut up_free, &mut awake_until);
            acks.push_back((back, next_id, decoder_free - repaired, repaired - came));
        };
        while let Some(f) = pending.front().copied() {
            if f.at_ms > ms || (!f.key && !flow_ok(&c, now)) {
                break;
            }
            pending.pop_front();
            send(f.bytes, f.key);
        }
        if s.scrolling.iter().any(|&(a, b)| (a..b).contains(&ms))
            && ms >= next_scroll_ms
            && flow_ok(&c, now)
        {
            let target = hub.target_kbps.load(Ordering::Relaxed) as f64;
            send((target * 1000.0 / 8.0 / 30.0) as usize, false);
            next_scroll_ms = ms + 33;
        }
        if ms % 10 == 0 {
            let weak =
                update_clients_link_and_rate(&hub, std::slice::from_ref(&c), 30_000, 2_000, now);
            if ms % 100 == 0 {
                samples.push(Sample {
                    ms,
                    weak,
                    narrow: c.link.lock().pushed_down_by_network,
                    target_kbps: hub.target_kbps.load(Ordering::Relaxed),
                    capacity_kbps: c.capacity_kbps() as u32,
                });
            }
        }
    }
    Trace(samples)
}

/// The capture loop's flow control (`video.rs` `flow_ok`) for one viewer.
fn flow_ok(c: &Client, now: Instant) -> bool {
    let (n, age) = c.backlog_at(now);
    if n == 0 {
        return true;
    }
    let low_bw = c.link.lock().target < 2500.0;
    let rtt = c.round_trip();
    let interval_ms = 1000.0 / 60.0;
    let max_n = if low_bw {
        (((rtt + 25.0) / interval_ms).ceil() as usize + 1).clamp(2, 8)
    } else {
        (((rtt + 40.0) / interval_ms).ceil() as usize + 2).clamp(3, 40)
    };
    let max_age = rtt as u128 + if low_bw { 70 } else { 100 };
    if n >= max_n || age > max_age {
        c.note_held_back(now);
        return false;
    }
    true
}

/// Opening the screen (an H.264 keyframe, the switch to HEVC with another, three sharpening
/// passes) and, at each of `switches`, another window coming up (a big change and its sharpening
/// passes).
fn opening_and_switches(switches: &[u64]) -> Vec<Frame> {
    let mut frames = vec![
        Frame {
            at_ms: 50,
            bytes: 300_000,
            key: true,
        },
        Frame {
            at_ms: 66,
            bytes: 200_000,
            key: true,
        },
        Frame {
            at_ms: 216,
            bytes: 150_000,
            key: false,
        },
        Frame {
            at_ms: 366,
            bytes: 150_000,
            key: false,
        },
        Frame {
            at_ms: 516,
            bytes: 150_000,
            key: false,
        },
    ];
    for &at in switches {
        frames.push(Frame {
            at_ms: at,
            bytes: 400_000,
            key: false,
        });
        for k in 1..=3 {
            frames.push(Frame {
                at_ms: at + 150 * k,
                bytes: 150_000,
                key: false,
            });
        }
    }
    frames
}

/// [`opening_and_switches`], then a still screen with a small animation (a spinner every 250 ms).
fn still_screen(switches: &[u64], total_ms: u64) -> Vec<Frame> {
    let mut frames = opening_and_switches(switches);
    let mut t = 1_000;
    while t < total_ms {
        if !switches.iter().any(|&at| (at..at + 600).contains(&t)) {
            frames.push(Frame {
                at_ms: t,
                bytes: 3_000,
                key: false,
            });
        }
        t += 250;
    }
    frames.sort_by_key(|f| f.at_ms);
    frames
}

/// [`opening_and_switches`], then a nearly still screen: a 1.6 KB spinner every 250 ms, and every
/// 1.5 s someone types, four 1.2 KB changes 30 ms apart (the letters and the caret).
fn nearly_still(switches: &[u64], total_ms: u64) -> Vec<Frame> {
    let mut frames = opening_and_switches(switches);
    let quiet = |t: u64| !switches.iter().any(|&at| (at..at + 600).contains(&t));
    for t in (1_000..total_ms).step_by(250).filter(|&t| quiet(t)) {
        frames.push(Frame {
            at_ms: t,
            bytes: 1_600,
            key: false,
        });
    }
    for t in (1_100..total_ms).step_by(1_500).filter(|&t| quiet(t)) {
        for k in 0..4 {
            frames.push(Frame {
                at_ms: t + 30 * k,
                bytes: 1_200,
                key: false,
            });
        }
    }
    frames.sort_by_key(|f| f.at_ms);
    frames
}

/// "20 ms · Slow link" all the time on home Wi-Fi with a good picture: opening the screen and
/// bringing up another window pushed the target under the narrow-link rate, snapped to what a still
/// screen sends, and nothing on a still screen could lift it again.
#[test]
fn opening_the_screen_and_a_window_switch_on_home_wifi_never_count_as_a_slow_link() {
    for (mbps, rtt) in [(30.0, 20.0), (12.0, 24.0), (8.0, 28.0)] {
        let trace = run(&Scenario {
            link: Link::new(mbps, rtt),
            frames: still_screen(&[8_000, 30_000], 60_000),
            scrolling: vec![],
            microphone: None,
            total_ms: 60_000,
        });
        assert_eq!(
            trace.first_weak_ms(),
            None,
            "{mbps} Mbit/s, {rtt} ms: weak from {:?} ms",
            trace.first_weak_ms()
        );
        // What the link carried is known from the first frames and is the link's, not the spinner's.
        let carried = trace.last().capacity_kbps as f64;
        assert!(
            carried >= mbps * 1000.0 * 0.5,
            "{mbps} Mbit/s link measured at {carried} kbit/s"
        );
    }
}

/// The Voice panel sends the phone's microphone up the same socket the acks and ping answers
/// take; on a home link it must not make the picture's link look slow.
#[test]
fn the_phone_microphone_beside_the_picture_does_not_make_the_link_slow() {
    let mut link = Link::new(12.0, 24.0);
    link.up_bps = 5e6;
    let trace = run(&Scenario {
        link,
        frames: still_screen(&[8_000, 30_000], 60_000),
        scrolling: vec![(40_000, 46_000)],
        microphone: Some((5_000, 60_000)),
        total_ms: 60_000,
    });
    assert_eq!(trace.first_weak_ms(), None);
}

/// A really narrow link (1.2 Mbit/s): slow while the person scrolls, and still so while they read,
/// so the stream does not flood it again when they scroll on.
#[test]
fn a_narrow_link_counts_as_slow_while_scrolling_and_stays_so_through_a_reading_pause() {
    let trace = run(&Scenario {
        link: Link::new(1.2, 50.0),
        frames: still_screen(&[], 60_000),
        scrolling: vec![(1_000, 12_000), (35_000, 45_000)],
        microphone: None,
        total_ms: 60_000,
    });
    let on = trace
        .first_weak_ms()
        .expect("a 1.2 Mbit/s link must count as slow");
    assert!(on <= 6_000, "weak only from {on} ms");
    assert!(
        trace.weak_all_through(on, 45_000),
        "weak dropped before 45 s"
    );
    let carried = trace.last().capacity_kbps as f64;
    assert!(
        carried <= 1_500.0,
        "1.2 Mbit/s link measured at {carried} kbit/s"
    );
}

/// The narrow link becomes a fast one (off the train onto Wi-Fi): the next big change shows it, and
/// the viewer stops counting as slow without having to scroll for it.
#[test]
fn a_narrow_link_that_turns_fast_stops_counting_as_slow_after_the_next_big_change() {
    let mut link = Link::new(1.2, 50.0);
    link.then_at_ms = 20_000;
    link.then_bps = 20e6;
    let trace = run(&Scenario {
        link,
        frames: still_screen(&[25_000], 40_000),
        scrolling: vec![(1_000, 12_000)],
        microphone: None,
        total_ms: 40_000,
    });
    assert!(trace.weak_at(15_000), "the narrow part must count as slow");
    assert!(
        !trace.weak_at(30_000),
        "still slow 5 s after the link showed 20 Mbit/s"
    );
}

/// A nearly still screen on home Wi-Fi with the phone's radio napping between messages, for one or
/// three beacons and waking for 10 or 25 ms, at 12 and 30 ms round trips. The first small change
/// after a quiet moment waits for the radio, the next ones queue behind it and flow control holds
/// one back; if the radio naps again before the next answer, the holds chain up. Those late, tiny
/// deliveries say how long the phone slept, not what the link carries.
#[test]
fn a_napping_phone_on_a_nearly_still_screen_never_makes_a_fast_link_slow() {
    for (beacons, awake_ms, rtt_ms) in [
        (1, 10.0, 12.0),
        (1, 10.0, 30.0),
        (1, 25.0, 12.0),
        (1, 25.0, 30.0),
        (3, 10.0, 12.0),
        (3, 10.0, 30.0),
        (3, 25.0, 12.0),
        (3, 25.0, 30.0),
    ] {
        let case = format!("naps of {beacons} beacons, awake {awake_ms} ms, {rtt_ms} ms");
        let mut link = Link::new(20.0, rtt_ms);
        link.naps = Some(Naps { beacons, awake_ms });
        let trace = run(&Scenario {
            link,
            frames: nearly_still(&[30_000], 60_000),
            scrolling: vec![],
            microphone: None,
            total_ms: 60_000,
        });
        assert_eq!(
            (trace.first_weak_ms(), trace.first_narrow_ms()),
            (None, None),
            "{case}: slow from {:?} ms, narrow from {:?} ms",
            trace.first_weak_ms(),
            trace.first_narrow_ms()
        );
        // Nothing is taken from the picture while the screen is nearly still, before and after
        // the window switch.
        for (from, to) in [(2_000, 30_000), (32_000, 60_000)] {
            let start = trace.at(from).target_kbps;
            let lowest = trace.lowest_target_in(from, to);
            assert!(
                lowest >= start,
                "{case}: the target fell from {start} to {lowest} kbit/s between {from} and {to} ms"
            );
        }
        // The window switch's frames can wait for a radio that sleeps before every answer, so what
        // they show may be what such a phone takes per wake, but never a narrow link.
        let lowest = (2_000..60_000)
            .step_by(100)
            .map(|ms| trace.at(ms).capacity_kbps)
            .min()
            .unwrap();
        assert!(
            lowest as f64 >= CLEAR_LINK_KBPS,
            "{case}: a 20 Mbit/s link measured at {lowest} kbit/s"
        );
    }
}

/// A 30 Mbit/s link drops to 1.2 Mbit/s at 15 s and the person scrolls from 17 to 27 s, then reads.
/// Found within seconds, measured as what it carries, and still slow while they read.
#[test]
fn a_link_that_drops_to_a_narrow_one_counts_as_slow_within_seconds_of_scrolling() {
    let mut link = Link::new(30.0, 20.0);
    link.then_at_ms = 15_000;
    link.then_bps = 1.2e6;
    let trace = run(&Scenario {
        link,
        frames: still_screen(&[], 40_000),
        scrolling: vec![(17_000, 27_000)],
        microphone: None,
        total_ms: 40_000,
    });
    let on = trace
        .first_weak_ms()
        .expect("the narrow link must count as slow");
    assert!((15_000..=21_000).contains(&on), "slow from {on} ms");
    assert!(
        trace.weak_all_through(on, 40_000),
        "slow dropped while reading"
    );
    let carried = trace.last().capacity_kbps as f64;
    assert!(
        (1_000.0..=1_500.0).contains(&carried),
        "1.2 Mbit/s measured at {carried} kbit/s"
    );
}

/// The same drop one second after a big change, and only five seconds of scrolling.
#[test]
fn a_drop_right_after_a_big_change_counts_as_slow_after_a_short_scroll() {
    let mut link = Link::new(30.0, 20.0);
    link.then_at_ms = 15_000;
    link.then_bps = 1.2e6;
    let trace = run(&Scenario {
        link,
        frames: still_screen(&[14_000], 40_000),
        scrolling: vec![(17_000, 22_000)],
        microphone: None,
        total_ms: 40_000,
    });
    let on = trace
        .first_weak_ms()
        .expect("the narrow link must count as slow");
    assert!((15_000..=21_000).contains(&on), "slow from {on} ms");
    assert!(
        trace.weak_all_through(on, 40_000),
        "slow dropped while reading"
    );
}

/// A 20 Mbit/s link drops to 1.2 Mbit/s at 30 s and from then on the person only switches windows
/// and types, then reads. A switch is one big frame, then one with everything that changed while
/// flow control held it back. That one takes 2.7 s with more typing waiting behind it, which shows
/// what the link carries, though the stream asks for nothing by the time its ack comes: slow from
/// the first switch on, and still so while they read.
#[test]
fn a_drop_mid_session_counts_as_slow_from_the_next_window_switch_and_stays_so() {
    let mut link = Link::new(20.0, 20.0);
    link.then_at_ms = 30_000;
    link.then_bps = 1.2e6;
    let change = |at_ms: u64, bytes: usize| Frame {
        at_ms,
        bytes,
        key: false,
    };
    let switches = [35_000, 50_000, 65_000];
    let mut frames = opening_and_switches(&[]);
    for at in switches {
        frames.extend([change(at, 400_000), change(at + 150, 400_000)]);
    }
    // What is typed while a switch's first frame is on its way goes out in the second one.
    let apart = |t: &u64| !switches.iter().any(|&at| (at..at + 2_800).contains(t));
    let typed = (2_000..72_000).step_by(700).filter(apart);
    frames.extend(typed.map(|t| change(t, 1_500)));
    frames.sort_by_key(|f| f.at_ms);
    let trace = run(&Scenario {
        link,
        frames,
        scrolling: vec![],
        microphone: None,
        total_ms: 80_000,
    });
    let on = trace
        .first_weak_ms()
        .expect("the narrow link must count as slow");
    assert!((35_000..=45_000).contains(&on), "slow from {on} ms");
    assert!(
        trace.weak_all_through(on, 80_000),
        "slow dropped while reading"
    );
}

/// A fast link with two window switches, 25 s of scrolling and the microphone on all the time never
/// counts as slow.
#[test]
fn a_fast_link_with_switches_long_scrolling_and_the_microphone_never_counts_as_slow() {
    let trace = run(&Scenario {
        link: Link::new(30.0, 20.0),
        frames: still_screen(&[8_000, 30_000], 60_000),
        scrolling: vec![(10_000, 35_000)],
        microphone: Some((0, 60_000)),
        total_ms: 60_000,
    });
    assert_eq!(trace.first_weak_ms(), None);
}

/// A 4 Mbit/s link. Scrolling at the starting rate overfills it for a moment; then the target
/// settles under what the link carries and the link stops counting as slow.
#[test]
fn a_moderate_link_settles_under_what_it_carries_while_scrolling() {
    let trace = run(&Scenario {
        link: Link::new(4.0, 40.0),
        frames: still_screen(&[], 40_000),
        scrolling: vec![(5_000, 35_000)],
        microphone: None,
        total_ms: 40_000,
    });
    assert!(
        !trace.weak_anywhere_in(15_000, 35_000),
        "still slow after the target settled"
    );
    let settled = trace.at(34_000);
    assert!(
        (2_400..=4_000).contains(&settled.target_kbps),
        "target settled at {} kbit/s",
        settled.target_kbps
    );
    assert!(
        (3_000..=4_400).contains(&settled.capacity_kbps),
        "a 4 Mbit/s link measured at {} kbit/s",
        settled.capacity_kbps
    );
}

/// On the direct route a frame that waits for a lost packet is late by more than a round trip, which
/// says nothing about how full the link is. A fast link far away keeps its rate through it.
#[test]
fn waiting_for_a_lost_packet_is_no_queue() {
    let mut link = Link::new(40.0, 60.0);
    link.repairs = Some((20, 90.0));
    let trace = run(&Scenario {
        link,
        frames: opening_and_switches(&[]),
        scrolling: vec![(2_000, 30_000)],
        microphone: None,
        total_ms: 30_000,
    });
    assert_eq!(trace.first_weak_ms(), None);
    let lowest = trace.lowest_target_in(10_000, 30_000);
    assert!(lowest >= 20_000, "cut to {lowest} kbit/s");
}

/// The same on a link of 1.2 Mbit/s: the direct route is no way around finding out that it is slow.
#[test]
fn a_narrow_link_counts_as_slow_on_the_direct_route_too() {
    let mut link = Link::new(1.2, 60.0);
    link.repairs = Some((20, 90.0));
    let trace = run(&Scenario {
        link,
        frames: opening_and_switches(&[]),
        scrolling: vec![(2_000, 20_000)],
        microphone: None,
        total_ms: 20_000,
    });
    let on = trace.first_weak_ms().expect("must count as slow");
    assert!(on <= 6_000, "slow from {on} ms");
    let last = trace.last();
    assert!(
        last.weak && (900..=1_400).contains(&last.capacity_kbps),
        "{last:?}"
    );
}

/// Being far away does not make a link slow, only what it carries does: 40 Mbit/s with a round trip of
/// 130 or 160 ms has room for 60 frames a second through a whole scroll, 1.2 Mbit/s is found out there
/// as it is nearby.
#[test]
fn a_viewer_far_away_is_slow_only_when_its_link_is() {
    let scroll = |mbps: f64, rtt_ms: f64| {
        run(&Scenario {
            link: Link::new(mbps, rtt_ms),
            frames: opening_and_switches(&[]),
            scrolling: vec![(3_000, 20_000)],
            microphone: None,
            total_ms: 20_000,
        })
    };
    for rtt_ms in [130.0, 160.0] {
        let fast = scroll(40.0, rtt_ms);
        assert_eq!(fast.first_weak_ms(), None, "40 Mbit/s, {rtt_ms} ms");
        let lowest = fast.lowest_target_in(5_000, 20_000);
        assert!(lowest >= 10_000, "{rtt_ms} ms: cut to {lowest} kbit/s");
        let narrow = scroll(1.2, rtt_ms);
        let on = narrow.first_weak_ms().expect("must count as slow");
        assert!(on <= 6_000, "{rtt_ms} ms: slow from {on} ms");
        assert!(narrow.weak_all_through(on, 20_000), "{rtt_ms} ms");
    }
}

/// What a viewer on the direct route is judged by: lost packets, but only while the stream asks for
/// more, and not the WebSocket's pings, which wait behind lost packets there. When the picture changes
/// its way everything starts over, except that a narrow link stays narrow.
#[test]
fn the_direct_route_goes_by_lost_packets_and_not_by_pings() {
    let t0 = Instant::now();
    let hub = Hub::new();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let c = hub.add_client(tx);
    c.started.store(true, Ordering::Relaxed);
    c.min_rtt_ms.store(150, Ordering::Relaxed);
    c.recent_floor_ms.store(400, Ordering::Relaxed);
    assert_eq!(c.ping_queue_ms(), 250.0);
    c.direct_on.store(true, Ordering::Relaxed);
    assert_eq!(c.ping_queue_ms(), 0.0);

    let target_after = |lost_permille: u32, asking: bool| {
        let mut link = ClientLinkCtl::new(t0);
        link.slow_start = false;
        for ms in (0..2_000).step_by(100) {
            let now = t0 + Duration::from_millis(ms);
            link.update(
                true,
                30_000.0,
                2_000.0,
                150,
                320.0,
                0.0,
                0.0,
                0.0,
                lost_permille,
                6_000.0,
                0.0,
                false,
                asking,
                now,
            );
        }
        link.target
    };
    assert!(target_after(150, true) < 4_000.0, "15% lost is a full link");
    assert_eq!(target_after(80, true), 8_000.0, "8% stops the climb");
    assert!(target_after(20, true) > 9_000.0, "2% is repaired");
    assert!(target_after(150, false) >= 8_000.0, "nothing is asked for");

    for (narrow, target) in [(true, 900.0), (false, 8_000.0)] {
        {
            let mut link = c.link.lock();
            (link.target, link.pushed_down_by_network) = (900.0, narrow);
        }
        c.loss_permille.store(200, Ordering::Relaxed);
        c.new_path();
        assert_eq!(c.link.lock().target, target);
        assert_eq!(c.loss_permille.load(Ordering::Relaxed), 0);
    }
}

/// Balanced shows 60 frames a second while big areas move only where every viewer's link has room, and
/// 30 elsewhere, a slow link included. Smooth has no limit anywhere, Sharp always 15.
#[test]
fn big_motion_gets_the_higher_limit_only_while_every_link_has_room() {
    let hub = Hub::new();
    let long_ago = Instant::now() - Duration::from_secs(10);
    let mut sockets = Vec::new();
    let clients: Vec<_> = (0..2)
        .map(|_| {
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
            sockets.push(rx);
            let c = hub.add_client(tx);
            c.started.store(true, Ordering::Relaxed);
            *c.link.lock() = ClientLinkCtl::new(long_ago);
            c
        })
        .collect();
    let (fast, other) = (&clients[0], &clients[1]);
    fast.link.lock().target = 20_000.0;
    MOTION_FPS.store(30, Ordering::Relaxed);
    ROOMY_MOTION_FPS.store(60, Ordering::Relaxed);
    let limit = |frame_kb: u64| {
        hub.stats
            .big_frame_bits
            .store(frame_kb * 8_000, Ordering::Relaxed);
        motion_limit(&hub, &clients)
    };
    // 60 frames of 50 KB take 24 Mbit/s, of 10 KB 4.8.
    assert_eq!(limit(50), 30, "8 Mbit/s are too few for big frames");
    assert_eq!(limit(10), 60, "small ones fit");
    other.link.lock().target = 10_000.0;
    assert_eq!(limit(50), 60, "10 Mbit/s are enough for any");
    other.link.lock().target = 8_500.0;
    assert_eq!(limit(50), 60, "and stay enough down to 8");
    other.link.lock().last_dec = Instant::now();
    assert_eq!(limit(10), 30, "not right after a full link");
    *other.link.lock() = ClientLinkCtl::new(long_ago);
    other.link.lock().weak = true;
    assert_eq!(limit(10), 30, "a slow link");
    MOTION_FPS.store(0, Ordering::Relaxed);
    ROOMY_MOTION_FPS.store(0, Ordering::Relaxed);
    assert_eq!(limit(10), 0, "Smooth has no limit on a slow link either");
    MOTION_FPS.store(15, Ordering::Relaxed);
    ROOMY_MOTION_FPS.store(15, Ordering::Relaxed);
    assert_eq!(limit(10), 15, "Sharp stays at 15");
    MOTION_FPS.store(0, Ordering::Relaxed);
    ROOMY_MOTION_FPS.store(0, Ordering::Relaxed);
}

/// An ack's interval runs from the previous ack, which already waited for its own frame's decode,
/// so taking out this frame's decode as well would make the link look faster than it is. Three
/// 100 KB frames on an 8 Mbit/s link with 10 ms each way; the phone acks each one 18 ms after the
/// last of it arrived.
#[test]
fn the_phone_decode_time_never_makes_the_link_look_faster_than_it_is() {
    let t0 = Instant::now();
    let at = |ms: u64| t0 + Duration::from_millis(ms);
    let hub = Hub::new();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let c = hub.add_client(tx);
    // Frames 1 and 2 leave together and take 0-100 and 100-200 ms on the link; frame 3 leaves
    // after the first ack and takes 200-300 ms.
    c.note_frame_sent(1, 100_000, at(0));
    c.note_frame_sent(2, 100_000, at(0));
    c.on_ack_at(1, Some(18.0), 0.0, at(138));
    c.note_frame_sent(3, 100_000, at(140));
    c.on_ack_at(2, Some(18.0), 0.0, at(238));
    c.on_ack_at(3, Some(18.0), 0.0, at(338));
    let carried = c.capacity_kbps();
    assert!(
        carried <= 8_000.0 * 1.01,
        "an 8 Mbit/s link measured at {carried:.0} kbit/s"
    );
    assert!(
        carried >= 8_000.0 * 0.99,
        "back-to-back frames show the whole link, measured {carried:.0} kbit/s"
    );
}

/// Forgetting the frames in flight (a new stream, a stalled viewer, video off and on) ends a hold:
/// the empty link does not go on reading as holding the stream back.
#[test]
fn forgetting_the_flight_ends_the_hold() {
    let t0 = Instant::now();
    let at = |ms: u64| t0 + Duration::from_millis(ms);
    let hub = Hub::new();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let c = hub.add_client(tx);
    c.note_frame_sent(1, 200_000, at(0));
    for ms in (100..400).step_by(4) {
        c.note_held_back(at(ms));
    }
    c.clear_inflight();
    let mut d = c.delivery.lock();
    assert!(
        d.held_since.is_none(),
        "still holding after the flight was forgotten"
    );
    // Nor is what goes out next paced by the link, however large it is: not the keyframe that
    // follows at once, and nothing half a second later.
    for ms in [410, 1_000] {
        assert!(!d.link_paced(at(ms), u64::MAX), "paced at {ms} ms");
    }
}

/// A long paced sample puts a link under the narrow line only until the link shows more than that:
/// 2.3 Mbit/s is over the line, though not yet clear of it.
#[test]
fn a_link_that_shows_more_than_the_narrow_line_no_longer_counts_as_shown_narrow() {
    let t0 = Instant::now();
    let mut d = Delivery::new(t0);
    let mut shown_narrow = |ms: u64, kbps: f64, took_ms: u64| {
        let (now, took) = (Duration::from_millis(ms), Duration::from_millis(took_ms));
        d.add_sample(t0 + now, kbps, true, took);
        d.narrow_shown
    };
    assert!(shown_narrow(1_000, 1_200.0, 600));
    assert!(shown_narrow(1_500, 1_900.0, 100));
    assert!(!shown_narrow(2_000, 2_300.0, 100));
}

/// While the stream asks the link for more, a ping counts toward the link's queue only if it went
/// out while the stream asked: one sent in an earlier spell of asking waited behind the link's
/// queue, one sent during a pause may have waited for a napping radio.
#[test]
fn a_ping_counts_toward_the_queue_only_if_it_went_out_while_the_stream_asked() {
    let t0 = Instant::now();
    let at = |ms: u64| t0 + Duration::from_millis(ms);
    let hub = Hub::new();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let c = hub.add_client(tx);
    let mut rtts = VecDeque::new();
    for ms in [0, 500, 1_000] {
        c.note_ping_rtt(&mut rtts, 12, at(ms));
    }
    // The stream asks for one look after sending a burst, and for nothing half a second later.
    let look = |ms: u64, send: bool| {
        if send {
            c.delivery.lock().note_sent(at(ms), 1_000_000);
        }
        c.update_link_and_rate(30_000.0, 2_000.0, at(ms));
    };
    look(2_000, true);
    look(2_700, false);
    look(3_000, true);
    c.note_ping_rtt(&mut rtts, 950, at(2_100));
    assert!(c.ping_queue_ms() >= 900.0, "a ping of the first spell");
    look(3_700, false);
    look(4_000, true);
    c.note_ping_rtt(&mut rtts, 300, at(3_800));
    assert_eq!(c.ping_queue_ms(), 0.0, "a ping sent during the pause");
}

#[test]
fn the_picture_is_simplified_only_on_a_weak_link_while_things_move() {
    let now = Instant::now();
    let moved = Some(now - Duration::from_millis(300));
    assert!(picture_simplified(true, moved, true, now));
    assert!(!picture_simplified(true, moved, false, now), "it all fits");
    assert!(!picture_simplified(false, moved, true, now));
    assert!(!picture_simplified(true, None, true, now));
    let long_ago = Some(now - SIMPLIFIED_HOLD);
    assert!(!picture_simplified(true, long_ago, true, now));
    // 900 kbit/s are 30 kbit for each of 30 frames, and 15 for each of 60.
    assert!(rate_falls_short(28_000, 30, 900));
    assert!(!rate_falls_short(14_000, 30, 900));
    assert!(rate_falls_short(14_000, 0, 900));
}
