//! Live encoder telemetry, per-viewer link/rate aggregation, and idle-freshness heartbeats.

use super::MOTION_FPS;
use crate::encoder::VideoCodec;
use crate::hub::{Client, Hub, Out, CLEAR_LINK_KBPS, START_KBPS};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Snapshot of live encoder/codec state exposed on `/stats`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TelemetrySnapshot {
    pub encoder: &'static str,
    pub codec: &'static str,
    pub hardware: bool,
    pub zero_copy_frames: u64,
    pub codec_switches: u64,
    pub weak_link: bool,
}

/// EWMA server encode duration in microseconds, reported in live latency telemetry.
static LAST_ENCODE_US: AtomicU64 = AtomicU64::new(0);
pub(super) static ACTIVE_CODEC_WIRE: AtomicU8 = AtomicU8::new(0);
pub(super) static ACTIVE_HW: AtomicBool = AtomicBool::new(false);
static ACTIVE_BACKEND: parking_lot::Mutex<&'static str> = parking_lot::Mutex::new("x264");
static TELEMETRY_SEQ: AtomicU64 = AtomicU64::new(0);
pub(super) static ZERO_COPY_FRAMES: AtomicU64 = AtomicU64::new(0);
pub(super) static LAST_ZERO_COPY: AtomicBool = AtomicBool::new(false);
static CODEC_SWITCHES: AtomicU64 = AtomicU64::new(0);
static ENCODER_GEN: AtomicU64 = AtomicU64::new(0);
pub(super) static WEAK_LINK: AtomicBool = AtomicBool::new(false);

/// How often live latency & idle-freshness telemetry is sent to connected viewers.
pub(super) const TELEMETRY_EVERY: Duration = Duration::from_millis(500);
/// How long after a big change a weak link's viewer is told its picture is simplified.
pub(super) const SIMPLIFIED_HOLD: Duration = Duration::from_secs(2);

/// Whether a viewer on a weak link is losing something to it now: big areas moved a moment ago, and
/// the rate `falls_short` of that motion ([`rate_falls_short`], or flow control held frames back). On a
/// still screen nothing is late and sharpening follows the last change, so the viewer is not told,
/// nor while the motion is easy enough to fit.
///
/// CDXC:RemoteScreen 2026-12-22 WHY: a phone said "Slow link" while the person read a still screen
/// with a good picture. Players tell a viewer only what it loses, when it loses it: Moonlight warns
/// on dropped frames only, after the first seconds, and WebRTC's `qualityLimitationReason` says
/// "bandwidth" only while resolution or frame rate is held back by it.
pub(super) fn picture_simplified(
    weak_link: bool,
    big_motion_at: Option<Instant>,
    falls_short: bool,
    now: Instant,
) -> bool {
    weak_link
        && falls_short
        && big_motion_at.is_some_and(|t| now.saturating_duration_since(t) < SIMPLIFIED_HOLD)
}

/// Whether big moving frames of `frame_bits` press against the target at `motion_fps` a second (0 = 60):
/// the encoder then made them smaller than it would have. Frames well under it kept their quality.
pub(super) fn rate_falls_short(frame_bits: u64, motion_fps: u32, target_kbps: u32) -> bool {
    let fps = if motion_fps == 0 { 60 } else { motion_fps } as u64;
    frame_bits * fps >= target_kbps as u64 * 800
}

pub(crate) fn telemetry_snapshot() -> TelemetrySnapshot {
    let codec = match ACTIVE_CODEC_WIRE.load(Ordering::Relaxed) {
        1 => "hevc",
        _ => "h264",
    };
    TelemetrySnapshot {
        encoder: *ACTIVE_BACKEND.lock(),
        codec,
        hardware: ACTIVE_HW.load(Ordering::Relaxed),
        zero_copy_frames: ZERO_COPY_FRAMES.load(Ordering::Relaxed),
        codec_switches: CODEC_SWITCHES.load(Ordering::Relaxed),
        weak_link: WEAK_LINK.load(Ordering::Relaxed),
    }
}

/// Whether VideoToolbox encodes. It gets the target rate as it is and spreads it over the frames
/// itself; x264 and an NVIDIA card are told what every single frame may take.
pub(super) fn videotoolbox_active() -> bool {
    cfg!(target_os = "macos") && ACTIVE_HW.load(Ordering::Relaxed)
}

pub(super) fn record_active_encoder(
    backend: &'static str,
    codec: VideoCodec,
    hw: bool,
    switched: bool,
) {
    *ACTIVE_BACKEND.lock() = backend;
    ACTIVE_CODEC_WIRE.store(codec.wire_id(), Ordering::Relaxed);
    ACTIVE_HW.store(hw, Ordering::Relaxed);
    ENCODER_GEN.fetch_add(1, Ordering::Relaxed);
    if switched {
        CODEC_SWITCHES.fetch_add(1, Ordering::Relaxed);
    }
}

pub(super) fn encoder_gen() -> u64 {
    ENCODER_GEN.load(Ordering::Relaxed)
}

pub(super) fn record_encode_us(enc_us: u64) {
    let prev = LAST_ENCODE_US.load(Ordering::Relaxed);
    let ewma = if prev == 0 {
        enc_us
    } else {
        (prev * 3 + enc_us) / 4
    };
    LAST_ENCODE_US.store(ewma, Ordering::Relaxed);
}

