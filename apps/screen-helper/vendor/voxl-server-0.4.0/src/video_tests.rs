//! Tests for dynamic codec negotiation, per-viewer link/rate control, and decode-time subtraction.

use super::codec_policy::decide_desired_codec;
use super::telemetry::update_clients_link_and_rate;
use super::{NextPass, Outcome, Sharpener};
use crate::encoder::VideoCodec;
use crate::hub::{ClientLinkCtl, Hub, Inflight, START_KBPS};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// How long one step of the controller sims below lasts, and so what each delivery sample spans.
const TICK: Duration = Duration::from_millis(100);

#[test]
fn dynamic_codec_negotiates_hevc_and_forces_h264_for_recording() {
    use VideoCodec::{Hevc, H264};
    // (can_hw, recording, all_hevc, current, downgraded_recently) -> desired
    let cases = [
        (true, false, false, H264, false, H264),
        (true, false, true, H264, false, Hevc),
        (true, false, false, Hevc, false, H264),
        (true, false, true, H264, true, H264),
        (true, false, true, Hevc, true, Hevc),
        (false, false, true, H264, false, H264),
        (true, true, true, Hevc, false, H264),
        (true, true, true, H264, false, H264),
    ];
    for (hw, rec, all_hevc, cur, recent, want) in cases {
        assert_eq!(
            decide_desired_codec(hw, rec, all_hevc, cur, recent),
            want,
            "case hw={hw} rec={rec} all_hevc={all_hevc} cur={cur:?} recent={recent}"
        );
    }
}

