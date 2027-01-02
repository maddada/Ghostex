//! A browser holds the same random page id as on a direct visit. Only gxserver holds
//! the computer grant. Both ends check the exact route before any forwarding or dispatch.
use super::{assets, serve, store, VISUAL_PAGE_ROUTE_PREFIX};
use crate::session_chat_files::SESSION_CHAT_IMAGE_MAX_BYTES;
use crate::{
    connected_computers as computers,
    server::{AppState, RoutedResponse},
};
use axum::{
    body::{to_bytes, Body},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri},
    response::IntoResponse,
};
use std::time::Duration;

pub(crate) fn peer_page<'a>(
    state: &AppState,
    method: &Method,
    path: &'a str,
    headers: &axum::http::HeaderMap,
) -> Option<(&'a str, u16)> {
    // A grant must still be live on the publishing computer even when the
    // request arrived on its main listener rather than the reverse tunnel.
    let (sid, visual) = split(path)?;
    if sid != state.metadata.server_id.as_str()
        || !matches!(
            crate::auth::bearer_token(headers).and_then(computers::authorize_peer_token),
            Some(computers::PeerAuthorization::Allowed { .. })
        )
    {
        return None;
    }
    let id = allowed(method, visual)?;
    // A recording's address is its own grant (videos/files.rs); it names no page.
    if !super::is_video_route(visual) && !super::page_is_stored(&state.paths.root_dir, id) {
        return None;
    }
    let port = headers.get(PORT)?.to_str().ok()?.parse::<u16>().ok()?;
    (port != 0).then_some((visual, port))
}

pub(crate) const PREFIX: &str = "/linked/";
pub(crate) const PEER: &str = "/peer-page/";
pub(crate) const PORT: &str = "x-ghostex-page-port";

pub(crate) fn split(path: &str) -> Option<(&str, &str)> {
    let (server, rest) = path.split_at_checked(path.find('/')?)?;
    (computers::is_server_id(server) && rest.starts_with(VISUAL_PAGE_ROUTE_PREFIX))
        .then_some((server, rest))
}

pub(crate) fn allowed<'a>(method: &Method, path: &'a str) -> Option<&'a str> {
    if *method == Method::GET && super::is_video_route(path) {
        return Some(path);
    }
    let tail = path.strip_prefix(VISUAL_PAGE_ROUTE_PREFIX)?;
    let (id, suffix) = tail.split_at_checked(32)?;
    if !store::is_page_id(id) {
        return None;
    }
    let valid = match *method {
        Method::GET => {
            matches!(suffix, "" | "/draft" | "/scroll" | "/image" | "/people")
                || assets::is_asset_route(path)
        }
        Method::POST => matches!(
            suffix,
            "/draft"
                | "/scroll"
                | "/image"
                | "/answers"
                | "/card"
                | "/hold"
                | "/notice"
                | "/people"
                | "/request-changes"
                | "/video-check"
        ),
        _ => false,
    };
    valid.then_some(id)
}

fn refuse(status: StatusCode) -> RoutedResponse {
    RoutedResponse {
        endpoint_path: None,
        response: status.into_response(),
    }
}