pub(super) fn sync_hello_codec(hub: &Hub, last_hello_gen: &mut u64) {
    let active_gen = ENCODER_GEN.load(Ordering::Relaxed);
    if active_gen != *last_hello_gen {
        *last_hello_gen = active_gen;
        let active_wire = ACTIVE_CODEC_WIRE.load(Ordering::Relaxed);
        let backend = *ACTIVE_BACKEND.lock();
        let codec_name = if active_wire == 1 { "hevc" } else { "h264" };
        let hw = ACTIVE_HW.load(Ordering::Relaxed);
        let mut extra = hub.hello_extra.lock();
        extra.insert("encoder".into(), backend.into());
        extra.insert("codec".into(), codec_name.into());
        extra.insert("hardwareEncoder".into(), hw.into());
    }
}

/// Evaluates each active video viewer's independent rate controller and weak-link state, updating
/// `hub.target_kbps` to the tightest active viewer target so no viewer is flooded while fast
/// viewers never inherit a slow viewer's weak-link status.
///
/// CDXC:RemoteScreen 2026-12-23 WHY: after a stall of 4 s or a restart no viewer is active when the
/// next keyframe is made, and it was sized for a new viewer's 8 Mbit/s even on a link known to be
/// slow: 367 KB at 0.5 Mbit/s, which took 6 s and stalled it again. So while nobody is active, a
/// target of a tight link counts. A stall cuts a fast link's target that low too; nothing tells the
/// two apart then, and its picture is only sharp half a second later. A good link's restart is as
/// before.
pub(super) fn update_clients_link_and_rate(
    hub: &Hub,
    clients: &[Arc<Client>],
    max_cap: u32,
    min_kbps: u32,
    now: Instant,
) -> bool {
    let max_f = max_cap as f64;
    let min_f = min_kbps as f64;
    let mut min_target = f64::INFINITY;
    let mut waiting_tight = f64::INFINITY;
    let mut any_weak = false;
    for c in clients {
        // A recording is made inside the helper: it has no link that could be too slow.
        if c.recorder.load(Ordering::Relaxed) {
            continue;
        }
        let (target, weak) = c.update_link_and_rate(max_f, min_f, now);
        if c.started.load(Ordering::Relaxed) {
            min_target = min_target.min(target);
        } else if target < CLEAR_LINK_KBPS {
            waiting_tight = waiting_tight.min(target);
        }
        if weak {
            any_weak = true;
        }
    }
    let effective_target = if min_target.is_finite() {
        min_target
    } else if waiting_tight.is_finite() {
        waiting_tight
    } else if max_f > 0.0 {
        START_KBPS.min(max_f)
    } else {
        START_KBPS
    };
    hub.target_kbps
        .store(effective_target as u32, Ordering::Relaxed);
    any_weak
}

/// Emits a lightweight latency & idle-freshness telemetry frame to each video viewer.
/// Carried over the same ordered WebSocket as video frames, so viewers can distinguish an idle
/// screen (healthy link, zero capture damage) from a stalled/frozen transport.
pub(super) fn emit_telemetry(hub: &Hub, clients: &[Arc<Client>], idle: bool) {
    let seq = TELEMETRY_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    let encoder = *ACTIVE_BACKEND.lock();
    let codec = match ACTIVE_CODEC_WIRE.load(Ordering::Relaxed) {
        1 => "hevc",
        _ => "h264",
    };
    let hw = ACTIVE_HW.load(Ordering::Relaxed);
    let zero_copy = LAST_ZERO_COPY.load(Ordering::Relaxed);
    let codec_switches = CODEC_SWITCHES.load(Ordering::Relaxed);
    let encode_ms = (LAST_ENCODE_US.load(Ordering::Relaxed) as f64) / 1000.0;
    let target_kbps = hub.target_kbps.load(Ordering::Relaxed);
    let now = Instant::now();
    let falls_short = rate_falls_short(
        hub.stats.big_frame_bits.load(Ordering::Relaxed),
        MOTION_FPS.load(Ordering::Relaxed),
        target_kbps,
    );
    let big_motion_at = *hub.big_motion_at.lock();
    for c in clients {
        let (inflight, oldest_ms) = c.backlog();
        let rtt_ms = c.current_rtt_ms();
        let min_rtt_ms = c.min_rtt_ms.load(Ordering::Relaxed);
        let queue_ms = c.effective_queue_ms(now);
        let net_queue_ms = c.effective_net_queue_ms(now);
        let client_weak_link = c.is_weak_link();
        let held_back_at = c.delivery.lock().held_back_at;
        let held_back =
            held_back_at.is_some_and(|t| now.saturating_duration_since(t) < SIMPLIFIED_HOLD);
        let simplified = picture_simplified(
            client_weak_link,
            big_motion_at,
            falls_short || held_back,
            now,
        );
        let capacity_kbps = c.capacity_kbps() as u64;
        let raw_rate = c.delivered.lock().rate_bps;
        let delivered_kbps = if raw_rate.is_finite() && raw_rate > 0.0 {
            (raw_rate / 1000.0) as u64
        } else {
            0
        };
        let payload = format!(
            "{{\"t\":\"telemetry\",\"seq\":{seq},\"idle\":{idle},\"encoder\":\"{encoder}\",\"codec\":\"{codec}\",\"hw\":{hw},\"zeroCopy\":{zero_copy},\"weakLink\":{client_weak_link},\"simplified\":{simplified},\"codecSwitches\":{codec_switches},\"encodeMs\":{encode_ms:.2},\"targetKbps\":{target_kbps},\"rttMs\":{rtt_ms},\"minRttMs\":{min_rtt_ms},\"queueMs\":{queue_ms:.1},\"netQueueMs\":{net_queue_ms:.1},\"deliveredKbps\":{delivered_kbps},\"capacityKbps\":{capacity_kbps},\"inflight\":{inflight},\"oldestMs\":{oldest_ms}}}"
        );
        c.send(Out::Text(payload));
    }
}
