//! The video and audio check `ghostex show` and `ghostex visual check` run on a prepared page: a
//! `<video>`, `<audio>` or `<source>` that still holds an H.264 or HEVC MP4 or MOV (or AAC sound)
//! after the publish step's conversion (visual_pages/videos/) plays as a blank box in Ghostex's
//! page viewer, so the agent is told to convert it to WebM.
//!
//! CDXC:SessionChat 2026-12-12 WHY:
//! Since the user's Live pages Q1409-Q1413 decisions (visual_pages/videos/embed.rs), MP4s up to 2 minutes are converted when the page is published and the rest become thumbnails with a Play link, which supersedes the 2026-12-03 "Guide + warning" decision for those. This warning now names only what that step left behind: an inline MP4 it could not convert, AAC sound, or anything on a computer without a converter. A data URI is decoded to read its codec (the MP4 sample entries `avc1`/`avc3`/`hvc1`/`hev1`, and `mp4a` for AAC sound), so an MP4 that already holds AV1 or VP9 with Opus is not flagged; a web address is flagged by its type or file extension alone.

use base64::{engine::general_purpose::STANDARD, Engine};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// The command the warnings and `ghostex show` suggest, with `{in}` and `{out}` for the file
/// names: the fast VP9 setting, about 25 times quicker than the default for a file about the same
/// size (visual_pages/videos/ffmpeg.rs `convert`).
pub(crate) const FAST_CONVERT: &str = "ffmpeg -i {in} -c:v libvpx-vp9 -deadline realtime -cpu-used 8 -row-mt 1 -crf 34 -b:v 0 -c:a libopus {out}";
/// The most of a `moov` box read to find the codecs.
const MAX_MOOV_BYTES: u64 = 64 * 1024 * 1024;

/// One warning per media element whose file Ghostex's viewer can't play.
pub(crate) fn media_warnings(html: &str) -> Vec<String> {
    let mut warnings = Vec::new();
    let mut parent: Option<String> = None;
    for tag in media_tags(html) {
        if tag.name != "source" {
            parent = Some(tag.label());
        }
        let Some(src) = tag.attr("src") else {
            continue;
        };
        let declared = tag.attr("type").unwrap_or_default().to_ascii_lowercase();
        let Some(verdict) = verdict(src, &declared) else {
            continue;
        };
        let name = match (&tag.name[..], &parent) {
            ("source", Some(parent)) => format!("{} in {parent}", tag.label()),
            _ => tag.label(),
        };
        let input = file_name(src).unwrap_or_else(|| "in.mp4".to_string());
        let output = Path::new(&input)
            .with_extension("webm")
            .to_string_lossy()
            .into_owned();
        let command = FAST_CONVERT
            .replace("{in}", &input)
            .replace("{out}", &output);
        warnings.push(format!(
            "{name} {verdict}, which Ghostex's page viewer can't play (the reader sees a blank video). Convert it to WebM and use that: `{command}`."
        ));
    }
    warnings
}

/// What is wrong with `src`, or `None` when it plays or is not an MP4 or MOV.
fn verdict(src: &str, declared: &str) -> Option<String> {
    let src = src.trim();
    let lower = src.to_ascii_lowercase();
    if let Some(data) = lower.strip_prefix("data:") {
        let mime = data.split([';', ',']).next().unwrap_or_default();
        if !is_mp4_type(mime) && !is_mp4_type(declared) {
            return None;
        }
        let bytes = src
            .split_once(',')
            .filter(|_| {
                data.split(',')
                    .next()
                    .unwrap_or_default()
                    .contains(";base64")
            })
            .and_then(|(_, payload)| STANDARD.decode(payload.trim()).ok());
        return codec_verdict(bytes.map(std::io::Cursor::new));
    }
    // A web address; a local file never gets here, since `prepare` refuses a local `src` that is
    // not an image.
    let path_part = src.split(['?', '#']).next().unwrap_or_default();
    (is_mp4_type(declared) || has_mp4_extension(path_part))
        .then(|| "is an MP4 or MOV file, most likely H.264 or HEVC".to_string())
}

/// Whether an MP4 or MOV file holds H.264, HEVC or AAC (or codecs that can't be read), which
/// Ghostex's page viewer can't play. Used by the publish step's video conversion when no converter
/// can probe the file (visual_pages/videos/embed.rs).
pub(crate) fn mp4_needs_conversion<R: Read + Seek>(file: R) -> bool {
    codec_verdict(Some(file)).is_some()
}

