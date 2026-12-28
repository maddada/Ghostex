//! Live pages only embed audio. Ghostex Apps still use the previous media path:
//! an exported app has no Live page grant or player bridge (Q11–13, Q15).
//! This keeps Q1410–13 for Apps and supersedes the Live page rules below.
//! The publish step for a page's video and audio: local files are embedded like local images,
//! MP4s (H.264, HEVC, AAC) are converted to WebM so Ghostex's page viewer can play them, web
//! links to MP4s are downloaded and embedded when they fit, and a video that can't play inside
//! Ghostex becomes a thumbnail with a Play link (tile.rs).
//!
//! CDXC:SessionChat 2026-12-12 DECISION:
//! User (Live pages Q1368/Q1369, Q1410, Q1411): convert H.264/HEVC/AAC MP4s in Live pages to WebM (VP9 and Opus) when the page is published, so readers never wait. The first half of that answer, "keep the standard CEF (no proprietary codecs)", is replaced by the user's "Please do the MP4" (2026-12-27, W1275); converting stays while people still use a Ghostex whose browser has no H.264. Only videos up to 2 minutes are converted. A local video file beside the page is embedded like a local image (converted when needed). A linked https MP4 is downloaded (up to 50 MB), converted and embedded when the page stays within its 8 MiB; too big, it is converted again at 720p; still too big, the page keeps the link and shows the thumbnail. This replaces the 2026-12-03 "Guide + warning" rule (ghostex_cli/visual_page_media.rs), whose warning now covers only what this step leaves behind.

use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Instant,
};

use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};

use super::{
    convert::{Converter, Probe, Target},
    fetch::{download, Fetched},
    files,
    scan::{media_elements, MediaElement},
    tile::{tile_html, Tile, BROWSER_MARK},
};
use crate::visual_pages::prepare::{is_absolute_path_start, relative_file_path};

/// CDXC:SessionChat 2026-12-12 DECISION:
/// User (Live pages Q1410 "limit-2min"): videos up to 2 minutes are converted; a longer one is not, and shows its thumbnail with a Play link.
pub(super) const MAX_CONVERT_SECONDS: f64 = 120.0;
/// The height a video too large for the page is converted down to before it gives up.
const SMALLER_HEIGHT: u32 = 720;
/// Conversions run side by side, each on several cores.
const PARALLEL_CONVERSIONS: usize = 3;
/// A local file that already plays is read whole to embed it; past this it can't fit anyway.
const EMBED_READ_MAX_BYTES: u64 = 16 * 1024 * 1024;

const PLAYABLE_VIDEO: &[&str] = &["vp8", "vp9", "av1", "theora"];
const PLAYABLE_AUDIO: &[&str] = &["opus", "vorbis", "mp3", "flac"];

/// What the step did, for `ghostex show` to tell the agent.
#[derive(Default)]
pub(crate) struct MediaReport {
    /// Videos and sounds now carried as WebM.
    pub(crate) converted: usize,
    /// How long the conversions took, in seconds.
    pub(crate) seconds: f64,
    /// One line per element left as a thumbnail with a Play link, or left unplayable.
    pub(crate) notes: Vec<String>,
}

/// Why a video shows as a thumbnail.
#[derive(Clone, Copy, PartialEq)]
enum Reason {
    Long,
    TooLarge,
    TooLargeToDownload,
    NeedsSignIn,
    NoConverter,
    Unreachable,
    Failed,
}

impl Reason {
    fn text(self) -> &'static str {
        match self {
            Self::Long => "it is longer than 2 minutes",
            Self::TooLarge => "it is too large to fit in the page, even at 720p",
            Self::TooLargeToDownload => "it is larger than 50 MB",
            Self::NeedsSignIn => "it needs a sign-in, so Ghostex couldn't download it",
            Self::NoConverter if cfg!(target_os = "macos") => {
                "Ghostex couldn't download its video converter (show the page again when this computer is online, or install ffmpeg with VP9 and Opus)"
            }
            Self::NoConverter => {
                "this computer has no video converter (install ffmpeg with VP9 and Opus)"
            }
            Self::Unreachable => "Ghostex couldn't download it",
            Self::Failed => "it could not be converted",
        }
    }
}

