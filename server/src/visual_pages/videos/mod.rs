//! A Live page's video and audio at publish: embedding, conversion to WebM, and the thumbnail
//! that stands in for a video that can't play inside Ghostex.

mod convert;
mod embed;
mod fetch;
mod ffmpeg;
mod files;
#[cfg(any(target_os = "macos", windows))]
mod native;
mod scan;
mod tile;

pub(crate) use embed::{embed_media, MediaReport};
pub(crate) use files::{is_video_route, serve_video};

/// Whether a `src` on this element is a video or audio file rather than a picture.
pub(super) fn is_media_element(name: &str) -> bool {
    matches!(name, "video" | "audio" | "source")
}