/// What the file's codecs say, or a plain "MP4" when they can't be read.
fn codec_verdict<R: Read + Seek>(file: Option<R>) -> Option<String> {
    let Some(entries) = file.and_then(|mut file| sample_entries(&mut file)) else {
        return Some(
            "is an MP4 or MOV whose codec could not be read, most likely H.264 or HEVC".to_string(),
        );
    };
    let video = entries.iter().find_map(|entry| match &entry[..] {
        b"avc1" | b"avc3" => Some("H.264"),
        b"hvc1" | b"hev1" => Some("HEVC"),
        _ => None,
    });
    let aac = entries.iter().any(|entry| entry == b"mp4a");
    match (video, aac) {
        (Some(video), true) => Some(format!("is an {video} MP4 with AAC sound")),
        (Some(video), false) => Some(format!("is an {video} MP4")),
        (None, true) => Some("has AAC sound in an MP4".to_string()),
        (None, false) => None,
    }
}

fn is_mp4_type(mime: &str) -> bool {
    let mime = mime.split(';').next().unwrap_or_default().trim();
    matches!(
        mime,
        "video/mp4" | "video/quicktime" | "video/x-m4v" | "audio/mp4" | "audio/x-m4a" | "audio/aac"
    )
}

fn has_mp4_extension(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".mp4", ".mov", ".m4v", ".m4a"]
        .iter()
        .any(|extension| lower.ends_with(extension))
}

