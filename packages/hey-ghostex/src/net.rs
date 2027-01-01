//! The network, run one step (30 ms) at a time. Its shape is `training/model.py`'s `Net`; the
//! weights are `model/hey-ghostex.bin`, written by `training/export.py` with the batch norms
//! already folded in.

use crate::spectrum::BANDS;

/// Mel frames the first layer looks at, and how many it moves on by.
pub(crate) const INPUT_FRAMES: usize = 6;
pub(crate) const STRIDE: usize = 3;
const KERNEL: usize = 7;
const DILATIONS: [usize; 6] = [1, 1, 2, 2, 3, 1];
const CHANNELS: usize = 96;

struct Block {
    dilation: usize,
    /// `[channel][tap]`, oldest tap first.
    depth: Vec<f32>,
    depth_bias: Vec<f32>,
    /// `[out][in]`.
    point: Vec<f32>,
    point_bias: Vec<f32>,
    /// The last inputs, a ring of `(KERNEL - 1) * dilation + 1` steps.
    past: Vec<f32>,
    at: usize,
}

impl Block {
    fn step(&mut self, values: &mut [f32; CHANNELS]) {
        let length = (KERNEL - 1) * self.dilation + 1;
        self.past[self.at * CHANNELS..][..CHANNELS].copy_from_slice(values);
        let mut mixed = [0.0f32; CHANNELS];
        for tap in 0..KERNEL {
            let back = (KERNEL - 1 - tap) * self.dilation;
            let step = (self.at + length - back) % length;
            let row = &self.past[step * CHANNELS..][..CHANNELS];
            for channel in 0..CHANNELS {
                mixed[channel] += self.depth[channel * KERNEL + tap] * row[channel];
            }
        }
        for (value, bias) in mixed.iter_mut().zip(&self.depth_bias) {
            *value = (*value + bias).max(0.0);
        }
        for (channel, value) in values.iter_mut().enumerate() {
            let row = &self.point[channel * CHANNELS..][..CHANNELS];
            *value = (*value + dot(row, &mixed) + self.point_bias[channel]).max(0.0);
        }
        self.at = (self.at + 1) % length;
    }
}

/// A dot product in eight lanes, which the compiler turns into vector instructions.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut lanes = [0.0f32; 8];
    for (a, b) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
        for lane in 0..8 {
            lanes[lane] += a[lane] * b[lane];
        }
    }
    let rest: f32 = (a.chunks_exact(8).remainder().iter())
        .zip(b.chunks_exact(8).remainder())
        .map(|(a, b)| a * b)
        .sum();
    lanes.iter().sum::<f32>() + rest
}

pub(crate) struct Net {
    /// `[out][frame][band]`.
    input: Vec<f32>,
    input_bias: Vec<f32>,
    blocks: Vec<Block>,
    out: Vec<f32>,
    out_bias: f32,
}

impl Net {
    /// Reads the weights file: every tensor in order, as little-endian half-precision floats.
    pub(crate) fn new(file: &[u8]) -> Self {
        let mut numbers = file
            .chunks_exact(2)
            .map(|pair| half(u16::from_le_bytes([pair[0], pair[1]])));
        let mut take = |count: usize| -> Vec<f32> { numbers.by_ref().take(count).collect() };
        let input = take(CHANNELS * INPUT_FRAMES * BANDS);
        let input_bias = take(CHANNELS);
        let blocks = DILATIONS
            .iter()
            .map(|dilation| Block {
                dilation: *dilation,
                depth: take(CHANNELS * KERNEL),
                depth_bias: take(CHANNELS),
                point: take(CHANNELS * CHANNELS),
                point_bias: take(CHANNELS),
                past: vec![0.0; ((KERNEL - 1) * dilation + 1) * CHANNELS],
                at: 0,
            })
            .collect();
        let out = take(CHANNELS);
        let bias = take(1);
        assert!(
            bias.len() == 1 && numbers.next().is_none(),
            "model/hey-ghostex.bin doesn't match net.rs"
        );
        Self {
            input,
            input_bias,
            blocks,
            out,
            out_bias: bias[0],
        }
    }

    /// The next score (0 to 1) for the newest [`INPUT_FRAMES`] mel frames, oldest first.
    pub(crate) fn step(&mut self, frames: &[f32]) -> f32 {
        let mut values = [0.0f32; CHANNELS];
        for (channel, value) in values.iter_mut().enumerate() {
            let row = &self.input[channel * INPUT_FRAMES * BANDS..][..INPUT_FRAMES * BANDS];
            *value = (dot(row, frames) + self.input_bias[channel]).max(0.0);
        }
        for block in &mut self.blocks {
            block.step(&mut values);
        }
        let logit = dot(&self.out, &values) + self.out_bias;
        1.0 / (1.0 + (-logit).exp())
    }

    /// Forgets what was heard.
    pub(crate) fn clear(&mut self) {
        for block in &mut self.blocks {
            block.past.fill(0.0);
        }
    }
}

/// IEEE half precision to `f32`.
fn half(bits: u16) -> f32 {
    let sign = if bits >> 15 == 1 { -1.0 } else { 1.0 };
    let (exponent, fraction) = (i32::from(bits >> 10 & 0x1f), f32::from(bits & 0x3ff));
    sign * match exponent {
        0 => fraction * 2f32.powi(-24),
        _ => (1.0 + fraction / 1024.0) * 2f32.powi(exponent - 15),
    }
}
