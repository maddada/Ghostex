//! Separate, seekable recordings and inline audio on Live pages.

mod carry;
mod check;
mod convert;
mod embed;
mod fetch;
mod ffmpeg;
pub(super) mod files;
pub(super) mod inside;
#[cfg(target_os = "macos")]
mod native;
pub(super) mod scan;
mod separate;
mod tile;

pub(crate) use carry::{carry_videos, read_chunk};
pub(crate) use check::{
    check_page_video, check_shared_video, is_video_check_route, prepare_copies, shared_copy,
};
pub(crate) use embed::{embed_media, MediaReport};
pub(crate) use files::{is_video_route, serve_video};
pub(super) use separate::keep_picture;

/// Writes one picture of the film at `film` to `output` (a JPEG), with what this computer has for it.
pub(crate) fn film_picture(film: &std::path::Path, output: &std::path::Path) -> bool {
    convert::Converter::here()
        .is_some_and(|converter| converter.thumbnail(&film.to_string_lossy(), 0.5, output))
}

/// Whether a `src` on this element is a video or audio file rather than a picture.
pub(super) fn is_media_element(name: &str) -> bool {
    matches!(name, "video" | "audio" | "source")
}
