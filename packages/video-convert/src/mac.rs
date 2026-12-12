//! The macOS decoder: AVFoundation reads the file and its system decoders (VideoToolbox, the AAC
//! decoder) hand back NV12 pictures and 48 kHz float sound.
#![allow(deprecated)]

use std::{path::Path, ptr::NonNull};

use objc2::{rc::Retained, runtime::AnyObject};
use objc2_av_foundation::{
    AVAsset, AVAssetReader, AVAssetReaderOutput, AVAssetReaderStatus, AVAssetReaderTrackOutput,
    AVAssetTrack, AVMediaTypeAudio, AVMediaTypeVideo, AVURLAsset,
};
use objc2_core_media::{
    kCMTimePositiveInfinity, CMFormatDescription, CMSampleBuffer, CMTime, CMTimeRange,
};
use objc2_core_video::{
    CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferGetHeight,
    CVPixelBufferGetPlaneCount, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};

use crate::{
    picture::{rotation_from_degrees, Picture},
    scaled_size, Probe, Writer,
};

/// `kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange` ('420v'): NV12, what the hardware decoder
/// produces without a conversion.
const PIXEL_FORMAT_NV12: i32 = 0x3432_3076;
/// `kAudioFormatLinearPCM` ('lpcm').
const AUDIO_FORMAT_LINEAR_PCM: i32 = 0x6C70_636D;

/// An opened file and what its first picture and sound tracks hold.
struct Source {
    asset: Retained<AVURLAsset>,
    video: Option<Retained<AVAssetTrack>>,
    audio: Option<Retained<AVAssetTrack>>,
    seconds: Option<f64>,
    /// The picture size as stored, before turning upright.
    natural: (u32, u32),
    rotation: u32,
}

fn open(input: &Path) -> Option<Source> {
    let path = NSString::from_str(input.to_str()?);
    let url = NSURL::fileURLWithPath(&path);
    unsafe {
        let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
        let video = first_track(&asset, AVMediaTypeVideo?);
        let audio = first_track(&asset, AVMediaTypeAudio?);
        if video.is_none() && audio.is_none() {
            return None;
        }
        let seconds = Some(asset.duration().seconds())
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0);
        let (natural, rotation) = match &video {
            Some(track) => {
                let size = track.naturalSize();
                let transform = track.preferredTransform();
                (
                    (
                        size.width.round().max(0.0) as u32,
                        size.height.round().max(0.0) as u32,
                    ),
                    rotation_from_degrees(transform.b.atan2(transform.a).to_degrees()),
                )
            }
            None => ((0, 0), 0),
        };
        Some(Source {
            asset,
            video,
            audio,
            seconds,
            natural,
            rotation,
        })
    }
}

unsafe fn first_track(asset: &AVAsset, media_type: &NSString) -> Option<Retained<AVAssetTrack>> {
    unsafe { asset.tracksWithMediaType(media_type) }.firstObject()
}

/// ffmpeg's name for a track's codec, from its four-character code.
unsafe fn codec(track: &AVAssetTrack) -> Option<String> {
    let descriptions = unsafe { track.formatDescriptions() };
    let first = descriptions.firstObject()?;
    let description =
        unsafe { &*(Retained::as_ptr(&first) as *const AnyObject as *const CMFormatDescription) };
    let code = unsafe { description.media_sub_type() }.to_be_bytes();
    Some(
        match &code {
            b"avc1" | b"avc3" => "h264",
            b"hvc1" | b"hev1" => "hevc",
            b"vp09" => "vp9",
            b"vp08" => "vp8",
            b"av01" => "av1",
            b"aac " | b"mp4a" | b"aach" | b"aacl" => "aac",
            b"opus" => "opus",
            b".mp3" => "mp3",
            b"flac" => "flac",
            b"alac" => "alac",
            b"ac-3" => "ac3",
            b"ec-3" => "eac3",
            b"lpcm" => "pcm_s16le",
            other => return Some(String::from_utf8_lossy(other).trim().to_lowercase()),
        }
        .to_owned(),
    )
}

impl Source {
    /// The upright picture size.
    fn display(&self) -> (u32, u32) {
        let (w, h) = self.natural;
        if self.rotation % 180 == 90 {
            (h, w)
        } else {
            (w, h)
        }
    }

    /// A reader output for the picture track, asking for NV12 at `size` (upright), stored size.
    unsafe fn video_output(
        &self,
        upright: (u32, u32),
    ) -> Option<Retained<AVAssetReaderTrackOutput>> {
        let track = self.video.as_ref()?;
        let (w, h) = if self.rotation % 180 == 90 {
            (upright.1, upright.0)
        } else {
            upright
        };
        // The values of kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey and
        // kCVPixelBufferHeightKey.
        let keys = [
            &*NSString::from_str("PixelFormatType"),
            &*NSString::from_str("Width"),
            &*NSString::from_str("Height"),
        ];
        let values = [
            NSNumber::new_i32(PIXEL_FORMAT_NV12),
            NSNumber::new_i32(w as i32),
            NSNumber::new_i32(h as i32),
        ];
        let settings = settings(&keys, &values);
        let output = unsafe {
            AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(
                track,
                Some(&settings),
            )
        };
        unsafe { output.setAlwaysCopiesSampleData(false) };
        Some(output)
    }

