//! `POST /visual/<id>/video-check`: the page's player (player.js) asks, when a video stops, whether
//! this gxserver answers and still has the file, and says what the browser reported. After a decode
//! error it also gets a copy the reader's decoder can play, when the recording needs one: pages
//! published before such copies were made at publishing (separate.rs) play too.
//!
//! CDXC:SessionChat 2026-12-24 WHY:
//! A browser gives a load that failed because the link between two computers dropped, or because one request was refused, the same media error (code 4) as a format it cannot play, so the player showed "Can't play here" for good on a video that had just played. Only an answer from here tells the two apart. The page may not read the video route itself (serve.rs `served_policy` names only `/visual/<id>/` for its requests), so the question has a route there.

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

use axum::{body::Body, http::StatusCode};
use serde_json::{json, Value};

use crate::server::{AppState, RoutedResponse};

use super::super::{answers::reply, serve::VISUAL_PAGE_ROUTE_PREFIX, store::page_exists};
use super::{convert::Converter, files, separate::normal_range_copy};

const SUFFIX: &str = "/video-check";
const BODY_MAX_BYTES: usize = 4 * 1024;
const MESSAGE_MAX_CHARS: usize = 200;
/// `MediaError.MEDIA_ERR_DECODE`.
const DECODE_ERROR: u64 = 3;
/// How long one answer waits for the copy; the page asks again while it is still being made.
const COPY_WAIT: Duration = Duration::from_secs(4);

pub(crate) fn is_video_check_route(path: &str) -> bool {
    page_of(path).is_some()
}

