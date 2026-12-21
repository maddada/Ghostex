//! The Opus encoder (libopus, built by audiopus_sys): 48 kHz float samples in 20 ms frames.

use audiopus_sys as sys;

/// Samples per channel in one 20 ms frame at 48 kHz.
pub(crate) const FRAME_SAMPLES: usize = 960;
/// ffmpeg's `-b:a 96k` (visual_pages/videos/ffmpeg.rs).
const BITRATE: i32 = 96_000;

pub(crate) struct OpusEncoder {
    encoder: *mut sys::OpusEncoder,
    channels: usize,
    /// Samples waiting for a whole frame, interleaved.
    pending: Vec<f32>,
    /// Samples per channel encoded so far, for the next frame's time.
    encoded: u64,
    /// The samples libopus delays its output by, which the player skips.
    pub(crate) pre_skip: u16,
}

unsafe impl Send for OpusEncoder {}

/// One encoded 20 ms frame and when it starts, in samples per channel at 48 kHz.
pub(crate) struct OpusPacket {
    pub(crate) data: Vec<u8>,
    pub(crate) start_sample: u64,
}

impl OpusEncoder {
    pub(crate) fn new(channels: usize) -> Option<Self> {
        let channels = channels.clamp(1, 2);
        let mut error = 0;
        let encoder = unsafe {
            sys::opus_encoder_create(
                48_000,
                channels as i32,
                sys::OPUS_APPLICATION_AUDIO,
                &mut error,
            )
        };
        if encoder.is_null() || error != sys::OPUS_OK {
            return None;
        }
        let mut lookahead: i32 = 0;
        unsafe {
            sys::opus_encoder_ctl(encoder, sys::OPUS_SET_BITRATE_REQUEST, BITRATE);
            sys::opus_encoder_ctl(
                encoder,
                sys::OPUS_GET_LOOKAHEAD_REQUEST,
                &mut lookahead as *mut i32,
            );
        }
        Some(Self {
            encoder,
            channels,
            pending: Vec::new(),
            encoded: 0,
            pre_skip: lookahead.clamp(0, u16::MAX as i32) as u16,
        })
    }

    pub(crate) fn channels(&self) -> usize {
        self.channels
    }

    /// Adds interleaved 48 kHz samples and returns the frames now complete.
    pub(crate) fn push(&mut self, samples: &[f32]) -> Vec<OpusPacket> {
        self.pending.extend_from_slice(samples);
        self.drain(false)
    }

    /// Encodes what is left, padded with silence to a whole frame.
    pub(crate) fn finish(&mut self) -> Vec<OpusPacket> {
        self.drain(true)
    }

    fn drain(&mut self, last: bool) -> Vec<OpusPacket> {
        let frame = FRAME_SAMPLES * self.channels;
        let mut packets = Vec::new();
        if last && !self.pending.len().is_multiple_of(frame) {
            let padded = self.pending.len().div_ceil(frame) * frame;
            self.pending.resize(padded, 0.0);
        }
        let mut output = vec![0u8; 4000];
        let mut used = 0;
        while self.pending.len() - used >= frame {
            let written = unsafe {
                sys::opus_encode_float(
                    self.encoder,
                    self.pending[used..used + frame].as_ptr(),
                    FRAME_SAMPLES as i32,
                    output.as_mut_ptr(),
                    output.len() as i32,
                )
            };
            used += frame;
            if written > 0 {
                packets.push(OpusPacket {
                    data: output[..written as usize].to_vec(),
                    start_sample: self.encoded,
                });
            }
            self.encoded += FRAME_SAMPLES as u64;
        }
        self.pending.drain(..used);
        packets
    }

    /// The `OpusHead` the WebM track carries as its codec data.
    pub(crate) fn head(&self) -> Vec<u8> {
        let mut head = b"OpusHead".to_vec();
        head.push(1);
        head.push(self.channels as u8);
        head.extend_from_slice(&self.pre_skip.to_le_bytes());
        head.extend_from_slice(&48_000u32.to_le_bytes());
        head.extend_from_slice(&0i16.to_le_bytes());
        head.push(0);
        head
    }
}

impl Drop for OpusEncoder {
    fn drop(&mut self) {
        unsafe { sys::opus_encoder_destroy(self.encoder) };
    }
}
