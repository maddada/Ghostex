//! Frozen Live page rendering for public sharing through an isolated ephemeral share-proxy
//! (`server/src/sharing/proxy.rs`).
//!
//! CDXC:Sharing 2026-11-24 DECISION:
//! Shared Live pages are served live from this machine over the share-proxy with `window.__gxShared`
//! set so outside visitors enter their name once and submit answers strictly to the share-proxy's
//! narrow `/__gx_share/answers` endpoint. The user's own drafts and answers are never leaked into
//! the shared HTML, and `connect-src 'self' https:` prevents the page from reaching gxserver.

use std::path::Path;

use serde_json::{json, Value};

use crate::paths::get_gxserver_paths;

use super::{
    cover::{cover, with_cover, Reader, COPY_WAITS},
    parts::media::scaled,
    questions::page_questions,
    serve::{in_head, with_page_state, with_todays_parts},
    store::{read_page, read_record},
    videos::inside::{films_inside, local_film, replace_pictures, MAX_FILM_BYTES},
};

/// Content policy for a publicly shared Live page served from its isolated ephemeral share-proxy:
/// allows same-origin fetch ONLY to the share-proxy itself (`/__gx_share/answers`), plus external
/// `https:` assets the page itself loads; never allows frames, arbitrary forms, or loopback gxserver.
pub(crate) const SHARED_PAGE_CONTENT_SECURITY_POLICY: &str =
    "default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval' https:; style-src 'unsafe-inline' https:; img-src 'self' data: blob: https:; font-src data: https:; connect-src 'self' https:; media-src 'self' data: blob: https:; frame-src 'none'; form-action 'self'; base-uri 'none'";

/// Goes before that policy in the response header (a page's own policy tag can't carry a sandbox).
/// It lets the page do all it could before but download: its visitors save a file through
/// `/__gx_share/save` (saves.rs). `allow-same-origin` keeps the visitor's typed answers and
/// passcode, which belong to the share's own address. Not `allow-popups-to-escape-sandbox`: in
/// Firefox a page could then save any number of files from an empty popup after one click. A link to
/// a file on the web, which a sandboxed popup can't show or save, goes through that page too.
pub(crate) const SHARED_PAGE_SANDBOX: &str =
    "sandbox allow-scripts allow-forms allow-modals allow-popups allow-same-origin";

/// A frozen, share-ready snapshot of a single Live page.
pub(crate) struct SharedPage {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) html: String,
    pub(crate) answerable: bool,
    pub(crate) videos: std::collections::HashMap<String, String>,
}

/// Builds the frozen HTML for sharing Live page `id`. Starts blank (never exposing the owner's
/// private drafts or answers) and embeds `window.__gxShared` so `PAGE_API` switches into shared
/// visitor answering mode.
pub(crate) fn shared_page(gxserver_state_dir: &Path, id: &str) -> Option<SharedPage> {
    let record = read_record(gxserver_state_dir, id)?;
    let page = with_todays_parts(read_page(gxserver_state_dir, id)?);
    let (page, videos) = shared_videos(page)?;
    let title = record
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("Live page")
        .to_string();
    let has_questions =
        page_questions(gxserver_state_dir, id).is_some_and(|(_, questions)| !questions.is_empty());
    let has_session = record
        .get("sessionRef")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    let answerable = has_questions && has_session;
    let html = with_page_state(
        page,
        Some(json!({})),
        false,
        SHARED_PAGE_CONTENT_SECURITY_POLICY,
    );
    let html = super::saves::without_media_names(String::from_utf8(html).unwrap_or_default());
    let html = in_head(html, &shared_marker(id, &title, answerable));
    let html = with_cover(
        html,
        cover(&get_gxserver_paths(None), COPY_WAITS),
        Reader::Copy,
    );
    Some(SharedPage {
        id: id.to_string(),
        title,
        html,
        answerable,
        videos,
    })
}

/// The scripts a page needs inside the page that opens it on GitHub Pages.
const ONLINE_PAGE_SCRIPT: &str = include_str!("online_page.js");

/// A page as one file for the copy online (sharing/online): its videos inside, the reader's own
/// state left out as in [`shared_page`].
pub(crate) struct OnlinePage {
    pub(crate) html: String,
    pub(crate) films_left_out: usize,
    /// The pictures kept beside the page, which go online as files of their own.
    pub(crate) pictures: Vec<Vec<u8>>,
}

