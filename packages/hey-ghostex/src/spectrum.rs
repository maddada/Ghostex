//! Sound to 40 log-mel bands every 10 ms, exactly as `training/model.py`'s `Front` makes them.

pub(crate) const WINDOW: usize = 400;
pub(crate) const HOP: usize = 160;
pub(crate) const BANDS: usize = 40;
const FFT: usize = 512;
const BINS: usize = FFT / 2 + 1;

pub(crate) struct Spectrum {
    window: [f32; WINDOW],
    /// Each band's first bin and its weights from there.
    bands: Vec<(usize, Vec<f32>)>,
    twiddles: Vec<(f32, f32)>,
}

impl Spectrum {
    pub(crate) fn new() -> Self {
        let mut window = [0.0; WINDOW];
        for (index, value) in window.iter_mut().enumerate() {
            let turn = std::f64::consts::TAU * index as f64 / WINDOW as f64;
            *value = (0.5 - 0.5 * turn.cos()) as f32;
        }
        let mel = |hz: f64| 2595.0 * (1.0 + hz / 700.0).log10();
        let hz = |mel: f64| 700.0 * (10f64.powf(mel / 2595.0) - 1.0);
        let (low, high) = (mel(60.0), mel(7_600.0));
        let edge = |index: usize| hz(low + (high - low) * index as f64 / (BANDS + 1) as f64);
        let bands = (0..BANDS)
            .map(|band| {
                let (lo, centre, hi) = (edge(band), edge(band + 1), edge(band + 2));
                let weight = |bin: usize| {
                    let f = bin as f64 * 16_000.0 / FFT as f64;
                    ((f - lo) / (centre - lo))
                        .min((hi - f) / (hi - centre))
                        .max(0.0) as f32
                };
                let first = (0..BINS).find(|bin| weight(*bin) > 0.0).unwrap_or(0);
                let weights = (first..BINS).map(weight).take_while(|w| *w > 0.0).collect();
                (first, weights)
            })
            .collect();
        let twiddles = (0..FFT / 2)
            .map(|index| {
                let turn = -std::f64::consts::TAU * index as f64 / FFT as f64;
                (turn.cos() as f32, turn.sin() as f32)
            })
            .collect();
        Self {
            window,
            bands,
            twiddles,
        }
    }

    /// The bands of one window of sound.
    pub(crate) fn frame(&self, sound: &[f32]) -> [f32; BANDS] {
        let mut real = [0.0f32; FFT];
        let mut imaginary = [0.0f32; FFT];
        for (index, sample) in sound.iter().take(WINDOW).enumerate() {
            real[(index as u32).reverse_bits() as usize >> (32 - FFT.trailing_zeros())] =
                sample * self.window[index];
        }
        let mut half = 1;
        while half < FFT {
            let step = FFT / 2 / half;
            for start in (0..FFT).step_by(half * 2) {
                for offset in 0..half {
                    let (cos, sin) = self.twiddles[offset * step];
                    let (a, b) = (start + offset, start + offset + half);
                    let (r, i) = (
                        real[b] * cos - imaginary[b] * sin,
                        real[b] * sin + imaginary[b] * cos,
                    );
                    (real[b], imaginary[b]) = (real[a] - r, imaginary[a] - i);
                    real[a] += r;
                    imaginary[a] += i;
                }
            }
            half *= 2;
        }
        let mut bands = [0.0; BANDS];
        for (value, (first, weights)) in bands.iter_mut().zip(&self.bands) {
            let power: f32 = weights
                .iter()
                .enumerate()
                .map(|(index, weight)| {
                    let bin = first + index;
                    weight * (real[bin] * real[bin] + imaginary[bin] * imaginary[bin])
                })
                .sum();
            *value = (power + 1e-6).ln() * 0.2 + 1.0;
        }
        bands
    }
}
