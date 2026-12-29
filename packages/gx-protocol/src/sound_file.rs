//! Sound files as every client and gxserver know them: which names and types are sounds, whether
//! bytes really are one, and how long one plays, read from its header alone.
//!
//! CDXC:SessionChat 2026-12-29 DECISION:
//! User: "pls add sound support from codex please", after a Ghostex user missed sound beside pictures and films. A sound an agent made or links plays in the chat's own small player. Nothing of it loads before Play is pressed except its length, which this file reads from a few kilobytes.

use std::io::{Read, Seek, SeekFrom};
use std::time::Duration;

/// The largest sound Ghostex takes over or plays: 180 seconds of Codex's WAV are 35 MB.
pub const MAX_SOUND_BYTES: u64 = 200 * 1024 * 1024;

/// The formats the player plays, as (extension, media type).
const KINDS: &[(&str, &str)] = &[
    ("wav", "audio/wav"),
    ("mp3", "audio/mpeg"),
    ("m4a", "audio/mp4"),
    ("ogg", "audio/ogg"),
    ("oga", "audio/ogg"),
    ("opus", "audio/ogg"),
    ("flac", "audio/flac"),
    ("aac", "audio/aac"),
];

fn extension(path: &str) -> String {
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    name.rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default()
}

/// The media type of a sound the player plays, by its name.
pub fn mime_for_path(path: &str) -> Option<&'static str> {
    let extension = extension(path);
    KINDS
        .iter()
        .find(|(known, _)| *known == extension)
        .map(|(_, mime)| *mime)
}

/// Whether `path` names a sound the player plays.
pub fn is_sound_path(path: &str) -> bool {
    mime_for_path(path).is_some()
}

/// Whether `path` is on a network share (`\\server\share`, `//server/share`).
///
/// CDXC:Security 2026-12-29 WHY: Windows signs in to a share as soon as anything there is looked at,
/// so a message could send this account's sign-in to any server by naming a sound on it. Such a
/// path stays a link and gets no player, whose length is read without a press.
pub fn is_on_share(path: &str) -> bool {
    let mut start = path.bytes().take(2);
    let slash = |byte: Option<u8>| matches!(byte, Some(b'/' | b'\\'));
    slash(start.next()) && slash(start.next())
}

/// The extension a sound of this media type is saved under.
pub fn extension_for_mime(mime: &str) -> Option<&'static str> {
    let mime = mime.split(';').next().unwrap_or_default().trim();
    Some(match mime.to_ascii_lowercase().as_str() {
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => "wav",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/mp4" | "audio/x-m4a" | "audio/m4a" => "m4a",
        "audio/ogg" | "application/ogg" => "ogg",
        "audio/opus" => "opus",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/aac" | "audio/aacp" => "aac",
        _ => return None,
    })
}

/// The extension the bytes themselves call for; `None` when they are no sound the player knows.
/// What an agent or a server calls a file is never enough to save it as a sound.
pub fn sniff(head: &[u8]) -> Option<&'static str> {
    if head.len() < 12 {
        return None;
    }
    if &head[..4] == b"RIFF" && &head[8..12] == b"WAVE" {
        return Some("wav");
    }
    if &head[..4] == b"fLaC" {
        return Some("flac");
    }
    if &head[..4] == b"OggS" {
        let opus = head.windows(8).take(64).any(|window| window == b"OpusHead");
        return Some(if opus { "opus" } else { "ogg" });
    }
    if &head[4..8] == b"ftyp" {
        return Some("m4a").filter(|_| matches!(&head[8..11], b"M4A" | b"M4B" | b"mp4" | b"iso"));
    }
    if &head[..3] == b"ID3" {
        return Some("mp3");
    }
    if head[0] == 0xff && head[1] & 0xf6 == 0xf0 {
        return Some("aac");
    }
    Mp3Frame::parse(head).map(|_| "mp3")
}

/// How long the sound plays, from its header; `None` when that would take reading all of it.
pub fn length(file: &mut (impl Read + Seek)) -> Option<Duration> {
    let size = file.seek(SeekFrom::End(0)).ok()?;
    let head = read_at(file, 0, 4096)?;
    let seconds = match sniff(&head)? {
        "wav" => wav_seconds(file, size)?,
        "flac" => flac_seconds(&head)?,
        "ogg" | "opus" => ogg_seconds(file, &head, size)?,
        "m4a" => mp4_seconds(file, size)?,
        "aac" => adts_seconds(&read_at(file, 0, 64 * 1024)?, size)?,
        _ => mp3_seconds(file, size)?,
    };
    // A header that lies must not become a player that is a year long.
    (seconds.is_finite() && seconds > 0.0 && seconds < 7.0 * 24.0 * 3600.0)
        .then(|| Duration::from_secs_f64(seconds))
}