#[test]
fn per_viewer_link_and_rate_handles_steady_narrow_pauses_spikes_and_multi_viewer() {
    struct SimResult {
        weak_on_at_s: Option<f64>,
        weak_by_sec: Vec<(u64, bool, u32)>,
        pause_peaks: Vec<(u32, f64)>,
        switches: u32,
        any_clear_while_narrow: bool,
    }

    fn run_sim(
        total_secs: u64,
        schedule: impl Fn(f64) -> (f64, bool, u32),
        watch_secs: &[u64],
        pause_windows: &[(f64, f64)],
        narrow_until_s: Option<f64>,
    ) -> SimResult {
        let t0 = Instant::now();
        let hub = Hub::new();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let c = hub.add_client(tx);
        c.video.store(true, Ordering::Relaxed);
        c.started.store(true, Ordering::Relaxed);
        c.supports_hevc.store(true, Ordering::Relaxed);
        *c.link.lock() = ClientLinkCtl::new(t0);

        let (mut queue_bits, mut codec, mut switches) = (0.0f64, VideoCodec::H264, 0u32);
        let (mut weak_on_at_s, mut any_clear_while_narrow) = (None, false);
        let mut pause_peaks = vec![(0u32, 0.0f64); pause_windows.len()];
        let mut weak_by_sec = Vec::new();
        let mut prev_target = START_KBPS;

        for tick in 0..(total_secs * 10) {
            let now = t0 + Duration::from_millis(tick * 100);
            let sec = tick as f64 * 0.1;
            let (pipe_kbps, scrolling, base_rtt_ms) = schedule(sec);
            c.min_rtt_ms.store(base_rtt_ms, Ordering::Relaxed);

            let in_bits = if scrolling { prev_target * 100.0 } else { 0.0 };
            let drain_bits = pipe_kbps * 100.0;
            let delivered_bits = (queue_bits + in_bits).min(drain_bits);
            // The link set the pace this tick when bits were left waiting for it: the stream asked
            // it for more than it carried.
            let link_limited = queue_bits + in_bits > drain_bits;
            queue_bits = (queue_bits + in_bits - drain_bits).max(0.0);
            if link_limited {
                c.note_held_back(now);
            } else {
                c.delivery.lock().end_hold(now);
            }
            if in_bits > 0.0 {
                c.delivery.lock().note_sent(now, (in_bits / 8.0) as usize);
            }
            if delivered_bits > 0.0 {
                c.delivery
                    .lock()
                    .add_sample(now, delivered_bits / 100.0, link_limited, TICK);
            }

            let net_q = (queue_bits / (pipe_kbps * 1000.0)) * 1000.0;
            c.recent_rtt_ms.store(
                (base_rtt_ms as f64 + net_q).round() as u32,
                Ordering::Relaxed,
            );
            {
                let mut d = c.delay.lock();
                d.has_net_sample = true;
                d.net_queue_ms = net_q;
                d.queue_ms = net_q;
                d.last_ack_at = now;
            }
            c.delivered.lock().rate_bps = delivered_bits * 10.0;

            let weak =
                update_clients_link_and_rate(&hub, std::slice::from_ref(&c), 12_000, 2000, now);
            let target_u32 = hub.target_kbps.load(Ordering::Relaxed);
            prev_target = target_u32 as f64;

            let next = decide_desired_codec(true, false, true, codec, false);
            if next != codec {
                codec = next;
                switches += 1;
            }
            if weak && weak_on_at_s.is_none() {
                weak_on_at_s = Some(sec);
            }
            if weak_on_at_s.is_some_and(|on| sec > on)
                && narrow_until_s.is_some_and(|u| sec < u)
                && !weak
            {
                any_clear_while_narrow = true;
            }
            for (idx, &(a, b)) in pause_windows.iter().enumerate() {
                if (a..b).contains(&sec) {
                    pause_peaks[idx].0 = pause_peaks[idx].0.max(target_u32);
                } else if (b..(b + 2.0)).contains(&sec) {
                    pause_peaks[idx].1 = pause_peaks[idx].1.max(net_q);
                }
            }
            if tick % 10 == 0 && watch_secs.contains(&(tick / 10)) {
                weak_by_sec.push((tick / 10, weak, target_u32));
            }
        }
        SimResult {
            weak_on_at_s,
            weak_by_sec,
            pause_peaks,
            switches,
            any_clear_while_narrow,
        }
    }

    // Steady 1.2 Mbps for 2 minutes from t = 0.0 s.
    let steady = run_sim(
        121,
        |_| (1200.0, true, 25),
        &[2, 5, 10, 20, 40, 60, 90, 120],
        &[],
        Some(120.0),
    );
    assert!(steady.weak_on_at_s.is_some_and(|t| t <= 2.5));
    assert!(!steady.any_clear_while_narrow);
    assert_eq!(steady.switches, 1);
    assert!(steady.weak_by_sec.iter().all(|&(_, w, _)| w));

    // 1.2 Mbps, 0..3 s idle, 3..60 s scrolling (must NOT expire at ~34 s).
    let delayed = run_sim(
        61,
        |sec| (1200.0, sec >= 3.0, 25),
        &[2, 5, 10, 34, 45, 60],
        &[],
        Some(60.0),
    );
    assert!(delayed
        .weak_on_at_s
        .is_some_and(|t| (4.0..=5.5).contains(&t)));
    assert!(!delayed.any_clear_while_narrow);

    // 1.2 Mbps + 8 s and 35 s pauses + resume + 20 Mbps recovery.
    let paused = run_sim(
        91,
        |sec| {
            let pipe = if sec < 65.0 { 1200.0 } else { 20_000.0 };
            let scrolling = !(10.0..18.0).contains(&sec) && !(24.0..59.0).contains(&sec);
            (pipe, scrolling, 25)
        },
        &[5, 15, 23, 57, 64, 85, 90],
        &[(10.0, 18.0), (24.0, 59.0)],
        Some(65.0),
    );
    for (peak_kbps, post_q) in &paused.pause_peaks {
        assert!(*peak_kbps <= 1300 && *post_q < 40.0);
    }
    assert!(!paused.any_clear_while_narrow);
    assert!(paused.weak_by_sec.iter().find(|p| p.0 == 64).unwrap().1);
    let pt_90 = paused.weak_by_sec.iter().find(|p| p.0 == 90).unwrap();
    assert!(!pt_90.1 && pt_90.2 >= 3000);

    // Single 150 ms spike on fast link while the stream uses it: gentle cut, never narrow/weak.
    let t0 = Instant::now();
    let mut spike = ClientLinkCtl::new(t0);
    let (t1_kbps, w1) = spike.update(
        true, 12_000.0, 2000.0, 35, 9.0, 55.0, 65.0, 80.0, 0, 400.0, 20_000.0, false, true, t0,
    );
    assert!(!w1 && !spike.pushed_down_by_network && t1_kbps >= 6000.0);
    let (_, w2) = spike.update(
        true,
        12_000.0,
        2000.0,
        9,
        9.0,
        1.0,
        2.0,
        2.0,
        0,
        4000.0,
        20_000.0,
        false,
        true,
        t0 + Duration::from_millis(200),
    );
    assert!(!w2 && !spike.pushed_down_by_network);

    // The same spike while the stream asks the link for nothing (the phone's radio napping on a
    // still screen) takes nothing from the target.
    let mut napping = ClientLinkCtl::new(t0);
    let (napped_kbps, napped_weak) = napping.update(
        true, 12_000.0, 2000.0, 35, 9.0, 55.0, 65.0, 80.0, 0, 40.0, 20_000.0, false, false, t0,
    );
    assert!(!napped_weak && napped_kbps == START_KBPS);

    // Fast link (9 ms) + slow decoder: never congested, never weak.
    let mut fast_slow_dec = ClientLinkCtl::new(t0);
    for step in 0..20 {
        let (tk, wk) = fast_slow_dec.update(
            true,
            12_000.0,
            2000.0,
            9,
            9.0,
            1.0,
            2.0,
            2.0,
            0,
            2000.0,
            20_000.0,
            false,
            true,
            t0 + Duration::from_millis(step * 500),
        );
        assert!(!wk && tk >= 8000.0);
    }

    // Two viewers with different speeds stay isolated (weakLink and shared pixel cap).
    let hub2 = Hub::new();
    let (tx_fast, _rx_fast) = tokio::sync::mpsc::unbounded_channel();
    let (tx_slow, _rx_slow) = tokio::sync::mpsc::unbounded_channel();
    let fast_c = hub2.add_client(tx_fast);
    let slow_c = hub2.add_client(tx_slow);
    for cl in [&fast_c, &slow_c] {
        cl.video.store(true, Ordering::Relaxed);
        cl.started.store(true, Ordering::Relaxed);
        *cl.link.lock() = ClientLinkCtl::new(t0);
    }
    fast_c.min_rtt_ms.store(2, Ordering::Relaxed);
    fast_c.recent_rtt_ms.store(2, Ordering::Relaxed);
    slow_c.min_rtt_ms.store(30, Ordering::Relaxed);
    let (mut slow_q_bits, mut shared_target) = (0.0f64, START_KBPS);
    for tick in 0..120u64 {
        let now = t0 + Duration::from_millis(tick * 100);
        let del_bits = (slow_q_bits + shared_target * 100.0).min(120_000.0);
        slow_q_bits = (slow_q_bits + shared_target * 100.0 - 120_000.0).max(0.0);
        let slow_q_ms = (slow_q_bits / 1_200_000.0) * 1000.0;
        slow_c
            .recent_rtt_ms
            .store((30.0 + slow_q_ms).round() as u32, Ordering::Relaxed);
        for (cl, q_ms, rate_bps, link_limited) in [
            (&slow_c, slow_q_ms, del_bits * 10.0, slow_q_bits > 0.0),
            (&fast_c, 1.0, shared_target * 1000.0, false),
        ] {
            let mut d = cl.delay.lock();
            d.has_net_sample = true;
            d.net_queue_ms = q_ms;
            d.last_ack_at = now;
            cl.delivered.lock().rate_bps = rate_bps;
            if link_limited {
                cl.note_held_back(now);
            } else {
                cl.delivery.lock().end_hold(now);
            }
            let mut delivery = cl.delivery.lock();
            delivery.note_sent(now, (shared_target * 100.0 / 8.0) as usize);
            delivery.add_sample(now, rate_bps / 1000.0, link_limited, TICK);
        }
        update_clients_link_and_rate(&hub2, &[fast_c.clone(), slow_c.clone()], 12_000, 2000, now);
        shared_target = hub2.target_kbps.load(Ordering::Relaxed) as f64;
        assert!(!fast_c.is_weak_link());
    }
    assert!(slow_c.is_weak_link());

    // Mild 35 ms blip during 100 kbps light typing on a narrow link must not snap ceiling.
    let mut narrow_typing = ClientLinkCtl::new(t0);
    narrow_typing.target = 1169.0;
    narrow_typing.ceiling = 1200.0;
    narrow_typing.slow_start = false;
    narrow_typing.pushed_down_by_network = true;
    narrow_typing.weak = true;
    let (after_blip, still_weak) = narrow_typing.update(
        true,
        12_000.0,
        2000.0,
        60,
        25.0,
        35.0,
        35.0,
        35.0,
        0,
        100.0,
        1200.0,
        false,
        true,
        t0 + Duration::from_secs(12),
    );
    assert!(still_weak && after_blip >= 900.0 && narrow_typing.ceiling >= 1150.0);

    // Secondary viewer's px=921600 must not shrink shared capture while fast viewer is uncapped.
    slow_c.max_pixels.store(921_600, Ordering::Relaxed);
    assert_eq!(hub2.desired_client_max_pixels(), None);
    hub2.remove_client(fast_c.id);
    assert_eq!(hub2.desired_client_max_pixels(), Some(921_600));
    slow_c.max_pixels.store(0, Ordering::Relaxed);
    assert_eq!(hub2.desired_client_max_pixels(), None);
}

