//! The Windows decoder: Media Foundation's source reader decodes with the system's decoders and
//! hands back NV12 pictures (its video processor scales them) and float sound.
//!
//! Written and type-checked but not yet run on a Windows computer; gxserver does not use it on
//! Windows until it has been (server/src/visual_pages/videos/native.rs).

use std::{mem::ManuallyDrop, path::Path};

use windows::{
    core::{GUID, HSTRING},
    Win32::{
        Media::MediaFoundation::*,
        System::{
            Com::{
                CoInitializeEx, CoUninitialize, StructuredStorage::PROPVARIANT,
                COINIT_MULTITHREADED,
            },
            Variant::VT_I8,
        },
    },
};

use crate::{
    picture::{rotation_from_degrees, Picture},
    scaled_size, Probe, Writer,
};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
const ALL: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
const SOURCE: u32 = MF_SOURCE_READER_MEDIASOURCE.0 as u32;
/// Media Foundation counts time in 100-nanosecond units.
const UNITS_PER_SECOND: f64 = 10_000_000.0;

/// COM and Media Foundation for the current thread, shut down when dropped.
struct Session {
    com: bool,
}

impl Session {
    fn start() -> Option<Self> {
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        if unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }.is_err() {
            if com {
                unsafe { CoUninitialize() };
            }
            return None;
        }
        Some(Self { com })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            if self.com {
                CoUninitialize();
            }
        }
    }
}

/// An opened file: its reader, length, and its picture's stored size and turn.
struct Source {
    reader: IMFSourceReader,
    seconds: Option<f64>,
    video: Option<IMFMediaType>,
    audio: Option<IMFMediaType>,
    natural: (u32, u32),
    rotation: u32,
}

fn open(input: &Path) -> Option<Source> {
    unsafe {
        let mut attributes: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attributes, 1).ok()?;
        let attributes = attributes?;
        attributes
            .SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)
            .ok()?;
        let reader =
            MFCreateSourceReaderFromURL(&HSTRING::from(input.as_os_str()), &attributes).ok()?;
        let video = reader.GetNativeMediaType(VIDEO, 0).ok();
        let audio = reader.GetNativeMediaType(AUDIO, 0).ok();
        if video.is_none() && audio.is_none() {
            return None;
        }
        let seconds = reader
            .GetPresentationAttribute(SOURCE, &MF_PD_DURATION)
            .ok()
            .map(|duration| duration.Anonymous.Anonymous.Anonymous.uhVal as f64 / UNITS_PER_SECOND)
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0);
        let (natural, rotation) = match &video {
            Some(kind) => {
                let size = kind.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
                // MF_MT_VIDEO_ROTATION turns counter-clockwise.
                let counter = kind.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0);
                (
                    ((size >> 32) as u32, size as u32),
                    rotation_from_degrees(360.0 - counter as f64),
                )
            }
            None => ((0, 0), 0),
        };
        Some(Source {
            reader,
            seconds,
            video,
            audio,
            natural,
            rotation,
        })
    }
}

/// ffmpeg's name for a stream's codec.
fn codec(kind: &IMFMediaType) -> Option<String> {
    let subtype = unsafe { kind.GetGUID(&MF_MT_SUBTYPE) }.ok()?;
    let known: [(GUID, &str); 9] = [
        (MFVideoFormat_H264, "h264"),
        (MFVideoFormat_HEVC, "hevc"),
        (MFVideoFormat_VP90, "vp9"),
        (MFVideoFormat_AV1, "av1"),
        (MFAudioFormat_AAC, "aac"),
        (MFAudioFormat_Opus, "opus"),
        (MFAudioFormat_MP3, "mp3"),
        (MFAudioFormat_FLAC, "flac"),
        (MFAudioFormat_Float, "pcm_f32le"),
    ];
    Some(known.iter().find(|(guid, _)| *guid == subtype).map_or_else(
        || format!("{:08x}", subtype.data1),
        |(_, name)| (*name).to_owned(),
    ))
}

impl Source {
    fn display(&self) -> (u32, u32) {
        let (w, h) = self.natural;
        if self.rotation % 180 == 90 {
            (h, w)
        } else {
            (w, h)
        }
    }