fn read_at(file: &mut (impl Read + Seek), at: u64, most: usize) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut bytes = Vec::with_capacity(most.min(64 * 1024));
    file.take(most as u64).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn be64(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

fn wav_seconds(file: &mut (impl Read + Seek), size: u64) -> Option<f64> {
    let mut at = 12;
    let mut bytes_per_second = None;
    // A WAV has a handful of chunks; a made-up one must not keep us here.
    for _ in 0..64 {
        let chunk = read_at(file, at, 24)?;
        let id = chunk.get(..4)?;
        let length = u64::from(le32(&chunk, 4)?);
        if id == b"fmt " {
            bytes_per_second = le32(&chunk, 16).filter(|rate| *rate > 0);
        } else if id == b"data" {
            // A recorder that never came back writes 0 or all ones: the rest of the file is sound.
            let rest = size.saturating_sub(at + 8);
            let length = if length == 0 { rest } else { length.min(rest) };
            return Some(length as f64 / f64::from(bytes_per_second?));
        }
        at += 8 + length + (length & 1);
    }
    None
}

fn flac_seconds(head: &[u8]) -> Option<f64> {
    // `fLaC`, a 4-byte block header, then STREAMINFO: 20 bits of rate and 36 of samples.
    let packed = be64(head, 4 + 4 + 10)?;
    let rate = packed >> 44;
    let samples = packed & 0xf_ffff_ffff;
    (rate > 0 && samples > 0).then(|| samples as f64 / rate as f64)
}

fn ogg_seconds(file: &mut (impl Read + Seek), head: &[u8], size: u64) -> Option<f64> {
    let find = |needle: &[u8]| head.windows(needle.len()).position(|part| part == needle);
    let (rate, skipped) = if let Some(at) = find(b"OpusHead") {
        let skipped = u16::from_le_bytes(head.get(at + 10..at + 12)?.try_into().ok()?);
        (48_000.0, f64::from(skipped))
    } else {
        let at = find(b"\x01vorbis")?;
        (f64::from(le32(head, at + 12)?), 0.0)
    };
    // The last page says how many samples came before it; a page is at most 65,307 bytes.
    let tail = read_at(file, size.saturating_sub(66 * 1024), 66 * 1024)?;
    let page = tail.windows(4).rposition(|part| part == b"OggS")?;
    let samples = u64::from_le_bytes(tail.get(page + 6..page + 14)?.try_into().ok()?);
    (samples != u64::MAX && rate > 0.0).then(|| (samples as f64 - skipped) / rate)
}

fn mp4_seconds(file: &mut (impl Read + Seek), size: u64) -> Option<f64> {
    let (mut at, mut end) = (0, size);
    for _ in 0..256 {
        if at + 8 > end {
            return None;
        }
        let atom = read_at(file, at, 48)?;
        let mut length = u64::from(be32(&atom, 0)?);
        let mut header = 8;
        if length == 1 {
            length = be64(&atom, 8)?;
            header = 16;
        } else if length == 0 {
            length = end - at;
        }
        if length < header {
            return None;
        }
        match atom.get(4..8)? {
            b"moov" => {
                end = end.min(at.checked_add(length)?);
                at += header;
                continue;
            }
            b"mvhd" => {
                let body = atom.get(header as usize..)?;
                let (scale, duration) = if *body.first()? == 1 {
                    (be32(body, 20)?, be64(body, 24)?)
                } else {
                    (be32(body, 12)?, u64::from(be32(body, 16)?))
                };
                return (scale > 0).then(|| duration as f64 / f64::from(scale));
            }
            _ => at = at.checked_add(length)?,
        }
    }
    None
}

fn adts_seconds(bytes: &[u8], size: u64) -> Option<f64> {
    const RATES: [f64; 13] = [
        96000.0, 88200.0, 64000.0, 48000.0, 44100.0, 32000.0, 24000.0, 22050.0, 16000.0, 12000.0,
        11025.0, 8000.0, 7350.0,
    ];
    let rate = *RATES.get(usize::from(bytes.get(2)? >> 2 & 0xf))?;
    let (mut at, mut frames) = (0, 0u32);
    while let Some(header) = bytes.get(at..at + 7) {
        if header[0] != 0xff || header[1] & 0xf6 != 0xf0 {
            break;
        }
        let length = usize::from(header[3] & 3) << 11
            | usize::from(header[4]) << 3
            | usize::from(header[5] >> 5);
        if length < 7 {
            break;
        }
        at += length;
        frames += 1;
    }
    // The first frames stand for the rest: walking all of them would read the whole file.
    (frames > 0).then(|| size as f64 / (at as f64 / f64::from(frames)) * 1024.0 / rate)
}

struct Mp3Frame {
    rate: f64,
    bits_per_second: f64,
    samples: f64,
    /// Where a Xing or Info header sits, from the frame's start.
    side_info: usize,
}

impl Mp3Frame {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let header = bytes.get(..4)?;
        if header[0] != 0xff || header[1] & 0xe0 != 0xe0 || header[1] >> 1 & 3 != 1 {
            return None;
        }
        let version = header[1] >> 3 & 3;
        if version == 1 {
            return None;
        }
        let newest = version == 3;
        let rate = *[44_100.0, 48_000.0, 32_000.0].get(usize::from(header[2] >> 2 & 3))?
            / match version {
                3 => 1.0,
                2 => 2.0,
                _ => 4.0,
            };
        const KBITS: [f64; 14] = [
            32.0, 40.0, 48.0, 56.0, 64.0, 80.0, 96.0, 112.0, 128.0, 160.0, 192.0, 224.0, 256.0,
            320.0,
        ];
        const OLDER_KBITS: [f64; 14] = [
            8.0, 16.0, 24.0, 32.0, 40.0, 48.0, 56.0, 64.0, 80.0, 96.0, 112.0, 128.0, 144.0, 160.0,
        ];
        let table = if newest { KBITS } else { OLDER_KBITS };
        let kbits = *table.get(usize::from(header[2] >> 4).checked_sub(1)?)?;
        let mono = header[3] >> 6 == 3;
        Some(Self {
            rate,
            bits_per_second: kbits * 1000.0,
            samples: if newest { 1152.0 } else { 576.0 },
            side_info: 4 + match (newest, mono) {
                (true, false) => 32,
                (true, true) | (false, false) => 17,
                (false, true) => 9,
            },
        })
    }
}