/// Where a `src` points.
enum Origin {
    Local(PathBuf),
    Data {
        bytes: Vec<u8>,
    },
    Web(String),
    /// `blob:`, a fragment, a template placeholder: left alone.
    Other,
}

/// The container a file's first bytes declare.
#[derive(Clone, Copy, PartialEq)]
enum Container {
    Webm,
    Ogg,
    Mp4,
    Mp3,
    Wav,
    Flac,
    Unknown,
}

/// One source's outcome.
enum Outcome {
    /// Plays as it is written.
    Plays,
    /// Plays once its `src` is this `data:` URI.
    Replace(String),
    /// Can't play inside Ghostex.
    Tile(Box<Tile>, Reason),
}

/// Embeds and converts the page's media. `max_total` is the most the page may weigh afterwards.
pub(crate) fn embed_media(
    html: &str,
    base_dir: &Path,
    max_total: usize,
    live: bool,
) -> Result<(String, MediaReport), String> {
    let elements = media_elements(html);
    let mut report = MediaReport::default();
    if elements.iter().all(|element| element.sources.is_empty()) {
        return Ok((html.to_string(), report));
    }
    let temp = tempfile::tempdir().map_err(|error| format!("Could not convert videos: {error}"))?;
    let converter = OnceLock::new();
    let mut step = Step {
        base_dir,
        kept_out: crate::agents::KeptOut::for_page_in(base_dir),
        temp: temp.path(),
        converter: &converter,
        inputs: HashMap::new(),
        refused: HashMap::new(),
        downloads: 0,
        conversion_seconds: 0.0,
        embedded_conversions: 0,
    };
    step.warm(&elements, live);
    let mut total = html.len();
    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    let mut unreadable = Vec::new();
    for element in &elements {
        if live && element.is_video {
            let markup = super::separate::video(html, element, base_dir, &mut report)?;
            total = total + markup.len() - element.range.len();
            edits.push((element.range.clone(), markup));
            continue;
        }
        let mut plays = false;
        let mut first_tile: Option<(Box<Tile>, Reason)> = None;
        let mut replacements = Vec::new();
        for source in &element.sources {
            match step.outcome(element, &source.src, &source.declared, max_total, total) {
                Ok(Outcome::Plays) => plays = true,
                Ok(Outcome::Replace(uri)) => {
                    total = total + uri.len() - source.span.len();
                    replacements.push((source.span.clone(), uri));
                    plays = true;
                }
                Ok(Outcome::Tile(tile, reason)) => {
                    first_tile.get_or_insert((tile, reason));
                }
                Err(why) => unreadable.push(format!("{} ({why})", source.src)),
            }
            if plays {
                break;
            }
        }
        if plays {
            edits.extend(replacements);
            continue;
        }
        let Some((mut tile, reason)) = first_tile else {
            continue;
        };
        let label = element_label(element);
        if !element.is_video {
            report.notes.push(format!(
                "{label} can't play inside Ghostex: {}. Use a shorter clip or WebM/Opus sound.",
                reason.text()
            ));
            continue;
        }
        if let Some(poster) = element
            .attribute("poster")
            .filter(|poster| !poster.is_empty())
        {
            tile.picture = Some(poster.to_string());
        }
        report.notes.push(format!(
            "{label} shows as a thumbnail with a Play link: {}.",
            reason.text()
        ));
        let markup = tile_html(&tile, &element.attributes);
        total = total + markup.len() - element.range.len();
        edits.push((element.range.clone(), markup));
    }
    if !unreadable.is_empty() {
        return Err(format!(
            "These local video or audio files could not be embedded in the page: {}. Point them at existing video files (relative to the HTML file's folder, or absolute), use https URLs, or remove them.",
            unreadable.join(", ")
        ));
    }
    report.seconds += step.conversion_seconds;
    report.converted += step.embedded_conversions;
    edits.sort_by_key(|(range, _)| range.start);
    let mut out = String::with_capacity(total);
    let mut cursor = 0;
    for (range, text) in edits {
        if range.start < cursor {
            continue;
        }
        out.push_str(&html[cursor..range.start]);
        out.push_str(&text);
        cursor = range.end;
    }
    out.push_str(&html[cursor..]);
    Ok((out, report))
}

