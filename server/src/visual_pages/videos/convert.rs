//! The converter a page's videos go through, and the cache that keeps each conversion so a page
//! published again (or refreshed from its file) does not convert the same clip twice.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use sha2::{Digest, Sha256};

/// What a converter read from a file.
#[derive(Clone, Debug, Default)]
pub(crate) struct Probe {
    pub(crate) seconds: Option<f64>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// `h264`, `hevc`, `vp9`, `av1`, …
    pub(crate) video_codec: Option<String>,
    /// `aac`, `opus`, `mp3`, …
    pub(crate) audio_codec: Option<String>,
    /// The picture uses the full colour range (`pc`, what screen recorders and browsers write)
    /// rather than the normal video range.
    pub(crate) full_range: bool,
}

impl Probe {
    /// CDXC:SessionChat 2026-12-24 WHY:
    /// The user's Live page video played once, then said "Can't play here". A Mac's hardware VP9 decoder fails on a full-range recording (DecoderStatus 104 in the page's Chromium). Chromium changes to its software decoder only when the failure arrives before the first picture, so the same file plays one time and stops with a decode error the next. In the normal range the same recording plays on the hardware decoder every time.
    pub(super) fn breaks_mac_decoder(&self) -> bool {
        self.full_range && self.video_codec.as_deref() == Some("vp9")
    }
}

/// What a conversion makes: WebM with a picture (at most `max_height` tall), or sound only.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Target {
    pub(crate) video: bool,
    pub(crate) max_height: Option<u32>,
}

/// Conversions not used for this long are deleted when the next one is written.
const CACHE_MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// CDXC:SessionChat 2026-12-12 DECISION:
/// User (Live pages Q1409 "native-converter"): MP4s in Live pages are converted to WebM when the page is published, on the computer where the agent runs, with the computer's ffmpeg when it has one; otherwise on Mac (and Windows, once its decoder is tested there) with Ghostex's own converter, which decodes with the system's decoder (AVFoundation, Media Foundation) and encodes VP9 and Opus, so Ghostex never ships ffmpeg's H.264 or AAC decoders. Linux uses the system ffmpeg, which its packages depend on.
pub(crate) enum Converter {
    Ffmpeg(&'static Path),
    #[cfg(target_os = "macos")]
    Native(PathBuf),
}

impl Converter {
    /// The converter for a file that needs one. A Mac without ffmpeg downloads its own the first
    /// time, so this can block for a while: call it off the async threads, and only for a file
    /// that isn't WebM or Ogg already ([`Converter::here`]).
    pub(crate) fn find() -> Option<Self> {
        #[cfg(target_os = "macos")]
        return Self::here().or_else(|| super::native::program().map(Self::Native));
        #[cfg(not(target_os = "macos"))]
        Self::here()
    }

    /// The converter this computer has already.
    pub(crate) fn here() -> Option<Self> {
        if let Some(path) = super::ffmpeg::ffmpeg() {
            return Some(Self::Ffmpeg(path));
        }
        #[cfg(target_os = "macos")]
        return super::native::installed().map(Self::Native);
        #[cfg(not(target_os = "macos"))]
        None
    }

    /// Whether `probe` and `thumbnail` can read a web address directly (only part of it).
    pub(crate) fn reads_web(&self) -> bool {
        matches!(self, Self::Ffmpeg(_))
    }

    pub(crate) fn probe(&self, input: &str) -> Option<Probe> {
        match self {
            Self::Ffmpeg(ffmpeg) => super::ffmpeg::probe(ffmpeg, input),
            #[cfg(target_os = "macos")]
            Self::Native(program) => super::native::probe(program, Path::new(input)),
        }
    }

    pub(crate) fn thumbnail(&self, input: &str, at: f64, output: &Path) -> bool {
        match self {
            Self::Ffmpeg(ffmpeg) => super::ffmpeg::thumbnail(ffmpeg, input, at, output),
            #[cfg(target_os = "macos")]
            Self::Native(program) => {
                super::native::thumbnail(program, Path::new(input), at, output)
            }
        }
    }

    /// The WebM for `input` at `target`, from the cache or converted now. `None` when it can't be
    /// converted.
    pub(crate) fn webm(&self, input: &Path, target: Target) -> Option<Converted> {
        let dir = cache_dir();
        fs::create_dir_all(&dir).ok()?;
        let key = cache_key(input, target)?;
        let output = dir.join(format!("{key}.webm"));
        if output.is_file() {
            touch(&output);
            return Some(Converted {
                path: output,
                fresh: false,
            });
        }
        // Two pages can need the same recording at once, each writing its own part.
        static PART: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let part = PART.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let partial = dir.join(format!("{key}.{}-{part}.part", std::process::id()));
        let done = match self {
            Self::Ffmpeg(ffmpeg) => super::ffmpeg::convert(ffmpeg, input, &partial, target),
            #[cfg(target_os = "macos")]
            Self::Native(program) => super::native::convert(program, input, &partial, target),
        };
        if !done || fs::rename(&partial, &output).is_err() {
            let _ = fs::remove_file(&partial);
            return None;
        }
        prune(&dir);
        Some(Converted {
            path: output,
            fresh: true,
        })
    }
}

/// A converted file, and whether it was converted now rather than taken from the cache.
pub(crate) struct Converted {
    pub(crate) path: PathBuf,
    pub(crate) fresh: bool,
}

fn cache_dir() -> PathBuf {
    ghostex_paths::GhostexPaths::resolve()
        .cache_dir
        .join("page-videos")
}

/// The file's content hash and the target, so an edited file is converted again.
fn cache_key(input: &Path, target: Target) -> Option<String> {
    let mut file = fs::File::open(input).ok()?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        let read = file.read(&mut buffer).ok()?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hex::encode(hasher.finalize());
    let shape = match (target.video, target.max_height) {
        (false, _) => "a".to_string(),
        (true, None) => "v".to_string(),
        (true, Some(height)) => format!("v{height}"),
    };
    Some(format!("{}-{shape}-2", &digest[..40]))
}

fn touch(path: &Path) {
    if let Ok(file) = fs::File::options().append(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

fn prune(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age > CACHE_MAX_AGE);
        if old {
            let _ = fs::remove_file(entry.path());
        }
    }
}