    /// A reader output for the sound track: interleaved 32-bit float, 48 kHz, stereo.
    unsafe fn audio_output(&self) -> Option<Retained<AVAssetReaderTrackOutput>> {
        let track = self.audio.as_ref()?;
        // The values of AVFormatIDKey, AVSampleRateKey, AVNumberOfChannelsKey and the
        // AVLinearPCM keys, which equal their names.
        let names = [
            "AVFormatIDKey",
            "AVSampleRateKey",
            "AVNumberOfChannelsKey",
            "AVLinearPCMBitDepthKey",
            "AVLinearPCMIsFloatKey",
            "AVLinearPCMIsNonInterleaved",
            "AVLinearPCMIsBigEndianKey",
        ]
        .map(NSString::from_str);
        let keys: Vec<&NSString> = names.iter().map(|name| &**name).collect();
        let values = [
            NSNumber::new_i32(AUDIO_FORMAT_LINEAR_PCM),
            NSNumber::new_i32(48_000),
            NSNumber::new_i32(2),
            NSNumber::new_i32(32),
            NSNumber::new_bool(true),
            NSNumber::new_bool(false),
            NSNumber::new_bool(false),
        ];
        let settings = settings(&keys, &values);
        let output = unsafe {
            AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(
                track,
                Some(&settings),
            )
        };
        unsafe { output.setAlwaysCopiesSampleData(false) };
        Some(output)
    }
}

fn settings(
    keys: &[&NSString],
    values: &[Retained<NSNumber>],
) -> Retained<NSDictionary<NSString, AnyObject>> {
    let objects: Vec<&AnyObject> = values.iter().map(|value| &***value as &AnyObject).collect();
    NSDictionary::from_slices(keys, &objects)
}

pub(crate) fn probe(input: &Path) -> Option<Probe> {
    objc2::rc::autoreleasepool(|_| {
        let source = open(input)?;
        let (width, height) = source.display();
        Some(Probe {
            seconds: source.seconds,
            width,
            height,
            video_codec: source
                .video
                .as_ref()
                .and_then(|track| unsafe { codec(track) }),
            audio_codec: source
                .audio
                .as_ref()
                .and_then(|track| unsafe { codec(track) }),
        })
    })
}

/// Turns a decoded picture upright. The pixel buffer is NV12 unless the decoder refused the
/// format, in which case the conversion fails.
unsafe fn picture(sample: &CMSampleBuffer, rotation: u32) -> Option<Picture> {
    let buffer = unsafe { sample.image_buffer() }?;
    if CVPixelBufferGetPlaneCount(&buffer) != 2 {
        return None;
    }
    if unsafe { CVPixelBufferLockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly) } != 0 {
        return None;
    }
    let width = CVPixelBufferGetWidth(&buffer);
    let height = CVPixelBufferGetHeight(&buffer);
    let y_stride = CVPixelBufferGetBytesPerRowOfPlane(&buffer, 0);
    let uv_stride = CVPixelBufferGetBytesPerRowOfPlane(&buffer, 1);
    let y = CVPixelBufferGetBaseAddressOfPlane(&buffer, 0);
    let uv = CVPixelBufferGetBaseAddressOfPlane(&buffer, 1);
    let picture = if y.is_null() || uv.is_null() || height < 2 {
        None
    } else {
        let y = unsafe { std::slice::from_raw_parts(y as *const u8, y_stride * height) };
        let uv =
            unsafe { std::slice::from_raw_parts(uv as *const u8, uv_stride * height.div_ceil(2)) };
        Picture::from_nv12(
            width as u32,
            height as u32,
            y,
            y_stride,
            uv,
            uv_stride,
            rotation,
        )
    };
    unsafe { CVPixelBufferUnlockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly) };
    picture
}

