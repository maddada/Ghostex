//! Video pipeline: damage-driven capture -> I420 -> x264 -> clients, with ack-based flow control.

use crate::capture::{Band, Capturer};
use crate::convert::I420;
use crate::encoder::{Encoded, Encoder, EncoderConfig, EncoderPreference, Planes, VideoCodec};
use crate::hub::{wait_any, Client, Hub, Out, START_KBPS};
use bytes::Bytes;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[path = "codec_policy.rs"]
mod codec_policy;
#[cfg(test)]
#[path = "link_tests.rs"]
mod link_tests;
#[path = "sharpen.rs"]
mod sharpen;
#[path = "telemetry.rs"]
mod telemetry;
#[cfg(test)]
#[path = "video_tests.rs"]
mod video_tests;

use sharpen::{NextPass, Outcome, Sharpener};
pub(crate) use telemetry::telemetry_snapshot;

#[derive(Clone)]
pub struct VideoConfig {
    pub display: Option<String>,
    #[cfg(target_os = "macos")]
    pub enable_resize: bool,
    pub fps: u32,
    pub preset: String,
    pub encoder: EncoderPreference,
    pub threads: u32,
    pub convert_threads: usize,
    pub crf: f32,
    pub max_kbps: u32,
    pub paintover_crf: f32,
    pub paintover_burst: u32,
    pub paintover_delay_ms: u64,
    pub min_kbps: u32,
    pub coalesce: Duration,
    pub stripes: u32,
    pub adaptive_threads: bool,
}

/// How far over its rate VideoToolbox may go for a frame that its quantizer sizes. It gives every
/// frame the bits of one frame interval, however long ago the last one was; this is a quarter of a
/// second's, more than such a frame takes.
const SIZED_ROOM: u32 = 15;

/// The most frames a second while big areas change (`crate::set_motion_framerate`); 0 = no limit.
pub(crate) static MOTION_FPS: AtomicU32 = AtomicU32::new(0);

/// Ghostex: the same limit while every viewer's connection has room to spare (`ClientLinkCtl::roomy`).
pub(crate) static ROOMY_MOTION_FPS: AtomicU32 = AtomicU32::new(0);

/// A capture is big motion when at least 1/`BIG_MOTION_SHARE` of its macroblocks changed: a
/// scrolled page or a moved window, not typing, a cursor or a small video.
const BIG_MOTION_SHARE: usize = 4;

struct Job {
    buf: Box<I420>,
    /// Zero-copy retained ScreenCaptureKit NV12 pixel buffer (single-stripe macOS VideoToolbox).
    #[cfg(target_os = "macos")]
    pixel_buf: Option<Arc<crate::mac::capture::RetainedPixelBuffer>>,
    /// Target codec requested for this frame (allows live H.264 <-> HEVC switching).
    want_codec: VideoCodec,
    /// How many frame intervals this frame stands for: a big-motion frame held back to the motion
    /// frame rate gets the bits of the frames it replaces.
    span: u32,
    /// Big areas moved.
    big: bool,
    idx: usize,
    force_idr: bool,
    /// The quantizer to encode at, and whether it alone is to size the frame ([`Sharpener::sizes`]).
    crf: f32,
    sized: bool,
    paintover: bool,
    /// The last pass of a burst, or any pass of a tight link: the capture loop waits for its outcome.
    paintover_final: bool,
    /// Which still picture this pass sharpens ([`Sharpener::pass_out`]).
    pass_of: Option<u64>,
    /// A small pass by itself: it fills what the changes leave of a tight link
    /// ([`Client::note_pass_sent`]).
    fills: bool,
    /// Rows that changed in this capture.
    band: Option<Band>,
    /// Per-macroblock change map for this capture (None: analyse everything).
    mb_dirty: Option<Arc<Vec<u8>>>,
    captured_at: Instant,
    marker_ms: i64,
}

/// A frame's buffer on its way back from the encoder, with what became of the frame.
struct Returned {
    idx: usize,
    buf: Box<I420>,
    outcome: Outcome,
}

fn union(a: Option<Band>, b: Band) -> Band {
    match a {
        None => b,
        Some(a) => Band {
            y0: a.y0.min(b.y0),
            y1: a.y1.max(b.y1),
        },
    }
}

/// One capture/encode setup for the current screen size.
struct Pipeline {
    cap: Capturer,
    job_tx: mpsc::SyncSender<Job>,
    ret_rx: mpsc::Receiver<Returned>,
    encode: std::thread::JoinHandle<()>,
}

/// Runs the pipeline. With a `Screen` (dynamic resolution), a client's size request
/// ends the capture loop: the encoder drains, the screen is resized and the pipeline
/// is rebuilt at the new size, and clients get the new geometry and a keyframe.
pub fn spawn(
    cfg: VideoConfig,
    hub: Arc<Hub>,
    mut screen: Option<crate::screen::Screen>,
) -> Result<(), String> {
    if let Some(s) = &screen {
        *hub.resize_max.lock() = Some(s.max());
    }
    let mut p = build(&cfg, &hub)?;
    std::thread::Builder::new()
        .name("capture".into())
        .spawn(move || loop {
            let Pipeline {
                mut cap,
                job_tx,
                ret_rx,
                encode,
            } = p;
            if let Err(e) = capture_loop(&mut cap, cfg.clone(), hub.clone(), job_tx, ret_rx) {
                #[cfg(target_os = "linux")]
                let resized = cap.geometry_changed();
                #[cfg(not(target_os = "linux"))]
                let resized = false;
                if resized {
                    log::info!("capture geometry changed: {e}");
                } else {
                    log::error!("capture loop ended: {e}");
                    crate::leave(1);
                }
            }
            drop(cap);
            let _ = encode.join();
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            let display_request = hub.display_req.lock().take();
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            if let Some(request) = display_request {
                // A resize for the old monitor must not be applied to the new one.
                hub.resize_req.lock().take();
                p = switch_display(request, &cfg, &hub, &mut screen).unwrap_or_else(|e| {
                    log::error!("display switch failed: {e}");
                    crate::leave(1);
                });
                continue;
            }
            let req = hub.resize_req.lock().take();
            if let (Some(s), Some((w, h))) = (screen.as_mut(), req) {
                if let Err(e) = s.resize(w, h) {
                    log::warn!("resize to {w}x{h} failed: {e}");
                }
            }
            p = match build(&cfg, &hub) {
                Ok(p) => p,
                Err(e) => {
                    log::error!("video restart failed: {e}");
                    crate::leave(1);
                }
            };
        })
        .unwrap();
    Ok(())
}

#[cfg(target_os = "linux")]
fn switch_display(
    request: crate::linux::DisplayRequest,
    cfg: &VideoConfig,
    hub: &Arc<Hub>,
    _screen: &mut Option<crate::screen::Screen>,
) -> Result<Pipeline, String> {
    let previous = crate::linux::current_display_id();
    let open = |id| {
        crate::linux::select_display(id)?;
        build(cfg, hub)
    };
    let attempt = request
        .ready
        .recv_timeout(Duration::from_secs(2))
        .map_err(|e| e.to_string())
        .and_then(|_| open(request.id));
    let pipeline = attempt.or_else(|e| {
        log::warn!("display switch: {e}; restoring the previous display");
        open(previous)
    })?;
    *hub.input.lock() = Some(request.sender);
    Ok(pipeline)
}

#[cfg(target_os = "macos")]
fn switch_display(
    request: crate::mac::DisplayRequest,
    cfg: &VideoConfig,
    hub: &Arc<Hub>,
    screen: &mut Option<crate::screen::Screen>,
) -> Result<Pipeline, String> {
    let previous = crate::mac::display();
    let mut open = |id| {
        // Best effort: an app-only mode change is undone by macOS when voxl exits.
        if let Some(mut old) = screen.take() {
            if let Err(e) = old.restore() {
                log::warn!("could not restore the previous display mode: {e}");
            }
        }
        crate::mac::select_display(id)?;
        *screen = if cfg.enable_resize {
            crate::screen::Screen::open(None)
                .inspect_err(|e| {
                    log::warn!("dynamic resolution unavailable: {e}");
                })
                .ok()
        } else {
            None
        };
        *hub.resize_max.lock() = screen.as_ref().map(|s| s.max());
        build(cfg, hub)
    };
    if request.ready.recv_timeout(Duration::from_secs(2)).is_err() {
        log::warn!("display switch: input is still busy with the previous source");
    }
    let pipeline = open(request.id).or_else(|e| {
        log::warn!("display switch: {e}; restoring the previous source");
        open(previous)
    })?;
    crate::mac::commit_target();
    *hub.input.lock() = Some(request.sender);
    Ok(pipeline)
}

