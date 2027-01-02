//! A Live page's large inline pictures served as their own files: `GET /visual/<id>` gives a viewer
//! that asks for it the page with each large `data:image/…;base64,` picture in an `<img src>` or a
//! CSS `url()` replaced by `/visual/<id>/asset/<hash>`, and that route answers the picture's bytes,
//! cached for good by the browser.
//!
//! CDXC:SessionChat 2026-12-08 WHY:
//! Pages carry their screenshots inline (prepare.rs): 745 pages held 1.01 GB, p95 6.22 MB, max 8.36 MB, and every open sent, parsed and kept all of it, over the phone's SSH forward too, with nothing the browser could cache. The stored `<id>.html` stays self-contained and unchanged, and the split happens when the page is served, because everything else that reads the stored page needs it whole (an export, a guest's copy, a page forwarded to another computer, Refresh, the questions and tags scan), and a gxserver the reader goes back to after an update reads the same file. Only a viewer that asks gets the split page: `?gx-assets=1` (the desktop's page window and Files view) or `?gx-page-script=1` (whose picture viewer is gxserver's own page script); a viewer that does not ask, such as the 11.2.1 phone's page sheet, whose picture viewer takes only `data:`, `https:` and `blob:` pictures, gets the page byte for byte as before.
//! SEE-ALSO: serve.rs (`served_policy` adds the route to `img-src`; `serve` splits before `render`), apps/desktop/src/app/window/visual_page_modal/page_script.js (`viewable` takes these pictures), apps/desktop/src/app/window/visual_page_modal/page.rs (asks with `gx-assets=1`).

use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::Mutex,
};

use axum::{
    body::Body,
    http::{header, HeaderValue, Response, StatusCode},
    response::IntoResponse,
};
use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use bytes::Bytes;
use sha2::{Digest, Sha256};

use crate::server::RoutedResponse;

use super::{
    serve::VISUAL_PAGE_ROUTE_PREFIX,
    serve_lane,
    store::{is_page_id, read_page},
};

/// The query a viewer that can show split pictures loads a page with: `/visual/<id>?gx-assets=1`.
pub(crate) const ASSETS_QUERY: &str = "gx-assets=1";
/// `/visual/<id>/asset/<hash>`.
const ASSET_SEGMENT: &str = "/asset/";
/// A picture whose base64 text is shorter than this stays inline: one more request costs more
/// than it saves.
const MIN_SPLIT_BASE64_BYTES: usize = 16 * 1024;
/// The decoded pictures kept for the requests that follow a page's open.
const CACHE_MAX_BYTES: usize = 48 * 1024 * 1024;
const CACHE_MAX_ENTRY_BYTES: usize = 12 * 1024 * 1024;
const HASH_HEX_LEN: usize = 32;
/// Put on an `<img>` whose picture is split, so the picture is fetched with CORS (the route
/// answers `Access-Control-Allow-Origin: *`) and a canvas that draws it is not tainted, as a
/// `data:` picture was not: the picture viewer's Copy image and a page's own canvas code keep
/// working.
const CROSS_ORIGIN_ATTRIBUTE: &str = " crossorigin=\"anonymous\"";

/// The address of picture `hash` of page `id`, as the split page writes it.
fn asset_path(id: &str, hash: &str) -> String {
    format!("{VISUAL_PAGE_ROUTE_PREFIX}{id}{ASSET_SEGMENT}{hash}")
}

/// The source the page's content policy adds to `img-src` for its split pictures.
pub(super) fn image_source(host: &str, id: &str) -> String {
    format!("http://{host}{VISUAL_PAGE_ROUTE_PREFIX}{id}{ASSET_SEGMENT}")
}

/// Whether `GET <path>` is a page's picture route, `/visual/<id>/asset/<hash>`.
pub(crate) fn is_asset_route(path: &str) -> bool {
    page_and_hash(path).is_some()
}

pub(super) fn page_and_hash(path: &str) -> Option<(String, String)> {
    let (id, hash) = path
        .strip_prefix(VISUAL_PAGE_ROUTE_PREFIX)?
        .split_once(ASSET_SEGMENT)?;
    let hash_ok = hash.len() == HASH_HEX_LEN
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    (is_page_id(id) && hash_ok).then(|| (id.to_string(), hash.to_string()))
}