fn page_of(path: &str) -> Option<&str> {
    let id = path
        .strip_prefix(VISUAL_PAGE_ROUTE_PREFIX)?
        .strip_suffix(SUFFIX)?;
    (id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(id)
}

enum Copy {
    Ready(String),
    Making,
    None,
}

/// A copy that could not be made is not tried again for this long: every reader who waits asks
/// again, and would start the same failing conversion over and over.
const FAILED_FOR: Duration = Duration::from_secs(10 * 60);

/// What became of the copy of each recording asked for since the server started, by its link.
static MADE: LazyLock<Mutex<HashMap<String, (Instant, Option<String>)>>> =
    LazyLock::new(Mutex::default);

fn made(video: &str, reader: Reader) -> Option<Copy> {
    let made = MADE.lock().unwrap_or_else(PoisonError::into_inner);
    match made.get(video)? {
        (_, Some(link)) => files::resolve(link).map(|_| Copy::Ready(link.clone())),
        (at, None) => {
            // Only the user's own Play tries a failed one again, never a visitor's.
            let kept = matches!(reader, Reader::Visitor) || at.elapsed() < FAILED_FOR;
            kept.then_some(Copy::None)
        }
    }
}

/// The largest recording a visitor makes this computer convert. The conversion ends after five
/// minutes (ffmpeg.rs `RUN_LIMIT`), but the file is read as a whole before that.
const VISITOR_MAX_BYTES: u64 = 1024 * 1024 * 1024;

/// Who waits for a copy. Each has a line of its own, so the user never waits behind a visitor of
/// a shared page.
#[derive(Clone, Copy)]
enum Reader {
    Own,
    Visitor,
}

/// The link of the normal-range copy of the recording at `video`. One is made at a time for each
/// kind of reader, so a page asking again waits for the one under way instead of starting another.
async fn playable_copy(video: String, reader: Reader) -> Copy {
    static OWN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    static VISITORS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let line = match reader {
        Reader::Own => &OWN,
        Reader::Visitor => &VISITORS,
    };
    let making = async {
        let turn = line.lock().await;
        tokio::task::spawn_blocking(move || {
            // Held to the end of the conversion, also when the wait below gives up on it.
            let _turn = turn;
            if let Some(copy) = made(&video, reader) {
                return copy;
            }
            // Without the file or the converter nothing was tried, so nothing is remembered.
            let (Some(file), Some(converter)) = (files::resolve(&video), Converter::here()) else {
                return Copy::None;
            };
            let too_big =
                || std::fs::metadata(&file).map_or(true, |found| found.len() > VISITOR_MAX_BYTES);
            if matches!(reader, Reader::Visitor) && too_big() {
                return Copy::None;
            }
            let link =
                normal_range_copy(&converter, &file).and_then(|copy| files::stream_link(&copy));
            // The other line may have made it meanwhile: a failure here never replaces that copy.
            if link.is_none() {
                if let Some(copy @ Copy::Ready(_)) = made(&video, reader) {
                    return copy;
                }
            }
            MADE.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(video, (Instant::now(), link.clone()));
            link.map_or(Copy::None, Copy::Ready)
        })
        .await
        .unwrap_or(Copy::None)
    };
    tokio::time::timeout(COPY_WAIT, making)
        .await
        .unwrap_or(Copy::Making)
}

/// The same question from a visitor of a shared page (sharing/proxy.rs), about the recording at
/// `video`, one of the page's own: `None` when the file is gone. `address` is the share's name for
/// it, and [`shared_copy`] what plays at `<address>/copy`; the visitor never sees the copy's own
/// link. `failed_copy`: it is that copy the visitor can't play, so there is nothing better to offer
/// while it is still there. Visitors together make this computer convert each
/// recording once at most while the server runs.
pub(crate) async fn check_shared_video(
    video: &str,
    address: &str,
    failed_copy: bool,
) -> Option<Value> {
    let asked = video.to_string();
    tokio::task::spawn_blocking(move || files::resolve(&asked))
        .await
        .ok()??;
    let mut answer = json!({"ok": true});
    if failed_copy && shared_copy(video).await.is_some() {
        return Some(answer);
    }
    match playable_copy(video.to_string(), Reader::Visitor).await {
        Copy::Ready(_) => answer["video"] = json!(format!("{address}/copy")),
        Copy::Making => answer["preparing"] = json!(true),
        Copy::None => {}
    }
    Some(answer)
}

/// The link of the copy made for the recording at `video`, never making one.
pub(crate) async fn shared_copy(video: &str) -> Option<String> {
    let video = video.to_string();
    match tokio::task::spawn_blocking(move || made(&video, Reader::Visitor))
        .await
        .ok()??
    {
        Copy::Ready(link) => Some(link),
        _ => None,
    }
}

/// Answers `{"ok": true, "found": <the file is still there>}`, with `video` (the address of a copy
/// that plays) or `preparing` (it is being made) after a decode error, and logs the failure, so the next
/// report of a video that stopped can be explained.
pub(crate) async fn check_page_video(
    state: Arc<AppState>,
    path: String,
    body: Body,
) -> RoutedResponse {
    let id = page_of(&path).unwrap_or_default().to_string();
    let Ok(bytes) = axum::body::to_bytes(body, BODY_MAX_BYTES).await else {
        return reply(StatusCode::PAYLOAD_TOO_LARGE, json!({"ok": false}));
    };
    let Ok(asked) = serde_json::from_slice::<Value>(&bytes) else {
        return reply(StatusCode::BAD_REQUEST, json!({"ok": false}));
    };
    let video = asked["video"].as_str().unwrap_or_default().to_string();
    let root = state.paths.root_dir.clone();
    let page = id.clone();
    let asked_for = video.clone();
    let looked = tokio::task::spawn_blocking(move || {
        page_exists(&root, &page).then(|| files::resolve(&asked_for).is_some())
    })
    .await
    .ok()
    .flatten();
    let Some(found) = looked else {
        return reply(StatusCode::NOT_FOUND, json!({"ok": false}));
    };
    let copy = if found && asked["code"].as_u64() == Some(DECODE_ERROR) {
        playable_copy(video, Reader::Own).await
    } else {
        Copy::None
    };
    let message: String = asked["message"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(MESSAGE_MAX_CHARS)
        .collect();
    let _ = state.logger.log(crate::logging::GxserverLogInput {
        level: crate::logging::LogLevel::Warn,
        event: "visualPages.videoFailed".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(json!({
            "pageId": id,
            "found": found,
            // MediaError.code: 2 network, 3 decode, 4 source; 0 when the load only stood still.
            "code": asked["code"].as_u64(),
            "message": message,
            "seconds": asked["seconds"].as_f64(),
            "attempt": asked["attempt"].as_u64(),
            "copy": match &copy {
                Copy::Ready(_) => "ready",
                Copy::Making => "making",
                Copy::None => "none",
            },
        })),
    });
    let mut answer = json!({"ok": true, "found": found});
    match copy {
        Copy::Ready(link) => answer["video"] = json!(link),
        Copy::Making => answer["preparing"] = json!(true),
        Copy::None => {}
    }
    reply(StatusCode::OK, answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_page_has_the_check_route() {
        let id = "d57e5e5ba02426f66b36947949f2e399";
        assert_eq!(page_of(&format!("/visual/{id}/video-check")), Some(id));
        for path in [
            "/visual/video-check",
            "/visual/../video-check",
            "/visual/video/575201865cb0d2b3bb2e2f42cfc84cd1/video-check",
        ] {
            assert!(!is_video_check_route(path), "{path}");
        }
    }
}
