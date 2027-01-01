//! The microphone's 24 kHz to the listener's 16 kHz.

/// Taps on each side of a sample, in input samples.
const HALF: usize = 24;
const PHASES: usize = 2;

/// Two samples out for every three in, through a low-pass at 7.6 kHz so nothing folds back.
pub struct To16k {
    taps: [[f32; HALF * 2]; PHASES],
    held: Vec<f32>,
    /// Where the next output lies in `held`, in halves of an input sample.
    next: usize,
}

impl Default for To16k {
    fn default() -> Self {
        let mut taps = [[0.0; HALF * 2]; PHASES];
        let cutoff = 7_600.0 / 24_000.0_f64;
        for (phase, row) in taps.iter_mut().enumerate() {
            let mut sum = 0.0;
            for (index, tap) in row.iter_mut().enumerate() {
                let distance = index as f64 - (HALF as f64 - 1.0) - phase as f64 / 2.0;
                let x = std::f64::consts::TAU * cutoff * distance;
                let sinc = if x.abs() < 1e-9 { 1.0 } else { x.sin() / x };
                let window = 0.5 + 0.5 * (std::f64::consts::PI * distance / HALF as f64).cos();
                *tap = (sinc * window) as f32;
                sum += *tap;
            }
            for tap in row.iter_mut() {
                *tap /= sum;
            }
        }
        Self {
            taps,
            held: vec![0.0; HALF - 1],
            next: 0,
        }
    }
}

impl To16k {
    /// Adds 24 kHz mono samples and appends what they give at 16 kHz to `out`.
    pub fn push(&mut self, samples: &[i16], out: &mut Vec<i16>) {
        self.held
            .extend(samples.iter().map(|sample| f32::from(*sample)));
        loop {
            let (start, phase) = (self.next / 2, self.next % 2);
            let Some(window) = self.held.get(start..start + HALF * 2) else {
                break;
            };
            let value: f32 = window
                .iter()
                .zip(&self.taps[phase])
                .map(|(a, b)| a * b)
                .sum();
            out.push(value.round().clamp(-32_768.0, 32_767.0) as i16);
            self.next += 3;
        }
        let done = (self.next / 2).min(self.held.len());
        self.held.drain(..done);
        self.next -= done * 2;
    }
}