/// Flow control marks every viewer over its own limit, not only the first one found: with two slow
/// viewers the second one's acks would count as the stream's own pace and its narrow link go
/// unmeasured. A viewer held back only because of another one stays application-limited.
#[test]
fn flow_control_marks_every_viewer_whose_own_link_holds_the_frame_back() {
    let hub = Hub::new();
    let mut viewers = Vec::new();
    let mut sockets = Vec::new();
    for _ in 0..3 {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let c = hub.add_client(tx);
        c.video.store(true, Ordering::Relaxed);
        viewers.push(c);
        sockets.push(rx);
    }
    // The first two viewers still wait for a frame sent half a second ago, past every limit.
    let sent = Instant::now()
        .checked_sub(Duration::from_millis(500))
        .expect("a clock half a second old");
    for c in &viewers[..2] {
        c.note_frame_sent(1, 40_000, sent);
    }
    assert!(!super::flow_ok(&hub, 1000.0 / 60.0, true));
    let held: Vec<bool> = viewers
        .iter()
        .map(|c| c.delivery.lock().held_since.is_some())
        .collect();
    assert_eq!(
        held,
        vec![true, true, false],
        "held back as the link's limit, per viewer"
    );
}

/// Small sharpening passes send at a slow link's target for seconds, and each is long on its way for
/// its size alone. The controller took every one for a queue and cut the target to the floor. They
/// neither lower nor raise it. What the link carries is measured with one that takes half a second or
/// more after another that did: a phone's radio never naps that long, and a hang is over by then.
#[test]
fn small_passes_leave_the_target_alone_and_measure_the_link() {
    // Passes or changes of 16 KB, one after another, each on its way for `takes` ms with the round trip
    // of 40, the tenth for `tenth`. After 110 ms flow control holds the next one back.
    let run = |passes: bool, (takes, tenth): (u64, u64), target: f64, showed: f64| {
        let hub = Hub::new();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let c = hub.add_client(tx);
        c.video.store(true, Ordering::Relaxed);
        c.started.store(true, Ordering::Relaxed);
        c.min_rtt_ms.store(40, Ordering::Relaxed);
        let t0 = Instant::now();
        *c.link.lock() = ClientLinkCtl::new(t0);
        {
            let mut l = c.link.lock();
            (l.target, l.slow_start) = (target, false);
        }
        c.delivery
            .lock()
            .add_sample(t0, showed, true, Duration::from_millis(600));
        let mut ms = 1_000;
        for n in 0..20u32 {
            let takes = if n == 10 { tenth } else { takes };
            let sent = t0 + Duration::from_millis(ms);
            ms += takes + 10;
            if passes {
                c.note_pass_sent(n, 16_000, sent);
            } else {
                c.note_frame_sent(n, 16_000, sent);
            }
            for ms in (20..takes).step_by(20) {
                let now = sent + Duration::from_millis(ms);
                if ms >= 110 && !passes {
                    c.note_held_back(now);
                }
                update_clients_link_and_rate(&hub, std::slice::from_ref(&c), 12_000, 2_000, now);
            }
            c.on_ack_at(n, Some(4.0), 0.0, sent + Duration::from_millis(takes));
        }
        let l = *c.link.lock();
        (l.target, c.capacity_kbps(), l.weak)
    };
    // On 1.2 Mbit/s, with a target well under what it carries.
    assert_eq!(run(true, (147, 147), 700.0, 1_150.0).0, 700.0);
    let (cut, ..) = run(false, (147, 147), 700.0, 1_150.0);
    assert!(cut < 700.0, "changes cut it");
    // A fast link, and a radio that wakes for each pass only at the third beacon.
    let fine = (2_100.0, 5_000.0, false);
    assert_eq!(run(true, (330, 330), 2_100.0, 5_000.0), fine);
    // A fast link that hangs for a second.
    assert_eq!(run(true, (60, 1_060), 2_100.0, 5_000.0), fine);
    // A link that carried 5 Mbit/s and now takes 0.6 s for each: found out, and slow, without a change.
    let (target, carries, slow) = run(true, (600, 600), 2_100.0, 5_000.0);
    assert_eq!(target, 2_100.0);
    assert!(carries < 300.0 && slow, "carries {carries:.0} kbit/s");
}