fn build(cfg: &VideoConfig, hub: &Arc<Hub>) -> Result<Pipeline, String> {
    let cap = Capturer::new(cfg.display.as_deref())?;
    let (w, h) = (cap.width, cap.height);
    hub.width.store(w, Ordering::Relaxed);
    hub.height.store(h, Ordering::Relaxed);
    hub.activity.reset(w, h);
    let (job_tx, job_rx) = mpsc::sync_channel::<Job>(1);
    let (ret_tx, ret_rx) = mpsc::channel::<Returned>();
    let layout = stripe_layout(h, cfg.stripes);
    let want_codec = VideoCodec::H264;
    // Stripes exist to spare x264 what has not changed.
    let preference = if layout.len() == 1 {
        cfg.encoder
    } else {
        EncoderPreference::X264
    };
    let max_kbps = cfg.max_kbps;
    let mut stripes = Vec::new();
    for &(y, sh) in &layout {
        let fixed = if cfg.adaptive_threads {
            1
        } else {
            (cfg.threads / layout.len() as u32).max(1)
        };
        let ecfg = EncoderConfig {
            width: w,
            height: sh,
            fps: cfg.fps,
            preset: cfg.preset.clone(),
            threads: fixed,
            crf: cfg.crf,
            max_kbps,
            codec: want_codec,
            preference,
        };
        let max_threads = if cfg.adaptive_threads {
            (cfg.threads / layout.len() as u32).max(1)
        } else {
            1
        };
        stripes.push(Stripe {
            y: y as usize,
            h: sh as usize,
            enc: Encoder::new(&ecfg)?,
            cfg: ecfg,
            max_threads,
            applied_kbps: 0,
            applied_crf: -1.0,
            hw_failures: 0,
        });
    }
    let active_backend = stripes
        .first()
        .map(|s| s.enc.backend_name())
        .unwrap_or("x264");
    let active_codec = stripes
        .first()
        .map(|s| s.enc.codec())
        .unwrap_or(VideoCodec::H264);
    let active_hw = stripes.first().is_some_and(|s| s.enc.is_hardware());
    telemetry::record_active_encoder(active_backend, active_codec, active_hw, false);
    log::info!(
        "capturing {}x{} @ {} fps, encoder {} (codec={}, hw={}, preset={}, threads={})",
        w,
        h,
        cfg.fps,
        active_backend,
        active_codec.name(),
        active_hw,
        cfg.preset,
        cfg.threads
    );
    {
        let mut extra = hub.hello_extra.lock();
        extra.insert("encoder".into(), active_backend.into());
        extra.insert("codec".into(), active_codec.name().into());
        extra.insert("hardwareEncoder".into(), active_hw.into());
    }
    *hub.stripes.lock() = layout;
    let hub2 = hub.clone();
    let encode = std::thread::Builder::new()
        .name("encode".into())
        .spawn(move || encode_loop(stripes, job_rx, ret_tx, hub2))
        .unwrap();
    #[cfg(target_os = "linux")]
    {
        let mut extra = hub.hello_extra.lock();
        if let Some(info) = crate::linux::display_info() {
            extra.insert("displays".into(), info);
        } else {
            extra.remove("displays");
        }
    }
    #[cfg(target_os = "macos")]
    {
        let resizing = hub.resize_max.lock().is_some();
        let mut extra = hub.hello_extra.lock();
        extra.insert("displays".into(), crate::mac::display_info());
        if resizing {
            extra.insert(
                "resize".into(),
                serde_json::json!({ "scale": crate::mac::resize_scale() }),
            );
        } else {
            extra.remove("resize");
        }
    }
    // New geometry (and a keyframe) for clients already connected; no-op at startup.
    hub.restart_clients();
    Ok(Pipeline {
        cap,
        job_tx,
        ret_rx,
        encode,
    })
}

/// Whether every viewer has room for another frame. A viewer that has none is told that its link holds
/// the stream back if the stream `asks` for the frame: a small sharpening pass only waits.
fn flow_ok(hub: &Hub, interval_ms: f64, asks: bool) -> bool {
    let now = Instant::now();
    let mut ok = true;
    for c in hub.video_clients() {
        let (n, age) = c.backlog_at(now);
        if n == 0 {
            continue;
        }
        // Each viewer's own target: a slow viewer's shared one must not tighten a fast one's limits.
        let low_bw = c.link.lock().target < 2500.0;
        let rtt = c.round_trip();
        // Enough frames in flight to cover one RTT plus decode, tighter on low-bandwidth links
        // so slow cellular links don't accumulate deep TCP queues.
        let max_n = if low_bw {
            (((rtt + 25.0) / interval_ms).ceil() as usize + 1).clamp(2, 8)
        } else {
            (((rtt + 40.0) / interval_ms).ceil() as usize + 2).clamp(3, 40)
        };
        let max_age = rtt as u128 + if low_bw { 70 } else { 100 };
        if age > 4000 {
            // Stalled client (hidden tab, dead socket): stop letting it gate everyone. It gets a
            // keyframe once it is heard again ([`Client::heard`]).
            log::warn!(
                "client {} stalled ({} frames, {} ms); no picture until it answers",
                c.id,
                n,
                age
            );
            c.clear_inflight();
            c.started.store(false, Ordering::Relaxed);
            c.stalled.store(true, Ordering::Relaxed);
            continue;
        }
        // Every viewer at its own limit is told so, not only the first one found: a second slow
        // viewer's acks would otherwise count as the stream's own pace and its link go unmeasured.
        if n >= max_n || age > max_age {
            if asks {
                c.note_held_back(now);
            }
            ok = false;
        }
    }
    ok
}

/// The most frames a second while big areas keep changing (0 = no limit): what the setting says, or
/// its higher limit while every viewer's link has room to spare, as the bits are there anyway then.
/// A slow link never has room, so there it is what the setting says.
fn motion_limit(hub: &Hub, clients: &[Arc<Client>]) -> u32 {
    let big_frame_bits = hub.stats.big_frame_bits.load(Ordering::Relaxed);
    let now = Instant::now();
    // Every link is asked: each remembers whether it had room.
    let roomy = clients
        .iter()
        .filter(|c| c.started.load(Ordering::Relaxed) && !c.recorder.load(Ordering::Relaxed))
        .fold(true, |all, c| {
            c.link.lock().roomy(big_frame_bits, now) && all
        });
    if roomy {
        ROOMY_MOTION_FPS.load(Ordering::Relaxed)
    } else {
        MOTION_FPS.load(Ordering::Relaxed)
    }
}

/// Regional sharpening. Blocks encoded while they changed carry motion-level quality;
/// once a block has been still for a while it is re-encoded at paint-over quality,
/// even while other parts of the screen keep moving (a playing video would otherwise
/// keep the frame-level paint-over from ever running).
struct Refiner {
    epoch: Instant,
    changed_ms: Vec<u32>,
    pending: Vec<bool>,
    last_refine: Instant,
    cols: usize,
}

const REFINE_STILL_MS: u32 = 300;
const REFINE_EVERY: Duration = Duration::from_millis(250);

impl Refiner {
    fn new(blocks: usize, cols: usize) -> Self {
        Refiner {
            epoch: Instant::now(),
            changed_ms: vec![0; blocks],
            pending: vec![false; blocks],
            last_refine: Instant::now(),
            cols,
        }
    }
    fn now(&self) -> u32 {
        self.epoch.elapsed().as_millis() as u32
    }
    fn mark(&mut self, dirty: &[u8]) {
        let now = self.now();
        for (i, &d) in dirty.iter().enumerate() {
            if d != 0 {
                self.pending[i] = true;
                self.changed_ms[i] = now;
            }
        }
    }
    fn mark_all(&mut self) {
        let now = self.now();
        self.pending.fill(true);
        self.changed_ms.fill(now);
    }
    fn clear_all(&mut self) {
        self.pending.fill(false);
    }
    /// Every block not yet sharpened (1 = encode) and the row band they span.
    fn pending_map(&self) -> Option<(Vec<u8>, Band)> {
        let (mut r0, mut r1) = (usize::MAX, 0);
        let map: Vec<u8> = self
            .pending
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                if p {
                    r0 = r0.min(i / self.cols);
                    r1 = r1.max(i / self.cols + 1);
                }
                p as u8
            })
            .collect();
        (r1 > r0).then(|| {
            (
                map,
                Band {
                    y0: (r0 * 16) as u32,
                    y1: (r1 * 16) as u32,
                },
            )
        })
    }
    /// Blocks due for sharpening (1 = refine) and the row band they span. They stay pending if more
    /// passes are to follow (`keep`).
    fn due(&mut self, keep: bool) -> Option<(Vec<u8>, Band)> {
        if self.last_refine.elapsed() < REFINE_EVERY {
            return None;
        }
        let now = self.now();
        let mut map = vec![0u8; self.pending.len()];
        let (mut r0, mut r1, mut any) = (usize::MAX, 0, false);
        for (i, m) in map.iter_mut().enumerate() {
            if self.pending[i] && now.saturating_sub(self.changed_ms[i]) >= REFINE_STILL_MS {
                *m = 1;
                self.pending[i] = keep;
                let row = i / self.cols;
                r0 = r0.min(row);
                r1 = r1.max(row + 1);
                any = true;
            }
        }
        if !any {
            return None;
        }
        self.last_refine = Instant::now();
        Some((
            map,
            Band {
                y0: (r0 * 16) as u32,
                y1: (r1 * 16) as u32,
            },
        ))
    }
}