/// One inline picture the page splits out.
struct Found {
    /// Where `data:` starts.
    start: usize,
    /// Where the base64 text starts and ends.
    payload: std::ops::Range<usize>,
    mime: &'static str,
    /// Where [`CROSS_ORIGIN_ATTRIBUTE`] goes: just after `<img`, for an `<img>` that has none.
    cross_origin_at: Option<usize>,
}

/// The stored page as a viewer that asked for split pictures gets it, and its pictures kept for
/// their requests; the page as stored when it has none to split.
pub(super) fn split_page(page: Vec<u8>, id: &str) -> Vec<u8> {
    split_page_at(page, id, "")
}

pub(super) fn split_page_at(page: Vec<u8>, id: &str, prefix: &str) -> Vec<u8> {
    let Ok(html) = std::str::from_utf8(&page) else {
        return page;
    };
    let found = find(html);
    if found.is_empty() {
        return page;
    }
    let mut hashes: HashMap<&str, Option<String>> = HashMap::new();
    let mut out = String::with_capacity(html.len().min(1024 * 1024));
    let mut cursor = 0;
    for item in &found {
        let payload = &html[item.payload.clone()];
        let hash = hashes
            .entry(payload)
            .or_insert_with(|| {
                let bytes = BASE64_STANDARD.decode(payload).ok()?;
                let hash =
                    hex::encode(Sha256::digest(payload.as_bytes()))[..HASH_HEX_LEN].to_string();
                keep(id, &hash, item.mime, Bytes::from(bytes));
                Some(hash)
            })
            .clone();
        // A picture whose text does not decode stays as the page wrote it.
        let Some(hash) = hash else {
            continue;
        };
        if let Some(at) = item.cross_origin_at {
            out.push_str(&html[cursor..at]);
            out.push_str(CROSS_ORIGIN_ATTRIBUTE);
            cursor = at;
        }
        out.push_str(&html[cursor..item.start]);
        out.push_str(prefix);
        out.push_str(&asset_path(id, &hash));
        cursor = item.payload.end;
    }
    out.push_str(&html[cursor..]);
    out.into_bytes()
}

/// The large base64 pictures of `html` in an `<img>`'s `src` or a CSS `url()`, outside scripts and
/// text-only elements, in document order.
fn find(html: &str) -> Vec<Found> {
    const NEEDLE: &str = "data:image/";
    let skipped = raw_text_ranges(html);
    let bytes = html.as_bytes();
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(offset) = html[from..].find(NEEDLE) {
        let start = from + offset;
        from = start + NEEDLE.len();
        if skipped
            .iter()
            .any(|range| range.start <= start && start < range.end)
        {
            continue;
        }
        let Some((mime, payload_start)) = media_type(html, from) else {
            continue;
        };
        let payload_end = payload_start
            + bytes[payload_start..]
                .iter()
                .take_while(|byte| {
                    byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=')
                })
                .count();
        if payload_end - payload_start < MIN_SPLIT_BASE64_BYTES {
            continue;
        }
        let Some(cross_origin_at) = context(html, start, payload_end) else {
            continue;
        };
        found.push(Found {
            start,
            payload: payload_start..payload_end,
            mime,
            cross_origin_at,
        });
        from = payload_end;
    }
    found
}

/// The picture's type and where its base64 text starts, for `data:image/<type>[;…];base64,`
/// beginning at `at` (just after `data:image/`). Raster types only: an SVG served from gxserver's
/// address is a document that could run scripts if opened on its own.
fn media_type(html: &str, at: usize) -> Option<(&'static str, usize)> {
    let rest = &html.as_bytes()[at..];
    let header_len = rest.iter().take(64).position(|byte| *byte == b',')?;
    let header = String::from_utf8_lossy(&rest[..header_len]).to_ascii_lowercase();
    let subtype = header.strip_suffix(";base64")?;
    let subtype = subtype.split(';').next()?;
    let mime = match subtype {
        "png" => "image/png",
        "jpeg" | "jpg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        _ => return None,
    };
    Some((mime, at + header_len + 1))
}

