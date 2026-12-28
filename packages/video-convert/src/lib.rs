//! Ghostex's own MP4 to WebM converter, for Mac and Windows computers without ffmpeg: the system
//! decodes the file (AVFoundation on macOS, Media Foundation on Windows), libvpx encodes VP9 and
//! libopus encodes Opus, so this converter carries no H.264, HEVC or AAC decoder of its own.
//!
//! CDXC:SessionChat 2026-12-12 DECISION:
//! User (Live pages Q1409 "native-converter"): with no ffmpeg on the computer, Mac and Windows convert a Live page's MP4s with a converter of Ghostex's own that decodes with the OS decoder and encodes with libvpx-vp9 and libopus, rather than shipping ffmpeg's H.264/AAC decoders. The reason after "rather than" no longer covers the Browser: the user's "Please do the MP4" (2026-12-27) ships those decoders there. The converter still uses the OS decoder. Same settings as the ffmpeg path (server/src/visual_pages/videos/ffmpeg.rs): constant quality 34, the realtime deadline at cpu-used 8 with row multithreading, Opus at 96 kb/s.
//! SEE-ALSO: server/src/visual_pages/videos/native.rs (gxserver runs this crate's program, src/main.rs).

mod opus;
mod picture;
mod vp9;
mod webm;
mod writer;

#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod windows;

use std::path::Path;

pub use vp9::I420;
pub use writer::Writer;

/// What the system decoder reads from a file.
#[derive(Clone, Debug, Default)]
pub struct Probe {
    pub seconds: Option<f64>,
    pub width: u32,
    pub height: u32,
    /// `h264`, `hevc`, `vp9`, `av1`, … (ffmpeg's names, so gxserver compares one set).
    pub video_codec: Option<String>,
    /// `aac`, `opus`, `mp3`, …
    pub audio_codec: Option<String>,
}

/// Whether this build has a system decoder to convert with.
pub fn available() -> bool {
    cfg!(any(target_os = "macos", windows))
}

/// Reads a file's length, picture size and codecs.
pub fn probe(input: &Path) -> Option<Probe> {
    #[cfg(target_os = "macos")]
    return mac::probe(input);
    #[cfg(windows)]
    return windows::probe(input);
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = input;
        None
    }
}

/// Converts `input` to WebM at `output`: with its picture (at most `max_height` tall) when `video`,
/// else its sound only.
pub fn convert(input: &Path, output: &Path, video: bool, max_height: Option<u32>) -> bool {
    #[cfg(target_os = "macos")]
    let bytes = mac::convert(input, video, max_height);
    #[cfg(windows)]
    let bytes = windows::convert(input, video, max_height);
    #[cfg(not(any(target_os = "macos", windows)))]
    let bytes: Option<Vec<u8>> = {
        let _ = (input, video, max_height);
        None
    };
    bytes.is_some_and(|bytes| std::fs::write(output, bytes).is_ok())
}

/// One frame `at` seconds in, as a JPEG at most 960 pixels wide.
pub fn thumbnail(input: &Path, at: f64, output: &Path) -> bool {
    #[cfg(target_os = "macos")]
    let jpeg = mac::thumbnail(input, at);
    #[cfg(windows)]
    let jpeg = windows::thumbnail(input, at);
    #[cfg(not(any(target_os = "macos", windows)))]
    let jpeg: Option<Vec<u8>> = {
        let _ = (input, at);
        None
    };
    jpeg.is_some_and(|jpeg| std::fs::write(output, jpeg).is_ok())
}

/// The size a picture is scaled to so it is at most `max_height` tall, with even sides (I420
/// halves them).
#[allow(dead_code)]
pub(crate) fn scaled_size(width: u32, height: u32, max_height: Option<u32>) -> (u32, u32) {
    let (width, height) = match max_height {
        Some(max) if height > max => ((width as u64 * max as u64 / height as u64) as u32, max),
        _ => (width, height),
    };
    ((width.max(2) / 2) * 2, (height.max(2) / 2) * 2)
}