/// The picture after a stall of 4 s, or after a restart, was sized for a new viewer's 8 Mbit/s although
/// the link was known to be slow: 367 KB at 0.5 Mbit/s, which stalled it again. A good link and a new
/// viewer start as before, and a stalled viewer holds nobody else back.
#[test]
fn a_keyframe_after_a_stall_is_sized_for_what_is_known_of_a_tight_link() {
    let now = Instant::now();
    let target = |viewers: &[(f64, bool)]| {
        let hub = Hub::new();
        let mut sockets = Vec::new();
        let clients: Vec<_> = viewers
            .iter()
            .map(|&(target, started)| {
                let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
                sockets.push(rx);
                let c = hub.add_client(tx);
                c.video.store(true, Ordering::Relaxed);
                c.started.store(started, Ordering::Relaxed);
                c.link.lock().target = target;
                c
            })
            .collect();
        update_clients_link_and_rate(&hub, &clients, 30_000, 2_000, now);
        hub.target_kbps.load(Ordering::Relaxed)
    };
    let start = START_KBPS as u32;
    assert_eq!(target(&[(3_000.0, false)]), start, "a good link");
    assert_eq!(target(&[(START_KBPS, false)]), start, "a new viewer");
    assert_eq!(target(&[(600.0, false), (9_000.0, true)]), 9_000);
    assert_eq!(target(&[(600.0, false)]), 600, "a tight link");
}

/// A page of text at 1280x720.
const PAGE: usize = 3_600;

/// A still picture, played with [`Sharpener`] by the capture loop's clock and an encoder that makes of
/// a pass at a quantizer what `encoder` says.
struct Still<'a> {
    sharpener: Sharpener,
    t0: Instant,
    /// Milliseconds since the start, and when the picture last changed.
    now: u64,
    changed: u64,
    encoder: &'a mut dyn FnMut(f32) -> Outcome,
    /// How often the loop looked for something to do.
    wakes: u32,
}

impl<'a> Still<'a> {
    fn new(encoder: &'a mut dyn FnMut(f32) -> Outcome) -> Self {
        let (t0, delay) = (Instant::now(), Duration::from_millis(150));
        Still {
            sharpener: Sharpener::new(3, delay, 24.0, 16.0, true, PAGE, t0),
            t0,
            now: 0,
            changed: 0,
            encoder,
            wakes: 0,
        }
    }
    fn change(&mut self, blocks: usize, bytes: usize, target: u32) -> f32 {
        self.changed = self.now;
        let quantizer = self.sharpener.changed(blocks, target);
        let at = self.t0 + Duration::from_millis(self.now);
        let made = Outcome {
            bytes,
            // A new window is far from the screen at first, a letter hardly moves the whole.
            error: Some(if blocks == PAGE { 500.0 } else { 2.6 }),
            by_quantizer: true,
            ..Default::default()
        };
        self.sharpener.made(&made, target, at);
        quantizer
    }
    /// Runs for `ms` and returns the passes: when, at which quantizer, how many bytes.
    fn run(&mut self, ms: u64, target: impl Fn(u64) -> u32) -> Vec<(u64, f32, usize)> {
        let (end, mut passes) = (self.now + ms, Vec::new());
        while self.now < end {
            let (at, target) = (self.t0 + Duration::from_millis(self.now), target(self.now));
            let still = Duration::from_millis(self.now - self.changed);
            match self.sharpener.next_pass(still, target, false, at) {
                NextPass::In(wait) => {
                    self.wakes += 1;
                    self.now += wait as u64;
                }
                NextPass::Due { quantizer, .. } => {
                    let of = self.sharpener.pass_out(target);
                    let made = Outcome {
                        pass_of: Some(of),
                        ..(self.encoder)(quantizer)
                    };
                    self.sharpener.made(&made, target, at);
                    passes.push((self.now, quantizer, made.bytes));
                    self.now += 17;
                }
            }
        }
        passes
    }
}

/// VideoToolbox with a page of text: 12 KB for each step finer, next to nothing where nothing is
/// left to gain, and an error that falls by a third with each step.
fn page_encoder() -> impl FnMut(f32) -> Outcome {
    let mut has = f32::MAX;
    move |quantizer| {
        let bytes = if quantizer < has { 12_000 } else { 200 };
        has = has.min(quantizer);
        Outcome {
            bytes,
            error: Some(2.5 * 2f64.powf((has as f64 - 20.0) / 3.5)),
            by_quantizer: true,
            ..Default::default()
        }
    }
}

fn quantizers(passes: &[(u64, f32, usize)]) -> Vec<i32> {
    passes.iter().map(|p| p.1 as i32).collect()
}