// CDXC:RemoteMachines 2026-12-21 WHY: A linked chat has no SSH port. Keep its browser
// on this gxserver and check the live registration for every request, including retries.
// Never pass browser headers, redirects or a browser-supplied destination through the link.
pub(crate) async fn relay(
    state: &AppState,
    method: Method,
    uri: &Uri,
    headers: &HeaderMap,
    body: Body,
) -> RoutedResponse {
    if crate::server::request_client_address().is_some_and(|addr| !addr.ip().is_loopback()) {
        return refuse(StatusCode::FORBIDDEN);
    }
    let Some((sid, path)) = uri.path().strip_prefix(PREFIX).and_then(split) else {
        return refuse(StatusCode::NOT_FOUND);
    };
    // A download is kept and named here; only its recording comes from the other computer.
    if super::saves::is_save_route(path) {
        if computers::find(sid).is_none() {
            return refuse(StatusCode::BAD_GATEWAY);
        }
        return super::saves::handle(method, uri.path(), uri.query(), headers, body).await;
    }
    let Some(id) = allowed(&method, path) else {
        return refuse(StatusCode::NOT_FOUND);
    };
    let in_app = super::saves::opened_in_app(headers);
    let limit = if method == Method::GET {
        0
    } else if path.ends_with("/image") {
        SESSION_CHAT_IMAGE_MAX_BYTES
    } else {
        super::answers::ANSWERS_BODY_MAX_BYTES
    };
    let Ok(bytes) = to_bytes(body, limit).await else {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE);
    };
    let Some(computer) = computers::find(sid) else {
        return refuse(StatusCode::BAD_GATEWAY);
    };
    if !computer.agent_access || computer.waiting_message().is_some() {
        return refuse(StatusCode::FORBIDDEN);
    }
    let port = state.config.listeners.local.port;
    if super::is_video_route(path) {
        let url = format!("{}{PEER}{sid}{path}", computer.base_url);
        if let Some(name) = super::saves::download_name(uri.query()) {
            return download_video(computer, url, port, name).await;
        }
        let range = headers.get(header::RANGE).cloned();
        return tokio::task::spawn_blocking(move || relay_video(&computer, &url, range, port))
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| refuse(StatusCode::BAD_GATEWAY));
    }
    let query = uri.query().unwrap_or_default();
    let mut url = format!("{}{PEER}{sid}{path}", computer.base_url);
    if !query.is_empty() {
        url.push('?');
        url.push_str(query);
    }
    let page = path.len() == VISUAL_PAGE_ROUTE_PREFIX.len() + id.len();
    let wants_gzip = crate::server::link_compression::request_allows_compression(&method, headers);
    let page_script = query.split('&').any(|q| q == serve::PAGE_SCRIPT_QUERY);
    let policy = if page {
        let host = format!("127.0.0.1:{port}{PREFIX}{sid}");
        let assets = query
            .split('&')
            .any(|q| matches!(q, assets::ASSETS_QUERY | serve::PAGE_SCRIPT_QUERY));
        Some(serve::served_policy(id, Some(&host), assets))
    } else {
        None
    };

    let result = tokio::task::spawn_blocking(move || -> Option<RoutedResponse> {
        computer.check_listener(&url).ok()?;
        let agent = crate::http_agent::answering_agent();
        let auth = format!("Bearer {}", computer.token());
        let mut answer = if method == Method::GET {
            let mut asked = agent
                .get(&url)
                .header("authorization", auth)
                .header(PORT, port.to_string());
            if in_app {
                asked = asked.header(super::saves::APP_PAGE_HEADER, "1");
            }
            asked
                .config()
                .max_redirects(0)
                .timeout_global(Some(Duration::from_secs(30)))
                .build()
                .call()
        } else {
            agent
                .post(&url)
                .header("authorization", auth)
                .header(PORT, port.to_string())
                .config()
                .max_redirects(0)
                .timeout_global(Some(Duration::from_secs(60)))
                .build()
                .send(bytes.as_ref())
        }
        .ok()?;
        let status = answer.status();
        if status.is_redirection() {
            return None;
        }
        // The peer cannot set cookies or relax the sandbox on the local gxserver origin.
        // A page that is gone says so in a page too (gone.rs).
        let shows_page = status.is_success() || status == StatusCode::NOT_FOUND;
        let mime = if policy.is_some() && shows_page {
            "text/html; charset=utf-8"
        } else {
            match crate::http_agent::header(&answer, "content-type")
                .unwrap_or("")
                .split(';')
                .next()?
            {
                image @ ("image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/avif"
                | "image/bmp") => image,
                _ => "application/json",
            }
        };
        let csp = policy
            .as_deref()
            .map(|p| format!("{}; {p}", super::saves::sandbox(in_app)))
            .unwrap_or_else(|| "sandbox; default-src 'none'".into());
        let mut builder = axum::http::Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, mime)
            .header(header::CONTENT_SECURITY_POLICY, csp)
            .header(header::CACHE_CONTROL, "no-store")
            .header(header::REFERRER_POLICY, "no-referrer")
            .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
        if !page {
            builder = builder.header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*");
        }
        let data = answer
            .body_mut()
            .with_config()
            .limit(SESSION_CHAT_IMAGE_MAX_BYTES as u64)
            .read_to_vec()
            .ok()?;
        let data = if page && status.is_success() {
            match policy.as_deref() {
                Some(p) => serve::upgrade_relayed_page(data, p, page_script),
                None => data,
            }
        } else {
            data
        };
        let body = if page && shows_page {
            builder = builder.header(header::VARY, "Accept-Encoding");
            if wants_gzip {
                if let Some(gzipped) = crate::server::link_compression::encode_gzip(&data) {
                    builder = builder
                        .header(header::CONTENT_ENCODING, "gzip")
                        .header(header::CONTENT_LENGTH, gzipped.len());
                    Body::from(gzipped)
                } else {
                    builder = builder.header(header::CONTENT_LENGTH, data.len());
                    Body::from(data)
                }
            } else {
                builder = builder.header(header::CONTENT_LENGTH, data.len());
                Body::from(data)
            }
        } else {
            Body::from(data)
        };
        Some(RoutedResponse {
            endpoint_path: None,
            response: builder.body(body).ok()?,
        })
    })
    .await;
    result
        .ok()
        .flatten()
        .unwrap_or_else(|| refuse(StatusCode::BAD_GATEWAY))
}

