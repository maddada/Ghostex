//! Ghostex's own converter for Mac and Windows computers without ffmpeg: decodes with the
//! system's decoder and encodes VP9 and Opus. Not built yet; until it is, such a computer shows
//! its MP4s as thumbnails with a Play link.

use std::path::Path;

use super::convert::{Probe, Target};

pub(super) fn available() -> bool {
    false
}

pub(super) fn probe(_input: &Path) -> Option<Probe> {
    None
}

pub(super) fn thumbnail(_input: &Path, _at: f64, _output: &Path) -> bool {
    false
}

pub(super) fn convert(_input: &Path, _output: &Path, _target: Target) -> bool {
    false
}
