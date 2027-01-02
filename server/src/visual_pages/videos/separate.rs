//! CDXC:SessionChat 2026-12-12 DECISION:
//! Q11–13: play inside the page, store every recording outside the HTML, including short
//! clips, and let recipients play through the same share. Supersedes Q1410–13's embedding,
//! web download and external-player tiles. Web origins aren't contacted during publishing.
use base64::{engine::general_purpose::STANDARD, Engine};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use super::super::prepare::{is_absolute_path_start, relative_file_path};
use super::{
    convert::{Converter, Target},
    embed::MediaReport,
    files,
    scan::MediaElement,
};

/// A content-addressed, immutable copy. A temporary recording can disappear as soon as
/// show returns. Never keep a symlink, or use a public URL based on a guessable filename.
pub(super) fn snapshot(reader: impl Read) -> Result<PathBuf, String> {
    store(
        reader,
        recording_kind,
        "Use a recording in MP4, MOV, WebM or Ogg format.",
    )
}

/// [`snapshot`] of whatever a page keeps beside itself: a recording or a picture.
pub(super) fn snapshot_any(reader: impl Read) -> Result<PathBuf, String> {
    store(
        reader,
        |first| recording_kind(first).or_else(|| picture_kind(first)),
        "This is neither a recording nor a picture.",
    )
}

/// Keeps a picture beside the page and returns its address. An SVG is refused: opened by its
/// address it would be a document of Ghostex's own origin, which may run scripts.
pub(in crate::visual_pages) fn keep_picture(bytes: &[u8]) -> Result<String, String> {
    let file = store(bytes, picture_kind, "not a picture that can be kept")?;
    files::stream_link(&file).ok_or_else(|| "it could not be kept".to_string())
}

fn picture_kind(first: &[u8]) -> Option<&'static str> {
    if first.starts_with(b"\x89PNG") {
        Some("png")
    } else if first.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if first.starts_with(b"GIF8") {
        Some("gif")
    } else if first.starts_with(b"RIFF") && first.get(8..12) == Some(b"WEBP") {
        Some("webp")
    } else if first.get(4..8) == Some(b"ftyp")
        && matches!(first.get(8..12), Some(b"avif" | b"avis" | b"mif1"))
    {
        Some("avif")
    } else {
        None
    }
}

fn recording_kind(first: &[u8]) -> Option<&'static str> {
    if picture_kind(first).is_some() {
        None
    } else if first.get(4..8) == Some(b"ftyp") {
        Some(if first.get(8..12) == Some(b"qt  ") {
            "mov"
        } else {
            "mp4"
        })
    } else if first.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        Some("webm")
    } else if first.starts_with(b"OggS") {
        Some("ogv")
    } else {
        None
    }
}

fn store(
    mut reader: impl Read,
    kind: impl Fn(&[u8]) -> Option<&'static str>,
    refusal: &str,
) -> Result<PathBuf, String> {
    let dir = files::records_dir().join("clips");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0; 256 * 1024];
    let mut first = Vec::new();
    loop {
        let n = reader.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        if first.len() < 32 {
            first.extend_from_slice(&buffer[..n.min(32 - first.len())]);
        }
        digest.update(&buffer[..n]);
        temp.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
    }
    let ext = kind(&first).ok_or(refusal)?;
    let dest = dir.join(format!("{}.{ext}", hex::encode(digest.finalize())));
    if let Err(err) = temp.persist_noclobber(&dest) {
        if err.error.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(err.error.to_string());
        }
        // The link's change time must stay stable when the same recording is published again.
    }
    Ok(dest)
}

fn recording(src: &str, dir: &Path) -> Result<Option<PathBuf>, String> {
    if src
        .get(..5)
        .is_some_and(|head| head.eq_ignore_ascii_case("data:"))
    {
        let data = &src[5..];
        let (meta, payload) = data.split_once(',').ok_or("Invalid video data.")?;
        if !meta.to_ascii_lowercase().ends_with(";base64") {
            return Err("Use base64 video data or a local video file.".into());
        }
        return snapshot(base64::read::DecoderReader::new(
            payload.as_bytes(),
            &STANDARD,
        ))
        .map(Some);
    }
    if files::is_video_route(src) || src.starts_with("//") {
        return Ok(None);
    }
    let path = if is_absolute_path_start(src.as_bytes()) {
        PathBuf::from(src)
    } else if let Some(p) = relative_file_path(src) {
        dir.join(p)
    } else {
        return Ok(None);
    };
    if !path.is_file() {
        return Err(format!("Could not find a video at {}", path.display()));
    }
    let file = crate::agents::KeptOut::for_page_in(dir)
        .open(&path)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    snapshot(file).map(Some)
}

/// A copy of `file` in the normal colour range, when it is one a Mac's decoder fails on
/// (convert.rs `breaks_mac_decoder`).
pub(super) fn normal_range_copy(converter: &Converter, file: &Path) -> Option<PathBuf> {
    if !converter
        .probe(&file.to_string_lossy())?
        .breaks_mac_decoder()
    {
        return None;
    }
    let done = converter.webm(
        file,
        Target {
            video: true,
            max_height: None,
        },
    )?;
    snapshot(fs::File::open(done.path).ok()?).ok()
}