/// The interleaved float samples of a decoded sound buffer.
unsafe fn sound(sample: &CMSampleBuffer) -> Option<Vec<f32>> {
    let block = unsafe { sample.data_buffer() }?;
    let length = unsafe { block.data_length() };
    let mut bytes = vec![0u8; length];
    let destination = NonNull::new(bytes.as_mut_ptr().cast())?;
    if length == 0 || unsafe { block.copy_data_bytes(0, length, destination) } != 0 {
        return None;
    }
    Some(
        bytes
            .chunks_exact(4)
            .map(|chunk| f32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
            .collect(),
    )
}

fn seconds_of(time: CMTime) -> Option<f64> {
    Some(unsafe { time.seconds() }).filter(|seconds| seconds.is_finite())
}

pub(crate) fn convert(input: &Path, video: bool, max_height: Option<u32>) -> Option<Vec<u8>> {
    objc2::rc::autoreleasepool(|_| unsafe {
        let source = open(input)?;
        let reader = AVAssetReader::assetReaderWithAsset_error(&source.asset).ok()?;
        let (width, height) = source.display();
        let video_output = if video && source.video.is_some() && width > 0 && height > 0 {
            source.video_output(scaled_size(width, height, max_height))
        } else {
            None
        };
        let audio_output = source.audio_output();
        for output in video_output.iter().chain(audio_output.iter()) {
            let output: &AVAssetReaderOutput = output;
            if !reader.canAddOutput(output) {
                return None;
            }
            reader.addOutput(output);
        }
        if (video_output.is_none() && audio_output.is_none()) || !reader.startReading() {
            return None;
        }
        let mut writer = if video_output.is_none() {
            Some(Writer::new(
                None,
                audio_output.as_ref().map(|_| (48_000, 2)),
            )?)
        } else {
            None
        };
        let (mut video_live, mut audio_live) = (video_output.is_some(), audio_output.is_some());
        let (mut video_at, mut audio_at) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        let mut end_ms = 0.0f64;
        // The two tracks are read in step so AVFoundation never queues much of one while the
        // other waits.
        while video_live || audio_live {
            if video_live && (!audio_live || video_at <= audio_at) {
                let Some(sample) = video_output
                    .as_ref()
                    .and_then(|output| output.copyNextSampleBuffer())
                else {
                    video_live = false;
                    continue;
                };
                let Some(pts) = seconds_of(sample.presentation_time_stamp()) else {
                    continue;
                };
                let duration = seconds_of(sample.duration())
                    .filter(|seconds| *seconds > 0.0)
                    .unwrap_or(1.0 / 30.0);
                let picture = picture(&sample, source.rotation)?;
                let writer = match writer.as_mut() {
                    Some(writer) => writer,
                    None => writer.insert(Writer::new(
                        Some((picture.width, picture.height)),
                        audio_output.as_ref().map(|_| (48_000, 2)),
                    )?),
                };
                if !writer.picture(
                    &picture.planes(),
                    (pts * 1000.0).round() as i64,
                    (duration * 1000.0).round() as u32,
                ) {
                    return None;
                }
                video_at = pts;
                end_ms = end_ms.max((pts + duration) * 1000.0);
            } else {
                let Some(sample) = audio_output
                    .as_ref()
                    .and_then(|output| output.copyNextSampleBuffer())
                else {
                    audio_live = false;
                    continue;
                };
                // Sound read before the first picture would have no writer yet; reading the
                // picture track first whenever it is behind keeps that from happening.
                let Some(writer) = writer.as_mut() else {
                    continue;
                };
                if let Some(samples) = sound(&sample) {
                    writer.sound(&samples);
                }
                if let Some(pts) = seconds_of(sample.presentation_time_stamp()) {
                    let duration = sample.num_samples() as f64 / 48_000.0;
                    audio_at = pts;
                    end_ms = end_ms.max((pts + duration) * 1000.0);
                }
            }
        }
        if reader.status() != AVAssetReaderStatus::Completed {
            return None;
        }
        let duration_ms = source.seconds.map_or(end_ms, |seconds| seconds * 1000.0);
        Some(writer?.finish(duration_ms))
    })
}

pub(crate) fn thumbnail(input: &Path, at: f64) -> Option<Vec<u8>> {
    objc2::rc::autoreleasepool(|_| unsafe {
        let source = open(input)?;
        let (width, height) = source.display();
        if width == 0 || height == 0 {
            return None;
        }
        let upright = if width > 960 {
            scaled_size(960, ((height as u64 * 960) / width as u64) as u32, None)
        } else {
            scaled_size(width, height, None)
        };
        let reader = AVAssetReader::assetReaderWithAsset_error(&source.asset).ok()?;
        let output = source.video_output(upright)?;
        if !reader.canAddOutput(&output) {
            return None;
        }
        reader.addOutput(&output);
        let at = source
            .seconds
            .map_or(at, |seconds| at.min(seconds / 2.0))
            .max(0.0);
        reader.setTimeRange(CMTimeRange {
            start: CMTime::with_seconds(at, 600),
            duration: kCMTimePositiveInfinity,
        });
        if !reader.startReading() {
            return None;
        }
        let sample = output.copyNextSampleBuffer()?;
        let picture = picture(&sample, source.rotation)?;
        reader.cancelReading();
        picture.jpeg()
    })
}
