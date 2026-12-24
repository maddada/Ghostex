//! Ghostex's own converter for a Mac without ffmpeg (packages/video-convert): AVFoundation
//! decodes, libvpx and libopus encode. Windows has the converter's Media Foundation decoder
//! written but not yet run on a Windows computer, so Windows without ffmpeg still shows its MP4s
//! as thumbnails with a Play link.

use std::path::Path;

use super::convert::{Probe, Target};

pub(super) fn available() -> bool {
    ghostex_video_convert::available()
}

pub(super) fn probe(input: &Path) -> Option<Probe> {
    let probe = ghostex_video_convert::probe(input)?;
    Some(Probe {
        seconds: probe.seconds,
        width: probe.width,
        height: probe.height,
        video_codec: probe.video_codec,
        audio_codec: probe.audio_codec,
        // It writes the normal range, and reads no WebM.
        full_range: false,
    })
}

pub(super) fn thumbnail(input: &Path, at: f64, output: &Path) -> bool {
    ghostex_video_convert::thumbnail(input, at, output)
}

pub(super) fn convert(input: &Path, output: &Path, target: Target) -> bool {
    ghostex_video_convert::convert(input, output, target.video, target.max_height)
}
