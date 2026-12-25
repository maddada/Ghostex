//! What a project text file says, and how it goes back to disk.

/// How a text file is written: its byte order mark, encoding and line ends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Utf8,
    Utf8Mark,
    Utf16Le,
    Utf16Be,
}

/// Why a file has no text to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotText {
    Binary,
    NotUtf8,
}

fn encoding(data: &[u8]) -> Encoding {
    match data {
        [0xef, 0xbb, 0xbf, ..] => Encoding::Utf8Mark,
        // FF FE 00 00 is UTF-32's mark, which stays a binary file.
        [0xff, 0xfe, 0, 0, ..] => Encoding::Utf8,
        [0xff, 0xfe, ..] => Encoding::Utf16Le,
        [0xfe, 0xff, ..] => Encoding::Utf16Be,
        _ => Encoding::Utf8,
    }
}

fn utf16(data: &[u8], unit: fn([u8; 2]) -> u16) -> Option<String> {
    if data.len() % 2 != 0 {
        return None;
    }
    let units: Vec<u16> = data
        .chunks_exact(2)
        .map(|pair| unit([pair[0], pair[1]]))
        .collect();
    String::from_utf16(&units)
        .ok()
        .filter(|text| !text.contains('\0'))
}

/// The file's text with its own line ends, without a byte order mark.
fn decode(mut data: Vec<u8>) -> Result<String, NotText> {
    match encoding(&data) {
        Encoding::Utf16Le => return utf16(&data[2..], u16::from_le_bytes).ok_or(NotText::Binary),
        Encoding::Utf16Be => return utf16(&data[2..], u16::from_be_bytes).ok_or(NotText::Binary),
        Encoding::Utf8Mark => {
            data.drain(..3);
        }
        Encoding::Utf8 => {}
    }
    if data.contains(&0) {
        return Err(NotText::Binary);
    }
    String::from_utf8(data).map_err(|_| NotText::NotUtf8)
}

fn unix_line_ends(text: String) -> String {
    if text.contains("\r\n") {
        text.replace("\r\n", "\n")
    } else {
        text
    }
}

/// A file's text as the Files view shows and edits it: no byte order mark, every line ending in
/// `\n`.
///
/// CDXC:Docs 2026-12-25 WHY:
/// Git for Windows checks files out with `\r\n`, and Windows PowerShell 5.1 writes a byte order mark (`Set-Content -Encoding UTF8`) or UTF-16 (`>`). The editors know only `\n`: End stopped behind the `\r`, so typing there wrote `two\rx\n`, new lines were saved as `\n` between `\r\n` ones, a mark kept the first line from being a heading, and UTF-16 counted as binary. Reading strips all of that and `encode_like` puts the file's own form back on save, so every client, phones already installed included, edits plain text and changes only what the user typed.
pub fn read(data: Vec<u8>) -> Result<String, NotText> {
    decode(data).map(unix_line_ends)
}

/// A committed version of a file, in the same form as `read`, so the two compare line by line.
pub fn read_lossy(data: Vec<u8>) -> String {
    match decode(data.clone()) {
        Ok(text) => unix_line_ends(text),
        Err(_) => unix_line_ends(String::from_utf8_lossy(&data).into_owned()),
    }
}

/// The bytes that save `text` over `existing`: the same encoding, byte order mark and line ends
/// (those most of its lines have). A file with no text or no line ends yet takes `text` as it is.
pub fn encode_like(text: &str, existing: &[u8]) -> Vec<u8> {
    let encoding = encoding(existing);
    let Ok(old) = decode(existing.to_vec()) else {
        return text.as_bytes().to_vec();
    };
    let lines = old.matches('\n').count();
    let windows_lines = old.matches("\r\n").count();
    let text = if lines == 0 {
        text.to_string()
    } else {
        let text = unix_line_ends(text.to_string());
        if windows_lines * 2 > lines {
            text.replace('\n', "\r\n")
        } else {
            text
        }
    };
    match encoding {
        Encoding::Utf8 => text.into_bytes(),
        Encoding::Utf8Mark => [&[0xef, 0xbb, 0xbf], text.as_bytes()].concat(),
        Encoding::Utf16Le => [0xff, 0xfe]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect(),
        Encoding::Utf16Be => [0xfe, 0xff]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_be_bytes))
            .collect(),
    }
}