/// Notes the damage the capturer has taken for /wait, whether or not anyone is watching.
fn note_changes(cap: &mut Capturer, hub: &Hub) {
    if !cap.changes.is_empty() {
        hub.activity.note(&cap.changes);
        cap.changes.clear();
    }
}

fn capture_loop(
    cap: &mut Capturer,
    cfg: VideoConfig,
    hub: Arc<Hub>,
    job_tx: mpsc::SyncSender<Job>,
    ret_rx: mpsc::Receiver<Returned>,
) -> Result<(), String> {
    let (w, h) = (cap.width as usize, cap.height as usize);
    let mut pool: Vec<Option<Box<I420>>> = vec![
        Some(Box::new(I420::new(w, h))),
        Some(Box::new(I420::new(w, h))),
    ];
    let mut pending: [Option<Band>; 2] = [Some(cap.full()), Some(cap.full())];
    let mut next_idx = 0usize;
    let interval = Duration::from_secs_f64(1.0 / cfg.fps as f64);
    // Allow slight early capture so source jitter doesn't alias into dropped frames.
    let min_interval = interval.mul_f64(0.85);
    let interval_ms = interval.as_secs_f64() * 1000.0;
    let mut last_capture = Instant::now() - interval;
    let mut last_motion = Instant::now();
    let mut last_telemetry = Instant::now() - telemetry::TELEMETRY_EVERY;
    let init_cap = cfg.max_kbps;
    let init_target = if init_cap > 0 {
        START_KBPS.min(init_cap as f64)
    } else {
        START_KBPS
    };
    hub.target_kbps.store(init_target as u32, Ordering::Relaxed);
    let mut had_clients = false;
    let mut full_next = true;
    let blocks = w.div_ceil(16) * h.div_ceil(16);
    let mut refiner = Refiner::new(blocks, w.div_ceil(16));
    let new_sharpener = |videotoolbox: bool| {
        Sharpener::new(
            cfg.paintover_burst,
            Duration::from_millis(cfg.paintover_delay_ms),
            cfg.crf,
            cfg.paintover_crf,
            videotoolbox,
            blocks,
            Instant::now(),
        )
    };
    let mut sharpens_for_videotoolbox = telemetry::videotoolbox_active();
    let mut sharpener = new_sharpener(sharpens_for_videotoolbox);
    // The last frame sent was big motion, so the next one waits for the motion frame rate.
    let mut last_big = false;
    let debug_marker = std::env::var("VOXL_DEBUG_MARKER").is_ok();
    let mut last_requested_codec = match telemetry::ACTIVE_CODEC_WIRE.load(Ordering::Relaxed) {
        1 => VideoCodec::Hevc,
        _ => VideoCodec::H264,
    };
    let mut last_codec_downgrade: Option<Instant> = None;

    loop {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if hub.display_req.lock().is_some() {
            return Ok(());
        }
        // A closed window has no other size, and setting its capture up again would fail.
        #[cfg(target_os = "macos")]
        if cap.ended() {
            hub.resize_req.lock().take();
            hub.pixel_cap_rebuild.store(false, Ordering::Relaxed);
        }
        if hub.resize_req.lock().is_some()
            || hub.pixel_cap_rebuild.swap(false, Ordering::Relaxed)
            || cap.needs_rebuild()
        {
            return Ok(());
        }
        cap.pump()?;
        if cap.needs_rebuild() {
            return Ok(());
        }
        note_changes(cap, &hub);
        hub.drain_wake();
        let snaps = std::mem::take(&mut *hub.snapshots.lock());
        if !snaps.is_empty() {
            // The whole current screen, whether or not anyone is watching. Damage
            // stays pending, so the stream still sends what changed. Only the pixels
            // are copied here (the framebuffer is live); the PNG is made off this thread.
            // The capturer takes the damage for exactly these pixels with them, so the
            // screenshot's seq covers what it shows and nothing drawn after it.
            let bgrx = cap.snapshot()?;
            note_changes(cap, &hub);
            let shot = Arc::new(crate::record::Snapshot {
                width: w,
                height: h,
                bgrx,
                seq: hub.activity.seq(),
            });
            for tx in snaps {
                let _ = tx.send(shot.clone());
            }
        }
        // x264 took over from a failed Apple encoder.
        if sharpens_for_videotoolbox != telemetry::videotoolbox_active() {
            sharpens_for_videotoolbox = !sharpens_for_videotoolbox;
            sharpener = new_sharpener(sharpens_for_videotoolbox);
            refiner.mark_all();
        }
        let target = hub.target_kbps.load(Ordering::Relaxed);
        while let Ok(r) = ret_rx.try_recv() {
            pool[r.idx] = Some(r.buf);
            if sharpener.made(&r.outcome, target, Instant::now()) {
                refiner.clear_all();
            }
        }
        let clients = hub.video_clients();
        if clients.is_empty() {
            if had_clients {
                let reset_cap = cfg.max_kbps;
                let reset_target = if reset_cap > 0 {
                    START_KBPS.min(reset_cap as f64)
                } else {
                    START_KBPS
                };
                hub.target_kbps
                    .store(reset_target as u32, Ordering::Relaxed);
                telemetry::WEAK_LINK.store(false, Ordering::Relaxed);
            }
            had_clients = false;
            wait_any(&[cap.fd(), hub.waker.waitable()], 500);
            continue;
        }
        let max_cap = cfg.max_kbps;
        let now_eval = Instant::now();
        let weak_link = telemetry::update_clients_link_and_rate(
            &hub,
            &clients,
            max_cap,
            cfg.min_kbps,
            now_eval,
        );
        telemetry::WEAK_LINK.store(weak_link, Ordering::Relaxed);

        // Dynamic codec negotiation: switch live between H.264 and HEVC without disconnecting.
        if codec_policy::HEVC_UNAVAILABLE.load(Ordering::Relaxed)
            && last_requested_codec == VideoCodec::Hevc
        {
            last_requested_codec = VideoCodec::H264;
        }
        let can_hw_switch = telemetry::videotoolbox_active()
            && !codec_policy::HEVC_UNAVAILABLE.load(Ordering::Relaxed);
        let recording_active = hub.active_recorders.load(Ordering::Relaxed) > 0;
        let all_clients_hevc = clients
            .iter()
            .all(|c| c.supports_hevc.load(Ordering::Relaxed));
        let downgraded_recently = last_codec_downgrade
            .is_some_and(|t| t.elapsed() < codec_policy::CODEC_UPGRADE_HYSTERESIS);
        let desired_codec = codec_policy::decide_desired_codec(
            can_hw_switch,
            recording_active,
            all_clients_hevc,
            last_requested_codec,
            downgraded_recently,
        );
        let codec_switch_due = desired_codec != last_requested_codec;

        if last_telemetry.elapsed() >= telemetry::TELEMETRY_EVERY {
            let idle = !cap.damaged && last_motion.elapsed() >= Duration::from_millis(350);
            telemetry::emit_telemetry(&hub, &clients, idle);
            last_telemetry = Instant::now();
        }
        let want_key = clients
            .iter()
            .any(|c| c.needs_keyframe.load(Ordering::Relaxed))
            || codec_switch_due;
        if !had_clients {
            had_clients = true;
            // Our shm copy may be stale: re-grab everything once.
            cap.grab(cap.full())?;
            pending = [Some(cap.full()), Some(cap.full())];
            cap.damaged = true;
            full_next = true;
        }
        let target = hub.target_kbps.load(Ordering::Relaxed);
        let arrived = clients.iter().all(|c| c.backlog().0 == 0);
        let pass = sharpener.next_pass(last_motion.elapsed(), target, arrived, Instant::now());
        let paintover_due = matches!(pass, NextPass::Due { .. });
        if let (false, false, NextPass::In(ms)) = (cap.damaged, want_key, pass) {
            wait_any(&[cap.fd(), hub.waker.waitable()], ms);
            continue;
        }
        let since = last_capture.elapsed();
        // Ghostex: while big areas keep changing, fewer frames with more bits each: text stays
        // readable as it scrolls, where 60 starved frames a second turned it into blocks.
        let motion_fps = motion_limit(&hub, &clients);
        let slowed = last_big && !want_key && motion_fps > 0 && motion_fps < cfg.fps;
        let min_wait = if slowed {
            Duration::from_secs_f64(1.0 / motion_fps as f64).mul_f64(0.85)
        } else {
            min_interval
        };
        if since < min_wait {
            let rem = min_wait - since;
            wait_any(
                &[hub.waker.waitable()],
                (rem.as_micros() as i32 + 999) / 1000,
            );
            continue;
        }
        // Apps present a frame as a burst of puts; give the burst a moment to land so
        // the capture holds one whole frame instead of its first tiles.
        if let Some(t) = cap.damaged_at {
            let el = t.elapsed();
            if el < cfg.coalesce {
                let rem = cfg.coalesce - el;
                std::thread::sleep(rem);
                continue;
            }
        }
        // A small pass waits its turn; only a change is held back.
        let asks = cap.damaged || !Sharpener::small_passes(target);
        if !want_key && !flow_ok(&hub, interval_ms, asks) {
            hub.stats.flow_blocked.fetch_add(1, Ordering::Relaxed);
            // Every answer from a viewer wakes the loop.
            let ms = if asks { 4 } else { 100 };
            wait_any(&[cap.fd(), hub.waker.waitable()], ms);
            continue;
        }
        // Need a free buffer (the encoder may still hold the other).
        if pool[next_idx].is_none() {
            match ret_rx.recv_timeout(Duration::from_millis(50)) {
                Ok(r) => {
                    pool[r.idx] = Some(r.buf);
                    if sharpener.made(&r.outcome, target, Instant::now()) {
                        refiner.clear_all();
                    }
                }
                Err(_) => continue,
            }
            if pool[next_idx].is_none() {
                continue;
            }
        }

        let t0 = Instant::now();
        let origin = cap.damaged_at.unwrap_or(t0);
        hub.stats
            .damage_wait_us
            .fetch_add((t0 - origin).as_micros() as u64, Ordering::Relaxed);
        let mut band = None;
        let mut mb_dirty = (!full_next).then(|| cap.take_mb_map());
        if full_next {
            cap.take_mb_map();
            full_next = false;
        }
        let changed = mb_dirty.as_ref().map_or(blocks, |m| {
            m.iter().filter(|&&changed| changed != 0).count()
        });
        let big = mb_dirty.is_some() && changed * BIG_MOTION_SHARE >= blocks;
        match &mb_dirty {
            Some(m) => refiner.mark(m),
            None => refiner.mark_all(),
        }
        if cap.damaged {
            band = cap.take_damage()?;
            if let Some(b) = band {
                cap.grab(b)?;
            }
        }
        let t1 = Instant::now();
        if debug_marker {
            log::info!(
                "cap dt {:.1} ms band {:?} grab {} us",
                last_capture.elapsed().as_secs_f64() * 1000.0,
                band,
                (t1 - t0).as_micros()
            );
        }
        let marker_ms = match cap.bgrx() {
            Some((px, stride)) if debug_marker => marker_probe(px, stride, "grab"),
            _ => -1,
        };
        let is_motion = band.is_some();
        let span = if slowed && big {
            (cfg.fps / motion_fps).max(1)
        } else {
            1
        };
        last_big = is_motion && big;
        if last_big {
            *hub.big_motion_at.lock() = Some(t1);
        }
        if !is_motion && !want_key && !paintover_due {
            // Damage was empty after all.
            continue;
        }
        // Sharpen only what was sent at motion quality; nothing pending, nothing to send.
        let paint_map = if paintover_due && !is_motion && !want_key {
            match refiner.pending_map() {
                Some(m) => Some(m),
                None => {
                    sharpener.done();
                    continue;
                }
            }
        } else {
            None
        };
        let idx = next_idx;
        let mut buf = pool[idx].take().unwrap();
        #[cfg(target_os = "macos")]
        let pixel_buf = if telemetry::ACTIVE_HW.load(Ordering::Relaxed) && cfg.stripes == 1 {
            cap.retain_pixel_buffer().map(Arc::new)
        } else {
            None
        };
        #[cfg(target_os = "macos")]
        let used_zero_copy = pixel_buf.is_some();
        #[cfg(not(target_os = "macos"))]
        let used_zero_copy = false;

        if used_zero_copy {
            // Keep both I420 pool slots marked dirty so any future fallback (window ended, x264)
            // converts a full frame instead of reading stale pixels.
            pending[idx] = Some(cap.full());
            pending[1 - idx] = Some(cap.full());
        } else {
            let todo = match (pending[idx], band) {
                (p, Some(b)) => Some(union(p, b)),
                (p, None) => p,
            };
            if let Some(b) = band {
                pending[1 - idx] = Some(union(pending[1 - idx], b));
            }
            pending[idx] = None;
            if let Some(t) = todo {
                cap.convert(&mut buf, t.y0 as usize, t.y1 as usize, cfg.convert_threads);
            }
        }
        let t2 = Instant::now();
        hub.stats
            .grab_us
            .fetch_add((t1 - t0).as_micros() as u64, Ordering::Relaxed);
        hub.stats
            .convert_us
            .fetch_add((t2 - t1).as_micros() as u64, Ordering::Relaxed);
        hub.stats.captured.fetch_add(1, Ordering::Relaxed);

        let mut refine = None;
        let (mut crf, mut last_pass, mut pass_of, mut fills) = (cfg.crf, false, None, false);
        let paintover = if is_motion {
            last_motion = Instant::now();
            crf = sharpener.changed(changed, target);
            // Piggyback sharpening of blocks that have gone still on this frame.
            let (along, a_pass) = sharpener.along(crf, target);
            refine = if want_key { None } else { refiner.due(a_pass) };
            if refine.is_some() {
                crf = along;
                pass_of = a_pass.then(|| sharpener.pass_out(target));
            }
            refine.is_some()
        } else if let (false, NextPass::Due { quantizer, last }) = (want_key, pass) {
            (crf, last_pass) = (quantizer, last);
            pass_of = Some(sharpener.pass_out(target));
            fills = Sharpener::small_passes(target);
            hub.stats.paintovers.fetch_add(1, Ordering::Relaxed);
            true
        } else {
            false
        };
        if want_key {
            for c in &clients {
                c.needs_keyframe.store(false, Ordering::Relaxed);
            }
            // A keyframe is squeezed into the rate cap; sharpen all of it once still. It is no pass
            // itself, and on a still screen no change would bring the passes.
            refiner.mark_all();
            crf = sharpener.changed(blocks, target);
        }
        let frame_paintover = paintover && refine.is_none();
        // A refinement frame encodes what moved plus what is due; everything else stays skipped.
        let mb_map = if want_key {
            None
        } else if frame_paintover {
            paint_map.map(|(m, b)| {
                band = Some(match band {
                    Some(x) => union(Some(x), b),
                    None => b,
                });
                Arc::new(m)
            })
        } else if let Some((rmap, rband)) = refine.take() {
            band = Some(match band {
                Some(b) => union(Some(b), rband),
                None => rband,
            });
            let mut m = mb_dirty.take().unwrap_or_else(|| vec![1; rmap.len()]);
            for (d, r) in m.iter_mut().zip(rmap) {
                *d |= r;
            }
            hub.stats.refines.fetch_add(1, Ordering::Relaxed);
            Some(Arc::new(m))
        } else {
            mb_dirty.take().map(Arc::new)
        };
        last_capture = t0;
        next_idx = 1 - idx;
        if desired_codec == VideoCodec::H264 && last_requested_codec == VideoCodec::Hevc {
            last_codec_downgrade = Some(Instant::now());
        }
        last_requested_codec = desired_codec;
        if job_tx
            .send(Job {
                buf,
                #[cfg(target_os = "macos")]
                pixel_buf,
                want_codec: desired_codec,
                span,
                big: last_big,
                idx,
                force_idr: want_key,
                crf,
                sized: sharpener.sizes(target),
                paintover,
                paintover_final: last_pass,
                pass_of,
                fills,
                mb_dirty: mb_map,
                band,
                captured_at: origin,
                marker_ms,
            })
            .is_err()
        {
            return Err("encoder gone".into());
        }
    }
}