/// The most of a recording one answer carries; the player asks for the rest from where it ends.
const VIDEO_RANGE_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// One part of a recording a linked page plays. Players ask for `bytes=<start>-` and take a shorter
/// answer, so a part is held in memory instead of the whole file.
fn relay_video(
    computer: &computers::ConnectedComputer,
    url: &str,
    range: Option<HeaderValue>,
    port: u16,
) -> Option<RoutedResponse> {
    let Some(range) = range else {
        return relay_picture(computer, url, port);
    };
    let Some((start, end)) = range.to_str().ok().and_then(video_range) else {
        return Some(refuse(StatusCode::RANGE_NOT_SATISFIABLE));
    };
    computer.check_listener(url).ok()?;
    let mut answer = crate::http_agent::answering_agent()
        .get(url)
        .header("authorization", format!("Bearer {}", computer.token()))
        .header(PORT, port.to_string())
        .header(header::RANGE.as_str(), format!("bytes={start}-{end}"))
        .config()
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .call()
        .ok()?;
    if answer.status() != StatusCode::PARTIAL_CONTENT {
        return Some(refuse(match answer.status() {
            StatusCode::RANGE_NOT_SATISFIABLE => StatusCode::RANGE_NOT_SATISFIABLE,
            _ => StatusCode::NOT_FOUND,
        }));
    }
    let content_range = crate::http_agent::header(&answer, "content-range")?.to_string();
    let mime = match crate::http_agent::header(&answer, "content-type").unwrap_or("") {
        kind @ ("video/mp4" | "video/webm" | "video/quicktime" | "video/ogg"
        | "video/x-matroska" | "audio/mp4") => kind.to_string(),
        _ => "application/octet-stream".to_string(),
    };
    let data = answer
        .body_mut()
        .with_config()
        .limit(VIDEO_RANGE_MAX_BYTES)
        .read_to_vec()
        .ok()?;
    let response = axum::http::Response::builder()
        .status(StatusCode::PARTIAL_CONTENT)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CONTENT_RANGE, content_range)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::REFERRER_POLICY, "no-referrer")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .body(Body::from(data))
        .ok()?;
    Some(RoutedResponse {
        endpoint_path: None,
        response,
    })
}

/// A picture kept beside a page (parts/media.rs): a browser asks for it whole, while it plays a
/// recording in pieces. So whatever is no picture is refused here.
fn relay_picture(
    computer: &computers::ConnectedComputer,
    url: &str,
    port: u16,
) -> Option<RoutedResponse> {
    computer.check_listener(url).ok()?;
    let mut answer = crate::http_agent::answering_agent()
        .get(url)
        .header("authorization", format!("Bearer {}", computer.token()))
        .header(PORT, port.to_string())
        .config()
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .call()
        .ok()?;
    if answer.status() != StatusCode::OK {
        return Some(refuse(StatusCode::NOT_FOUND));
    }
    let Some(mime) = picture_type(crate::http_agent::header(&answer, "content-type")) else {
        return Some(refuse(StatusCode::RANGE_NOT_SATISFIABLE));
    };
    let data = answer
        .body_mut()
        .with_config()
        .limit(super::prepare::IMAGE_MAX_BYTES)
        .read_to_vec()
        .ok()?;
    let response = axum::http::Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "private, max-age=86400")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::REFERRER_POLICY, "no-referrer")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .body(Body::from(data))
        .ok()?;
    Some(RoutedResponse {
        endpoint_path: None,
        response,
    })
}

