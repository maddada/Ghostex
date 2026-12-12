//! A video file on this computer that a Live page links rather than embeds (too long or too large
//! to carry inside the page): `GET /visual/video/<token>/<file name>` answers the file, so the
//! page's thumbnail can open it in the reader's video player.
//!
//! CDXC:SessionChat 2026-12-12 WHY:
//! A page opens from gxserver's address, where a `file://` link is refused by the browser, and the file-link tokens (file_links/registry.rs) live in memory until gxserver restarts while a page lives 90 days. So `ghostex show` (or gxserver itself, when it prepares a page) records the file here on disk, named by a token made from the file's path, size and change time; the token in the page is the only grant, it reads that one file, and only while the file is unchanged. Records older than the pages that use them are deleted as new ones are written.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use std::io::Read;

use axum::{
    body::Body,
    http::{header, HeaderMap, HeaderValue, Response, StatusCode},
    response::IntoResponse,
};
use bytes::Bytes;
use sha2::{Digest, Sha256};

use crate::server::RoutedResponse;

use super::super::serve::VISUAL_PAGE_ROUTE_PREFIX;

const RECORDS_DIR: &str = "visual-page-videos";
/// `/visual/video/`.
const ROUTE_SEGMENT: &str = "video/";
const TOKEN_LEN: usize = 32;
const STREAM_CHUNK_BYTES: usize = 256 * 1024;
/// A record outlives the 90 days a page is kept (store.rs `PAGE_MAX_AGE`) by a little.
const RECORD_MAX_AGE: Duration = Duration::from_secs(100 * 24 * 60 * 60);

const PATH_SEGMENT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.');

/// Records `file` and returns the page-relative address that answers it, or `None` when it can't
/// be recorded.
pub(super) fn link(file: &Path) -> Option<String> {
    let file = fs::canonicalize(file).ok()?;
    let token = token(&file)?;
    let dir = records_dir();
    fs::create_dir_all(&dir).ok()?;
    let record = dir.join(&token);
    if !record.is_file() {
        prune(&dir);
        fs::write(&record, file.to_string_lossy().as_bytes()).ok()?;
    }
    let name = file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "video.mp4".to_string());
    Some(format!(
        "{VISUAL_PAGE_ROUTE_PREFIX}{ROUTE_SEGMENT}{token}/{}",
        percent_encoding::utf8_percent_encode(&name, PATH_SEGMENT)
    ))
}

fn records_dir() -> PathBuf {
    ghostex_paths::GhostexPaths::resolve()
        .gxserver_state_dir()
        .join(RECORDS_DIR)
}

/// From the file's path, size and change time, so a changed file is not served by an old link.
fn token(file: &Path) -> Option<String> {
    let metadata = fs::metadata(file).ok()?;
    let modified = metadata
        .modified()
        .ok()?
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    let mut hasher = Sha256::new();
    hasher.update(file.to_string_lossy().as_bytes());
    hasher.update(metadata.len().to_le_bytes());
    hasher.update(modified.to_le_bytes());
    Some(hex::encode(hasher.finalize())[..TOKEN_LEN].to_string())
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
            .is_some_and(|age| age > RECORD_MAX_AGE);
        if old {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn route_token(path: &str) -> Option<&str> {
    let rest = path
        .strip_prefix(VISUAL_PAGE_ROUTE_PREFIX)?
        .strip_prefix(ROUTE_SEGMENT)?;
    let (token, name) = rest.split_once('/')?;
    let ok = token.len() == TOKEN_LEN
        && token
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && !name.is_empty()
        && !name.contains('/');
    ok.then_some(token)
}

/// Whether `GET <path>` is a page's video file route.
pub(crate) fn is_video_route(path: &str) -> bool {
    route_token(path).is_some()
}

/// `GET /visual/video/<token>/<name>`: the recorded file, while it is unchanged. A ranged request
/// (a player seeking) is answered by the file links' reader; a whole-file request (the desktop
/// fetching it for the video player) is streamed, since the file can be hundreds of megabytes.
pub(crate) async fn serve_video(path: String, headers: HeaderMap) -> RoutedResponse {
    let resolved = tokio::task::spawn_blocking(move || {
        let token = route_token(&path)?;
        let recorded = fs::read_to_string(records_dir().join(token)).ok()?;
        let file = PathBuf::from(recorded.trim());
        (self::token(&file).as_deref() == Some(token)).then_some(file)
    })
    .await
    .ok()
    .flatten();
    let Some(file) = resolved else {
        return status(StatusCode::NOT_FOUND);
    };
    if headers.contains_key(header::RANGE) {
        return tokio::task::spawn_blocking(move || {
            crate::file_links::read_file_answer(&file, &headers)
        })
        .await
        .unwrap_or_else(|_| status(StatusCode::INTERNAL_SERVER_ERROR));
    }
    stream(file).await
}

async fn stream(file: PathBuf) -> RoutedResponse {
    let opened = tokio::task::spawn_blocking(move || {
        let handle = fs::File::open(&file).ok()?;
        let length = handle.metadata().ok()?.len();
        Some((handle, length, file))
    })
    .await
    .ok()
    .flatten();
    let Some((handle, length, file)) = opened else {
        return status(StatusCode::NOT_FOUND);
    };
    let body = Body::from_stream(futures_util::stream::unfold(
        Some(handle),
        |handle| async move {
            let mut handle = handle?;
            let read = tokio::task::spawn_blocking(move || {
                let mut chunk = vec![0u8; STREAM_CHUNK_BYTES];
                let read = handle.read(&mut chunk);
                (handle, chunk, read)
            })
            .await
            .ok()?;
            match read {
                (handle, mut chunk, Ok(count)) if count > 0 => {
                    chunk.truncate(count);
                    Some((Ok::<_, std::io::Error>(Bytes::from(chunk)), Some(handle)))
                }
                (_, _, Ok(_)) => None,
                (_, _, Err(error)) => Some((Err(error), None)),
            }
        },
    ));
    let mut response = Response::new(body);
    let headers = response.headers_mut();
    let content_type = match file
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("mp4" | "m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        Some("mkv") => "video/x-matroska",
        Some("m4a") => "audio/mp4",
        _ => "application/octet-stream",
    };
    for (name, value) in [
        (header::CONTENT_TYPE, content_type.to_string()),
        (header::CONTENT_LENGTH, length.to_string()),
        (header::ACCEPT_RANGES, "bytes".to_string()),
        (header::CACHE_CONTROL, "no-store".to_string()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        (header::REFERRER_POLICY, "no-referrer".to_string()),
    ] {
        if let Ok(value) = HeaderValue::from_str(&value) {
            headers.insert(name, value);
        }
    }
    RoutedResponse {
        endpoint_path: None,
        response,
    }
}

fn status(code: StatusCode) -> RoutedResponse {
    RoutedResponse {
        endpoint_path: None,
        response: code.into_response(),
    }
}