/// Split the screen into horizontal stripes, each an independent H.264 stream.
/// x264 pays ~9 ms of CPU per 2560x1600 frame even when nothing changed, and sliced
/// threading triples that; independent single-threaded stripes are encoded in
/// parallel (low latency) and only when they changed (low CPU).
fn stripe_layout(height: u32, n: u32) -> Vec<(u32, u32)> {
    let n = n.clamp(1, 16);
    let each = (height.div_ceil(n) + 15) & !15;
    let mut v = Vec::new();
    let mut y = 0;
    while y < height {
        let h = each.min(height - y);
        v.push((y, h));
        y += h;
    }
    v
}

struct Stripe {
    y: usize,
    h: usize,
    enc: Encoder,
    cfg: EncoderConfig,
    /// Sliced threads to fan out to under sustained heavy motion (1 = never).
    max_threads: u32,
    applied_kbps: u32,
    applied_crf: f32,
    /// Frames in a row that a hardware encoder failed on.
    hw_failures: u32,
}

/// So many frames in a row a hardware encoder may fail on, each time opened anew, before x264 takes
/// over.
const MAX_HW_FAILURES: u32 = 3;

const HDR: usize = 16;

struct SendPtr<T>(*const T);
unsafe impl<T> Send for SendPtr<T> {}
impl<T> Clone for SendPtr<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for SendPtr<T> {}