/// The kinds of picture kept beside a page (videos/separate.rs `picture_kind`).
fn picture_type(sent: Option<&str>) -> Option<&'static str> {
    [
        "image/png",
        "image/jpeg",
        "image/webp",
        "image/gif",
        "image/avif",
    ]
    .into_iter()
    .find(|kind| sent == Some(*kind))
}

/// The whole recording as a file to save, asked for one part at a time like a player would.
async fn download_video(
    computer: computers::ConnectedComputer,
    url: String,
    port: u16,
    name: String,
) -> RoutedResponse {
    let computer = std::sync::Arc::new(computer);
    let part = move |start: u64| {
        let (computer, url) = (computer.clone(), url.clone());
        async move {
            let answer = tokio::task::spawn_blocking(move || {
                let range = HeaderValue::from_str(&format!("bytes={start}-")).ok()?;
                relay_video(&computer, &url, Some(range), port)
            })
            .await
            .ok()??
            .response;
            let total = answer
                .headers()
                .get(header::CONTENT_RANGE)?
                .to_str()
                .ok()?
                .strip_prefix(&format!("bytes {start}-"))?
                .split_once('/')?
                .1
                .parse::<u64>()
                .ok()?;
            let bytes = to_bytes(answer.into_body(), VIDEO_RANGE_MAX_BYTES as usize)
                .await
                .ok()?;
            Some((bytes, total))
        }
    };
    let Some((first, total)) = part(0).await else {
        return refuse(StatusCode::BAD_GATEWAY);
    };
    let sent = first.len() as u64;
    let rest = futures_util::stream::try_unfold(sent, move |done| {
        let next = part(done);
        async move {
            if done >= total {
                return Ok(None);
            }
            match next.await {
                Some((bytes, now)) if now == total && !bytes.is_empty() => {
                    let done = done + bytes.len() as u64;
                    Ok(Some((bytes, done)))
                }
                // An error ends the answer short of its length, so the browser says it failed.
                _ => Err(std::io::Error::other(
                    "The other computer stopped answering.",
                )),
            }
        }
    });
    let first = futures_util::stream::once(async move { Ok::<_, std::io::Error>(first) });
    let mut response = axum::http::Response::new(Body::from_stream(
        futures_util::StreamExt::chain(first, rest),
    ));
    for (name, value) in [
        (header::CONTENT_TYPE, "application/octet-stream".to_string()),
        (header::CONTENT_LENGTH, total.to_string()),
        (header::CACHE_CONTROL, "no-store".to_string()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
    ] {
        if let Ok(value) = HeaderValue::from_str(&value) {
            response.headers_mut().insert(name, value);
        }
    }
    super::saves::as_download(&mut response, &name);
    RoutedResponse {
        endpoint_path: None,
        response,
    }
}

/// `bytes=<start>-` or `bytes=<start>-<end>`, cut to [`VIDEO_RANGE_MAX_BYTES`].
fn video_range(value: &str) -> Option<(u64, u64)> {
    let (start, end) = value.strip_prefix("bytes=")?.split_once('-')?;
    let start = start.parse::<u64>().ok()?;
    let most = start.checked_add(VIDEO_RANGE_MAX_BYTES - 1)?;
    let end = if end.is_empty() {
        most
    } else {
        end.parse::<u64>().ok()?.min(most)
    };
    (start <= end).then_some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_linked_page_may_ask_about_its_video() {
        let id = "d57e5e5ba02426f66b36947949f2e399";
        let path = format!("/visual/{id}/video-check");
        assert_eq!(allowed(&Method::POST, &path), Some(id));
        assert_eq!(allowed(&Method::GET, &path), None);
    }

    #[test]
    fn only_a_picture_comes_through_without_a_range() {
        assert_eq!(picture_type(Some("image/webp")), Some("image/webp"));
        assert_eq!(picture_type(Some("image/svg+xml")), None);
        assert_eq!(picture_type(Some("video/mp4")), None);
        assert_eq!(picture_type(None), None);
    }
}