/// A file ready to probe or convert, and what is known about it.
struct Input {
    file: PathBuf,
    probe: Option<Probe>,
    container: Container,
    /// The converted full-size WebM, once made.
    converted: Option<PathBuf>,
}

/// What a web link gave.
enum WebInput {
    Saved(String),
    Refused(Reason),
}

struct Step<'a> {
    base_dir: &'a Path,
    kept_out: crate::agents::KeptOut,
    temp: &'a Path,
    /// Looked for when the first file needs it, because finding it can mean downloading it.
    converter: &'a OnceLock<Option<Converter>>,
    /// Each file read once, by the `src` it came from (`web:` and `data:` keyed by address).
    inputs: HashMap<String, Input>,
    /// Web links that could not be downloaded, and why.
    refused: HashMap<String, Reason>,
    downloads: usize,
    /// How long the conversions made now (not taken from the cache) took.
    conversion_seconds: f64,
    /// Converted files now embedded in the page.
    embedded_conversions: usize,
}

impl<'a> Step<'a> {
    fn converter(&self) -> Option<&'a Converter> {
        self.converter.get_or_init(Converter::find).as_ref()
    }

    fn origin(&self, src: &str) -> Origin {
        let lower = src.to_ascii_lowercase();
        if lower.starts_with("data:") {
            let Some((head, payload)) = src.split_once(',') else {
                return Origin::Other;
            };
            if !head.to_ascii_lowercase().contains(";base64") {
                return Origin::Other;
            }
            return match BASE64_STANDARD.decode(payload.trim()) {
                Ok(bytes) => Origin::Data { bytes },
                Err(_) => Origin::Other,
            };
        }
        if lower.starts_with("https://") || lower.starts_with("http://") {
            return Origin::Web(src.replace("&amp;", "&"));
        }
        if is_absolute_path_start(src.as_bytes()) {
            return Origin::Local(PathBuf::from(src));
        }
        match relative_file_path(src) {
            Some(relative) => Origin::Local(self.base_dir.join(relative)),
            None => Origin::Other,
        }
    }

    /// Reads, downloads and probes every source, then converts the ones that need it, side by
    /// side, so the page's conversions take about as long as its longest.
    fn warm(&mut self, elements: &[MediaElement], live: bool) {
        let mut jobs = Vec::new();
        for element in elements.iter().filter(|e| !live || !e.is_video) {
            for source in &element.sources {
                let key = source.src.clone();
                if self.inputs.contains_key(&key) {
                    continue;
                }
                let origin = self.origin(&source.src);
                let local = matches!(origin, Origin::Local(_));
                let file = match origin {
                    // `local_outcome` names the one that can't be read.
                    Origin::Local(path) if self.local_file(&path).is_err() => continue,
                    Origin::Local(path) => path,
                    Origin::Data { bytes } => {
                        if !needs_work_data(&bytes) {
                            continue;
                        }
                        let path = self.temp.join(format!("data-{}", self.inputs.len()));
                        if fs::write(&path, &bytes).is_err() {
                            continue;
                        }
                        path
                    }
                    Origin::Web(url) => {
                        if !web_needs_work(&url, &source.declared) || self.converter().is_none() {
                            continue;
                        }
                        match self.download(&url) {
                            WebInput::Saved(path) => PathBuf::from(path),
                            WebInput::Refused(reason) => {
                                self.refused.insert(key, reason);
                                continue;
                            }
                        }
                    }
                    Origin::Other => continue,
                };
                let Some(mut input) = self.read_input(&file) else {
                    continue;
                };
                let wants = self.wants_conversion(&input);
                if wants && local {
                    // The converter opens its file by path, so it gets a copy of the allowed one.
                    let Ok(copy) = self.copy_local(&file) else {
                        continue;
                    };
                    input.file = copy;
                }
                self.inputs.insert(key.clone(), input);
                if wants {
                    jobs.push((key, element.is_video));
                }
            }
        }
        if jobs.is_empty() {
            return;
        }
        let Some(converter) = self.converter() else {
            return;
        };
        let started = Instant::now();
        let mut fresh = false;
        for chunk in jobs.chunks(PARALLEL_CONVERSIONS) {
            let results: Vec<(String, Option<super::convert::Converted>)> =
                std::thread::scope(|scope| {
                    let handles: Vec<_> = chunk
                        .iter()
                        .map(|(key, video)| {
                            let file = self.inputs[key].file.clone();
                            let target = Target {
                                video: *video,
                                max_height: None,
                            };
                            let key = key.clone();
                            scope.spawn(move || (key, converter.webm(&file, target)))
                        })
                        .collect();
                    handles
                        .into_iter()
                        .filter_map(|handle| handle.join().ok())
                        .collect()
                });
            for (key, converted) in results {
                fresh |= converted.as_ref().is_some_and(|done| done.fresh);
                if let Some(input) = self.inputs.get_mut(&key) {
                    input.converted = converted.map(|done| done.path);
                }
            }
        }
        if fresh {
            self.conversion_seconds += started.elapsed().as_secs_f64();
        }
    }

    fn local_file(&self, path: &Path) -> Result<fs::File, String> {
        if !fs::metadata(path).map_err(|_| "not found")?.is_file() {
            return Err("not a file".to_string());
        }
        self.kept_out.open(path).map_err(|error| error.to_string())
    }

    fn copy_local(&self, path: &Path) -> Result<PathBuf, String> {
        let name = format!("local-{}", self.inputs.len());
        let mut copy = self.temp.join(name);
        // Some converters tell the kind of a file from its ending.
        if let Some(ending) = path.extension() {
            copy.set_extension(ending);
        }
        let mut from = self.local_file(path)?;
        fs::File::create(&copy)
            .and_then(|mut to| std::io::copy(&mut from, &mut to))
            .map_err(|error| error.to_string())?;
        Ok(copy)
    }

    fn read_input(&self, file: &Path) -> Option<Input> {
        if !fs::metadata(file).ok()?.is_file() {
            return None;
        }
        let container = sniff_file(file);
        let read = |converter: &Converter| converter.probe(&file.to_string_lossy());
        // WebM and Ogg play as they are, so they are read only by a converter that is here already.
        let probe = match container {
            Container::Webm | Container::Ogg => Converter::here().as_ref().and_then(read),
            _ => self.converter().and_then(read),
        };
        Some(Input {
            file: file.to_path_buf(),
            probe,
            container,
            converted: None,
        })
    }

    /// Whether `input` must be converted and may be (short enough).
    fn wants_conversion(&self, input: &Input) -> bool {
        needs_conversion(input)
            && self.converter().is_some()
            && input
                .probe
                .as_ref()
                .and_then(|probe| probe.seconds)
                .is_some_and(|seconds| seconds <= MAX_CONVERT_SECONDS)
    }

    fn download(&mut self, url: &str) -> WebInput {
        let path = self.temp.join(format!(
            "web-{}.{}",
            self.downloads,
            download_extension(url)
        ));
        self.downloads += 1;
        match download(url, &path) {
            Fetched::Saved => WebInput::Saved(path.to_string_lossy().into_owned()),
            Fetched::TooLarge => WebInput::Refused(Reason::TooLargeToDownload),
            Fetched::NeedsSignIn => WebInput::Refused(Reason::NeedsSignIn),
            Fetched::Failed => WebInput::Refused(Reason::Unreachable),
        }
    }

    /// What becomes of one source, given how much the page already weighs.
    fn outcome(
        &mut self,
        element: &MediaElement,
        src: &str,
        declared: &str,
        max_total: usize,
        total: usize,
    ) -> Result<Outcome, String> {
        let video = element.is_video;
        match self.origin(src) {
            Origin::Other => Ok(Outcome::Plays),
            Origin::Data { bytes } => {
                if !needs_work_data(&bytes) {
                    return Ok(Outcome::Plays);
                }
                // An inline MP4 that can't be converted stays as it was; ghostex show's media
                // warning names it.
                Ok(match self.fit(src, video, max_total, total - src.len()) {
                    Some(uri) => Outcome::Replace(uri),
                    None => Outcome::Plays,
                })
            }
            Origin::Local(path) => self.local_outcome(src, &path, video, max_total, total),
            Origin::Web(url) => Ok(self.web_outcome(src, &url, declared, video, max_total, total)),
        }
    }

    fn local_outcome(
        &mut self,
        src: &str,
        path: &Path,
        video: bool,
        max_total: usize,
        total: usize,
    ) -> Result<Outcome, String> {
        let mut file = self.local_file(path)?;
        let length = file.metadata().map_err(|_| "unreadable")?.len();
        let Some(input) = self.inputs.get(src) else {
            return Err("unreadable".to_string());
        };
        let name = file_name(path);
        let base = total - src.len();
        if !needs_conversion(input) {
            if input.container == Container::Unknown && input.probe.is_none() {
                return Err("not a video or audio file".to_string());
            }
            let mime = mime_for(input.container, video);
            if length <= EMBED_READ_MAX_BYTES {
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes).map_err(|_| "unreadable")?;
                let uri = data_uri(mime, &bytes);
                if base + uri.len() <= max_total {
                    return Ok(Outcome::Replace(uri));
                }
            }
            let tile = self.local_tile(src, path, &name);
            return Ok(Outcome::Tile(tile, Reason::TooLarge));
        }
        if self.converter().is_none() {
            let tile = self.local_tile(src, path, &name);
            return Ok(Outcome::Tile(tile, Reason::NoConverter));
        }
        if input.probe.is_none() {
            return Err("not a video or audio file".to_string());
        }
        if is_long(input) {
            let tile = self.local_tile(src, path, &name);
            return Ok(Outcome::Tile(tile, Reason::Long));
        }
        match self.fit(src, video, max_total, base) {
            Some(uri) => Ok(Outcome::Replace(uri)),
            None => {
                let reason = if self.inputs[src].converted.is_some() {
                    Reason::TooLarge
                } else {
                    Reason::Failed
                };
                let tile = self.local_tile(src, path, &name);
                Ok(Outcome::Tile(tile, reason))
            }
        }
    }

    fn web_outcome(
        &mut self,
        src: &str,
        url: &str,
        declared: &str,
        video: bool,
        max_total: usize,
        total: usize,
    ) -> Outcome {
        if !web_needs_work(url, declared) {
            return Outcome::Plays;
        }
        let name = url_file_name(url);
        let mut tile = Tile {
            href: src.to_string(),
            picture: None,
            seconds: None,
            width: 0,
            height: 0,
            name,
        };
        if self.converter().is_none() {
            return Outcome::Tile(Box::new(tile), Reason::NoConverter);
        }
        if self.inputs.contains_key(src) {
            let input = &self.inputs[src];
            if let Some(probe) = &input.probe {
                tile.seconds = probe.seconds;
                tile.width = probe.width;
                tile.height = probe.height;
            }
            if !needs_conversion(input) {
                // An MP4 that holds VP9 or AV1 already plays from the web.
                return Outcome::Plays;
            }
            let long = is_long(input);
            if !long {
                if let Some(uri) = self.fit(src, video, max_total, total - src.len()) {
                    return Outcome::Replace(uri);
                }
            }
            let reason = if long {
                Reason::Long
            } else if self.inputs[src].converted.is_some() {
                Reason::TooLarge
            } else {
                Reason::Failed
            };
            let file = self.inputs[src].file.to_string_lossy().into_owned();
            tile.picture = self.frame(&file, tile.seconds);
            return Outcome::Tile(Box::new(tile), reason);
        }
        let reason = self.refused.get(src).copied().unwrap_or(Reason::Failed);
        if reason == Reason::NeedsSignIn {
            if !tile.href.contains('#') {
                tile.href.push_str(BROWSER_MARK);
            }
            return Outcome::Tile(Box::new(tile), reason);
        }
        // Too large to download: read only what the frame and the length need.
        if self.converter().is_some_and(Converter::reads_web) {
            if let Some(probe) = self.converter().and_then(|converter| converter.probe(url)) {
                tile.seconds = probe.seconds;
                tile.width = probe.width;
                tile.height = probe.height;
            }
            tile.picture = self.frame(url, tile.seconds);
        }
        Outcome::Tile(Box::new(tile), reason)
    }

    /// The converted file as a `data:` URI when the page still fits with it, trying 720p when the
    /// full size does not.
    fn fit(&mut self, key: &str, video: bool, max_total: usize, base: usize) -> Option<String> {
        let converter = self.converter()?;
        let input = self.inputs.get(key)?;
        if !self.wants_conversion(input) {
            return None;
        }
        let mime = if video { "video/webm" } else { "audio/webm" };
        let full = input.converted.clone()?;
        let size = fs::metadata(&full).ok()?.len() as usize;
        if base + data_uri_len(mime, size) <= max_total {
            let uri = fs::read(&full).ok().map(|bytes| data_uri(mime, &bytes))?;
            self.embedded_conversions += 1;
            return Some(uri);
        }
        let tall = input
            .probe
            .as_ref()
            .is_some_and(|probe| probe.height > SMALLER_HEIGHT);
        if !video || !tall {
            return None;
        }
        let file = input.file.clone();
        let started = Instant::now();
        let smaller = converter.webm(
            &file,
            Target {
                video: true,
                max_height: Some(SMALLER_HEIGHT),
            },
        )?;
        if smaller.fresh {
            self.conversion_seconds += started.elapsed().as_secs_f64();
        }
        let bytes = fs::read(&smaller.path).ok()?;
        if base + data_uri_len(mime, bytes.len()) > max_total {
            return None;
        }
        self.embedded_conversions += 1;
        Some(data_uri(mime, &bytes))
    }

    fn local_tile(&mut self, src: &str, path: &Path, name: &str) -> Box<Tile> {
        let probe = self.inputs.get(src).and_then(|input| input.probe.clone());
        let seconds = probe.as_ref().and_then(|probe| probe.seconds);
        let picture = self.frame(&path.to_string_lossy(), seconds);
        let href = files::link(path).unwrap_or_default();
        Box::new(Tile {
            href,
            picture,
            seconds,
            width: probe.as_ref().map_or(0, |probe| probe.width),
            height: probe.as_ref().map_or(0, |probe| probe.height),
            name: name.to_string(),
        })
    }

    /// One frame about a second in, as a `data:` JPEG.
    fn frame(&self, input: &str, seconds: Option<f64>) -> Option<String> {
        let converter = self.converter()?;
        let at = match seconds {
            Some(seconds) if seconds < 2.0 => 0.0,
            _ => 1.0,
        };
        let output = self.temp.join(format!("frame-{}.jpg", rand_suffix(input)));
        if !converter.thumbnail(input, at, &output) {
            return None;
        }
        let bytes = fs::read(&output).ok()?;
        Some(data_uri("image/jpeg", &bytes))
    }
}