struct StripeJob {
    /// Valid until the worker replies: the encode loop waits for every stripe.
    buf: SendPtr<I420>,
    #[cfg(target_os = "macos")]
    pixel_buf: Option<Arc<crate::mac::capture::RetainedPixelBuffer>>,
    want_codec: VideoCodec,
    ts: i64,
    force_idr: bool,
    /// A paint-over or refinement pass.
    paintover: bool,
    crf: f32,
    /// The quantizer alone is to size the frame, if this stripe's encoder goes by it.
    sized: bool,
    cap: u32,
    mb_dirty: Option<Arc<Vec<u8>>>,
    mb_cols: usize,
}

/// The stripe, what its encoder made of the job, and what that says about the picture.
type StripeResult = (usize, Option<(bool, u8, Vec<u8>)>, Outcome);

/// x264's sliced threading costs ~3x the CPU of one thread on desktop content (and on
/// small updates is even slower), so a stripe encodes single-threaded and only fans out
/// while sustained heavy motion would otherwise blow the frame budget.
struct ThreadGovernor {
    threads: u32,
    ewma_ms: f64,
    heavy: u32,
    light_since: Option<Instant>,
    budget_ms: f64,
    /// One-thread encode time as a function of changed macroblocks, learned from
    /// single-threaded frames, to tell when one thread would fit again.
    fit: CostFit,
    /// Predicted one-thread time while threaded.
    predicted_ms: f64,
}

/// Exponentially weighted least squares fit of encode ms = a + b * changed MBs.
#[derive(Default)]
struct CostFit {
    w: f64,
    x: f64,
    y: f64,
    xx: f64,
    xy: f64,
}

impl CostFit {
    fn add(&mut self, x: f64, y: f64) {
        let k = 0.995;
        self.w = self.w * k + 1.0;
        self.x = self.x * k + x;
        self.y = self.y * k + y;
        self.xx = self.xx * k + x * x;
        self.xy = self.xy * k + x * y;
    }
    fn predict(&self, x: f64) -> Option<f64> {
        if self.w < 30.0 {
            return None;
        }
        let var = self.xx * self.w - self.x * self.x;
        if var <= f64::EPSILON * self.w * self.w {
            return Some(self.y / self.w);
        }
        let b = (self.xy * self.w - self.x * self.y) / var;
        let a = (self.y - b * self.x) / self.w;
        Some(a + b * x)
    }
}

impl ThreadGovernor {
    fn want(&mut self, enc_ms: f64, changed_mbs: f64, max: u32) -> Option<u32> {
        self.ewma_ms = self.ewma_ms * 0.8 + enc_ms * 0.2;
        if self.threads == 1 {
            self.fit.add(changed_mbs, enc_ms);
            // Before one thread runs out of frame budget: encode times vary from frame to
            // frame, and at ~90% of the budget on average enough frames miss it to drop
            // the frame rate.
            self.heavy = if self.ewma_ms > self.budget_ms * 0.65 {
                self.heavy + 1
            } else {
                0
            };
            if self.heavy >= 20 {
                self.predicted_ms = self.ewma_ms;
                return Some(max);
            }
            return None;
        }
        // Without enough one-thread history, assume one thread is no faster than these.
        let one = self.fit.predict(changed_mbs).unwrap_or(enc_ms);
        self.predicted_ms = self.predicted_ms * 0.8 + one * 0.2;
        if self.predicted_ms < self.budget_ms * 0.5 {
            // One thread would fit with room to spare (switching reopens the encoder,
            // which costs a keyframe, so not on a brief lull).
            let since = *self.light_since.get_or_insert_with(Instant::now);
            (since.elapsed() >= Duration::from_secs(2)).then_some(1)
        } else {
            self.light_since = None;
            None
        }
    }
}

/// x264's CRF raises the QP of frames it judges complex, and its quick half-resolution
/// estimate can't follow a dragged window or a fast scroll: the moved area counts as new
/// pixels and the QP lands 7-10 steps above `--crf`, although the real search codes the
/// move as cheap motion vectors (a few KB a frame). Big moves went blocky, with nothing
/// saved that the bitrate cap needed. Motion frames that come out that cheap get a CRF
/// lowered by what the estimate adds, so they stay at the configured quality. Video and
/// new content really are complex, and x264's higher QP there saves real bits, so those
/// are left alone, as are the lower QPs x264 picks for small updates (typing) and
/// paint-overs. VBV still raises the QP when the link is short.
#[derive(Default)]
struct MotionQuality {
    /// QP steps x264's complexity estimate adds to the next frame (negative for simple
    /// ones). x264 blurs it over the frames it encodes, paint-overs included, so each
    /// frame's is a good guess at the next one's.
    complexity: f32,
    /// log2 of the bits per changed macroblock of recent motion frames, scaled to the
    /// configured CRF. Averaged in the log domain: one frame of new content (a menu
    /// opening mid-drag) shouldn't outweigh the run of cheap frames around it.
    mb_bits_log2: f32,
    /// QP steps taken off the CRF of motion frames now.
    applied: f32,
}

/// Most QP steps taken off a motion frame's CRF.
const MAX_MOTION_EXCESS: f32 = 12.0;

/// Bits per changed macroblock (at the configured CRF) under which motion counts as
/// cheap: a dragged window or a scrolled page costs 10-30, video and new content 50 and
/// more.
const CHEAP_MB_BITS: f32 = 40.0;

impl MotionQuality {
    /// The CRF to encode a motion frame with, for the configured `crf`.
    fn crf(&mut self, crf: f32) -> f32 {
        let want = if self.mb_bits_log2 < CHEAP_MB_BITS.log2() {
            self.complexity.clamp(0.0, MAX_MOTION_EXCESS)
        } else {
            0.0
        };
        // Whole steps, and only once the estimate has moved a full step: every change
        // reconfigures x264.
        if (want - self.applied).abs() >= 1.0 {
            self.applied = want.round();
        }
        (crf - self.applied).max(0.0)
    }

    /// Notes what x264 made of a frame it was given `crf` for. `size` is set for a
    /// motion frame (not a paint-over).
    fn note(&mut self, e: &Encoded, crf: f32, size: Option<MotionSize>) {
        // A keyframe's QP isn't picked from the complexity estimate.
        let (false, Some(qp)) = (e.keyframe, e.qp) else {
            return;
        };
        self.observe(crf, qp, e);
        // Small updates cost more per macroblock (headers, a cursor's edges) and never
        // get x264's QP up; only big ones tell what kind of motion this is.
        if let Some(m) = size.filter(|m| m.changed * 16 >= m.mbs) {
            // Halving the quantizer step (6 QP) about doubles the bits.
            let b = (m.bits.max(1) as f32 / m.changed.max(1) as f32).log2() + (qp - m.crf) / 6.0;
            self.mb_bits_log2 = self.mb_bits_log2 * 0.7 + b * 0.3;
        }
    }

    /// x264 starts from QP0 = `crf` + complexity. VBV may raise that before the frame
    /// (to `qp`) and row by row within it (to an average x264 doesn't report), never
    /// below QP0 or, with a VBV buffer over 1.1 frames, below the frame's starting QP,
    /// and `e.crf_avg` is `crf` + average - QP0. So the complexity lies between
    /// `qp - e.crf_avg` (no row raised) and `qp - crf` (nothing raised before the
    /// frame), give or take the rounding of `qp`: one value when VBV stayed out, a range
    /// when it didn't. Then the last estimate is kept while it fits, else moved to the
    /// nearest end, so a frame VBV squeezed doesn't throw away what earlier frames showed.
    fn observe(&mut self, crf: f32, qp: f32, e: &Encoded) {
        let lo = qp - 0.5 - e.crf_avg;
        let hi = qp + 0.5 - crf;
        self.complexity = if hi - lo < 1.25 {
            (lo + hi) / 2.0
        } else {
            self.complexity.max(lo).min(hi)
        };
    }
}

