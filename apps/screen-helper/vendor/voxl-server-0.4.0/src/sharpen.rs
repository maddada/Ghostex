//! How a picture gets sharp once it stands still.
//!
//! On a good link by a burst of passes a frame apart, each at the full paint-over quality. On a tight
//! link every frame holds up the next change for as long as it is on its way, so nothing is sent at
//! once: a new window comes as coarse as fits into a quarter of a second, and small passes follow,
//! each a little finer and only when the one before has left, until the picture is sharp.

use std::time::{Duration, Instant};

/// Under this target (kbit/s) a link is tight.
const TIGHT_KBPS: u32 = 2500;

/// How long one frame may keep a tight link busy (s).
const FRAME_SECS: f64 = 0.25;

/// What a 16x16 block of dense text costs at quantizer 45 when it is new to the picture (bytes);
/// every six quantizer steps finer double it. Measured with VideoToolbox: 22 to 24 KB for a page at
/// 1280x720.
const TEXT_BLOCK_BYTES: f64 = 6.5;

/// How much finer a pass is than the picture it sharpens.
const STEP: f32 = 2.0;

/// What sharpening asks of the capture loop now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum NextPass {
    /// A pass is due at this quantizer. The last one of a burst and every pass of a tight link has to
    /// go out (`last`): the encoder may leave frames out.
    Due { quantizer: f32, last: bool },
    /// None is due for this long (ms).
    In(i32),
}

/// What the encoder made of a frame.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Outcome {
    /// The still picture whose pass this was ([`Sharpener::pass_out`]).
    pub pass_of: Option<u64>,
    /// What was sent on; 0 when nothing was made.
    pub bytes: usize,
    /// Nothing was made and nothing failed: the encoder left the frame out to keep to its rate.
    ///
    /// CDXC:RemoteScreen 2026-12-23 WHY: Apple's low-latency encoder leaves frames out, keyframes
    /// too, while it is over its rate (WWDC21 session 10158). On a slow link most changes went that
    /// way, and with them the one pass meant to follow, so a still screen could show the window from
    /// before the last change until something moved again.
    pub left_out: bool,
    /// The quantizer the frame's blocks got on average, where the encoder tells it (x264, an NVIDIA
    /// card).
    pub quantizer: Option<f32>,
    /// The mean squared luma error of the whole picture, where the encoder tells it (VideoToolbox).
    pub error: Option<f64>,
    /// The quantizer sizes this encoder's frames ([`crate::encoder::Encoder::quantizer_sizes`]).
    pub by_quantizer: bool,
}

pub(super) struct Sharpener {
    /// Passes of a burst, and how long a picture stands still before the first.
    burst: u32,
    delay: Duration,
    /// The quantizers of a change and of a burst's passes.
    crf: f32,
    burst_crf: f32,
    /// The encoder that made the last frame goes by the quantizer: VideoToolbox takes the finest it is
    /// allowed and leaves out what it has no bits for. x264 keeps every frame inside the rate cap by
    /// itself, and so does VideoToolbox where it has no low-latency mode, which the other codec of the
    /// same computer may have.
    by_quantizer: bool,
    /// Blocks of the whole picture.
    blocks: usize,

    /// Counts still pictures: every change begins a new one.
    still: u64,
    /// Passes left of a good link's burst.
    left: u32,
    /// More of a tight link's small passes are to come.
    more: bool,
    /// The quantizer a tight link's picture still has where it is coarsest; `None` once it is sharp.
    has: Option<f32>,
    /// What the small passes of this picture may still cost.
    allowance: f64,
    /// The encoder's error at its last frame, and how many passes in a row brought nothing.
    error: Option<f64>,
    idle: u32,
    /// A small pass is in the encoder; what comes of it decides about the next.
    in_encoder: bool,
    /// When all that was sent has left, at the target rate. The answers often tell it sooner.
    free_at: Instant,
}