fn rand_suffix(input: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(input.as_bytes()))[..12].to_string()
}

fn is_long(input: &Input) -> bool {
    input
        .probe
        .as_ref()
        .and_then(|probe| probe.seconds)
        .is_some_and(|seconds| seconds > MAX_CONVERT_SECONDS)
}

/// Whether the file's codecs need converting for Ghostex's page viewer.
fn needs_conversion(input: &Input) -> bool {
    if let Some(probe) = &input.probe {
        let video_ok = probe
            .video_codec
            .as_deref()
            .is_none_or(|codec| PLAYABLE_VIDEO.contains(&codec));
        let audio_ok = probe
            .audio_codec
            .as_deref()
            .is_none_or(|codec| PLAYABLE_AUDIO.contains(&codec) || codec.starts_with("pcm_"));
        let container_ok = !matches!(input.container, Container::Unknown);
        return !(video_ok && audio_ok && container_ok);
    }
    match input.container {
        Container::Mp4 => fs::File::open(&input.file)
            .is_ok_and(|file| crate::ghostex_cli::mp4_needs_conversion(file)),
        Container::Unknown => true,
        _ => false,
    }
}

/// Whether an inline `data:` file is an MP4 that needs converting.
fn needs_work_data(bytes: &[u8]) -> bool {
    sniff(bytes) == Container::Mp4
        && crate::ghostex_cli::mp4_needs_conversion(std::io::Cursor::new(bytes))
}