/// How big a motion frame came out, for MotionQuality.
#[derive(Clone, Copy)]
struct MotionSize {
    bits: usize,
    /// Macroblocks that changed, of the stripe's `mbs`.
    changed: usize,
    mbs: usize,
    /// The configured CRF.
    crf: f32,
}

fn stripe_worker(
    i: usize,
    mut s: Stripe,
    rx: mpsc::Receiver<StripeJob>,
    done: mpsc::Sender<StripeResult>,
    debug: bool,
) {
    let mut gov = ThreadGovernor {
        threads: 1,
        ewma_ms: 0.0,
        heavy: 0,
        light_since: None,
        budget_ms: 1000.0 / s.cfg.fps as f64,
        fit: CostFit::default(),
        predicted_ms: 0.0,
    };
    let mut motion = MotionQuality::default();
    while let Ok(mut job) = rx.recv() {
        let switched = codec_policy::switch_stripe_codec(i, &mut s, job.want_codec);
        let force_idr = job.force_idr || switched;

        let buf = unsafe { &*job.buf.0 };
        let is_hw = s.enc.is_hardware();
        let by_quantizer = s.enc.quantizer_sizes();
        if job.sized && by_quantizer {
            job.cap = job.cap.saturating_mul(SIZED_ROOM);
        }
        let is_motion = !force_idr && !job.paintover;
        let crf = if is_motion && !is_hw {
            motion.crf(job.crf)
        } else {
            job.crf
        };
        if force_idr {
            // A keyframe is what a new viewer sees first; don't starve it to the
            // steady-state frame budget, but keep low-bandwidth/cellular IDRs inside the link cap.
            let boost = if is_hw && !s.enc.on_card() {
                if job.cap < 2500 {
                    job.cap
                } else {
                    job.cap.saturating_mul(2).min(16_000)
                }
            } else if job.cap < 2500 {
                job.cap.saturating_mul(2).max(2_000)
            } else {
                job.cap.saturating_mul(4).max(16_000)
            };
            s.enc
                .set_rate_buf(job.crf, boost, boost / s.cfg.fps.max(1) * 8);
            s.applied_kbps = 0;
        } else {
            let moved = s.applied_kbps == 0
                || (job.cap as f64 - s.applied_kbps as f64).abs() > s.applied_kbps as f64 * 0.04;
            if crf != s.applied_crf || moved {
                s.enc.set_rate(crf, job.cap);
                s.applied_crf = crf;
                s.applied_kbps = job.cap;
            }
        }
        let mut out = Vec::with_capacity(64 << 10);
        out.resize(HDR, 0);
        let stripe_mbs = s.h.div_ceil(16) * job.mb_cols;
        let mut changed = stripe_mbs;
        let te = Instant::now();
        #[cfg(target_os = "macos")]
        let zero_copy_pb = is_hw.then(|| job.pixel_buf.as_ref()).flatten();
        #[cfg(not(target_os = "macos"))]
        let zero_copy_pb: Option<()> = None;
        let r = if let Some(pb) = zero_copy_pb {
            #[cfg(target_os = "macos")]
            {
                telemetry::ZERO_COPY_FRAMES.fetch_add(1, Ordering::Relaxed);
                telemetry::LAST_ZERO_COPY.store(true, Ordering::Relaxed);
                s.enc.encode_pixel_buffer(pb.0, job.ts, force_idr, &mut out)
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = pb;
                unreachable!()
            }
        } else {
            telemetry::LAST_ZERO_COPY.store(false, Ordering::Relaxed);
            let suv = buf.stride_uv();
            let planes = Planes {
                y: &buf.y[s.y * buf.width..],
                u: &buf.u[(s.y / 2) * suv..],
                v: &buf.v[(s.y / 2) * suv..],
                stride_y: buf.width,
                stride_uv: suv,
            };
            let mut info = (!is_hw).then(|| job.mb_dirty.as_ref()).flatten().map(|d| {
                let rows = s.h.div_ceil(16);
                let start = (s.y / 16) * job.mb_cols;
                d[start..start + rows * job.mb_cols]
                    .iter()
                    .map(|&x| (x == 0) as u8)
                    .collect::<Vec<u8>>()
            });
            changed = info
                .as_ref()
                .map_or(stripe_mbs, |m| m.iter().filter(|&&c| c == 0).count());
            s.enc.encode(
                &planes,
                job.ts,
                force_idr,
                None,
                info.as_deref_mut(),
                &mut out,
            )
        };
        let frame_codec_wire = s.enc.codec().wire_id();
        if debug {
            let cpu_now = thread_cpu_us();
            log::info!(
                "stripe y{} ({}) encode {} us wall, thread cpu total {} us, {} bytes",
                s.y,
                s.enc.backend_name(),
                te.elapsed().as_micros(),
                cpu_now,
                out.len()
            );
        }
        if !is_hw && s.max_threads > 1 {
            if let Some(t) = gov.want(
                te.elapsed().as_secs_f64() * 1000.0,
                changed as f64,
                s.max_threads,
            ) {
                match Encoder::new(&EncoderConfig {
                    threads: t,
                    ..s.cfg.clone()
                }) {
                    Ok(e) => {
                        log::info!(
                            "stripe {i}: encoder now {t} thread(s) (encode {:.1} ms)",
                            gov.ewma_ms
                        );
                        // A fresh encoder opens with an IDR on its next frame, and
                        // its rate control starts over.
                        s.enc = e;
                        motion = MotionQuality::default();
                        s.applied_kbps = 0;
                        gov.threads = t;
                        gov.heavy = 0;
                        gov.light_since = None;
                    }
                    Err(e) => log::error!("encoder reopen failed: {e}"),
                }
            }
        }
        let outcome = Outcome {
            pass_of: None,
            bytes: if r.is_ok() { out.len() - HDR } else { 0 },
            left_out: r.is_ok() && out.len() == HDR,
            quantizer: r.as_ref().ok().and_then(|e| e.quantizer),
            error: r.as_ref().ok().and_then(|e| e.luma_error),
            by_quantizer,
        };
        let res = match r {
            Ok(e) => {
                s.hw_failures = 0;
                if !is_hw {
                    let size = is_motion.then(|| MotionSize {
                        bits: (out.len() - HDR) * 8,
                        changed,
                        mbs: stripe_mbs,
                        crf: job.crf,
                    });
                    motion.note(&e, crf, size);
                }
                (out.len() > HDR).then_some((e.keyframe, frame_codec_wire, out))
            }
            Err(e) => {
                log::error!("{e}");
                if is_hw {
                    // A dead Apple session gets a new one; an NVIDIA card, or a session that keeps
                    // failing, gives way to x264.
                    s.hw_failures += 1;
                    s.cfg.codec = s.enc.codec();
                    if s.enc.on_card() || s.hw_failures >= MAX_HW_FAILURES {
                        s.cfg.preference = EncoderPreference::X264;
                        s.cfg.codec = VideoCodec::H264;
                    }
                    match Encoder::new(&s.cfg) {
                        // Opens with an IDR on the next frame, like the reopen above.
                        Ok(e) => {
                            log::info!(
                                "encoder reopened: {} (codec={}, hw={})",
                                e.backend_name(),
                                e.codec().name(),
                                e.is_hardware()
                            );
                            telemetry::record_active_encoder(
                                e.backend_name(),
                                e.codec(),
                                e.is_hardware(),
                                false,
                            );
                            s.enc = e;
                            motion = MotionQuality::default();
                            s.applied_kbps = 0;
                            s.applied_crf = -1.0;
                        }
                        Err(e) => log::error!("encoder reopen failed: {e}"),
                    }
                }
                None
            }
        };
        if done.send((i, res, outcome)).is_err() {
            return;
        }
    }
}