pub(super) fn video(
    html: &str,
    element: &MediaElement,
    dir: &Path,
    report: &mut MediaReport,
) -> Result<String, String> {
    let mut edits = Vec::new();
    let mut extra = String::from(" playsinline preload=\"none\"");
    if element.attribute("controls").is_none() {
        extra.push_str(" controls");
    }
    let mut variant = None;
    // The first H.264 copy among the sources, which phones decode in hardware (player.js).
    let mut h264 = None;
    let mut total = 0;
    for source in &element.sources {
        let Some(file) = recording(&source.src, dir)? else {
            continue;
        };
        let mut url = files::stream_link(&file).ok_or("Could not save this recording.")?;
        let mp4 = matches!(
            file.extension().and_then(|s| s.to_str()),
            Some("mp4" | "mov")
        );
        if total != 0 && h264.is_none() && mp4 {
            h264 = Converter::find()
                .and_then(|c| c.probe(&file.to_string_lossy()))
                .filter(|probe| probe.video_codec.as_deref() == Some("h264"))
                .map(|_| url.clone());
        }
        if total == 0 {
            total = fs::metadata(&file).map_err(|e| e.to_string())?.len();
            if mp4 {
                extra.push_str(" data-gx-native=\"1\"");
            }
            extra.push_str(&format!(" data-gx-bytes=\"{total}\""));
            // Only a file it can add something for is worth fetching the converter.
            let converter = if mp4 {
                Converter::find()
            } else {
                Converter::here()
            };
            if let Some(c) = converter {
                if let Some(probe) = c.probe(&file.to_string_lossy()) {
                    if mp4 && probe.video_codec.as_deref() == Some("h264") {
                        h264 = Some(url.clone());
                    }
                    if matches!(probe.video_codec.as_deref(), Some("h264" | "hevc"))
                        || probe.audio_codec.as_deref() == Some("aac")
                    {
                        extra.push_str(" data-gx-avc=\"1\"");
                    }
                    if let Some(d) = probe.seconds.filter(|s| s.is_finite() && *s > 0.) {
                        extra.push_str(&format!(" data-gx-duration=\"{d:.3}\""));
                    }
                    if probe.width > 0 && probe.height > 0 {
                        extra.push_str(&format!(
                            " data-gx-ratio=\"{}/{}\"",
                            probe.width, probe.height
                        ));
                    }
                    if element.attribute("poster").is_none() {
                        if let Ok(tmp) = tempfile::Builder::new().suffix(".jpg").tempfile() {
                            if c.thumbnail(&file.to_string_lossy(), 0., tmp.path()) {
                                if let Ok(bytes) = fs::read(tmp.path()) {
                                    if bytes.len() <= 96 * 1024 {
                                        extra.push_str(&format!(
                                            " poster=\"data:image/jpeg;base64,{}\"",
                                            STANDARD.encode(bytes)
                                        ));
                                    }
                                }
                            }
                        }
                    }
                    let short = probe
                        .seconds
                        .is_some_and(|s| s > 0. && s <= super::embed::MAX_CONVERT_SECONDS);
                    if short && probe.breaks_mac_decoder() {
                        // A longer one gets its copy when a reader's decoder fails (check.rs).
                        let start = std::time::Instant::now();
                        if let Some(link) =
                            normal_range_copy(&c, &file).and_then(|copy| files::stream_link(&copy))
                        {
                            url = link;
                            report.converted += 1;
                            report.seconds += start.elapsed().as_secs_f64();
                        }
                    }
                    if short
                        && (matches!(probe.video_codec.as_deref(), Some("h264" | "hevc"))
                            || probe.audio_codec.as_deref() == Some("aac"))
                    {
                        let start = std::time::Instant::now();
                        if let Some(done) = c.webm(
                            &file,
                            Target {
                                video: true,
                                max_height: None,
                            },
                        ) {
                            let copy =
                                snapshot(fs::File::open(done.path).map_err(|e| e.to_string())?)?;
                            if let Some(url) = files::stream_link(&copy) {
                                variant = Some(url);
                                report.converted += 1;
                                if done.fresh {
                                    report.seconds += start.elapsed().as_secs_f64()
                                }
                            }
                        }
                    }
                }
            }
        }
        edits.push((source.span.clone(), url));
    }
    if let Some(url) = variant {
        extra.push_str(&format!(" data-gx-webm=\"{url}\""))
    }
    if let Some(url) = h264 {
        extra.push_str(&format!(" data-gx-h264=\"{url}\""))
    }
    // First attribute wins in HTML, even if the author set preload=auto.
    let at = element.range.start + 6;
    let mut output = html[element.range.clone()].to_owned();
    for (span, value) in edits.into_iter().rev() {
        output.replace_range(
            span.start - element.range.start..span.end - element.range.start,
            &value,
        )
    }
    output.insert_str(at - element.range.start, &extra);
    Ok(output)
}