/// The file name a `src` ends with, for the suggested command.
fn file_name(src: &str) -> Option<String> {
    if src.trim_start().to_ascii_lowercase().starts_with("data:") {
        return None;
    }
    let path = src.split(['?', '#']).next()?;
    path.rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

/// The sample entry types (`avc1`, `mp4a`, `av01`, …) of every track in an MP4 or MOV, read from
/// its `moov` box wherever it sits; `None` when the file is not one or has no readable `moov`.
fn sample_entries<R: Read + Seek>(file: &mut R) -> Option<Vec<[u8; 4]>> {
    let end = file.seek(SeekFrom::End(0)).ok()?;
    let mut at = 0u64;
    while at + 8 <= end {
        file.seek(SeekFrom::Start(at)).ok()?;
        let (kind, size, header) = box_header(file, end - at)?;
        if &kind == b"moov" {
            let body = size.checked_sub(header)?.min(MAX_MOOV_BYTES);
            let mut moov = vec![0; body as usize];
            file.read_exact(&mut moov).ok()?;
            let mut entries = Vec::new();
            collect_entries(&moov, &mut entries);
            return Some(entries);
        }
        at += size;
    }
    None
}

/// A box's type, size (to the end of the file for size 0) and header length.
fn box_header<R: Read>(file: &mut R, left: u64) -> Option<([u8; 4], u64, u64)> {
    let mut head = [0u8; 8];
    file.read_exact(&mut head).ok()?;
    let kind = [head[4], head[5], head[6], head[7]];
    let size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as u64;
    let (size, header) = match size {
        0 => (left, 8),
        1 => {
            let mut large = [0u8; 8];
            file.read_exact(&mut large).ok()?;
            (u64::from_be_bytes(large), 16)
        }
        size => (size, 8),
    };
    (size >= header && size <= left).then_some((kind, size, header))
}

/// Walks the container boxes down to each `stsd` and adds its entries' types.
fn collect_entries(data: &[u8], entries: &mut Vec<[u8; 4]>) {
    let mut at = 0usize;
    while at + 8 <= data.len() {
        let size =
            u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as usize;
        let kind = [data[at + 4], data[at + 5], data[at + 6], data[at + 7]];
        let size = if size == 0 { data.len() - at } else { size };
        if size < 8 || at + size > data.len() {
            return;
        }
        let body = &data[at + 8..at + size];
        match &kind {
            b"trak" | b"mdia" | b"minf" | b"stbl" => collect_entries(body, entries),
            // Version and flags (4 bytes), the entry count (4), then the entries, each a box.
            b"stsd" if body.len() >= 8 => {
                let mut entry = 8usize;
                while entry + 8 <= body.len() {
                    let length = u32::from_be_bytes([
                        body[entry],
                        body[entry + 1],
                        body[entry + 2],
                        body[entry + 3],
                    ]) as usize;
                    entries.push([
                        body[entry + 4],
                        body[entry + 5],
                        body[entry + 6],
                        body[entry + 7],
                    ]);
                    if length < 8 {
                        break;
                    }
                    entry += length;
                }
            }
            _ => {}
        }
        at += size;
    }
}

/// A `<video>`, `<audio>` or `<source>` start tag and its attributes.
struct MediaTag {
    name: String,
    attrs: Vec<(String, String)>,
}

impl MediaTag {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// How a warning names it: by its id, else its file, else just the tag.
    fn label(&self) -> String {
        if let Some(id) = self.attr("id").filter(|id| !id.is_empty()) {
            return format!("<{} id=\"{id}\">", self.name);
        }
        match self.attr("src") {
            Some(src) if src.trim_start().to_ascii_lowercase().starts_with("data:") => {
                let mime = src.trim_start()[5..]
                    .split([';', ','])
                    .next()
                    .unwrap_or_default();
                format!("<{} src=\"data:{mime};…\">", self.name)
            }
            Some(src) => format!("<{} src=\"{src}\">", self.name),
            None => format!("<{}>", self.name),
        }
    }
}

/// The page's media start tags in order, skipping comments, scripts and styles.
fn media_tags(html: &str) -> Vec<MediaTag> {
    let lower = html.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut tags = Vec::new();
    let mut at = 0usize;
    while let Some(offset) = lower[at..].find('<') {
        let start = at + offset;
        if lower[start..].starts_with("<!--") {
            at = lower[start..]
                .find("-->")
                .map_or(lower.len(), |end| start + end + 3);
            continue;
        }
        let name_end = lower[start + 1..]
            .find(|c: char| !c.is_ascii_alphanumeric())
            .map_or(lower.len(), |end| start + 1 + end);
        let name = &lower[start + 1..name_end];
        // A `<` in text (`a < b`, `<3`) starts no tag; `</…` and `<!…` are skipped whole below.
        if name.is_empty() && !lower[start + 1..].starts_with(['/', '!']) {
            at = start + 1;
            continue;
        }
        let Some(tag_end) = tag_end(bytes, name_end) else {
            break;
        };
        if name == "script" || name == "style" {
            let closing = format!("</{name}");
            at = lower[tag_end..]
                .find(&closing)
                .map_or(lower.len(), |end| tag_end + end);
            continue;
        }
        if matches!(name, "video" | "audio" | "source") {
            tags.push(MediaTag {
                name: name.to_string(),
                attrs: attributes(&html[name_end..tag_end - 1]),
            });
        }
        at = tag_end.max(start + 1);
    }
    tags
}

/// Just past the `>` that ends a tag whose attributes start at `from`, honouring quotes.
fn tag_end(bytes: &[u8], from: usize) -> Option<usize> {
    let mut quote = None;
    for (index, &byte) in bytes.iter().enumerate().skip(from) {
        match (quote, byte) {
            (Some(open), _) if byte == open => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(byte),
            (None, b'>') => return Some(index + 1),
            _ => {}
        }
    }
    None
}

/// A start tag's attributes, names lowercased, values unquoted.
fn attributes(text: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    let mut rest = text.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
    while !rest.is_empty() {
        let before = rest.len();
        let name_end = rest
            .find(|c: char| c.is_whitespace() || c == '=' || c == '/' || c == '>')
            .unwrap_or(rest.len());
        let name = rest[..name_end].to_ascii_lowercase();
        rest = rest[name_end..].trim_start();
        let mut value = String::new();
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            match after.chars().next() {
                Some(quote @ ('"' | '\'')) => {
                    let close = after[1..].find(quote).map_or(after.len(), |end| end + 1);
                    value = after[1..close].to_string();
                    rest = after.get(close + 1..).unwrap_or_default();
                }
                _ => {
                    let end = after
                        .find(|c: char| c.is_whitespace() || c == '>')
                        .unwrap_or(after.len());
                    value = after[..end].to_string();
                    rest = &after[end..];
                }
            }
        }
        if !name.is_empty() {
            attrs.push((name, value));
        }
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        if rest.len() == before {
            // A character no attribute starts with (a stray `>`): step over it.
            let skip = rest.chars().next().map_or(1, char::len_utf8);
            rest = &rest[skip..];
        }
    }
    attrs
}