fn mp3_seconds(file: &mut (impl Read + Seek), size: u64) -> Option<f64> {
    let head = read_at(file, 0, 10)?;
    // An ID3 tag (often with a cover picture) stands in front of the sound.
    let start = if head.starts_with(b"ID3") {
        10 + head[6..10]
            .iter()
            .fold(0u64, |size, byte| size << 7 | u64::from(byte & 0x7f))
    } else {
        0
    };
    let bytes = read_at(file, start, 8192)?;
    let at = (0..bytes.len()).find(|at| Mp3Frame::parse(&bytes[*at..]).is_some())?;
    let bytes = &bytes[at..];
    let frame = Mp3Frame::parse(bytes)?;
    let counted = match bytes.get(frame.side_info..frame.side_info + 4) {
        Some(b"Xing" | b"Info") if be32(bytes, frame.side_info + 4)? & 1 == 1 => {
            be32(bytes, frame.side_info + 8)
        }
        _ if bytes.get(36..40) == Some(b"VBRI") => be32(bytes, 50),
        _ => None,
    };
    Some(match counted.filter(|frames| *frames > 0) {
        Some(frames) => f64::from(frames) * frame.samples / frame.rate,
        None => size.saturating_sub(start + at as u64) as f64 * 8.0 / frame.bits_per_second,
    })
}

/// A length or position as the player shows it: `0:07`, `3:00`, `1:02:05`.
pub fn clock(time: Duration) -> String {
    let seconds = time.as_secs();
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// A name an agent or another computer gave a sound, made safe to save under: no folders, no
/// control or reserved characters, no leading dot, at most 80 characters, ending in `extension`.
pub fn clean_name(name: &str, extension: &str) -> String {
    let name = name.split(['?', '#']).next().unwrap_or_default();
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = match name.rsplit_once('.') {
        Some((stem, end)) if end.len() <= 5 => stem,
        _ => name,
    };
    // Direction marks can make `gnp.exe` read as something else.
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
    };
    let cleaned: String = stem
        .chars()
        .filter(|c| !hidden(*c))
        .map(|c| if "<>:\"|?*%".contains(c) { '-' } else { c })
        .take(80)
        .collect();
    let cleaned = cleaned.trim_matches(['.', ' ', '-']);
    // Windows opens a device instead of a file under these names.
    let upper = cleaned.to_ascii_uppercase();
    let device = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.ends_with(|c: char| c.is_ascii_digit()));
    if cleaned.is_empty() || device {
        format!("sound.{extension}")
    } else {
        format!("{cleaned}.{extension}")
    }
}