fn encode_loop(
    stripes_in: Vec<Stripe>,
    rx: mpsc::Receiver<Job>,
    ret: mpsc::Sender<Returned>,
    hub: Arc<Hub>,
) {
    let epoch = Instant::now();
    let mut frame_id: u32 = 0;
    let n = stripes_in.len();
    let debug_stripes = std::env::var("VOXL_DEBUG_STRIPES").is_ok();
    // Geometry and paint-over bookkeeping stay here; encoders move to their workers.
    let mut stripes: Vec<(usize, usize, bool)> =
        stripes_in.iter().map(|s| (s.y, s.h, false)).collect();
    let (done_tx, done_rx) = mpsc::channel::<StripeResult>();
    let workers: Vec<(mpsc::Sender<StripeJob>, std::thread::JoinHandle<()>)> = stripes_in
        .into_iter()
        .enumerate()
        .map(|(i, s)| {
            let (tx, rx) = mpsc::channel();
            let done = done_tx.clone();
            let h = std::thread::Builder::new()
                .name(format!("enc-{i}"))
                .spawn(move || stripe_worker(i, s, rx, done, debug_stripes))
                .unwrap();
            (tx, h)
        })
        .collect();
    let mut last_hello_gen = telemetry::encoder_gen();
    while let Ok(job) = rx.recv() {
        let t0 = Instant::now();
        let selected: Vec<bool> = stripes
            .iter()
            .map(|&(y, h, touched)| {
                job.force_idr
                    || (job.paintover && touched)
                    || job
                        .band
                        .is_some_and(|b| (b.y0 as usize) < y + h && (b.y1 as usize) > y)
            })
            .collect();
        if !selected.iter().any(|&x| x) {
            let _ = ret.send(Returned {
                idx: job.idx,
                buf: job.buf,
                outcome: Outcome {
                    pass_of: job.pass_of,
                    ..Default::default()
                },
            });
            continue;
        }
        let target = hub.target_kbps.load(Ordering::Relaxed);
        let videotoolbox = telemetry::videotoolbox_active();
        // VideoToolbox gets the target as it is.
        // x264 and an NVIDIA card treat every frame as one fixed `1/fps` interval (`b_vfr_input = 0`),
        // so it scales by `job.span` and gives multi-stripe streams 2x area slack.
        let share = if videotoolbox && n == 1 {
            target
        } else {
            ((target as u64 * 2) / n as u64).max(target as u64 / n as u64 + 1) as u32
        };
        let ts = job.captured_at.duration_since(epoch).as_millis() as i64;
        // Persistent per-stripe workers keep each encoder's state warm in one core's cache.
        let buf_ptr = SendPtr(&*job.buf as *const I420);
        let mut pending = 0;
        for (i, &on) in selected.iter().enumerate() {
            if on {
                let cap = if videotoolbox {
                    share
                } else if job.paintover {
                    share.saturating_mul(2)
                } else {
                    // They count every frame as one interval of the configured rate.
                    share.saturating_mul(job.span)
                };
                let _ = workers[i].0.send(StripeJob {
                    buf: buf_ptr,
                    #[cfg(target_os = "macos")]
                    pixel_buf: job.pixel_buf.clone(),
                    want_codec: job.want_codec,
                    ts,
                    force_idr: job.force_idr,
                    paintover: job.paintover,
                    crf: job.crf,
                    sized: job.sized,
                    cap,
                    mb_dirty: job.mb_dirty.clone(),
                    mb_cols: job.buf.width.div_ceil(16),
                });
                pending += 1;
            }
        }
        let mut results: Vec<Option<(bool, u8, Vec<u8>)>> = (0..n).map(|_| None).collect();
        let mut outcome = Outcome {
            pass_of: job.pass_of,
            left_out: true,
            ..Default::default()
        };
        for _ in 0..pending {
            if let Ok((i, r, o)) = done_rx.recv() {
                results[i] = r;
                outcome.bytes += o.bytes;
                outcome.left_out &= o.left_out;
                // The coarsest stripe speaks for the picture.
                outcome.quantizer = match (outcome.quantizer, o.quantizer) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
                outcome.error = o.error;
                outcome.by_quantizer = o.by_quantizer;
            }
        }
        #[cfg(target_os = "macos")]
        drop(job.pixel_buf);
        let give_back = |back: Returned| {
            let _ = ret.send(back);
            if job.paintover_final {
                hub.wake();
            }
        };
        let back = Returned {
            idx: job.idx,
            buf: job.buf,
            outcome,
        };
        // Nothing came out though the encoder was given a frame: it failed, or left the frame out.
        let failed = !back.outcome.left_out;
        // A small pass is given back once it is in flight: the next one waits for its answer.
        let back = if job.fills && back.outcome.bytes > 0 {
            Some(back)
        } else {
            give_back(back);
            None
        };
        for (y, h, touched) in stripes.iter_mut() {
            if job.paintover_final {
                *touched = false;
            }
            if job
                .band
                .is_some_and(|b| (b.y0 as usize) < *y + *h && (b.y1 as usize) > *y)
            {
                *touched = true;
            }
        }
        let parts: Vec<(usize, bool, u8, Vec<u8>)> = results
            .into_iter()
            .enumerate()
            .filter_map(|(i, r)| r.map(|(k, c, o)| (i, k, c, o)))
            .collect();
        if parts.is_empty() {
            if let Some(back) = back {
                give_back(back);
            }
            // The whole picture somebody waits for was left out, or the encoder failed and opens
            // anew with one: it is still owed.
            if job.force_idr || failed {
                for c in hub.video_clients() {
                    if failed || !c.started.load(Ordering::Relaxed) {
                        c.needs_keyframe.store(true, Ordering::Relaxed);
                    }
                }
                hub.wake();
            }
            continue;
        }
        let enc_us = t0.elapsed().as_micros() as u64;
        telemetry::record_encode_us(enc_us);
        telemetry::sync_hello_codec(&hub, &mut last_hello_gen);
        let all_key = parts.len() == n && parts.iter().all(|p| p.1);
        let total: usize = parts.iter().map(|p| p.3.len()).sum();
        hub.stats.encode_us.fetch_add(enc_us, Ordering::Relaxed);
        hub.stats.encoded.fetch_add(1, Ordering::Relaxed);
        hub.stats.bytes.fetch_add(total as u64, Ordering::Relaxed);
        if job.big && !all_key {
            let before = hub.stats.big_frame_bits.load(Ordering::Relaxed);
            let bits = (before + total as u64 * 8) / 2;
            hub.stats.big_frame_bits.store(bits, Ordering::Relaxed);
        }
        if all_key {
            hub.stats.keyframes.fetch_add(1, Ordering::Relaxed);
        }
        frame_id = frame_id.wrapping_add(1);
        // Server-side pipeline latency (capture -> sent) in 1/10 ms, for client stats.
        let mut pipe = (job.captured_at.elapsed().as_micros() / 100).min(u32::MAX as u128) as u32;
        if job.marker_ms >= 0 {
            // Debug: wall-clock send time instead of pipeline latency.
            pipe = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis() as u32;
        }
        let nparts = parts.len() as u8;
        let msgs: Vec<Bytes> = parts
            .into_iter()
            .map(|(i, key, codec_wire, mut out)| {
                // type, flags, frame id, pipe, stripe, stripe count, parts in frame, codec, y
                out[0] = 0x01;
                out[1] = (key as u8) | if job.paintover { 2 } else { 0 };
                out[2..6].copy_from_slice(&frame_id.to_be_bytes());
                out[6..10].copy_from_slice(&pipe.to_be_bytes());
                out[10] = i as u8;
                out[11] = n as u8;
                out[12] = nparts;
                out[13] = codec_wire;
                out[14..16].copy_from_slice(&(stripes[i].0 as u16).to_be_bytes());
                Bytes::from(out)
            })
            .collect();
        let now = Instant::now();
        for c in hub.video_clients() {
            if !c.started.load(Ordering::Relaxed) {
                if !all_key {
                    continue;
                }
                c.started.store(true, Ordering::Relaxed);
                c.clear_inflight();
            }
            if c.inflight.lock().len() > 600 {
                log::warn!("client {} hopelessly behind; dropping", c.id);
                c.send(Out::Text("{\"t\":\"close\"}".into()));
                continue;
            }
            if job.fills {
                c.note_pass_sent(frame_id, total, now);
            } else {
                c.note_frame_sent(frame_id, total, now);
            }
            for m in &msgs {
                c.send(Out::Bin(m.clone()));
            }
        }
        if let Some(back) = back {
            give_back(back);
        }
        hub.stats.send_lat_us.fetch_add(
            job.captured_at.elapsed().as_micros() as u64,
            Ordering::Relaxed,
        );
        if job.marker_ms >= 0 {
            log::info!(
                "marker sent age {} ms (encode {} us)",
                marker_age(job.marker_ms),
                enc_us
            );
        }
    }
    // Wait for every stripe worker to finish dropping its encoder (releasing GPU sessions) before
    // `encode.join()` returns to `spawn()`, which may immediately open a fresh pipeline on resize.
    for (tx, h) in workers {
        drop(tx);
        let _ = h.join();
    }
}

/// Debug: decode the bench loadgen marker at (300,150) and log its age.
/// CPU time this thread has used, in microseconds.
#[cfg(unix)]
fn thread_cpu_us() -> i64 {
    use nix::time::{clock_gettime, ClockId};
    clock_gettime(ClockId::CLOCK_THREAD_CPUTIME_ID)
        .map(|t| t.tv_sec() * 1_000_000 + t.tv_nsec() / 1000)
        .unwrap_or(0)
}

