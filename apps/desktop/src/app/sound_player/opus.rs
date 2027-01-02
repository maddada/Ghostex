//! Ogg Opus, which rodio's decoders don't know: the packets are taken out of their Ogg pages here
//! and decoded with libopus, 48,000 stereo samples a second.

use std::num::NonZero;
use std::os::raw::c_int;
use std::time::Duration;

use rodio::Source;

const RATE: u32 = 48_000;
/// The longest Opus packet (120 ms), both channels.
const MAX_PACKET_SAMPLES: usize = 5760 * 2;
/// What a decoder needs to hear before a seek's target to sound right there (RFC 7845: 80 ms).
const PRE_ROLL_FRAMES: u64 = 3840;

struct Decoder(*mut opusic_sys::OpusDecoder);

// libopus keeps no thread state; the decoder is only ever used by its owner.
unsafe impl Send for Decoder {}

impl Decoder {
    fn new() -> Option<Self> {
        let mut error: c_int = 0;
        let decoder = unsafe { opusic_sys::opus_decoder_create(RATE as i32, 2, &mut error) };
        (error == opusic_sys::OPUS_OK as c_int && !decoder.is_null()).then_some(Self(decoder))
    }

    /// Decodes one packet into `out`; an unreadable one is silence of no length.
    fn decode(&mut self, packet: &[u8], out: &mut Vec<f32>) {
        out.resize(MAX_PACKET_SAMPLES, 0.0);
        let frames = unsafe {
            opusic_sys::opus_decode_float(
                self.0,
                packet.as_ptr(),
                packet.len() as i32,
                out.as_mut_ptr(),
                (MAX_PACKET_SAMPLES / 2) as c_int,
                0,
            )
        };
        out.truncate(frames.max(0) as usize * 2);
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { opusic_sys::opus_decoder_destroy(self.0) };
    }
}

pub(super) struct OpusSound {
    decoder: Decoder,
    packets: Vec<Vec<u8>>,
    next_packet: usize,
    samples: Vec<f32>,
    at: usize,
    /// Frames still to drop: the encoder's lead-in, or a seek's way to its exact spot.
    skip: u64,
    lead_in: u64,
    /// Frames from the start of the file, the lead-in not counted.
    frames: u64,
}

impl OpusSound {
    pub(super) fn open(bytes: &[u8]) -> Option<Self> {
        let mut packets = packets(bytes);
        let head = packets.first()?;
        if !head.starts_with(b"OpusHead") {
            return None;
        }
        // Surround sound needs libopus' multistream decoder: say it can't be read instead of noise.
        if head.get(18).copied()? != 0 {
            return None;
        }
        let lead_in = u64::from(u16::from_le_bytes([*head.get(10)?, *head.get(11)?]));
        // The head and the tags stand in front of the sound.
        packets.drain(..2.min(packets.len()));
        if packets.is_empty() {
            return None;
        }
        let total: u64 = packets.iter().map(|packet| packet_frames(packet)).sum();
        Some(Self {
            decoder: Decoder::new()?,
            packets,
            next_packet: 0,
            samples: Vec::new(),
            at: 0,
            skip: lead_in,
            lead_in,
            frames: total.saturating_sub(lead_in),
        })
    }
}

impl Iterator for OpusSound {
    type Item = rodio::Sample;

    fn next(&mut self) -> Option<Self::Item> {
        while self.at >= self.samples.len() {
            let packet = self.packets.get(self.next_packet)?;
            self.next_packet += 1;
            self.decoder.decode(packet, &mut self.samples);
            let dropped = self.skip.min(self.samples.len() as u64 / 2);
            self.skip -= dropped;
            self.at = dropped as usize * 2;
        }
        self.at += 1;
        Some(self.samples[self.at - 1])
    }
}

impl Source for OpusSound {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> rodio::ChannelCount {
        NonZero::new(2).expect("two is not zero")
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        NonZero::new(RATE).expect("the rate is not zero")
    }

    fn total_duration(&self) -> Option<Duration> {
        Some(Duration::from_secs_f64(
            self.frames as f64 / f64::from(RATE),
        ))
    }

    fn try_seek(&mut self, to: Duration) -> Result<(), rodio::source::SeekError> {
        let target = (to.as_secs_f64() * f64::from(RATE)) as u64 + self.lead_in;
        let from = target.saturating_sub(PRE_ROLL_FRAMES);
        let mut passed = 0;
        self.next_packet = self.packets.len();
        for (index, packet) in self.packets.iter().enumerate() {
            let frames = packet_frames(packet);
            if passed + frames > from {
                self.next_packet = index;
                break;
            }
            passed += frames;
        }
        self.skip = target.saturating_sub(passed);
        self.samples.clear();
        self.at = 0;
        Ok(())
    }
}

/// How many frames a packet holds at 48 kHz, from its first bytes (RFC 6716, section 3).
fn packet_frames(packet: &[u8]) -> u64 {
    let Some(&toc) = packet.first() else {
        return 0;
    };
    let config = toc >> 3;
    let one: u64 = match config {
        0..=11 => [480, 960, 1920, 2880][usize::from(config & 3)],
        12..=15 => [480, 960][usize::from(config & 1)],
        _ => [120, 240, 480, 960][usize::from(config & 3)],
    };
    let count = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => packet.get(1).map_or(0, |second| u64::from(second & 0x3f)),
    };
    // A packet holds at most 120 ms; a made-up count must not stretch the length.
    (one * count).min(5760)
}

/// The packets of the file's first Ogg stream.
fn packets(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut packets = Vec::new();
    let mut open: Vec<u8> = Vec::new();
    let mut stream: Option<[u8; 4]> = None;
    let mut at = 0;
    while let Some(header) = bytes.get(at..at + 27) {
        if &header[..4] != b"OggS" {
            break;
        }
        let serial = [header[14], header[15], header[16], header[17]];
        let count = usize::from(header[26]);
        let Some(lacing) = bytes.get(at + 27..at + 27 + count) else {
            break;
        };
        let mut body = at + 27 + count;
        let ours = *stream.get_or_insert(serial) == serial;
        for &length in lacing {
            let end = (body + usize::from(length)).min(bytes.len());
            if ours {
                open.extend_from_slice(&bytes[body..end]);
                if length < 255 {
                    packets.push(std::mem::take(&mut open));
                }
            }
            body = end;
        }
        at = body;
    }
    packets
}
