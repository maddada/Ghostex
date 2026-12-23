//! Clients record 24 kHz mono PCM16 WAV; the engines on this computer work at 16 kHz mono. This
//! brings one to the other in memory, without starting `ffmpeg` or `afconvert`.
//!
//! CDXC:Dictate 2026-12-22 WHY: Superwhisper's Offline modes refuse anything but 16 kHz mono ("audio must be mono 16kHz"), while its Cloud mode takes the recording as it is, so a recording handed over at 24 kHz works for some people and fails for others. Hex's `/streams` takes 16 kHz only.

pub(crate) const RATE_16K: u32 = 16_000;
/// What the phone and the desktop record at.
const RATE_24K: u32 = 24_000;
/// The header every client writes (`fmt ` right after `WAVE`, then `data`).
pub(crate) const HEADER_BYTES: usize = 44;

/// The sample rate of a mono PCM16 WAV whose 44-byte header is in `bytes`; `None` for anything else.
pub(crate) fn mono_pcm16_rate(bytes: &[u8]) -> Option<u32> {
    let header = bytes.get(..HEADER_BYTES)?;
    let u16_at = |at: usize| u16::from_le_bytes([header[at], header[at + 1]]);
    let plain = &header[..4] == b"RIFF"
        && &header[8..16] == b"WAVEfmt "
        && u16_at(20) == 1
        && u16_at(22) == 1
        && u16_at(34) == 16
        && &header[36..40] == b"data";
    plain.then(|| u32::from_le_bytes([header[24], header[25], header[26], header[27]]))
}

/// Whether [`To16k`] takes audio at `rate`.
pub(crate) fn converts(rate: u32) -> bool {
    matches!(rate, RATE_16K | RATE_24K)
}

/// `wav` (a client's recording) as a 16 kHz mono PCM16 WAV; `None` when it isn't the kind clients
/// record.
pub(crate) fn wav_at_16k(wav: &[u8]) -> Option<Vec<u8>> {
    let rate = mono_pcm16_rate(wav).filter(|rate| converts(*rate))?;
    let recorded = &wav[HEADER_BYTES..];
    if rate == RATE_16K {
        return Some(with_header(recorded));
    }
    let samples: Vec<f32> = recorded
        .chunks_exact(2)
        .map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])))
        .collect();
    let filter = low_pass();
    let count = (samples.len() * 2).div_ceil(3);
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let share = count.div_ceil(cores.min(MAX_THREADS)).max(MIN_SHARE);
    let mut pcm = vec![0u8; count * 2];
    std::thread::scope(|scope| {
        for (number, part) in pcm.chunks_mut(share * 2).enumerate() {
            let (samples, filter) = (&samples, &filter);
            scope.spawn(move || {
                for (place, out) in part.chunks_exact_mut(2).enumerate() {
                    let at = (number * share + place) as i64;
                    out.copy_from_slice(&sample_at(samples, 0, filter, at));
                }
            });
        }
    });
    Some(with_header(&pcm))
}

/// A whole recording is converted while somebody waits for its text, so it is shared out over the
/// cores: 100 s took over a second on one in a build from source, whose code is not optimized.
const MAX_THREADS: usize = 8;
/// Two seconds of audio; less is not worth a thread.
const MIN_SHARE: usize = 32_000;