/// Above 2,500 kbit/s nothing depends on the encoder's answers: three passes, a frame apart.
#[test]
fn a_good_link_gets_the_burst_it_always_had() {
    let mut encoder = page_encoder();
    let mut still = Still::new(&mut encoder);
    assert_eq!(still.change(PAGE, 140_000, 8_000), 24.0);
    let passes = still.run(3_000, |_| 8_000);
    assert_eq!(quantizers(&passes), [16, 16, 16]);
    assert_eq!(
        passes.iter().map(|p| p.0).collect::<Vec<_>>(),
        [151, 168, 185]
    );
}

/// A window that comes up on a tight link is sent coarse, then each pass is a little finer and goes
/// out only when the one before has left. Once it is sharp nothing more is sent, and a small change
/// on it costs one pass.
#[test]
fn a_tight_link_gets_a_new_window_coarse_and_then_finer_until_it_is_sharp() {
    for (target, coarse) in [(1_010, 42.0), (400, 50.0)] {
        let mut encoder = page_encoder();
        let mut still = Still::new(&mut encoder);
        assert_eq!(still.change(PAGE, 20_000, target), coarse);
        let passes = still.run(20_000, |_| target);
        let steps: Vec<i32> = (20..coarse as i32 - 1)
            .rev()
            .step_by(2)
            .chain([20])
            .collect();
        assert_eq!(quantizers(&passes), steps, "at {target} kbit/s");
        for (a, b) in passes.iter().zip(&passes[1..]) {
            let leaves = a.2 as f64 * 8.0 / target as f64;
            assert!(
                (b.0 - a.0) as f64 >= leaves,
                "a pass at {} ms, before the one at {} ms had left ({leaves:.0} ms)",
                b.0,
                a.0
            );
        }
        let wakes = std::mem::take(&mut still.wakes);
        assert!(wakes < 400, "the loop woke {wakes} times in 20 s");
        assert_eq!(still.change(3, 300, target), 24.0);
        assert_eq!(quantizers(&still.run(5_000, |_| target)), [20]);
    }
}

/// Allowed more, the encoder would repair the whole picture with a typed line.
#[test]
fn a_small_change_is_no_finer_than_the_picture_it_lands_on() {
    let mut encoder = page_encoder();
    let mut still = Still::new(&mut encoder);
    still.change(PAGE, 20_000, 1_010);
    let first = quantizers(&still.run(600, |_| 1_010));
    let has = *first.last().unwrap() as f32;
    assert!(has > 24.0, "the picture is still coarse, {first:?}");
    assert_eq!(still.change(40, 3_000, 1_010), has);
    // The passes go on where they were.
    assert_eq!(quantizers(&still.run(1_000, |_| 1_010))[0], has as i32 - 2);
}

/// The other codec of the same computer may have no low-latency mode, and then its rate control sizes
/// the frames again.
#[test]
fn a_change_goes_by_the_encoder_that_made_the_last_frame() {
    let mut encoder = page_encoder();
    let mut still = Still::new(&mut encoder);
    assert!(still.sharpener.sizes(1_010) && !still.sharpener.sizes(8_000));
    let other = Outcome {
        bytes: 20_000,
        ..Default::default()
    };
    still.sharpener.made(&other, 1_010, still.t0);
    assert!(!still.sharpener.sizes(1_010));
    assert_eq!(still.change(PAGE, 20_000, 1_010), 24.0);
}

/// The encoder leaves frames out while it is over its rate. The same pass goes again a frame later.
#[test]
fn a_pass_the_encoder_leaves_out_goes_again() {
    for (target, want) in [(1_010, vec![40, 40, 40, 38]), (8_000, vec![16; 5])] {
        let (mut encoder, mut n) = (page_encoder(), 0);
        // Of the tight link's passes the first two are left out, of the burst the last two.
        let lost = if target < 2_500 { 0..2 } else { 2..4 };
        let mut some_left_out = |quantizer| {
            n += 1;
            if lost.contains(&(n - 1)) {
                return Outcome {
                    left_out: true,
                    ..Default::default()
                };
            }
            encoder(quantizer)
        };
        let mut still = Still::new(&mut some_left_out);
        still.change(PAGE, 0, target);
        let got = quantizers(&still.run(400, |_| target));
        assert_eq!(got[..want.len()], want[..], "at {target} kbit/s");
        assert_eq!(got.len() > want.len(), target < 2_500, "{got:?}");
    }
}

/// The target counts when a pass is due. When it falls in the middle of a burst the small passes take
/// over until the picture is sharp; when it rises in the middle of those, the whole burst follows.
#[test]
fn passes_follow_the_target_when_it_crosses_the_line() {
    let mut encoder = page_encoder();
    let mut still = Still::new(&mut encoder);
    still.change(PAGE, 20_000, 8_000);
    let falls = still.run(9_000, |t| if t < 160 { 8_000 } else { 1_010 });
    assert_eq!(falls[0].1, 16.0);
    assert_eq!(falls.last().unwrap().1, 20.0, "{falls:?}");
    let mut encoder = page_encoder();
    let mut still = Still::new(&mut encoder);
    still.change(PAGE, 20_000, 1_010);
    let rises = quantizers(&still.run(9_000, |t| if t < 600 { 1_010 } else { 8_000 }));
    let small = rises.iter().filter(|&&q| q > 16).count();
    assert!(small > 0 && rises[small..] == [16, 16, 16], "{rises:?}");
    // At 3,000 kbit/s the encoder's rate control may have made the page as coarse as 33. The first
    // small pass does not send all that is missing at once.
    let mut encoder = page_encoder();
    let mut still = Still::new(&mut encoder);
    assert_eq!(still.change(PAGE, 90_000, 3_000), 24.0);
    assert_eq!(quantizers(&still.run(1_500, |_| 2_000))[0], 31);
}

