//! Films inside an exported page: the one file has no Ghostex server behind it, so each recording a
//! page plays from beside itself (files.rs) goes into the file as one `data:` copy.
//!
//! CDXC:LivePages 2026-12-28 DECISION:
//! User picked "C. Fix films in Export page" (Q3306): an exported page kept the addresses of its recordings, which only the Ghostex server answers, so Play did nothing in the file someone was sent.
//!
//! CDXC:LivePages 2026-12-28 WHY:
//! One copy goes in, not the three a page names: H.264 first, which Safari, phones and Chrome all play, then WebM. A film past the limit, or gone from its computer, is replaced by its picture and a line that says so, never by a Play that does nothing.

use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};

use super::{
    super::{markup, prepare::parse_start_tag, shared::PICTURE_ATTRIBUTES},
    files,
    scan::{media_elements, MediaElement},
    tile::{escape, raw_attribute},
};

/// All films of one exported file together, before base64 adds a third: about what a mail or chat
/// still takes. The page around them takes its share of it (exported.rs `film_room`).
pub const MAX_FILM_BYTES: u64 = 24 * 1024 * 1024;

/// The same for a caller that names no limit of its own (`filmBytes`): the phone, which gets the
/// file as one answer over its chat link. That answer stays as small as the largest page
/// (store.rs `VISUAL_PAGE_MAX_BYTES`), so apps people already have can still export every page.
pub(in crate::visual_pages) const PLAIN_CALLER_FILM_BYTES: u64 = 6 * 1024 * 1024;

/// Why a film is not in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::visual_pages) enum Missing {
    TooBig,
    Gone,
}

impl Missing {
    fn text(self) -> &'static str {
        match self {
            Self::TooBig => {
                "This video is too big to send in one file. Ask whoever sent you this page for it."
            }
            Self::Gone => "This video is no longer on the computer this page came from.",
        }
    }
}

/// `html` with up to `room` bytes of its films inside, and how many had to stay out. `read` gets a film's address as the
/// page names it and the most bytes it may have.
pub(in crate::visual_pages) fn films_inside(
    html: String,
    mut room: u64,
    read: &dyn Fn(&str, u64) -> Result<Vec<u8>, Missing>,
) -> (String, usize) {
    let mut left_out = 0;
    let mut film = |addresses: Vec<&str>| {
        let mut missing = Missing::Gone;
        for address in addresses {
            match read(address, room) {
                Ok(bytes) if bytes.len() as u64 <= room => {
                    room -= bytes.len() as u64;
                    return Ok(data_uri(&bytes));
                }
                Ok(_) | Err(Missing::TooBig) => missing = Missing::TooBig,
                Err(Missing::Gone) => {}
            }
        }
        left_out += 1;
        Err(missing)
    };
    let mut edits = Vec::new();
    for element in media_elements(&html).iter().filter(|m| m.is_video) {
        let addresses = addresses(element);
        if addresses.is_empty() {
            continue;
        }
        let markup = match film(addresses) {
            Ok(uri) => with_film(&html, element, &uri),
            Err(missing) => note(element.attribute("poster"), missing),
        };
        edits.push((element.range.clone(), markup));
    }
    // Pages from before 2026-12-12 link a long film from its thumbnail (tile.rs), which the page's
    // player turns into a video.
    for token in markup::tokens(&html) {
        let markup::Token::Start(anchor) = token else {
            continue;
        };
        if anchor.name != "a" {
            continue;
        }
        let Some(tag) = parse_start_tag(&html, anchor.start) else {
            continue;
        };
        let Some(at) = tag.attributes.iter().position(|(name, _)| name == "href") else {
            continue;
        };
        let address = tag.attributes[at].1.as_str();
        if tag.attribute("data-gx-video-tile").is_none() || !is_film_address(address) {
            continue;
        }
        match film(vec![address]) {
            Ok(uri) => edits.push((tag.value_spans[at].clone(), uri)),
            Err(missing) => {
                let end = html[tag.end..]
                    .find("</a>")
                    .map_or(tag.end, |close| tag.end + close + "</a>".len());
                edits.push((anchor.start..end, note(None, missing)));
            }
        }
    }
    edits.sort_by_key(|(range, _)| range.start);
    let mut out =
        String::with_capacity(html.len() + edits.iter().map(|(_, text)| text.len()).sum::<usize>());
    let mut at = 0;
    for (range, text) in edits {
        if range.start < at {
            continue;
        }
        out.push_str(&html[at..range.start]);
        out.push_str(&text);
        at = range.end;
    }
    out.push_str(&html[at..]);
    (out, left_out)
}