    /// Asks for NV12 at `upright` (turned back to the stored orientation); false when the reader
    /// refuses.
    unsafe fn select_video(&self, upright: (u32, u32)) -> bool {
        let (w, h) = if self.rotation % 180 == 90 {
            (upright.1, upright.0)
        } else {
            upright
        };
        let Ok(kind) = (unsafe { MFCreateMediaType() }) else {
            return false;
        };
        unsafe {
            kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).is_ok()
                && kind.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).is_ok()
                && kind
                    .SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)
                    .is_ok()
                && self.reader.SetStreamSelection(VIDEO, true).is_ok()
                && self.reader.SetCurrentMediaType(VIDEO, None, &kind).is_ok()
        }
    }

    /// Asks for float sound; the rate and channel count stay the decoder's.
    unsafe fn select_audio(&self) -> Option<(u32, usize)> {
        let kind = unsafe { MFCreateMediaType() }.ok()?;
        unsafe {
            kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).ok()?;
            kind.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float).ok()?;
            self.reader.SetStreamSelection(AUDIO, true).ok()?;
            self.reader.SetCurrentMediaType(AUDIO, None, &kind).ok()?;
            let current = self.reader.GetCurrentMediaType(AUDIO).ok()?;
            Some((
                current.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).ok()?,
                current.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).ok()? as usize,
            ))
        }
    }

    /// The next sample of `stream`: `None` at its end or on an error, `Some(None)` for a gap.
    unsafe fn read(&self, stream: u32) -> Option<Option<(IMFSample, f64)>> {
        let mut flags = 0u32;
        let mut time = 0i64;
        let mut sample: Option<IMFSample> = None;
        unsafe {
            self.reader
                .ReadSample(
                    stream,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut time),
                    Some(&mut sample),
                )
                .ok()?;
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            return None;
        }
        Some(sample.map(|sample| (sample, time as f64 / UNITS_PER_SECOND)))
    }
}

pub(crate) fn probe(input: &Path) -> Option<Probe> {
    let _session = Session::start()?;
    let source = open(input)?;
    let (width, height) = source.display();
    Some(Probe {
        seconds: source.seconds,
        width,
        height,
        video_codec: source.video.as_ref().and_then(codec),
        audio_codec: source.audio.as_ref().and_then(codec),
    })
}