/// CDXC:LivePages 2026-12-30 WHY:
/// A page opens as soon as it is there, with a small preview of each picture; online_page.js asks for the picture itself when the reader comes near it. In the one file they would all have to arrive first, and it may weigh 48 MB at most (sharing/online).
pub(crate) fn online_page(gxserver_state_dir: &Path, page: &SharedPage) -> Option<OnlinePage> {
    let stored = with_todays_parts(read_page(gxserver_state_dir, &page.id)?);
    let stored = String::from_utf8(stored).ok()?;
    let (html, films_left_out) = films_inside(stored, MAX_FILM_BYTES, &local_film);
    let mut pictures: Vec<Vec<u8>> = Vec::new();
    let mut known = std::collections::HashMap::new();
    let html = replace_pictures(&html, |address, waits| {
        let (number, preview) = match known.get(address) {
            Some(known) => Clone::clone(known),
            None => {
                let bytes = local_film(address, MAX_FILM_BYTES).ok()?;
                let preview = scaled(&bytes, 240).unwrap_or_else(|| "data:,".to_string());
                pictures.push(bytes);
                let one = (pictures.len() - 1, preview);
                known.insert(address.to_string(), one.clone());
                one
            }
        };
        // A gallery's picture has its preview already, and is asked for by the gallery.
        let shown = if waits { String::new() } else { preview };
        Some((shown, format!(" data-gx-online=\"{number}\"")))
    });
    let marker = shared_marker(&page.id, &page.title, page.answerable);
    let html = with_page_state(
        html.into_bytes(),
        Some(json!({})),
        false,
        SHARED_PAGE_CONTENT_SECURITY_POLICY,
    );
    let html = in_head(
        super::saves::without_media_names(String::from_utf8(html).ok()?),
        &format!("<script>{ONLINE_PAGE_SCRIPT}</script>{marker}"),
    );
    Some(OnlinePage {
        html: with_cover(
            html,
            cover(&get_gxserver_paths(None), COPY_WAITS),
            Reader::Copy,
        ),
        films_left_out,
        pictures,
    })
}

/// What turns a page's own scripts to answering for a visitor.
fn shared_marker(id: &str, title: &str, answerable: bool) -> String {
    let marker = json!({
        "page": id,
        "title": title,
        "answerable": answerable,
    })
    .to_string()
    .replace('<', "\\u003c");
    format!("<script>window.__gxShared={marker};</script>")
}

/// Freeze the media allowlist with the page, before adding bootstrap scripts. Give the
/// recipient share-local addresses only. The original bearer grant must never escape.
/// Older published posters have the address in href instead of a video src.
fn shared_videos(page: Vec<u8>) -> Option<(Vec<u8>, std::collections::HashMap<String, String>)> {
    use super::videos::files;
    let mut videos = std::collections::HashMap::new();
    let mut html = String::from_utf8(page).ok()?;
    for link in page_media_links(&html) {
        let address = format!("/__gx_share/video/{}", uuid::Uuid::new_v4().simple());
        html = html.replace(&link, &address);
        // Don't expose a stale owner URL or make the rest of an old page unshareable.
        if files::resolve(&link).is_some() {
            videos.insert(address, link);
        }
    }
    Some((html.into_bytes(), videos))
}

/// The page with `prefix` before the address of each of its recordings.
pub(super) fn with_video_prefix(page: Vec<u8>, prefix: &str) -> Vec<u8> {
    match String::from_utf8(page) {
        Ok(mut html) => {
            for link in page_media_links(&html) {
                html = html.replace(&link, &format!("{prefix}{link}"));
            }
            html.into_bytes()
        }
        Err(error) => error.into_bytes(),
    }
}

/// Everything kept beside a page: its recordings and its pictures (parts/media.rs).
pub(super) fn page_media_links(html: &str) -> Vec<String> {
    let mut links = page_video_links(html);
    links.extend(page_picture_links(html));
    links.sort_unstable();
    links.dedup();
    links
}

/// Where an `<img>` names a picture kept beside the page: at once, or once the reader is near it
/// (parts/look/gallery.js).
pub(super) const PICTURE_ATTRIBUTES: [&str; 2] = ["src", "data-gx-full"];

/// The pictures kept beside a page, in the order they stand in it.
pub(super) fn page_picture_links(html: &str) -> Vec<String> {
    let mut links: Vec<String> = Vec::new();
    for token in super::markup::tokens(html) {
        let super::markup::Token::Start(tag) = token else {
            continue;
        };
        if tag.name != "img" {
            continue;
        }
        let Some(tag) = super::prepare::parse_start_tag(html, tag.start) else {
            continue;
        };
        for link in PICTURE_ATTRIBUTES
            .iter()
            .filter_map(|name| tag.attribute(name))
        {
            if super::videos::files::is_video_route(link)
                && !links.iter().any(|known| known == link)
            {
                links.push(link.to_string());
            }
        }
    }
    links
}

/// Every address of a recording kept beside the page (videos/files.rs) that `html` plays or links.
pub(super) fn page_video_links(html: &str) -> Vec<String> {
    use super::{
        prepare::parse_start_tag,
        videos::{files, scan::media_elements},
    };
    let mut links = Vec::new();
    for element in media_elements(html).into_iter().filter(|m| m.is_video) {
        links.extend(element.sources.iter().map(|s| s.src.clone()));
        for copy in ["data-gx-webm", "data-gx-h264"] {
            if let Some(link) = element.attribute(copy) {
                links.push(link.to_string())
            }
        }
    }
    for token in super::markup::tokens(html) {
        let super::markup::Token::Start(anchor) = token else {
            continue;
        };
        if anchor.name != "a" {
            continue;
        }
        let at = anchor.start;
        if let Some(tag) = parse_start_tag(html, at) {
            if tag.attribute("data-gx-video-tile").is_some() {
                if let Some(href) = tag.attribute("href") {
                    links.push(href.to_owned())
                }
            }
        }
    }
    links.sort_unstable();
    links.dedup();
    links.retain(|link| files::is_video_route(link));
    links
}