/// Whether a web address names an MP4 or MOV (by its declared type or its extension).
fn web_needs_work(url: &str, declared: &str) -> bool {
    let mime = declared.split(';').next().unwrap_or_default().trim();
    if matches!(
        mime,
        "video/mp4" | "video/quicktime" | "video/x-m4v" | "audio/mp4" | "audio/x-m4a" | "audio/aac"
    ) {
        return true;
    }
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    [".mp4", ".mov", ".m4v", ".m4a"]
        .iter()
        .any(|extension| path.ends_with(extension))
}

fn sniff_file(path: &Path) -> Container {
    let mut head = [0u8; 16];
    let read = fs::File::open(path)
        .and_then(|mut file| file.read(&mut head))
        .unwrap_or(0);
    sniff(&head[..read])
}

fn sniff(bytes: &[u8]) -> Container {
    if bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        Container::Webm
    } else if bytes.starts_with(b"OggS") {
        Container::Ogg
    } else if bytes.len() >= 8 && &bytes[4..8] == b"ftyp" {
        Container::Mp4
    } else if bytes.starts_with(b"ID3")
        || (bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] & 0xE0 == 0xE0)
    {
        Container::Mp3
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        Container::Wav
    } else if bytes.starts_with(b"fLaC") {
        Container::Flac
    } else {
        Container::Unknown
    }
}