impl Sharpener {
    pub fn new(
        burst: u32,
        delay: Duration,
        crf: f32,
        burst_crf: f32,
        by_quantizer: bool,
        blocks: usize,
        now: Instant,
    ) -> Self {
        Sharpener {
            burst,
            delay,
            crf,
            burst_crf,
            by_quantizer,
            blocks,
            still: 0,
            left: 0,
            more: false,
            has: None,
            allowance: 0.0,
            error: None,
            idle: 0,
            in_encoder: false,
            free_at: now,
        }
    }

    /// The quantizer at which a tight link's picture counts as sharp: halfway between a change and a
    /// burst's passes. At 20, the default, text cannot be told from the screen (43 dB), and going on
    /// to 16 would cost half as much again.
    fn sharp_at(&self) -> f32 {
        (self.crf + self.burst_crf) / 2.0
    }

    /// Whether a still picture gets small passes, one at a time: on a tight link.
    pub fn small_passes(target_kbps: u32) -> bool {
        target_kbps < TIGHT_KBPS
    }

    /// Whether the quantizer alone sizes the frames, so that the encoder's rate control must not hold
    /// them back or leave them out: on a tight link with VideoToolbox. How often they go out is up to
    /// [`Sharpener::next_pass`] and flow control.
    pub fn sizes(&self, target_kbps: u32) -> bool {
        Self::small_passes(target_kbps) && self.by_quantizer
    }

    /// The finest quantizer at which `blocks` new blocks of dense text fit into one frame.
    fn fitting(&self, blocks: usize, target_kbps: u32) -> f32 {
        let room = target_kbps.max(1) as f64 * 125.0 * FRAME_SECS;
        let over = blocks as f64 * TEXT_BLOCK_BYTES / room;
        ((45.0 + 6.0 * over.log2()).round() as f32).clamp(self.sharp_at(), 51.0)
    }

    /// What `blocks` blocks cost from new to sharp if all of them are dense text: no window needs
    /// more, and what does (a photo, noise) is not worth more of a tight link.
    fn text_cost(&self, blocks: usize) -> f64 {
        let finer = (45.0 - self.sharp_at()) as f64 / 6.0;
        blocks as f64 * TEXT_BLOCK_BYTES * finer.exp2()
    }

    /// `blocks` blocks changed, or a keyframe carries all of them. Returns the quantizer to send the
    /// change at.
    ///
    /// CDXC:RemoteScreen 2026-12-23 WHY: a window that came up on a 0.5 Mbit/s link went out as one
    /// frame of 140 KB, a line typed right after it waited two seconds, and in the middle of a scroll
    /// VideoToolbox's rate control let 277 KB through, which stopped a 1.2 Mbit/s link for as long. A
    /// big change is therefore no finer than fits, and a small one no finer than the picture it lands
    /// on: allowed more, VideoToolbox repairs the whole picture with it (31 KB for a typed line
    /// instead of 3).
    pub fn changed(&mut self, blocks: usize, target_kbps: u32) -> f32 {
        self.still += 1;
        self.left = self.burst;
        self.more = self.burst > 0;
        self.in_encoder = false;
        self.error = None;
        self.idle = 0;
        self.allowance =
            (self.allowance.max(0.0) + self.text_cost(blocks)).min(self.text_cost(self.blocks));
        if !self.sizes(target_kbps) {
            // Should the target fall now: x264 may take the last quantizer at once, but what
            // VideoToolbox's rate control made of the change can be as coarse as just fits.
            let coarsest = if self.by_quantizer {
                self.fitting(blocks, target_kbps)
            } else {
                self.sharp_at()
            };
            self.has = Some(self.has.unwrap_or(0.0).max(coarsest));
            return self.crf;
        }
        let quantizer = self
            .crf
            .max(self.fitting(blocks, target_kbps))
            .max(self.has.unwrap_or(0.0));
        // What went at the quantizer of any change is one pass away from sharp.
        self.has = Some(if quantizer > self.crf {
            quantizer
        } else {
            self.sharp_at()
        });
        quantizer
    }

    /// The quantizer of the next small pass.
    fn finer(&self) -> f32 {
        (self.has.unwrap_or(0.0) - STEP).max(self.sharp_at())
    }