/// Whether the picture from `start` (its `data:`) to `end` (its base64 text's end) is the whole
/// value of an `<img>`'s `src` or of a CSS `url()`: `Some(Some(at))` for an `<img>` without a
/// `crossorigin` attribute (`at` is where one goes), `Some(None)` for one with it or a `url()`,
/// `None` for anything else.
fn context(html: &str, start: usize, end: usize) -> Option<Option<usize>> {
    let before = &html[..start];
    let after = &html[end..];
    let quote = before
        .as_bytes()
        .last()
        .copied()
        .filter(|byte| matches!(byte, b'"' | b'\''));
    let opened = match quote {
        Some(_) => &before[..before.len() - 1],
        None => before,
    };
    // `url(…)`, `url('…')`, `url("…")`.
    if opened
        .get(opened.len().saturating_sub(4)..)
        .is_some_and(|tail| tail.eq_ignore_ascii_case("url("))
    {
        let closed = match quote {
            Some(quote) => {
                after.as_bytes().first() == Some(&quote) && after[1..].trim_start().starts_with(')')
            }
            None => after.starts_with(')'),
        };
        return closed.then_some(None);
    }
    // `src="…"` or `src='…'` inside an `<img …>` tag.
    let quote = quote?;
    if after.as_bytes().first() != Some(&quote) {
        return None;
    }
    let name_end = opened.trim_end().strip_suffix('=')?.trim_end();
    let name_start = name_end.len().checked_sub(3)?;
    if !name_end[name_start..].eq_ignore_ascii_case("src")
        || !name_end[..name_start]
            .chars()
            .next_back()
            .is_some_and(char::is_whitespace)
    {
        return None;
    }
    let tag_start = before.rfind('<')?;
    if before[tag_start..].contains('>') {
        return None;
    }
    let tag = &html[tag_start..];
    let is_img = tag
        .get(1..4)
        .is_some_and(|name| name.eq_ignore_ascii_case("img"))
        && tag
            .as_bytes()
            .get(4)
            .is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b'/');
    if !is_img {
        return None;
    }
    let tag_end = end + after.find('>').unwrap_or(after.len());
    let has_cross_origin = contains_ignore_case(&html[tag_start..start], "crossorigin")
        || contains_ignore_case(&html[end..tag_end], "crossorigin");
    Some((!has_cross_origin).then_some(tag_start + 4))
}

/// The contents of `<script>`, `<textarea>`, `<title>` and `<xmp>` elements, where a picture's
/// text is not one the page shows: a script may read it as data (`atob`, a canvas), and a text box
/// shows it as text.
fn raw_text_ranges(html: &str) -> Vec<std::ops::Range<usize>> {
    const NAMES: [&str; 4] = ["script", "textarea", "title", "xmp"];
    let bytes = html.as_bytes();
    let mut ranges = Vec::new();
    let mut at = 0;
    while let Some(offset) = html[at..].find('<') {
        let open = at + offset;
        at = open + 1;
        let Some(name) = NAMES.iter().find(|name| {
            html.get(open + 1..open + 1 + name.len())
                .is_some_and(|text| text.eq_ignore_ascii_case(name))
                && bytes
                    .get(open + 1 + name.len())
                    .is_some_and(|byte| byte.is_ascii_whitespace() || matches!(byte, b'>' | b'/'))
        }) else {
            continue;
        };
        let close = find_ignore_case(html, open + 1, &format!("</{name}")).unwrap_or(html.len());
        ranges.push(open..close);
        at = close.max(open + 1);
    }
    ranges
}

fn contains_ignore_case(text: &str, needle: &str) -> bool {
    find_ignore_case(text, 0, needle).is_some()
}

fn find_ignore_case(text: &str, from: usize, needle: &str) -> Option<usize> {
    let haystack = text.as_bytes().get(from..)?;
    let needle = needle.as_bytes();
    haystack
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
        .map(|at| from + at)
}

struct Kept {
    id: String,
    hash: String,
    mime: &'static str,
    bytes: Bytes,
}

/// The pictures last split out, most recently used last.
static CACHE: Mutex<VecDeque<Kept>> = Mutex::new(VecDeque::new());

pub(super) fn keep(id: &str, hash: &str, mime: &'static str, bytes: Bytes) {
    if bytes.len() > CACHE_MAX_ENTRY_BYTES {
        return;
    }
    let mut cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    cache.retain(|kept| !(kept.id == id && kept.hash == hash));
    cache.push_back(Kept {
        id: id.to_string(),
        hash: hash.to_string(),
        mime,
        bytes,
    });
    let mut total: usize = cache.iter().map(|kept| kept.bytes.len()).sum();
    while total > CACHE_MAX_BYTES {
        let Some(oldest) = cache.pop_front() else {
            break;
        };
        total -= oldest.bytes.len();
    }
}

