//! Takes decoded pictures and sound from a platform decoder and writes the WebM.

use crate::{
    opus::OpusEncoder,
    vp9::{Vp9Encoder, I420},
    webm::{self, AudioTrack, Block, VideoTrack, AUDIO_TRACK, VIDEO_TRACK},
};

/// Encodes what a decoder reads and assembles the file.
pub struct Writer {
    video: Option<(Vp9Encoder, VideoTrack)>,
    audio: Option<(OpusEncoder, Resampler)>,
    blocks: Vec<Block>,
    last_video_ms: i64,
}

impl Writer {
    /// `video` is the picture size (even numbers work best), `audio` the decoder's sample rate and
    /// channel count. `None` when an encoder can't start.
    pub fn new(video: Option<(u32, u32)>, audio: Option<(u32, usize)>) -> Option<Self> {
        let video = match video {
            Some((width, height)) => Some((
                Vp9Encoder::new(width, height)?,
                VideoTrack { width, height },
            )),
            None => None,
        };
        let audio = match audio {
            Some((rate, channels)) => {
                let encoder = OpusEncoder::new(channels)?;
                let out_channels = encoder.channels();
                Some((encoder, Resampler::new(rate, channels, out_channels)))
            }
            None => None,
        };
        Some(Self {
            video,
            audio,
            blocks: Vec::new(),
            last_video_ms: -1,
        })
    }

    /// One decoded picture shown at `pts_ms` for `duration_ms`. False when it could not be encoded.
    pub fn picture(&mut self, picture: &I420, pts_ms: i64, duration_ms: u32) -> bool {
        let Some((encoder, _)) = self.video.as_mut() else {
            return true;
        };
        // libvpx needs rising times; a decoder that repeats one is nudged forward.
        let pts_ms = pts_ms.max(self.last_video_ms + 1);
        self.last_video_ms = pts_ms;
        let Some(packets) = encoder.encode(picture, pts_ms, duration_ms) else {
            return false;
        };
        self.blocks.extend(packets.into_iter().map(|packet| Block {
            track: VIDEO_TRACK,
            time_ms: packet.pts_ms,
            keyframe: packet.keyframe,
            data: packet.data,
        }));
        true
    }

    /// Decoded sound: interleaved float samples at the rate and channel count given to `new`.
    pub fn sound(&mut self, samples: &[f32]) {
        let Some((encoder, resampler)) = self.audio.as_mut() else {
            return;
        };
        let resampled = resampler.push(samples);
        let packets = encoder.push(&resampled);
        self.blocks.extend(packets.into_iter().map(|packet| Block {
            track: AUDIO_TRACK,
            time_ms: (packet.start_sample * 1000 / 48_000) as i64,
            keyframe: true,
            data: packet.data,
        }));
    }

    /// Flushes both encoders and returns the WebM file.
    pub fn finish(mut self, duration_ms: f64) -> Vec<u8> {
        let mut video_track = None;
        if let Some((mut encoder, track)) = self.video.take() {
            self.blocks
                .extend(encoder.finish().into_iter().map(|packet| Block {
                    track: VIDEO_TRACK,
                    time_ms: packet.pts_ms,
                    keyframe: packet.keyframe,
                    data: packet.data,
                }));
            video_track = Some(track);
        }
        let mut audio_track = None;
        if let Some((mut encoder, _)) = self.audio.take() {
            self.blocks
                .extend(encoder.finish().into_iter().map(|packet| Block {
                    track: AUDIO_TRACK,
                    time_ms: (packet.start_sample * 1000 / 48_000) as i64,
                    keyframe: true,
                    data: packet.data,
                }));
            audio_track = Some(AudioTrack {
                channels: encoder.channels() as u32,
                head: encoder.head(),
                pre_skip: encoder.pre_skip,
            });
        }
        webm::write(
            video_track.as_ref(),
            audio_track.as_ref(),
            self.blocks,
            duration_ms,
        )
    }
}

/// Linear resampling to 48 kHz, and down to the encoder's channels (at most two).
struct Resampler {
    rate: u32,
    channels: usize,
    out_channels: usize,
    /// Where the next output sample falls in the input, in input frames from `carry`'s start.
    position: f64,
    /// The last input frame of the previous push, so interpolation runs across pushes.
    carry: Vec<f32>,
}

impl Resampler {
    fn new(rate: u32, channels: usize, out_channels: usize) -> Self {
        Self {
            rate: rate.max(1),
            channels: channels.max(1),
            out_channels,
            position: 0.0,
            carry: Vec::new(),
        }
    }

    fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        let channels = self.channels;
        // Mixed down to the output channels first: mono stays, stereo keeps two, more keep the
        // first two.
        let mut frames: Vec<f32> = self.carry.clone();
        for frame in samples.chunks_exact(channels) {
            if self.out_channels == 1 {
                frames.push(frame.iter().sum::<f32>() / channels as f32);
            } else {
                frames.push(frame[0]);
                frames.push(*frame.get(1).unwrap_or(&frame[0]));
            }
        }
        let width = self.out_channels;
        let count = frames.len() / width;
        if self.rate == 48_000 {
            self.carry.clear();
            return frames;
        }
        let step = self.rate as f64 / 48_000.0;
        let mut out = Vec::with_capacity((count as f64 / step) as usize * width + width);
        while self.position + 1.0 < count as f64 {
            let index = self.position as usize;
            let fraction = (self.position - index as f64) as f32;
            for channel in 0..width {
                let a = frames[index * width + channel];
                let b = frames[(index + 1) * width + channel];
                out.push(a + (b - a) * fraction);
            }
            self.position += step;
        }
        // Keep the last frame for the next push and move the position to count from it.
        let keep_from = count.saturating_sub(1);
        self.position -= keep_from as f64;
        self.carry = frames[keep_from * width..].to_vec();
        out
    }
}