/// A small pass is given back to the capture loop only once it is in flight. Given back before, the
/// loop saw everything arrived and could send the next one behind it.
#[test]
fn a_small_pass_is_in_flight_before_the_capture_loop_hears_of_it() {
    use super::{encode_loop, Band, Job, Returned, Stripe};
    use crate::convert::I420;
    use crate::encoder::{Encoder, EncoderConfig, EncoderPreference};
    use std::sync::mpsc;

    let (w, h) = (320usize, 192usize);
    let cfg = EncoderConfig {
        width: w as u32,
        height: h as u32,
        fps: 60,
        preset: "superfast".into(),
        threads: 1,
        crf: 24.0,
        max_kbps: 8_000,
        codec: VideoCodec::H264,
        preference: EncoderPreference::X264,
    };
    let stripe = Stripe {
        y: 0,
        h,
        enc: Encoder::new(&cfg).expect("x264 init"),
        cfg,
        max_threads: 1,
        applied_kbps: 0,
        applied_crf: -1.0,
        hw_failures: 0,
    };
    let hub = Hub::new();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let viewer = hub.add_client(tx);
    viewer.video.store(true, Ordering::Relaxed);
    let (job_tx, job_rx) = mpsc::sync_channel::<Job>(1);
    let (ret_tx, ret_rx) = mpsc::channel::<Returned>();
    let loop_hub = hub.clone();
    let encode = std::thread::spawn(move || encode_loop(vec![stripe], job_rx, ret_tx, loop_hub));
    let job = |n: usize| Job {
        buf: Box::new(I420::new(w, h)),
        #[cfg(target_os = "macos")]
        pixel_buf: None,
        want_codec: VideoCodec::H264,
        span: 1,
        big: false,
        idx: 0,
        force_idr: n == 0,
        crf: 24.0,
        sized: false,
        paintover: n > 0,
        paintover_final: n > 0,
        pass_of: Some(1),
        fills: n > 0,
        mb_dirty: None,
        band: Some(Band {
            y0: 0,
            y1: h as u32,
        }),
        captured_at: Instant::now(),
        marker_ms: -1,
    };
    job_tx.send(job(0)).unwrap();
    ret_rx.recv().expect("the keyframe's buffer");
    for n in 1..20 {
        job_tx.send(job(n)).unwrap();
        ret_rx.recv().expect("the pass's buffer");
        assert_eq!(
            viewer.backlog().0,
            n + 1,
            "in flight as pass {n} comes back"
        );
    }
    drop(job_tx);
    encode.join().unwrap();
}

/// A photo or noise takes more than any window of text. It stays at what the bytes of a whole page of
/// dense text gave it.
#[test]
fn passes_stop_at_what_a_page_of_text_costs() {
    let mut error = 500.0;
    let mut noise = |_| {
        error *= 0.8;
        Outcome {
            bytes: 30_000,
            error: Some(error),
            by_quantizer: true,
            ..Default::default()
        }
    };
    let mut still = Still::new(&mut noise);
    still.change(PAGE, 20_000, 1_010);
    let total: usize = still.run(60_000, |_| 1_010).iter().map(|p| p.2).sum();
    assert!((400_000..460_000).contains(&total), "{total} bytes");
}

#[test]
fn delay_est_subtracts_client_decode_and_decays_when_idle() {
    let now = Instant::now();
    let hub = Hub::new();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let client = hub.add_client(tx);
    // Simulate a fast link (4 ms total RTT) with a slow 120 ms client decoder.
    {
        let mut q = client.inflight.lock();
        q.push_back(Inflight::new(1, now - Duration::from_millis(124), 20_000));
    }
    client.on_ack(1, Some(120.0), 0.0);
    // Second slow-decoded frame: total delay jumps to 164 ms while network stays ~4 ms.
    {
        let mut q = client.inflight.lock();
        q.push_back(Inflight::new(
            2,
            Instant::now() - Duration::from_millis(164),
            20_000,
        ));
    }
    client.on_ack(2, Some(160.0), 0.0);
    let net_q = client.effective_net_queue_ms(Instant::now());
    assert!(
        net_q < 10.0,
        "decode time must not leak into net_queue_ms (got {net_q:.1} ms)"
    );

    // Now verify idle decay clears any residual queueing after 5 seconds with no inflight frames.
    {
        let mut d = client.delay.lock();
        d.net_queue_ms = 80.0;
        d.queue_ms = 80.0;
        d.has_net_sample = true;
        d.last_ack_at = now - Duration::from_secs(6);
    }
    assert_eq!(client.effective_net_queue_ms(now), 0.0);
    assert_eq!(client.effective_queue_ms(now), 0.0);
}

