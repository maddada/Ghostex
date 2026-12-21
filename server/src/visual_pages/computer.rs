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
    http::{header, Method, StatusCode, Uri},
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
    if !super::page_is_stored(&state.paths.root_dir, id) {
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
    let tail = path.strip_prefix(VISUAL_PAGE_ROUTE_PREFIX)?;
    let (id, suffix) = tail.split_at_checked(32)?;
    if !store::is_page_id(id) {
        return None;
    }
    let valid = match *method {
        Method::GET => {
            matches!(suffix, "" | "/draft" | "/scroll" | "/image") || assets::is_asset_route(path)
        }
        Method::POST => matches!(
            suffix,
            "/draft" | "/scroll" | "/image" | "/answers" | "/notice" | "/request-changes"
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
    body: Body,
) -> RoutedResponse {
    if crate::server::request_client_address().is_some_and(|addr| !addr.ip().is_loopback()) {
        return refuse(StatusCode::FORBIDDEN);
    }
    let Some((sid, path)) = uri.path().strip_prefix(PREFIX).and_then(split) else {
        return refuse(StatusCode::NOT_FOUND);
    };
    let Some(id) = allowed(&method, path) else {
        return refuse(StatusCode::NOT_FOUND);
    };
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
    let query = uri.query().unwrap_or_default();
    let mut url = format!("{}{PEER}{sid}{path}", computer.base_url);
    if !query.is_empty() {
        url.push('?');
        url.push_str(query);
    }
    let page = path.len() == VISUAL_PAGE_ROUTE_PREFIX.len() + id.len();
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
            agent
                .get(&url)
                .header("authorization", auth)
                .header(PORT, port.to_string())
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
        let mime = if policy.is_some() && status.is_success() {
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
            .map(|p| format!("sandbox allow-scripts allow-forms allow-popups; {p}"))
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
        Some(RoutedResponse {
            endpoint_path: None,
            response: builder.body(Body::from(data)).ok()?,
        })
    })
    .await;
    result
        .ok()
        .flatten()
        .unwrap_or_else(|| refuse(StatusCode::BAD_GATEWAY))
}
