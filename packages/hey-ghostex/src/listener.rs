//! Sound in, "that was the name" out.

use std::collections::VecDeque;

use crate::net::{Net, INPUT_FRAMES, STRIDE};
use crate::spectrum::{Spectrum, BANDS, HOP, WINDOW};

pub const SAMPLE_RATE: usize = 16_000;
static WEIGHTS: &[u8] = include_bytes!("../model/hey-ghostex.bin");
/// How sure the network has to be, unless setup measured the user's own voice.
pub const THRESHOLD: f32 = 0.4;
/// The sound kept in memory: the name and the first words after it, for Hex to check.
const KEEP: usize = SAMPLE_RATE * 3;
/// From this score on the network has no doubt.
pub const SURE: f32 = 0.9;
/// The score goes on rising after it reached the threshold: the highest within this long counts.
const RISING: usize = SAMPLE_RATE / 4;
/// The name counts once within this long.
const QUIET_AFTER: usize = SAMPLE_RATE * 2;

/// The name was heard.
#[derive(Clone, Debug)]
pub struct Heard {
    /// How sure the network is, 0 to 1.
    pub score: f32,
    /// The last seconds of sound (16 kHz mono), ending where the name did.
    pub sound: Vec<i16>,
}

pub struct Listener {
    spectrum: Spectrum,
    net: Net,
    /// Sound not yet turned into a frame.
    pending: Vec<f32>,
    /// The newest [`INPUT_FRAMES`] frames.
    frames: Vec<f32>,
    /// New frames since the network's last step.
    fresh: usize,
    kept: VecDeque<i16>,
    threshold: f32,
    /// The threshold was reached: the best score since, and the samples left to wait for a better one.
    rising: Option<(f32, usize)>,
    /// Samples until the name may count again.
    quiet: usize,
    best: f32,
}

impl Default for Listener {
    fn default() -> Self {
        Self::new(THRESHOLD)
    }
}

impl Listener {
    pub fn new(threshold: f32) -> Self {
        Self {
            spectrum: Spectrum::new(),
            net: Net::new(WEIGHTS),
            pending: Vec::with_capacity(WINDOW * 4),
            frames: Vec::with_capacity(INPUT_FRAMES * BANDS),
            fresh: 0,
            kept: VecDeque::with_capacity(KEEP),
            threshold,
            rising: None,
            quiet: 0,
            best: 0.0,
        }
    }

    /// The highest score since the last call: setup's "say it three times" measures the voice by it.
    pub fn take_best(&mut self) -> f32 {
        std::mem::take(&mut self.best)
    }

    /// The last seconds of sound (16 kHz mono).
    pub fn sound(&self) -> Vec<i16> {
        self.kept.iter().copied().collect()
    }

    /// Hears 16 kHz mono sound; answers when the name was in it.
    pub fn hear(&mut self, sound: &[i16]) -> Option<Heard> {
        let mut heard = None;
        for piece in sound.chunks(HOP) {
            for sample in piece {
                if self.kept.len() == KEEP {
                    self.kept.pop_front();
                }
                self.kept.push_back(*sample);
                self.pending.push(f32::from(*sample) / 32_768.0);
            }
            self.quiet = self.quiet.saturating_sub(piece.len());
            while self.pending.len() >= WINDOW {
                let bands = self.spectrum.frame(&self.pending);
                self.pending.drain(..HOP);
                if self.frames.len() == INPUT_FRAMES * BANDS {
                    self.frames.drain(..BANDS);
                }
                self.frames.extend_from_slice(&bands);
                self.fresh += 1;
                let due = if self.frames.len() < INPUT_FRAMES * BANDS {
                    false
                } else {
                    self.fresh >= STRIDE
                };
                if !due {
                    continue;
                }
                self.fresh = 0;
                let score = self.net.step(&self.frames);
                self.best = self.best.max(score);
                self.rising = match self.rising {
                    None if score >= self.threshold && self.quiet == 0 => Some((score, RISING)),
                    None => None,
                    Some((best, left)) if left > HOP * STRIDE && score >= self.threshold => {
                        Some((best.max(score), left - HOP * STRIDE))
                    }
                    Some((best, _)) => {
                        self.quiet = QUIET_AFTER;
                        heard = Some(Heard {
                            score: best.max(score),
                            sound: self.sound(),
                        });
                        None
                    }
                };
            }
        }
        heard
    }

    /// Forgets everything heard so far (the user paused listening).
    pub fn clear(&mut self) {
        self.net.clear();
        self.pending.clear();
        self.frames.clear();
        self.kept.clear();
        self.fresh = 0;
        self.rising = None;
        self.best = 0.0;
    }
}