/// A page of text scrolls at the 30 frames a second Balanced sends on a slow link, and at Smooth's 60,
/// at a slow link's target, right after a keyframe. VideoToolbox's rate control goes by frames, not by
/// time, and left out 23 of 30 at 15 a second. With the quantizer to size them and room in the bitrate, none is left out and each stays
/// within a quarter of a second of the link.
#[cfg(target_os = "macos")]
#[test]
fn the_hardware_encoder_leaves_no_frame_out_that_its_quantizer_sizes() {
    use super::{stripe_worker, SendPtr, Stripe, StripeJob, StripeResult};
    use crate::convert::I420;
    use crate::encoder::{Encoder, EncoderConfig, EncoderPreference};
    use std::sync::mpsc;

    let (w, h, tall) = (1280usize, 720usize, 1440usize);
    // Lines of made-up letters: strokes in 8x12 cells, words and paragraph ends.
    let mut page = vec![235u8; w * tall];
    let mut dice = 1u32;
    let mut roll = |n: u32| {
        dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (dice >> 16) % n
    };
    for line in 0..tall / 20 {
        for cell in 4..(60 + roll(90) as usize) {
            let strokes = if roll(6) == 0 { 0 } else { 1 + roll(3) };
            for _ in 0..strokes {
                let (x, y) = (roll(6) as usize, roll(9) as usize);
                let down = roll(2) == 0;
                for i in 0..if down { 12 - y } else { 7 - x } {
                    let (x, y) = if down { (x, y + i) } else { (x + i, y) };
                    page[(line * 20 + y) * w + cell * 8 + x] = 30;
                }
            }
        }
    }
    for (codec, step_ms) in [
        (VideoCodec::Hevc, 33),
        (VideoCodec::Hevc, 17),
        (VideoCodec::H264, 33),
        (VideoCodec::H264, 17),
    ] {
        let cfg = EncoderConfig {
            width: w as u32,
            height: h as u32,
            fps: 60,
            preset: "superfast".into(),
            threads: 1,
            crf: 24.0,
            max_kbps: 8_000,
            codec,
            preference: EncoderPreference::Hardware,
        };
        let enc = Encoder::new(&cfg).expect("VideoToolbox init");
        assert!(enc.is_hardware() && enc.codec() == codec);
        let stripe = Stripe {
            y: 0,
            h,
            enc,
            cfg,
            max_threads: 1,
            applied_kbps: 0,
            applied_crf: -1.0,
            hw_failures: 0,
        };
        let (job_tx, job_rx) = mpsc::channel::<StripeJob>();
        let (done_tx, done_rx) = mpsc::channel::<StripeResult>();
        let worker = std::thread::spawn(move || stripe_worker(0, stripe, job_rx, done_tx, false));
        let mut frame = I420::new(w, h);
        let (mut ts, mut left_out, mut largest) = (0, Vec::new(), 0);
        let mut sharpener = Still::new(&mut |_| Outcome::default()).sharpener;
        let crf = sharpener.changed(PAGE, 1_010);
        for n in 0..31usize {
            let top = n * 24;
            frame.y.copy_from_slice(&page[top * w..(top + h) * w]);
            ts += step_ms;
            job_tx
                .send(StripeJob {
                    buf: SendPtr(&frame as *const I420),
                    pixel_buf: None,
                    want_codec: codec,
                    ts,
                    force_idr: n == 0,
                    paintover: false,
                    crf,
                    sized: sharpener.sizes(1_010),
                    cap: 1_010,
                    mb_dirty: None,
                    mb_cols: w / 16,
                })
                .expect("send stripe job");
            let made = done_rx.recv().expect("receive stripe result").2;
            if made.left_out {
                left_out.push(n);
            } else if n > 0 {
                largest = largest.max(made.bytes);
            }
        }
        drop(job_tx);
        worker.join().unwrap();
        assert!(
            left_out.is_empty(),
            "{}, a frame every {step_ms} ms: left out {} of 30 of a scroll: {left_out:?}",
            codec.name(),
            left_out.len()
        );
        let quarter = 1_010 * 125 / 4;
        assert!(
            largest <= quarter,
            "{}, a frame every {step_ms} ms: {largest} bytes",
            codec.name()
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn codec_switch_runs_on_forced_keyframe_for_still_screen_decoder_failure_and_second_viewer() {
    use super::{stripe_worker, SendPtr, Stripe, StripeJob, StripeResult, HDR};
    use crate::convert::I420;
    use crate::encoder::{Encoder, EncoderConfig, EncoderPreference};
    use std::sync::mpsc;

    fn nal_types(annexb: &[u8], codec: VideoCodec) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0;
        while i + 4 < annexb.len() {
            if annexb[i..i + 4] == [0, 0, 0, 1] {
                let hdr = annexb[i + 4];
                out.push(match codec {
                    VideoCodec::H264 => hdr & 0x1f,
                    VideoCodec::Hevc => (hdr >> 1) & 0x3f,
                });
                i += 4;
            } else {
                i += 1;
            }
        }
        out
    }

    let (w, h) = (640usize, 360usize);
    let ecfg = EncoderConfig {
        width: w as u32,
        height: h as u32,
        fps: 30,
        preset: "superfast".into(),
        threads: 1,
        crf: 24.0,
        max_kbps: 8_000,
        codec: VideoCodec::H264,
        preference: EncoderPreference::Hardware,
    };
    let enc = Encoder::new(&ecfg).expect("VideoToolbox H.264 init");
    assert!(
        enc.is_hardware(),
        "expected Apple hardware VideoToolbox encoder"
    );
    let stripe = Stripe {
        y: 0,
        h,
        enc,
        cfg: ecfg,
        max_threads: 1,
        applied_kbps: 0,
        applied_crf: -1.0,
        hw_failures: 0,
    };
    let (job_tx, job_rx) = mpsc::channel::<StripeJob>();
    let (done_tx, done_rx) = mpsc::channel::<StripeResult>();
    let worker = std::thread::spawn(move || stripe_worker(0, stripe, job_rx, done_tx, false));

    let mut frame = I420::new(w, h);
    for row in 0..h {
        for x in 0..w {
            frame.y[row * w + x] = if ((x / 16) ^ (row / 16)) & 1 == 1 {
                40
            } else {
                220
            };
        }
    }

    let mut ts = 0i64;
    let mut encode_still_frame = |want_codec: VideoCodec, force_idr: bool| {
        ts += 33;
        job_tx
            .send(StripeJob {
                buf: SendPtr(&frame as *const I420),
                pixel_buf: None,
                want_codec,
                ts,
                force_idr,
                paintover: false,
                crf: 24.0,
                sized: false,
                cap: 8_000,
                mb_dirty: None,
                mb_cols: w / 16,
            })
            .expect("send stripe job");
        let (idx, res, _) = done_rx.recv().expect("receive stripe result");
        assert_eq!(idx, 0);
        res.expect("non-empty encoded frame")
    };

    let hub = Hub::new();
    let (tx_a, _rx_a) = tokio::sync::mpsc::unbounded_channel();
    let viewer_a = hub.add_client(tx_a);
    viewer_a.video.store(true, Ordering::Relaxed);
    viewer_a.needs_keyframe.store(false, Ordering::Relaxed);

    // 1. Still screen: single HEVC-capable viewer advertises `co,hevc,h264`; capture_loop sets
    // `want_key = codec_switch_due` (so `force_idr = true`). The switch must happen on THIS frame.
    let mut last_codec = VideoCodec::H264;
    viewer_a.supports_hevc.store(true, Ordering::Relaxed);
    let clients = hub.video_clients();
    let all_hevc = clients
        .iter()
        .all(|c| c.supports_hevc.load(Ordering::Relaxed));
    let desired = decide_desired_codec(true, false, all_hevc, last_codec, false);
    let want_key = clients
        .iter()
        .any(|c| c.needs_keyframe.load(Ordering::Relaxed))
        || desired != last_codec;
    assert_eq!(desired, VideoCodec::Hevc);
    assert!(want_key);
    let (is_key, wire, pkt) = encode_still_frame(desired, want_key);
    assert!(is_key, "still-screen switch must emit an IDR");
    assert_eq!(
        wire,
        VideoCodec::Hevc.wire_id(),
        "still-screen H.264 -> HEVC switch was skipped when force_idr=true"
    );
    let nals = nal_types(&pkt[HDR..], VideoCodec::Hevc);
    assert!(
        nals.contains(&32) && nals.contains(&33),
        "HEVC IDR missing VPS/SPS: {nals:?}"
    );
    assert_eq!(super::telemetry::telemetry_snapshot().codec, "hevc");
    last_codec = desired;

    // 2. HEVC decoder failure on a still screen: phone sends `co,h264` + `kf`, so both
    // `needs_keyframe` and `codec_switch_due` set `force_idr = true`. Must switch to H.264 at once.
    viewer_a.supports_hevc.store(false, Ordering::Relaxed);
    viewer_a.needs_keyframe.store(true, Ordering::Relaxed);
    let clients = hub.video_clients();
    let all_hevc = clients
        .iter()
        .all(|c| c.supports_hevc.load(Ordering::Relaxed));
    let desired = decide_desired_codec(true, false, all_hevc, last_codec, false);
    let want_key = clients
        .iter()
        .any(|c| c.needs_keyframe.load(Ordering::Relaxed))
        || desired != last_codec;
    assert_eq!(desired, VideoCodec::H264);
    assert!(want_key);
    let (is_key, wire, pkt) = encode_still_frame(desired, want_key);
    assert!(is_key, "decoder-failure recovery must emit an IDR");
    assert_eq!(
        wire,
        VideoCodec::H264.wire_id(),
        "HEVC decoder failure fallback to H.264 was skipped when force_idr=true"
    );
    let nals = nal_types(&pkt[HDR..], VideoCodec::H264);
    assert!(
        nals.contains(&7) && nals.contains(&5),
        "H.264 IDR missing SPS/IDR: {nals:?}"
    );
    assert_eq!(super::telemetry::telemetry_snapshot().codec, "h264");
    viewer_a.needs_keyframe.store(false, Ordering::Relaxed);
    last_codec = desired;

    // Return to an active HEVC stream before testing a second viewer joining.
    viewer_a.supports_hevc.store(true, Ordering::Relaxed);
    let desired = decide_desired_codec(true, false, true, last_codec, false);
    let (is_key, wire, _) = encode_still_frame(desired, true);
    assert!(is_key && wire == VideoCodec::Hevc.wire_id());
    last_codec = desired;

    // 3. Second viewer without HEVC joins an active HEVC stream on a still screen: new viewer has
    // `supports_hevc = false` and `needs_keyframe = true`. Must switch to H.264 on this IDR frame.
    let (tx_b, _rx_b) = tokio::sync::mpsc::unbounded_channel();
    let viewer_b = hub.add_client(tx_b);
    viewer_b.video.store(true, Ordering::Relaxed);
    viewer_b.supports_hevc.store(false, Ordering::Relaxed);
    viewer_b.needs_keyframe.store(true, Ordering::Relaxed);
    let clients = hub.video_clients();
    let all_hevc = clients
        .iter()
        .all(|c| c.supports_hevc.load(Ordering::Relaxed));
    let desired = decide_desired_codec(true, false, all_hevc, last_codec, false);
    let want_key = clients
        .iter()
        .any(|c| c.needs_keyframe.load(Ordering::Relaxed))
        || desired != last_codec;
    assert_eq!(desired, VideoCodec::H264);
    assert!(want_key);
    let (is_key, wire, pkt) = encode_still_frame(desired, want_key);
    assert!(is_key, "second-viewer join must emit an IDR");
    assert_eq!(
        wire,
        VideoCodec::H264.wire_id(),
        "second non-HEVC viewer downgrade to H.264 was skipped when force_idr=true"
    );
    let nals = nal_types(&pkt[HDR..], VideoCodec::H264);
    assert!(
        nals.contains(&7) && nals.contains(&5),
        "second-viewer H.264 IDR missing SPS/IDR: {nals:?}"
    );
    assert_eq!(super::telemetry::telemetry_snapshot().codec, "h264");

    drop(job_tx);
    worker.join().expect("stripe worker thread clean exit");
}