/// `html` with each picture kept beside it (parts/media.rs) as `with` gives it back: its new address,
/// and attributes to add. `with` also hears whether the picture waits for the reader behind a
/// preview (`data-gx-full`). One it has no answer for shows only its preview, or its words.
pub(in crate::visual_pages) fn replace_pictures(
    html: &str,
    mut with: impl FnMut(&str, bool) -> Option<(String, String)>,
) -> String {
    let mut out = String::with_capacity(html.len());
    let mut at = 0;
    for token in markup::tokens(html) {
        let markup::Token::Start(image) = token else {
            continue;
        };
        if image.name != "img" {
            continue;
        }
        let Some(tag) = parse_start_tag(html, image.start) else {
            continue;
        };
        for (place, (name, address)) in tag.attributes.iter().enumerate() {
            if !PICTURE_ATTRIBUTES.contains(&name.as_str()) || !is_film_address(address) {
                continue;
            }
            let waits = name != "src";
            let (address, more) = with(address, waits).unwrap_or_else(|| {
                let nothing = if waits { "" } else { "data:," };
                (nothing.to_string(), String::new())
            });
            let value = &tag.value_spans[place];
            out.push_str(&html[at..value.start]);
            at = value.end;
            // An agent's own HTML can have a value without quotes: it gets them here, since an empty
            // one would take the next attribute for its value.
            let bytes = html.as_bytes();
            let quote = bytes[value.start - 1];
            if matches!(quote, b'"' | b'\'') && bytes.get(at) == Some(&quote) {
                out.push_str(&address);
                at += 1;
                out.push(char::from(quote));
            } else {
                out.push_str(&format!("\"{address}\""));
            }
            out.push_str(&more);
        }
    }
    out.push_str(&html[at..]);
    out
}

/// `html` with its pictures inside, for a reader who can't ask this Ghostex for them, and takes what
/// they weigh off `room`. When they don't all fit as they are, each goes in smaller.
pub(in crate::visual_pages) fn pictures_inside(
    html: String,
    room: &mut u64,
    read: &dyn Fn(&str, u64) -> Result<Vec<u8>, Missing>,
) -> String {
    use super::super::parts::media::{as_data_uri, scaled};
    let mut pictures = std::collections::HashMap::new();
    replace_pictures(&html, |address, _| {
        if !pictures.contains_key(address) {
            let picture = read(
                address,
                super::super::store::VISUAL_PAGE_MAX_BYTES as u64 * 2,
            )
            .ok();
            pictures.insert(address.to_string(), picture);
        }
        None
    });
    if pictures.is_empty() {
        return html;
    }
    let weight = |bytes: &Vec<u8>| bytes.len() as u64;
    let whole = pictures.values().flatten().map(weight).sum::<u64>() <= *room;
    let inside: std::collections::HashMap<String, String> = pictures
        .into_iter()
        .filter_map(|(address, bytes)| {
            let bytes = bytes?;
            if whole {
                *room -= weight(&bytes);
                return Some((address, as_data_uri(&bytes)));
            }
            // A quarter of base64 is not picture.
            [1400, 700, 240].into_iter().find_map(|side| {
                let smaller = scaled(&bytes, side)?;
                let takes = smaller.len() as u64 * 3 / 4;
                *room = room.checked_sub(takes)?;
                Some((address.clone(), smaller))
            })
        })
        .collect();
    replace_pictures(&html, |address, _| {
        inside.get(address).map(|uri| (uri.clone(), String::new()))
    })
}

/// Whether `address` is a recording kept beside a page, also as a page read through a connected
/// computer names it (`/linked/<computer>/visual/video/…`).
pub(in crate::visual_pages) fn is_film_address(address: &str) -> bool {
    use super::super::computer;
    let path = address
        .strip_prefix(computer::PREFIX)
        .and_then(computer::split)
        .map_or(address, |(_, path)| path);
    files::is_video_route(path)
}

