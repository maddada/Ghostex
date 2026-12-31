//! Seekable media for a Live page, and the pictures kept beside one (parts/media.rs). New grants end in /stream. Already published
//! links with a file name still work for earlier readers.
//!
//! CDXC:SessionChat 2026-12-12 WHY:
//! A page opens from gxserver's address, where a `file://` link is refused by the browser, and the file-link tokens (file_links/registry.rs) live in memory until gxserver restarts while a page lives 90 days. So `ghostex show` (or gxserver itself, when it prepares a page) records the file here on disk, named by a token made from the file's path, size and change time; the token in the page is the only grant, it reads that one file, and only while the file is unchanged. Records older than the pages that use them are deleted as new ones are written.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use std::{
    io::{Read, Seek, SeekFrom},
    sync::Arc,
};

use axum::{
    body::Body,
    http::{header, HeaderMap, HeaderValue, StatusCode},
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
    // Existing Apps still open the file by its extension.
    let route = stream_link(file)?;
    let name = file.file_name()?.to_string_lossy();
    Some(format!(
        "{}{}",
        route.strip_suffix("stream")?,
        percent_encoding::utf8_percent_encode(&name, PATH_SEGMENT)
    ))
}

pub(super) fn stream_link(file: &Path) -> Option<String> {
    let file = fs::canonicalize(file).ok()?;
    let token = token(&file)?;
    let dir = records_dir();
    fs::create_dir_all(&dir).ok()?;
    let record = dir.join(&token);
    if !record.is_file() {
        prune(&dir);
        fs::write(&record, file.to_string_lossy().as_bytes()).ok()?;
    }
    // Refresh the record, never the clip mtime (part of its identity).
    fs::File::options()
        .append(true)
        .open(&record)
        .ok()?
        .set_modified(SystemTime::now())
        .ok()?;
    Some(format!(
        "{VISUAL_PAGE_ROUTE_PREFIX}{ROUTE_SEGMENT}{token}/stream"
    ))
}

pub(in crate::visual_pages) fn records_dir() -> PathBuf {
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
        if entry.file_name().len() != TOKEN_LEN {
            continue;
        }
        let old = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age > RECORD_MAX_AGE);
        if old {
            if let Ok(path) = fs::read_to_string(entry.path()) {
                let path = PathBuf::from(path);
                if path.parent() == Some(dir.join("clips").as_path())
                    && token(&path).as_deref() == entry.file_name().to_str()
                {
                    let _ = fs::remove_file(path);
                }
            }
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

/// One range, including open-ended and suffix requests. Stream it instead of allocating
/// an attacker-selected length, and recheck the share on each chunk (even for a full GET).
fn range(value: &str, total: u64) -> Option<(u64, u64)> {
    let (start, end) = value.strip_prefix("bytes=")?.split_once('-')?;
    let last = total.checked_sub(1)?;
    let (start, end) = if start.is_empty() {
        let n = end.parse::<u64>().ok()?.min(total);
        (total - n, last)
    } else {
        (
            start.parse().ok()?,
            if end.is_empty() {
                last
            } else {
                end.parse::<u64>().ok()?.min(last)
            },
        )
    };
    (start <= end).then_some((start, end))
}

pub(crate) fn resolve(path: &str) -> Option<PathBuf> {
    let key = route_token(path)?;
    let file = PathBuf::from(fs::read_to_string(records_dir().join(key)).ok()?);
    (token(&file).as_deref() == Some(key)).then_some(file)
}

pub(crate) async fn serve_video(
    path: String,
    headers: HeaderMap,
    head: bool,
    active: Arc<dyn Fn() -> bool + Send + Sync>,
    download: Option<String>,
) -> RoutedResponse {
    let opened = tokio::task::spawn_blocking(move || {
        let file = resolve(&path)?;
        let handle = fs::File::open(&file).ok()?;
        let length = handle.metadata().ok()?.len();
        Some((handle, length, file))
    })
    .await
    .ok()
    .flatten();
    let Some((handle, total, file)) = opened else {
        return status(StatusCode::NOT_FOUND);
    };
    let mut start = 0;
    let mut length = total;
    let mut answer = status(StatusCode::OK);
    if let Some(value) = headers.get(header::RANGE) {
        let Some((first, last)) = value.to_str().ok().and_then(|v| range(v, total)) else {
            let mut error = status(StatusCode::RANGE_NOT_SATISFIABLE);
            error.response.headers_mut().insert(
                header::CONTENT_RANGE,
                format!("bytes */{total}").parse().unwrap(),
            );
            return error;
        };
        start = first;
        length = last - first + 1;
        *answer.response.status_mut() = StatusCode::PARTIAL_CONTENT;
        answer.response.headers_mut().insert(
            header::CONTENT_RANGE,
            format!("bytes {first}-{last}/{total}").parse().unwrap(),
        );
    }
    if !active() {
        return status(StatusCode::GONE);
    }
    if !head {
        let stream = futures_util::stream::try_unfold(
            (handle, length, Some(start), active),
            |(mut f, left, offset, active)| async move {
                if left == 0 {
                    return Ok::<_, std::io::Error>(None);
                }
                if !active() {
                    return Err(std::io::ErrorKind::PermissionDenied.into());
                }
                let (f, bytes) = tokio::task::spawn_blocking(move || {
                    if let Some(at) = offset {
                        f.seek(SeekFrom::Start(at))?;
                    }
                    let mut bytes = vec![0; left.min(STREAM_CHUNK_BYTES as u64) as usize];
                    f.read_exact(&mut bytes)?;
                    Ok::<_, std::io::Error>((f, bytes))
                })
                .await??;
                if !active() {
                    return Err(std::io::ErrorKind::PermissionDenied.into());
                }
                let remaining = left - bytes.len() as u64;
                Ok(Some((Bytes::from(bytes), (f, remaining, None, active))))
            },
        );
        *answer.response.body_mut() = Body::from_stream(stream);
    }
    let headers = answer.response.headers_mut();
    let content_type = match file
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("mp4" | "m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("ogv") => "video/ogg",
        Some("webm") => "video/webm",
        Some("mkv") => "video/x-matroska",
        Some("m4a") => "audio/mp4",
        Some("png") => "image/png",
        Some("jpg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("avif") => "image/avif",
        _ => "application/octet-stream",
    };
    for (name, value) in [
        (header::CONTENT_TYPE, content_type.to_string()),
        (header::CONTENT_LENGTH, length.to_string()),
        (header::ACCEPT_RANGES, "bytes".to_string()),
        // A picture's address changes with the picture, and a gallery shows the same ones again and again.
        (
            header::CACHE_CONTROL,
            if content_type.starts_with("image/") {
                "private, max-age=86400".to_string()
            } else {
                "no-store".to_string()
            },
        ),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        (header::REFERRER_POLICY, "no-referrer".to_string()),
    ] {
        if let Ok(value) = HeaderValue::from_str(&value) {
            headers.insert(name, value);
        }
    }
    // The page's sandbox gives it no origin of its own; without this the picture viewer can show a
    // picture but not copy it. The address is the grant either way.
    if content_type.starts_with("image/") {
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_ORIGIN,
            HeaderValue::from_static("*"),
        );
    }
    if let Some(name) = download {
        super::super::saves::as_download(&mut answer.response, &name);
    }
    answer
}

fn status(code: StatusCode) -> RoutedResponse {
    RoutedResponse {
        endpoint_path: None,
        response: code.into_response(),
    }
}