/// `pcm` (16 kHz mono PCM16) behind a WAV header.
pub(crate) fn with_header(pcm: &[u8]) -> Vec<u8> {
    let data = pcm.len() as u32;
    let mut wav = Vec::with_capacity(HEADER_BYTES + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&RATE_16K.to_le_bytes());
    wav.extend_from_slice(&(RATE_16K * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    wav.extend_from_slice(pcm);
    wav
}

/// Half the low-pass filter's length, in 48 kHz steps (1 ms).
const HALF: i64 = 48;
/// Keeps speech up to 7 kHz and removes what 16 kHz can't hold (above 8 kHz).
const CUTOFF_HZ: f64 = 7_300.0;

/// PCM16 bytes at 24 kHz to PCM16 bytes at 16 kHz, piece by piece: 24 kHz is every second step of
/// 48 kHz and 16 kHz every third, so each output sample is one windowed-sinc sum over the input
/// around it. Pieces may end anywhere, even between a sample's two bytes. 16 kHz passes through.
pub(crate) struct To16k {
    rate: u32,
    filter: Vec<f32>,
    /// Input samples still needed; `first` is the first one's place in the recording.
    held: Vec<f32>,
    first: i64,
    /// The next output sample's place.
    next: i64,
    odd_byte: Option<u8>,
}

impl To16k {
    pub(crate) fn new(rate: u32) -> Self {
        To16k {
            rate,
            filter: low_pass(),
            held: Vec::new(),
            first: 0,
            next: 0,
            odd_byte: None,
        }
    }

    pub(crate) fn push(&mut self, bytes: &[u8]) -> Vec<u8> {
        if self.rate == RATE_16K {
            return bytes.to_vec();
        }
        let mut bytes = bytes;
        if let (Some(low), Some((high, rest))) = (self.odd_byte, bytes.split_first()) {
            self.odd_byte = None;
            self.hold(i16::from_le_bytes([low, *high]));
            bytes = rest;
        }
        let pairs = bytes.chunks_exact(2);
        if let [low] = pairs.remainder() {
            self.odd_byte = Some(*low);
        }
        for pair in pairs {
            self.hold(i16::from_le_bytes([pair[0], pair[1]]));
        }
        self.convert(false)
    }

    /// The last samples, which waited for audio that will not come.
    pub(crate) fn finish(&mut self) -> Vec<u8> {
        self.convert(true)
    }

    fn hold(&mut self, sample: i16) {
        self.held.push(f32::from(sample));
    }

    fn convert(&mut self, ended: bool) -> Vec<u8> {
        let end = self.first + self.held.len() as i64;
        let mut out = Vec::new();
        loop {
            // In 48 kHz steps: input sample `i` sits at `2 * i`, output sample `n` at `3 * n`.
            let centre = self.next * 3;
            let to = (centre + HALF).div_euclid(2);
            if centre >= end * 2 || (to >= end && !ended) {
                break;
            }
            out.extend_from_slice(&sample_at(&self.held, self.first, &self.filter, self.next));
            self.next += 1;
        }
        let needed = (self.next * 3 - HALF + 1).div_euclid(2);
        let spent = (needed - self.first).clamp(0, self.held.len() as i64);
        self.held.drain(..spent as usize);
        self.first += spent;
        out
    }
}

/// The 16 kHz sample at place `at` of a recording whose 24 kHz samples from place `first` on are
/// `held`: a windowed-sinc sum over the ones around it.
fn sample_at(held: &[f32], first: i64, filter: &[f32], at: i64) -> [u8; 2] {
    let centre = at * 3;
    let from = (centre - HALF + 1).div_euclid(2).max(first);
    let to = (centre + HALF)
        .div_euclid(2)
        .min(first + held.len() as i64 - 1);
    let sum: f32 = (from..=to)
        .map(|i| held[(i - first) as usize] * filter[(2 * i - centre + HALF) as usize])
        .sum();
    let loudest = f32::from(i16::MAX);
    (sum.round().clamp(-loudest, loudest) as i16).to_le_bytes()
}

/// A Blackman-windowed sinc over `-HALF..=HALF` steps of 48 kHz, scaled for an input that fills
/// every second step.
fn low_pass() -> Vec<f32> {
    use std::f64::consts::PI;
    let cutoff = CUTOFF_HZ / 48_000.0;
    let taps: Vec<f64> = (-HALF..=HALF)
        .map(|step| {
            let x = step as f64;
            let sinc = if step == 0 {
                2.0 * cutoff
            } else {
                (2.0 * PI * cutoff * x).sin() / (PI * x)
            };
            let turn = PI * x / HALF as f64;
            sinc * (0.42 + 0.5 * turn.cos() + 0.08 * (2.0 * turn).cos())
        })
        .collect();
    let gain: f64 = taps.iter().sum();
    taps.iter().map(|tap| (tap * 2.0 / gain) as f32).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f64, rate: u32, seconds: f64) -> Vec<u8> {
        (0..(f64::from(rate) * seconds) as usize)
            .flat_map(|i| {
                let turn = 2.0 * std::f64::consts::PI * hz * i as f64 / f64::from(rate);
                ((turn.sin() * 10_000.0) as i16).to_le_bytes()
            })
            .collect()
    }

    /// The loudest sample, away from the ends.
    fn peak(pcm: &[u8]) -> i16 {
        let samples: Vec<i16> = pcm
            .chunks_exact(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        let edge = 200.min(samples.len() / 4);
        samples[edge..samples.len() - edge]
            .iter()
            .map(|sample| sample.saturating_abs())
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn speech_keeps_its_length_and_loudness_and_hiss_above_16_khz_is_gone() {
        for (hz, loud) in [(300.0, true), (3_000.0, true), (11_000.0, false)] {
            let mut converter = To16k::new(24_000);
            let mut pcm = converter.push(&tone(hz, 24_000, 0.5));
            pcm.extend(converter.finish());
            assert_eq!(pcm.len(), 16_000, "{hz} Hz");
            if loud {
                assert!(
                    (9_700..=10_300).contains(&peak(&pcm)),
                    "{hz} Hz {}",
                    peak(&pcm)
                );
            } else {
                assert!(peak(&pcm) < 100, "{hz} Hz {}", peak(&pcm));
            }
        }
    }

    #[test]
    fn pieces_cut_anywhere_make_the_same_audio_as_one() {
        let recorded = tone(700.0, 24_000, 0.4);
        let mut whole = To16k::new(24_000);
        let mut expected = whole.push(&recorded);
        expected.extend(whole.finish());
        for size in [1usize, 3, 501, 4_096] {
            let mut converter = To16k::new(24_000);
            let mut pcm = Vec::new();
            for piece in recorded.chunks(size) {
                pcm.extend(converter.push(piece));
            }
            pcm.extend(converter.finish());
            assert_eq!(pcm, expected, "pieces of {size}");
        }
    }

    #[test]
    fn only_the_wav_clients_record_is_converted() {
        let mut wav = with_header(&tone(300.0, 24_000, 0.3));
        wav[24..28].copy_from_slice(&24_000u32.to_le_bytes());
        let converted = wav_at_16k(&wav).expect("converted");
        assert_eq!(mono_pcm16_rate(&converted), Some(16_000));
        assert_eq!(converted.len(), HEADER_BYTES + 9_600);
        // The recording shared out over threads is the one a live transcription gets piece by piece.
        let recorded = tone(500.0, 24_000, 5.3);
        let mut long = with_header(&recorded);
        long[24..28].copy_from_slice(&24_000u32.to_le_bytes());
        let mut converter = To16k::new(24_000);
        let mut pcm = converter.push(&recorded);
        pcm.extend(converter.finish());
        assert_eq!(wav_at_16k(&long).expect("converted")[HEADER_BYTES..], pcm);
        wav[24..28].copy_from_slice(&44_100u32.to_le_bytes());
        assert_eq!(wav_at_16k(&wav), None);
        assert_eq!(wav_at_16k(b"RIFF"), None);
        let mut stereo = with_header(&[0; 64]);
        stereo[22] = 2;
        assert_eq!(wav_at_16k(&stereo), None);
    }
}