pub(super) fn cached(id: &str, hash: &str) -> Option<(&'static str, Bytes)> {
    let mut cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    let at = cache
        .iter()
        .position(|kept| kept.id == id && kept.hash == hash)?;
    let kept = cache.remove(at)?;
    let answer = (kept.mime, kept.bytes.clone());
    cache.push_back(kept);
    Some(answer)
}

/// Picture `hash` of page `id`: kept from the page's last split, or split out of the stored page
/// again (after a restart, or once it left the cache). Only a picture the page itself holds.
pub(super) fn picture(
    gxserver_state_dir: &std::path::Path,
    id: &str,
    hash: &str,
) -> Option<(&'static str, Bytes)> {
    if let Some(kept) = cached(id, hash) {
        return Some(kept);
    }
    let page = read_page(gxserver_state_dir, id)?;
    split_page(page, id);
    cached(id, hash)
}

/// `GET /visual/<id>/asset/<hash>`: a picture of the page, answered before the auth gate like the
/// page itself (its unguessable id is the grant), only when that page holds it. The address names
/// the picture's content, so the browser keeps it for good.
pub(crate) async fn serve_asset(gxserver_state_dir: PathBuf, path: String) -> RoutedResponse {
    let Some((id, hash)) = page_and_hash(&path) else {
        return not_found();
    };
    let picture = serve_lane::run(move || picture(&gxserver_state_dir, &id, &hash))
        .await
        .flatten();
    let Some((mime, bytes)) = picture else {
        return not_found();
    };
    let mut response = Response::new(Body::from(bytes));
    for (name, value) in [
        (header::CONTENT_TYPE, mime),
        (
            header::CACHE_CONTROL,
            "private, max-age=31536000, immutable",
        ),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        // Opened on its own, the picture gets no origin and runs nothing.
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; sandbox",
        ),
        (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
        (header::REFERRER_POLICY, "no-referrer"),
    ] {
        response
            .headers_mut()
            .insert(name, HeaderValue::from_static(value));
    }
    RoutedResponse {
        endpoint_path: None,
        response,
    }
}

fn not_found() -> RoutedResponse {
    RoutedResponse {
        endpoint_path: None,
        response: StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef";

    fn png_base64(len: usize) -> String {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.resize(len, 7);
        BASE64_STANDARD.encode(bytes)
    }

    #[test]
    fn a_large_img_picture_becomes_its_route_with_cors() {
        let data = png_base64(20_000);
        let page = format!("<p><img alt=x src=\"data:image/png;base64,{data}\"></p>");
        let split = String::from_utf8(split_page(page.into_bytes(), ID)).unwrap();
        let hash = &hex::encode(Sha256::digest(data.as_bytes()))[..32];
        assert_eq!(
            split,
            format!(
                "<p><img crossorigin=\"anonymous\" alt=x src=\"/visual/{ID}/asset/{hash}\"></p>"
            )
        );
        let (mime, bytes) = cached(ID, hash).unwrap();
        assert_eq!(mime, "image/png");
        assert!(bytes.starts_with(b"\x89PNG"));
    }

    #[test]
    fn css_urls_split_and_scripts_small_pictures_and_svg_stay() {
        let data = png_base64(20_000);
        let small = png_base64(100);
        let page = format!(
            "<style>.a{{background:url('data:image/png;base64,{data}')}}</style>\
             <script>var s=\"data:image/png;base64,{data}\";</script>\
             <img src='data:image/png;base64,{small}'>\
             <img src=\"data:image/svg+xml;base64,{data}\">\
             <div data-x=\"data:image/png;base64,{data}\"></div>"
        );
        let split = String::from_utf8(split_page(page.into_bytes(), ID)).unwrap();
        assert_eq!(split.matches("/asset/").count(), 1);
        assert!(split.contains(&format!("url('/visual/{ID}/asset/")));
        assert_eq!(split.matches(&data).count(), 3);
    }

    #[test]
    fn a_page_without_pictures_is_untouched() {
        let page = b"<!doctype html><p>hi</p>".to_vec();
        assert_eq!(split_page(page.clone(), ID), page);
    }

    #[test]
    fn only_a_page_picture_route_matches() {
        assert!(is_asset_route(&format!("/visual/{ID}/asset/{ID}")));
        assert!(!is_asset_route(&format!("/visual/{ID}/asset/../x")));
        assert!(!is_asset_route(&format!("/visual/{ID}/image")));
    }
}