/// The film's copies kept beside the page, the one most browsers play first.
fn addresses(element: &MediaElement) -> Vec<&str> {
    let mut found = Vec::new();
    let named = [
        element.attribute("data-gx-h264"),
        element.attribute("data-gx-webm"),
    ];
    for address in named
        .into_iter()
        .flatten()
        .chain(element.sources.iter().map(|source| source.src.as_str()))
    {
        if is_film_address(address) && !found.contains(&address) {
            found.push(address);
        }
    }
    found
}

/// The `<video>` with `uri` as its only copy; what else is written on it and inside it stays.
fn with_film(html: &str, element: &MediaElement, uri: &str) -> String {
    let mut markup = String::from("<video");
    let mut written: Vec<&str> = Vec::new();
    for (name, value) in &element.attributes {
        if matches!(name.as_str(), "src" | "data-gx-webm" | "data-gx-h264")
            || written.contains(&name.as_str())
        {
            continue;
        }
        written.push(name);
        markup.push_str(&format!(" {name}=\"{}\"", raw_attribute(value)));
    }
    markup.push_str(&format!(" src=\"{uri}\">"));
    let inner = parse_start_tag(html, element.range.start).map_or(element.range.end, |t| t.end);
    let mut at = inner;
    for source in element.sources.iter().filter(|s| s.span.start >= inner) {
        let start = html[..source.span.start].rfind('<').unwrap_or(at).max(at);
        let end = html[source.span.end..]
            .find('>')
            .map_or(element.range.end, |close| source.span.end + close + 1);
        markup.push_str(&html[at..start]);
        at = end.min(element.range.end);
    }
    markup.push_str(&html[at..element.range.end]);
    if !markup.ends_with("</video>") {
        markup.push_str("</video>");
    }
    markup
}

/// The film's picture with a line under it, where the film would be.
fn note(poster: Option<&str>, missing: Missing) -> String {
    let picture = poster
        .filter(|poster| poster.starts_with("data:"))
        .map(|poster| {
            format!(
                "<img src=\"{}\" alt=\"\" style=\"display:block;width:100%;margin:0;opacity:.6\">",
                raw_attribute(poster)
            )
        })
        .unwrap_or_default();
    format!(
        "<div data-gx-film-left-out=\"\" style=\"overflow:hidden;border:1px solid var(--gx-line);border-radius:10px\">{picture}<p style=\"margin:0;padding:10px 12px;font-size:14px\">{}</p></div>",
        escape(missing.text())
    )
}

fn data_uri(bytes: &[u8]) -> String {
    let kind = if bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        "video/webm"
    } else if bytes.starts_with(b"OggS") {
        "video/ogg"
    } else {
        "video/mp4"
    };
    format!("data:{kind};base64,{}", BASE64_STANDARD.encode(bytes))
}

/// A recording kept on this computer.
pub(in crate::visual_pages) fn local_film(address: &str, most: u64) -> Result<Vec<u8>, Missing> {
    let file = files::resolve(address).ok_or(Missing::Gone)?;
    let length = std::fs::metadata(&file).map_err(|_| Missing::Gone)?.len();
    if length > most {
        return Err(Missing::TooBig);
    }
    std::fs::read(file).map_err(|_| Missing::Gone)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two pictures without quotes and a quote further on once ended the online copy.
    #[test]
    fn pictures_written_without_quotes_are_replaced_too() {
        let address = |digit: &str| format!("/visual/video/{}/stream", digit.repeat(32));
        let (one, two) = (address("1"), address("2"));
        let html = format!(
            "<img src={one} alt=a><img alt=b data-gx-full={two}><p title=\"it's\">x</p><img src='{one}' alt=c>"
        );
        let online = replace_pictures(&html, |address, waits| {
            Some((
                format!("new{}", &address[14..15]),
                format!(" data-n=\"{waits}\""),
            ))
        });
        assert_eq!(
            online,
            "<img src=\"new1\" data-n=\"false\" alt=a><img alt=b data-gx-full=\"new2\" data-n=\"true\"><p title=\"it's\">x</p><img src='new1' data-n=\"false\" alt=c>"
        );
        let gone = replace_pictures(&html, |_, _| None);
        assert!(gone.contains("data-gx-full=\"\">") && gone.contains("src=\"data:,\" alt=a"));
    }
}