fn mime_for(container: Container, video: bool) -> &'static str {
    match (container, video) {
        (Container::Webm, true) => "video/webm",
        (Container::Webm, false) => "audio/webm",
        (Container::Ogg, true) => "video/ogg",
        (Container::Ogg, false) => "audio/ogg",
        (Container::Mp4, true) => "video/mp4",
        (Container::Mp4, false) => "audio/mp4",
        (Container::Mp3, _) => "audio/mpeg",
        (Container::Wav, _) => "audio/wav",
        (Container::Flac, _) => "audio/flac",
        (Container::Unknown, true) => "video/webm",
        (Container::Unknown, false) => "audio/webm",
    }
}

fn data_uri_len(mime: &str, bytes: usize) -> usize {
    "data:;base64,".len() + mime.len() + bytes.div_ceil(3) * 4
}

fn data_uri(mime: &str, bytes: &[u8]) -> String {
    format!("data:{mime};base64,{}", BASE64_STANDARD.encode(bytes))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "video".to_string())
}

/// The extension a downloaded file keeps: the address's own when it has a short one, else `mp4`.
/// CDXC:SessionChat 2026-12-12 WHY: the Mac's converter (AVFoundation) tells containers apart by the file's extension and refuses a download saved without one, which turned every linked web video on a Mac without ffmpeg into a "could not be converted" tile.
fn download_extension(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let last = path.rsplit('/').next().unwrap_or_default();
    last.rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .filter(|extension| {
            (1..=5).contains(&extension.len())
                && extension
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric())
        })
        .unwrap_or_else(|| "mp4".to_string())
}

fn url_file_name(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let last = path.rsplit('/').next().unwrap_or_default();
    // A share page (`loom.com/share/0281…`) is named by its site, not its id.
    if !last.contains('.') {
        url::Url::parse(url)
            .ok()
            .and_then(|url| {
                url.host_str()
                    .map(|host| host.trim_start_matches("www.").to_string())
            })
            .unwrap_or_else(|| "video".to_string())
    } else {
        percent_encoding::percent_decode_str(last)
            .decode_utf8_lossy()
            .into_owned()
    }
}

/// How a note names an element: by its id, else its first file.
fn element_label(element: &MediaElement) -> String {
    let tag = if element.is_video { "video" } else { "audio" };
    if let Some(id) = element.attribute("id").filter(|id| !id.is_empty()) {
        return format!("<{tag} id=\"{id}\">");
    }
    match element.sources.first() {
        Some(source) if source.src.to_ascii_lowercase().starts_with("data:") => {
            format!("<{tag}> (an inline file)")
        }
        Some(source) => format!("<{tag} src=\"{}\">", source.src),
        None => format!("<{tag}>"),
    }
}