    /// The next pass of a picture that has stood `still`; `arrived` says that the viewers have all that
    /// was sent. The target counts at the moment a pass is due: when it falls, the small passes take
    /// over from the burst, and when it rises, the burst is still there.
    pub fn next_pass(
        &self,
        still: Duration,
        target_kbps: u32,
        arrived: bool,
        now: Instant,
    ) -> NextPass {
        let tight = Self::small_passes(target_kbps);
        if !(if tight { self.more } else { self.left > 0 }) {
            return NextPass::In(100);
        }
        if still < self.delay {
            return NextPass::In((self.delay - still).as_millis() as i32 + 1);
        }
        if !tight {
            return NextPass::Due {
                quantizer: self.burst_crf,
                last: self.left == 1,
            };
        }
        if self.in_encoder {
            // The encode loop wakes the capture loop when it knows more.
            return NextPass::In(100);
        }
        if now < self.free_at && !arrived {
            return NextPass::In(((self.free_at - now).as_millis() as i32 + 1).min(100));
        }
        NextPass::Due {
            quantizer: self.finer(),
            last: true,
        }
    }

    /// The quantizer for blocks that have gone still while others go on moving, sent along with a
    /// change that was to go at `change`, and whether that is a small pass
    /// ([`Sharpener::pass_out`]). VideoToolbox encodes the whole picture every time, so on a tight
    /// link it has to be one, or a window would stay coarse for as long as something moves in it.
    pub fn along(&self, change: f32, target_kbps: u32) -> (f32, bool) {
        if self.sizes(target_kbps) {
            (self.finer().min(change), true)
        } else {
            (self.burst_crf, false)
        }
    }

    /// The pass that was due goes to the encoder. Returns which still picture it belongs to.
    pub fn pass_out(&mut self, target_kbps: u32) -> u64 {
        if Self::small_passes(target_kbps) {
            self.in_encoder = true;
        } else {
            self.left = self.left.saturating_sub(1);
        }
        self.still
    }

    /// Nothing is left to sharpen.
    pub fn done(&mut self) {
        self.left = 0;
        self.more = false;
        self.has = None;
    }

    /// Takes in what the encoder made of a frame. Returns true when it was the last pass this picture
    /// needed.
    pub fn made(&mut self, o: &Outcome, target_kbps: u32, now: Instant) -> bool {
        let secs = o.bytes as f64 / (target_kbps.max(1) as f64 * 125.0);
        self.free_at = self.free_at.max(now) + Duration::from_secs_f64(secs);
        if o.bytes > 0 {
            self.by_quantizer = o.by_quantizer;
        }
        let before = self.error;
        self.error = o.error.or(before);
        if o.pass_of != Some(self.still) {
            return false;
        }
        if !self.in_encoder {
            // A pass of a burst, whose last one has to go out.
            if self.left == 0 && o.left_out {
                self.left = 1;
            } else if self.left == 0 {
                self.done();
                return true;
            }
            return false;
        }
        self.in_encoder = false;
        if o.left_out {
            // The same again, a frame later.
            return false;
        }
        let sent_at = self.finer();
        self.has = Some(sent_at);
        self.allowance -= o.bytes as f64;
        // VideoToolbox: the error fell by less than a tenth. x264: next to nothing in the frame, which
        // it also makes while its buffer is empty, or for good once its size prediction has settled on
        // a quantizer too coarse to change anything.
        let (nothing, enough) = match o.quantizer {
            None => {
                let better = matches!((before, o.error), (Some(b), Some(e)) if e < b * 0.9);
                (!better, 1)
            }
            Some(_) => (o.bytes * 30 < self.blocks, 4),
        };
        let at_last = sent_at <= self.sharp_at();
        self.idle = if nothing && at_last { self.idle + 1 } else { 0 };
        if self.idle >= enough || o.quantizer.is_some_and(|q| q <= self.sharp_at() + 1.5) {
            self.done();
        } else if self.allowance <= 0.0 || o.bytes == 0 {
            // As sharp as it gets for now, or the encoder failed. What it has stays known.
            self.left = 0;
            self.more = false;
        }
        !self.more
    }
}