/// The upright picture in a decoded NV12 sample.
unsafe fn picture(source: &Source, sample: &IMFSample) -> Option<Picture> {
    let kind = unsafe { source.reader.GetCurrentMediaType(VIDEO) }.ok()?;
    let size = unsafe { kind.GetUINT64(&MF_MT_FRAME_SIZE) }.ok()?;
    let (width, height) = ((size >> 32) as u32, size as u32);
    let buffer = unsafe { sample.ConvertToContiguousBuffer() }.ok()?;
    let mut data = std::ptr::null_mut();
    let mut length = 0u32;
    unsafe { buffer.Lock(&mut data, None, Some(&mut length)) }.ok()?;
    let bytes = unsafe { std::slice::from_raw_parts(data as *const u8, length as usize) };
    // A contiguous NV12 buffer holds the Y rows, then the UV rows, each `stride` long; the plane
    // may be padded below the picture, which the length shows.
    let stride = unsafe { kind.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
        .map(|stride| (stride as i32).unsigned_abs() as usize)
        .unwrap_or(width as usize)
        .max(width as usize);
    let rows = (bytes.len() / stride * 2 / 3).max(height as usize);
    let picture = bytes.split_at_checked(stride * rows).and_then(|(y, uv)| {
        Picture::from_nv12(width, height, y, stride, uv, stride, source.rotation)
    });
    let _ = unsafe { buffer.Unlock() };
    picture
}

unsafe fn sound(sample: &IMFSample) -> Option<Vec<f32>> {
    let buffer = unsafe { sample.ConvertToContiguousBuffer() }.ok()?;
    let mut data = std::ptr::null_mut();
    let mut length = 0u32;
    unsafe { buffer.Lock(&mut data, None, Some(&mut length)) }.ok()?;
    let bytes = unsafe { std::slice::from_raw_parts(data as *const u8, length as usize) };
    let samples = bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect();
    let _ = unsafe { buffer.Unlock() };
    Some(samples)
}

pub(crate) fn convert(input: &Path, video: bool, max_height: Option<u32>) -> Option<Vec<u8>> {
    let _session = Session::start()?;
    let source = open(input)?;
    unsafe {
        source.reader.SetStreamSelection(ALL, false).ok()?;
        let (width, height) = source.display();
        let with_video = video
            && source.video.is_some()
            && width > 0
            && height > 0
            && source.select_video(scaled_size(width, height, max_height));
        let audio = if source.audio.is_some() {
            source.select_audio()
        } else {
            None
        };
        if !with_video && audio.is_none() {
            return None;
        }
        let mut writer = if with_video {
            None
        } else {
            Some(Writer::new(None, audio)?)
        };
        let (mut video_live, mut audio_live) = (with_video, audio.is_some());
        let (mut video_at, mut audio_at) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        let mut end_ms = 0.0f64;
        while video_live || audio_live {
            if video_live && (!audio_live || video_at <= audio_at) {
                let Some(read) = source.read(VIDEO) else {
                    video_live = false;
                    continue;
                };
                let Some((sample, pts)) = read else {
                    continue;
                };
                let duration = sample
                    .GetSampleDuration()
                    .ok()
                    .map(|units| units as f64 / UNITS_PER_SECOND)
                    .filter(|seconds| *seconds > 0.0)
                    .unwrap_or(1.0 / 30.0);
                let picture = picture(&source, &sample)?;
                let writer = match writer.as_mut() {
                    Some(writer) => writer,
                    None => {
                        writer.insert(Writer::new(Some((picture.width, picture.height)), audio)?)
                    }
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
                let Some(read) = source.read(AUDIO) else {
                    audio_live = false;
                    continue;
                };
                let Some((sample, pts)) = read else {
                    continue;
                };
                let Some(writer) = writer.as_mut() else {
                    continue;
                };
                if let Some(samples) = sound(&sample) {
                    writer.sound(&samples);
                }
                let duration = sample
                    .GetSampleDuration()
                    .map_or(0.0, |units| units as f64 / UNITS_PER_SECOND);
                audio_at = pts;
                end_ms = end_ms.max((pts + duration) * 1000.0);
            }
        }
        let duration_ms = source.seconds.map_or(end_ms, |seconds| seconds * 1000.0);
        Some(writer?.finish(duration_ms))
    }
}

pub(crate) fn thumbnail(input: &Path, at: f64) -> Option<Vec<u8>> {
    let _session = Session::start()?;
    let source = open(input)?;
    unsafe {
        let (width, height) = source.display();
        if width == 0 || height == 0 {
            return None;
        }
        let upright = if width > 960 {
            scaled_size(960, ((height as u64 * 960) / width as u64) as u32, None)
        } else {
            scaled_size(width, height, None)
        };
        source.reader.SetStreamSelection(ALL, false).ok()?;
        if !source.select_video(upright) {
            return None;
        }
        let at = source
            .seconds
            .map_or(at, |seconds| at.min(seconds / 2.0))
            .max(0.0);
        let mut position = PROPVARIANT::default();
        {
            let inner = &mut *position.Anonymous.Anonymous;
            inner.vt = VT_I8;
            inner.Anonymous.hVal = (at * UNITS_PER_SECOND) as i64;
        }
        let seeked = source
            .reader
            .SetCurrentPosition(&GUID::zeroed(), &position)
            .is_ok();
        let _ = ManuallyDrop::new(position);
        if !seeked {
            return None;
        }
        // Up to a second of pictures after the seek, so the frame is the one at `at` rather than
        // the keyframe before it.
        let mut last = None;
        for _ in 0..60 {
            let Some(read) = source.read(VIDEO) else {
                break;
            };
            let Some((sample, pts)) = read else {
                continue;
            };
            last = Some(sample);
            if pts + 0.001 >= at {
                break;
            }
        }
        picture(&source, &last?)?.jpeg()
    }
}