#[cfg(windows)]
fn thread_cpu_us() -> i64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
    let (mut c, mut e, mut k, mut u) = Default::default();
    let ft = |f: FILETIME| ((f.dwHighDateTime as i64) << 32 | f.dwLowDateTime as i64) / 10;
    match unsafe { GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u) } {
        Ok(()) => ft(k) + ft(u),
        Err(_) => 0,
    }
}

fn marker_probe(buf: &[u8], stride: usize, what: &str) -> i64 {
    let mut v: u64 = 0;
    let (mx, my) = std::env::var("VOXL_DEBUG_MARKER")
        .ok()
        .and_then(|s| {
            s.split_once(',')
                .and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?)))
        })
        .unwrap_or((300, 150));
    for b in 0..40 {
        let x = mx + (b % 20) * 24 + 12;
        let y = my + (b / 20) * 24 + 12;
        let i = y * stride + x * 4;
        if buf[i + 2] > 128 {
            v |= 1 << b;
        }
    }
    let ms = (v & 0xffffff) as i64;
    let now = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64)
        & 0xffffff;
    log::info!("marker {} frame {} age {} ms", what, v >> 24, now - ms);
    ms
}

fn marker_age(ms: i64) -> i64 {
    let now = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64)
        & 0xffffff;
    now - ms
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 1280;
    const H: usize = 768;

    /// What the screen shows in a test sequence.
    #[derive(Clone, Copy)]
    enum Scene {
        /// A window of text-like detail dragged 48 px a frame across a gradient desktop.
        Drag,
        /// Noise over the whole screen, new every frame: content that really is complex.
        Noise,
    }

    fn draw(y: &mut [u8], scene: Scene, frame: usize) {
        match scene {
            Scene::Drag => {
                let (ww, wh) = (W / 2, H / 2);
                let x0 = 48 * frame % (W - ww);
                let y0 = H / 4;
                for row in 0..H {
                    let line = &mut y[row * W..(row + 1) * W];
                    line.fill((40 + row * 120 / H) as u8);
                    if (y0..y0 + wh).contains(&row) {
                        let r = row - y0;
                        for (x, p) in line[x0..x0 + ww].iter_mut().enumerate() {
                            // Lines of "glyphs": dark strokes on white, a gap between lines.
                            let glyph =
                                ((x / 9) as u64 * 2654435761 + (r / 18) as u64 * 40503) >> 7;
                            let ink = r % 18 < 12 && (glyph >> (x % 9 + r % 18 % 6)) & 1 == 1;
                            *p = if ink { 30 } else { 235 };
                        }
                    }
                }
            }
            Scene::Noise => {
                let mut state = (frame as u64 + 1).wrapping_mul(0x9E3779B97F4A7C15);
                for p in y.iter_mut() {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    *p = 64 + (state % 128) as u8;
                }
            }
        }
    }

    /// One frame as a stripe worker saw it: the CRF it handed x264 and what came back.
    struct Frame {
        crf: f32,
        e: Encoded,
        complexity: f32,
    }

    /// Encodes frames the way a stripe worker does, under a bitrate cap of `max_kbps`
    /// (0: none), with or without MotionQuality.
    struct Run {
        enc: Encoder,
        motion: MotionQuality,
        correct: bool,
        crf: f32,
        max_kbps: u32,
        applied: f32,
        y: Vec<u8>,
        n: usize,
    }

    impl Run {
        fn new(correct: bool, crf: f32, max_kbps: u32) -> Run {
            Run {
                enc: Encoder::new_x264(&EncoderConfig {
                    width: W as u32,
                    height: H as u32,
                    fps: 60,
                    preset: "ultrafast".into(),
                    threads: 1,
                    crf,
                    max_kbps,
                    codec: VideoCodec::H264,
                    preference: EncoderPreference::X264,
                })
                .unwrap(),
                motion: MotionQuality::default(),
                correct,
                crf,
                max_kbps,
                applied: crf,
                y: vec![0; W * H],
                n: 0,
            }
        }

        /// Encodes the next frame of `scene` as a motion frame, or the current picture
        /// again as a paint-over at `paintover_crf`.
        fn frame(&mut self, scene: Scene, paintover_crf: Option<f32>) -> Frame {
            let motion = paintover_crf.is_none();
            if motion {
                draw(&mut self.y, scene, self.n);
            }
            let c = match paintover_crf {
                Some(c) => c,
                None if self.correct => self.motion.crf(self.crf),
                None => self.crf,
            };
            if c != self.applied {
                self.enc.set_rate(c, self.max_kbps);
                self.applied = c;
            }
            let (u, v) = (vec![128u8; W * H / 4], vec![128u8; W * H / 4]);
            let planes = Planes {
                y: &self.y,
                u: &u,
                v: &v,
                stride_y: W,
                stride_uv: W / 2,
            };
            let mut out = Vec::new();
            let e = self
                .enc
                .encode(
                    &planes,
                    self.n as i64 * 16,
                    self.n == 0,
                    None,
                    None,
                    &mut out,
                )
                .unwrap();
            let mbs = W / 16 * H / 16;
            let size = motion.then_some(MotionSize {
                bits: out.len() * 8,
                changed: mbs,
                mbs,
                crf: self.crf,
            });
            self.motion.note(&e, c, size);
            self.n += 1;
            Frame {
                crf: c,
                complexity: self.motion.complexity,
                e,
            }
        }

        /// 40 motion frames of `scene`; returns the last 30, once rate control settled.
        fn motion(mut self, scene: Scene) -> Vec<Frame> {
            (0..40).map(|_| self.frame(scene, None)).skip(10).collect()
        }
    }

    fn mean(v: impl Iterator<Item = f32>) -> f32 {
        let (sum, n) = v.fold((0.0, 0), |(s, n), x| (s + x, n + 1));
        sum / n as f32
    }

    fn qp(f: &Frame) -> f32 {
        f.e.qp.unwrap()
    }

    #[test]
    fn dragged_window_stays_at_crf() {
        let crf = 24.0;
        let plain = mean(Run::new(false, crf, 0).motion(Scene::Drag).iter().map(qp));
        let corrected = mean(Run::new(true, crf, 0).motion(Scene::Drag).iter().map(qp));
        // The scene has to show the problem for the check below to mean anything.
        assert!(
            plain > crf + 3.0,
            "x264 coded the drag at QP {plain:.1} without the correction (CRF {crf})"
        );
        assert!(
            corrected < crf + 1.0,
            "drag frames at QP {corrected:.1} for CRF {crf}"
        );
    }

    /// Under a bitrate cap VBV raises rows within a frame, which the frame's starting QP
    /// doesn't show; the estimate must not take that for a simple frame and drop the
    /// correction.
    #[test]
    fn capped_drag_keeps_its_estimate() {
        let crf = 24.0;
        // Without a cap the complexity is exactly what x264 added to the QP.
        let plain = Run::new(false, crf, 0).motion(Scene::Drag);
        let complexity = mean(plain.iter().map(|f| qp(f) - f.crf));
        let capped = Run::new(true, crf, 20_000).motion(Scene::Drag);
        let start_qp_says = capped
            .iter()
            .map(|f| qp(f) - f.e.crf_avg)
            .fold(f32::MAX, f32::min);
        assert!(
            start_qp_says < complexity - 4.0,
            "VBV never raised rows enough to matter (lowest {start_qp_says:.1}, complexity {complexity:.1})"
        );
        let lowest = capped.iter().map(|f| f.complexity).fold(f32::MAX, f32::min);
        assert!(
            lowest > complexity - 3.0,
            "estimate fell to {lowest:.1} under the cap, complexity {complexity:.1}"
        );
    }

    /// Content that really is complex keeps x264's QP: lowering it would only spend bits.
    #[test]
    fn complex_content_is_left_alone() {
        let crf = 24.0;
        let plain = mean(Run::new(false, crf, 0).motion(Scene::Noise).iter().map(qp));
        let corrected = Run::new(true, crf, 0).motion(Scene::Noise);
        assert!(
            plain > crf + 3.0,
            "x264 didn't raise the QP for noise ({plain:.1}, CRF {crf})"
        );
        let lowered = corrected.iter().filter(|f| f.crf != crf).count();
        assert_eq!(lowered, 0, "{lowered} noise frames got a lowered CRF");
    }

    /// Once the screen goes still the paint-overs show x264 forgetting the drag, so the
    /// next motion frame isn't handed the drag's correction.
    #[test]
    fn paintovers_wind_the_correction_down() {
        let crf = 24.0;
        let mut run = Run::new(true, crf, 0);
        for _ in 0..40 {
            run.frame(Scene::Drag, None);
        }
        let during = crf - run.motion.crf(crf);
        for _ in 0..3 {
            run.frame(Scene::Drag, Some(16.0));
        }
        let after = crf - run.motion.crf(crf);
        assert!(
            after <= during / 2.0,
            "correction {after} after the paint-overs, {during} during the drag"
        );
    }
}
