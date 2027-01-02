//! `route_http`: the gxserver HTTP gate (CORS/OPTIONS, health, auth, method, body and protocol checks) and the dispatch that offers each endpoint to the per-area route modules in turn.

use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
    response::IntoResponse,
};
use serde_json::{json, Value};
use std::sync::Arc;

use crate::{
    auth::{bearer_token, hash_device_api_token, is_authorized_headers},
    connected_computers::{authorize_peer_token, PeerAuthorization},
    extensions::serve_extension_static,
    protocol::{
        endpoint_for, is_remote_endpoint_allowed, protocol_mismatch_error, rpc_error,
        EndpointDescriptor, ListenerKind, MinimalHealthResponse, Transport,
    },
    security::Principal,
};

use super::*;

/// What every per-area `route_*_http` dispatcher needs. An area that does not own the
/// endpoint hands it back unchanged, so `route_http` can offer it to the next area.
pub(super) struct RouteHttpRequest {
    pub(super) state: Arc<AppState>,
    pub(super) endpoint: EndpointDescriptor,
    pub(super) request_id: String,
    pub(super) body_json: Value,
    pub(super) token_extension_id: Option<String>,
    /// Who is calling, settled at the auth gate (`crate::security::Principal`). Handlers pass
    /// it to `require_owner_presence` and to capability checks.
    pub(super) caller: Principal,
}

/*
CDXC:ServerApi 2026-11-26 WHY:
The routing future is over 30 KB, and a debug build gives every `.await` of it its own copy in the
caller's frame, so a test that routes about twenty requests in one body took 1.1 MB of its 2 MB
thread and overflowed (connected_computers_routes). It is boxed here, once, so every caller
(http_dispatch.rs, peer_http.rs, autopilot_judge.rs and the route tests) holds only a pointer.
*/
pub(in crate::server) fn route_http(
    state: Arc<AppState>,
    request: Request<Body>,
    request_id: String,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = RoutedResponse> + Send>> {
    Box::pin(route_http_unboxed(state, request, request_id))
}

async fn route_http_unboxed(
    state: Arc<AppState>,
    request: Request<Body>,
    request_id: String,
) -> RoutedResponse {
    let (parts, body) = request.into_parts();
    let path = parts.uri.path().to_string();
    let method = parts.method.clone();

    if method == Method::GET && path.starts_with("/ext/") {
        return serve_extension_static(state.extension_registry.clone(), path).await;
    }

    if method == Method::GET && path.starts_with("/project-view-report/") {
        return crate::project_views::serve(path).await;
    }

    if matches!(method, Method::GET | Method::PUT)
        && path.starts_with(crate::file_links::FILE_LINK_ROUTE_PREFIX)
    {
        let query = parts.uri.query().map(str::to_string);
        return crate::file_links::serve(
            state.paths.root_dir.clone(),
            method,
            path,
            query,
            parts.headers,
            body,
        )
        .await;
    }

    use crate::visual_pages::computer;
    if path.starts_with(computer::PREFIX) {
        return computer::relay(&state, method, &parts.uri, &parts.headers, body).await;
    }

    let (path, linked_port) = if let Some(rest) = path.strip_prefix(computer::PEER) {
        let Some((visual, port)) = computer::peer_page(&state, &method, rest, &parts.headers)
        else {
            return RoutedResponse {
                endpoint_path: None,
                response: StatusCode::FORBIDDEN.into_response(),
            };
        };
        (visual.to_owned(), Some(port))
    } else {
        (path, None)
    };

    // Before the page itself: `/visual/<id>/scroll` is the page's own scroll position.
    if matches!(method, Method::GET | Method::POST) && crate::visual_pages::is_scroll_route(&path) {
        return crate::visual_pages::page_scroll(state.clone(), method, path, body).await;
    }

    // Before the page itself too: `GET /visual/<id>/draft` is the page's saved draft.
    if method == Method::GET && crate::visual_pages::is_draft_route(&path) {
        return crate::visual_pages::read_draft(state.clone(), path).await;
    }

    // `/visual/<id>/people`: who answered the page's share link meanwhile, and that the user saw it.
    if crate::visual_pages::is_people_route(&path) {
        if method == Method::GET {
            let query = parts.uri.query().map(str::to_string);
            return crate::visual_pages::read_page_people(state.clone(), path, query).await;
        }
        if method == Method::POST {
            return crate::visual_pages::note_people_seen(state.clone(), path, body).await;
        }
    }

    // `GET /visual/<id>/mentions` lists Boosts, agents and skills for `*`, `+`, `/` and `$` menus.
    if method == Method::GET && crate::visual_pages::is_mentions_route(&path) {
        return crate::visual_pages::read_page_mentions(state.clone(), path).await;
    }

    // `GET /visual/<id>/image?path=…` is a picture the page's boxes refer to (images.rs `read`).
    if method == Method::GET && crate::visual_pages::is_image_route(&path) {
        let query = parts.uri.query().map(str::to_string);
        return crate::visual_pages::read_page_image(state.clone(), path, query).await;
    }

    // `?w=<width>` behind a page picture's address is a copy for a phone (phone_pictures.rs).
    if method == Method::GET
        && (crate::visual_pages::is_video_route(&path)
            || crate::visual_pages::is_asset_route(&path))
    {
        if let Some(answer) = crate::visual_pages::serve_phone_picture(
            &state.paths.root_dir,
            &path,
            parts.uri.query(),
        )
        .await
        {
            return answer;
        }
    }

    // Capability-scoped media, including HEAD and ranges for playback and seeking.
    if (method == Method::GET || method == Method::HEAD)
        && crate::visual_pages::is_video_route(&path)
    {
        let name = crate::visual_pages::saves::download_name(parts.uri.query());
        return crate::visual_pages::serve_page_video(
            path,
            parts.headers,
            method == Method::HEAD,
            std::sync::Arc::new(|| true),
            name,
        )
        .await;
    }

    // `/visual/<id>/save` and what follows it: a download from the page (saves.rs). Not for
    // another computer, whose reader saves through its own gxserver (computer.rs).
    if linked_port.is_none() && crate::visual_pages::saves::is_save_route(&path) {
        return crate::visual_pages::save_from_page(
            state,
            method,
            &parts.uri,
            &parts.headers,
            body,
        )
        .await;
    }

    if method == Method::POST && crate::visual_pages::is_video_check_route(&path) {
        return crate::visual_pages::check_page_video(state.clone(), path, body).await;
    }

    // `GET /visual/<id>/asset/<hash>` is a picture split out of the page as it is served
    // (assets.rs).
    if method == Method::GET && crate::visual_pages::is_asset_route(&path) {
        return crate::visual_pages::serve_page_asset(state.paths.root_dir.clone(), path).await;
    }

    // `GET /visual/<id>/link?href=…` is a link the page wrote to an HTML file beside it, sent to
    // that file's own page (linked.rs).
    if method == Method::GET && crate::visual_pages::is_link_route(&path) {
        let query = parts.uri.query().map(str::to_string);
        return crate::visual_pages::follow_page_link(state.clone(), path, query).await;
    }

    // `GET /visual/<id>/export` is the page's exported file, as a download (exported.rs).
    if method == Method::GET && crate::visual_pages::is_export_route(&path) {
        return crate::visual_pages::download_exported_page(
            state.paths.root_dir.clone(),
            path,
            parts.headers,
        )
        .await;
    }

    if method == Method::GET && path.starts_with(crate::visual_pages::VISUAL_PAGE_ROUTE_PREFIX) {
        let query = parts.uri.query().map(str::to_string);
        crate::visual_pages::number_opened_page(&state, &path).await;
        return crate::visual_pages::serve(
            state.paths.clone(),
            state.metadata.server_id.as_str().to_string(),
            path,
            query,
            linked_port,
            parts.headers,
        )
        .await;
    }

    // A Ghostex App and its icon (`/app/<id>`, `/app/<id>/icon`) and its own calls
    // (`/app/<id>/bridge`, which take only the app's launch token): server/src/ghostex_apps/.
    if method == Method::GET && crate::ghostex_apps::is_app_route(&path) {
        let host = parts
            .headers
            .get(axum::http::header::HOST)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        return Box::pin(crate::ghostex_apps::serve(
            state.clone(),
            path,
            host,
            crate::visual_pages::saves::opened_in_app(&parts.headers),
        ))
        .await;
    }
    if method == Method::OPTIONS && crate::ghostex_apps::is_bridge_route(&path) {
        return crate::ghostex_apps::bridge_preflight(&state, &parts.headers);
    }
    if method == Method::POST && crate::ghostex_apps::is_bridge_route(&path) {
        // Boxed: the routing future is large (see http_dispatch.rs).
        return Box::pin(crate::ghostex_apps::bridge_call(
            state.clone(),
            path,
            parts.headers.clone(),
            body,
        ))
        .await;
    }

    let mut body = body;
    if method == Method::POST && crate::visual_pages::moved::may_have_moved(&path) {
        body = match crate::visual_pages::moved::pass_on(&state, &path, body).await {
            Ok(answered) => return answered,
            Err(body) => body,
        };
    }

    if method == Method::POST && crate::visual_pages::is_answers_route(&path) {
        let answered = crate::visual_pages::submit_answers_http(
            state.clone(),
            path.clone(),
            parts.headers.clone(),
            body,
        )
        .await;
        crate::visual_pages::note_held_answered(&path, answered.response.status());
        return answered;
    }

    if method == Method::POST && crate::visual_pages::is_hold_route(&path) {
        return crate::visual_pages::submit_hold_http(
            state.clone(),
            path,
            parts.headers.clone(),
            body,
        )
        .await;
    }

    if method == Method::POST && crate::visual_pages::is_card_route(&path) {
        return crate::visual_pages::submit_card_http(
            state.clone(),
            path,
            parts.headers.clone(),
            body,
        )
        .await;
    }

    if method == Method::POST && crate::visual_pages::is_draft_route(&path) {
        return crate::visual_pages::save_draft(state.clone(), path, body).await;
    }

    if method == Method::POST && crate::visual_pages::is_image_route(&path) {
        return crate::visual_pages::save_page_image(state.clone(), path, body).await;
    }

    if method == Method::POST && crate::visual_pages::is_notice_route(&path) {
        return crate::visual_pages::dismiss_page_notice(state.clone(), path, body).await;
    }

    if method == Method::POST && crate::visual_pages::is_request_changes_route(&path) {
        return crate::visual_pages::submit_request_changes_http(state.clone(), path, body).await;
    }

    // Composio's sign-in comes back in the user's browser, which has no gxserver token; the
    // handler trusts only the OAuth `state` a workspace's own sign-in issued.
    if method == Method::GET
        && path == crate::connectors::OAUTH_REDIRECT_PATH
        && crate::connectors::connectors_enabled(&state.paths)
    {
        let query = parts.uri.query().map(str::to_string);
        return crate::connectors::serve_oauth_redirect(state.clone(), query).await;
    }
    // The same for a remote MCP server's sign-in (crate::connectors servers/oauth_route.rs).
    if method == Method::GET
        && path == crate::connectors::SERVERS_OAUTH_REDIRECT_PATH
        && crate::connectors::connectors_enabled(&state.paths)
    {
        let query = parts.uri.query().map(str::to_string);
        return crate::connectors::serve_server_oauth_redirect(state.clone(), query).await;
    }

    // The GBot API (server/src/gbots/api/): opened only by a GBot's own key, which this handler
    // checks itself, so the key never passes the token gate below as any other caller.
    if path.starts_with(crate::gbots::BOT_API_ROUTE_PREFIX) {
        let query = parts.uri.query().map(str::to_string);
        return crate::gbots::serve_bot_api(
            state.clone(),
            method,
            path,
            query,
            parts.headers,
            body,
        )
        .await;
    }

    // The scoped extension API (server/src/extensions/ext_api.rs): it settles its own callers, so
    // an extension's token reaches these routes and, at the token gate below, only its three old
    // endpoints.
    if path.starts_with(crate::extensions::ext_api::EXT_API_ROUTE_PREFIX) {
        // CDXC:Extensions 2026-12-23 WHY: The web build calls these routes from another origin, and a browser's check before such a call carries no token, so asking it for one refused every chat extension action there as "Couldn't reach Ghostex. It may be restarting." The call itself still needs its token, and `apply_cors_headers` decides which origins may make it.
        if method == Method::OPTIONS {
            return RoutedResponse {
                endpoint_path: Some(crate::extensions::ext_api::EXT_API_ROUTE_PREFIX.to_string()),
                response: StatusCode::NO_CONTENT.into_response(),
            };
        }
        let query = parts.uri.query().map(str::to_string);
        return crate::extensions::ext_api::serve_ext_api(
            state.clone(),
            method,
            path,
            query,
            parts.headers,
            body,
        )
        .await;
    }

    if path.starts_with(crate::connected_computers::RELAY_ROUTE_PREFIX) {
        /*
        CDXC:SessionLinks 2026-11-08 FIX:
        GitHub #497. Inside a session the CLI sends that session's own `gxs_` token, not the token file, so the relay's front gate turned every agent away once sessions had tokens ("Only this computer's own agents can reach its connected computers"), and a coordinator could not relay anything. The token file (agent level), a session's token and the owner's own session now pass, as the caller they are: the relay judges the calls that depend on it (connected_computers/thread_scope.rs).
        */
        /*
        CDXC:VoiceMode 2026-11-10 WHY:
        The user's Android voice call from the Sessions list, on his PC, could not see or reach his Mac ("only this computer's sessions are readable"): the voice agent's tools act with the phone's own device token (`voice_agent/loopback.rs`), and this gate let only the token file, session tokens and the owner's session through, so every relayed read answered 401 and the failure hid the Mac from that call for 15 seconds. A paired phone is the owner's device and may do everything (CDXC:Security 2026-11-10 DECISION, option B), so its token passes as that device; the relay judges it like the owner's session (`thread_scope.rs`).
        */
        // Never accept a desktop door session as general relay authentication.
        let board = crate::connected_computers::parse_relay_path(&path)
            .is_some_and(|(_, route)| route == crate::connected_computers::BOARD_ENDPOINT);
        let relay_caller = if is_authorized_headers(&parts.headers, &state.auth_token) {
            Some(Principal::LocalAgent)
        } else {
            bearer_token(&parts.headers).and_then(|token| {
                state
                    .security
                    .session_tokens
                    .resolve(token)
                    .or_else(|| {
                        board
                            .then(|| {
                                state
                                    .security
                                    .session_tokens
                                    .resolve_door(token, crate::security::now_ms())
                            })
                            .flatten()
                    })
                    .or_else(|| {
                        state
                            .device_api_tokens
                            .entry_for(token)
                            .map(|entry| Principal::Device {
                                device_id: entry.device_id.unwrap_or_else(|| {
                                    let hash = hash_device_api_token(token);
                                    format!("token:{}", &hash[..hash.len().min(12)])
                                }),
                            })
                    })
            })
        };
        let Some(relay_caller) = relay_caller else {
            return routed_json(
                Some(crate::connected_computers::RELAY_ROUTE_PREFIX.to_string()),
                StatusCode::UNAUTHORIZED,
                rpc_error(
                    "unauthorized",
                    if board {
                        "Your sign-in expired. Reopen the card and try again."
                    } else {
                        "Only this computer's own agents can reach its connected computers."
                    },
                    Some(request_id),
                ),
            );
        };
        return crate::connected_computers::relay(
            state.clone(),
            method,
            &path,
            parts.uri.query(),
            parts.headers,
            body,
            request_id,
            &relay_caller,
        )
        .await;
    }

    // Authenticated binary GET `/api/media/file/<id>[?thumb=1]` for Media Gen images & videos.
    if method == Method::GET && path.starts_with(crate::media::MEDIA_FILE_ROUTE_PREFIX) {
        let authorized = is_authorized_headers(&parts.headers, &state.auth_token)
            || bearer_token(&parts.headers).is_some_and(|token| {
                state.security.session_tokens.resolve(token).is_some()
                    || state.device_api_tokens.entry_for(token).is_some()
            });
        if !authorized {
            return routed_json(
                Some(crate::media::MEDIA_FILE_ROUTE_PREFIX.to_string()),
                StatusCode::UNAUTHORIZED,
                rpc_error("unauthorized", "Authorization required.", Some(request_id)),
            );
        }
        return crate::media::serve_media_file(state.clone(), &path, parts.uri.query()).await;
    }

    let endpoint = endpoint_for(&path);

    /*
    CDXC:ServerApi 2026-06-22-04:10:
    Rust routing must preserve TypeScript's protocol gate order: CORS/OPTIONS is answered before minimal health, auth, method, body, and protocol checks. Unknown or WebSocket-only OPTIONS requests therefore return the HTTP-endpoint 404 envelope instead of the generic endpoint lookup message.
    */
    if method == Method::OPTIONS {
        let Some(endpoint) = endpoint else {
            return routed_json(
                None,
                StatusCode::NOT_FOUND,
                rpc_error(
                    "notFound",
                    format!("{path} is not a gxserver HTTP endpoint."),
                    Some(request_id),
                ),
            );
        };
        if endpoint.transport != Transport::Http {
            return routed_json(
                Some(endpoint.path),
                StatusCode::NOT_FOUND,
                rpc_error(
                    "notFound",
                    format!("{path} is not a gxserver HTTP endpoint."),
                    Some(request_id),
                ),
            );
        }
        if !is_remote_endpoint_allowed(ListenerKind::Local, endpoint.permission) {
            return routed_json(
                Some(endpoint.path.clone()),
                StatusCode::FORBIDDEN,
                rpc_error(
                    "forbidden",
                    format!(
                        "{} is not available on the remote gxserver listener.",
                        endpoint.path
                    ),
                    Some(request_id),
                ),
            );
        }
        return RoutedResponse {
            endpoint_path: Some(endpoint.path),
            response: StatusCode::NO_CONTENT.into_response(),
        };
    }

    if method == Method::GET && path == "/api/health" {
        return routed_json(
            Some("/api/health".to_string()),
            StatusCode::OK,
            MinimalHealthResponse::new(&state.version),
        );
    }

    let Some(endpoint) = endpoint else {
        return routed_json(
            None,
            StatusCode::NOT_FOUND,
            rpc_error(
                "notFound",
                format!("No gxserver endpoint for {} {}.", method.as_str(), path),
                Some(request_id),
            ),
        );
    };

    if endpoint.transport != Transport::Http {
        return routed_json(
            None,
            StatusCode::NOT_FOUND,
            rpc_error(
                "notFound",
                format!("No gxserver endpoint for {} {}.", method.as_str(), path),
                Some(request_id),
            ),
        );
    }

    if endpoint.path != "/api/health/server" && method != Method::POST {
        return routed_json(
            Some(endpoint.path.clone()),
            StatusCode::METHOD_NOT_ALLOWED,
            rpc_error(
                "methodNotAllowed",
                format!("{} requires POST.", endpoint.path),
                Some(request_id),
            ),
        );
    }
    if endpoint.path == "/api/health/server" && method != Method::GET {
        return routed_json(
            Some(endpoint.path.clone()),
            StatusCode::METHOD_NOT_ALLOWED,
            rpc_error(
                "methodNotAllowed",
                format!("{} requires GET.", endpoint.path),
                Some(request_id),
            ),
        );
    }

    let token_extension_id = state
        .extension_registry
        .authorize_api_token(&parts.headers, &endpoint.path);
    /*
    CDXC:RemoteMachines 2026-11-03 WHY:
    A connected computer's agents reach this gxserver with the token this computer gave that computer (`issueComputerGrant`), never this computer's own token, so turning off its Agent access or disconnecting it cuts them off at once. That token opens only `PEER_ALLOWED_ENDPOINTS` (connected_computers/scope.rs), not the whole `RemoteAllowed` surface a remote desktop client uses.
    */
    let peer = (endpoint.requires_auth
        && token_extension_id.is_none()
        && !is_authorized_headers(&parts.headers, &state.auth_token))
    .then(|| bearer_token(&parts.headers).and_then(authorize_peer_token))
    .flatten();
    match &peer {
        Some(PeerAuthorization::AccessOff { name }) => {
            let this = crate::connected_computers::this_computer_name();
            return crate::connected_computers::peer_refusal(
                "agentAccessOff",
                format!(
                    "{this} has Agent access for this computer turned off. In {this}'s Settings > Devices, click {name} and turn on Agents can use it."
                ),
                request_id,
            );
        }
        Some(PeerAuthorization::Allowed { server_id, .. })
            if endpoint.path == crate::connected_computers::BOARD_ENDPOINT =>
        {
            if !crate::connected_computers::marked_board_request(&endpoint.path, &parts.headers)
                || !crate::connected_computers::owner_issued(server_id)
            {
                return crate::connected_computers::peer_refusal(
                    "forbidden",
                    "Only you can change this card from a linked computer.".into(),
                    request_id,
                );
            }
        }
        Some(PeerAuthorization::Allowed { .. })
            if !crate::connected_computers::is_peer_allowed(&endpoint.path) =>
        {
            return crate::connected_computers::peer_refusal(
                "forbidden",
                format!(
                    "Agents on another computer can't use {} on {}.",
                    endpoint.path,
                    crate::connected_computers::this_computer_name()
                ),
                request_id,
            );
        }
        _ => {}
    }
    // Which paired phone's own token (if any) authorized this request is settled once, here,
    // before the body is read: a phone removed while its body arrives must not pass the gate as
    // itself and then reach the push registration as the main token (CDXC:Notifications
    // 2026-11-07 DECISION in push/registration.rs).
    let caller_device = bearer_token(&parts.headers).and_then(|token| {
        state
            .device_api_tokens
            .entry_for(token)
            .map(|entry| (hash_device_api_token(token), entry.device_id))
    });
    let caller_token_hash = caller_device.as_ref().map(|(hash, _)| hash.clone());
    // A Ghostex Collab share token (the component's, server/src/collab_shim/registry.rs): only
    // its own chat, only `GUEST_READ_ENDPOINTS`, checked again against the request's ids once the
    // body is read.
    let share = (endpoint.requires_auth
        && token_extension_id.is_none()
        && peer.is_none()
        && !is_authorized_headers(&parts.headers, &state.auth_token)
        && caller_token_hash.is_none())
    .then(|| bearer_token(&parts.headers).and_then(crate::collab_shim::registry::authorize_token))
    .flatten();
    // A session's own `gxs_` token or the desktop's `gxo_` owner session (crate::security).
    // Chief's own token is the head for this request (chief/head.rs).
    // A door session (the app's, for pairing codes and approvals) only on the door's routes
    // (review M2 in security/policy.rs); everywhere else it is no token at all.
    // On `/api/approvedComputerPair` and `/api/computerMesh`, a bare door session is rejected (401); the desktop app
    // sends both the full server auth token and its enrolled owner session header
    // (`OWNER_SESSION_HEADER`), proving both full server access and owner key sign-in.
    let main_token_ok = is_authorized_headers(&parts.headers, &state.auth_token);
    let pair_full_owner = (matches!(
        endpoint.path.as_str(),
        crate::connected_computers::pairs::ENDPOINT | crate::connected_computers::mesh::ENDPOINT
    ) && main_token_ok)
        .then(|| {
            let owner_header = parts
                .headers
                .get(crate::connected_computers::pairs::OWNER_SESSION_HEADER)
                .and_then(|value| value.to_str().ok())
                .map(str::trim)
                .filter(|value| !value.is_empty())?;
            let principal = state
                .security
                .session_tokens
                .resolve(owner_header)
                .or_else(|| {
                    state
                        .security
                        .session_tokens
                        .resolve_door(owner_header, crate::security::now_ms())
                })?;
            match &principal {
                Principal::Owner { device_id } => {
                    let key_active = state.security.owner_keys.list().is_empty()
                        || state
                            .security
                            .listed_owner_keys()
                            .iter()
                            .any(|key| &key.device_id == device_id);
                    key_active.then_some(principal)
                }
                _ => None,
            }
        })
        .flatten();
    let token_principal = pair_full_owner.clone().or_else(|| {
        bearer_token(&parts.headers)
            .and_then(|token| {
                state.security.session_tokens.resolve(token).or_else(|| {
                    crate::security::DOOR_SESSION_ENDPOINTS
                        .contains(&endpoint.path.as_str())
                        .then(|| {
                            state
                                .security
                                .session_tokens
                                .resolve_door(token, crate::security::now_ms())
                        })
                        .flatten()
                })
            })
            .map(|principal| crate::chief::settle_principal(principal, &state.paths))
    });
    if share.is_some()
        && !crate::collab_shim::registry::GUEST_READ_ENDPOINTS.contains(&endpoint.path.as_str())
    {
        return crate::collab_shim::http::guest_refusal(endpoint.path, request_id);
    }
    if endpoint.requires_auth
        && !main_token_ok
        && caller_token_hash.is_none()
        && token_extension_id.is_none()
        && peer.is_none()
        && share.is_none()
        && token_principal.is_none()
    {
        return routed_json(
            Some(endpoint.path),
            StatusCode::UNAUTHORIZED,
            rpc_error(
                "unauthorized",
                "gxserver auth token is required for this endpoint.",
                Some(request_id),
            ),
        );
    }

    let caller = resolve_caller(
        main_token_ok && pair_full_owner.is_none(),
        token_principal,
        token_extension_id.as_deref(),
        caller_device
            .as_ref()
            .map(|(hash, device_id)| (hash.as_str(), device_id.as_deref())),
        peer.as_ref(),
        share.as_ref(),
    );
    let caller = crate::connected_computers::user_acted::told_by(caller, &parts.headers);

    let body_json = if method == Method::POST {
        let body_limit_bytes = json_body_limit_bytes(&endpoint.path);
        match read_json_body(&parts.headers, body, body_limit_bytes).await {
            Ok(value) => value,
            Err(ReadBodyError::TooLarge { size_bytes }) => {
                let mut response = routed_json(
                    Some(endpoint.path),
                    StatusCode::PAYLOAD_TOO_LARGE,
                    rpc_error(
                        "payloadTooLarge",
                        match size_bytes {
                            Some(size) => format!(
                                "Request body is {size} bytes; the limit is {body_limit_bytes} bytes."
                            ),
                            None => {
                                format!("Request body exceeds the {body_limit_bytes} byte limit.")
                            }
                        },
                        Some(request_id),
                    ),
                );
                response.response.extensions_mut().insert(BodySizeLimit {
                    size_bytes,
                    limit_bytes: body_limit_bytes,
                });
                response.response.extensions_mut().insert(BodyReadFailure {
                    code: "payloadTooLarge",
                    received_bytes: None,
                    declared_bytes: content_length(&parts.headers),
                });
                return response;
            }
            Err(ReadBodyError::InvalidJson) => {
                let mut response = routed_json(
                    Some(endpoint.path),
                    StatusCode::BAD_REQUEST,
                    rpc_error(
                        "badRequest",
                        "Ghostex couldn't read the request it was sent. Try again.",
                        Some(request_id),
                    ),
                );
                response.response.extensions_mut().insert(BodyReadFailure {
                    code: "badRequest",
                    received_bytes: None,
                    declared_bytes: content_length(&parts.headers),
                });
                return response;
            }
            Err(ReadBodyError::Incomplete { received_bytes }) => {
                let mut response = routed_json(
                    Some(endpoint.path),
                    StatusCode::BAD_REQUEST,
                    rpc_error(
                        "incompleteRequest",
                        "The request didn't arrive whole: the connection dropped while it was being sent. Try again.",
                        Some(request_id),
                    ),
                );
                response.response.extensions_mut().insert(BodyReadFailure {
                    code: "incompleteRequest",
                    received_bytes: Some(received_bytes),
                    declared_bytes: content_length(&parts.headers),
                });
                return response;
            }
        }
    } else {
        json!({})
    };
    // A peer can only reach this endpoint with the sending relay's owner
    // mark above. Recheck the actual parsed operation here before any handler.
    if endpoint.path == crate::connected_computers::BOARD_ENDPOINT
        && matches!(caller, Principal::Peer { .. })
        && !crate::connected_computers::board_action(&body_json)
    {
        return crate::connected_computers::peer_refusal(
            "forbidden",
            "This action needs a full connection to the other computer.".into(),
            request_id,
        );
    }
    let mut body_json = body_json;
    // CDXC:Coordinators 2026-12-13 FIX: a connected computer can relay ordinary workers.
    // Require the sending relay's own user mark for management, never a body flag.
    if let Some(params) = body_json.get_mut("params").and_then(Value::as_object_mut) {
        params.remove("allowWakeRetired");
    }
    let op = body_json
        .pointer("/params/op")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let manages = match endpoint.path.as_str() {
        "/api/roleAddresses" => !matches!(op, "resolve" | "list" | ""),
        "/api/roleHandoff" | "/api/cleanup" | "/api/cleanupGrants" => true,
        "/api/importCoordinatorWork" => ["carryNotes", "carryNotesRef", "handoffId"]
            .iter()
            .any(|key| body_json["params"].get(key).is_some()),
        _ => false,
    };
    if manages {
        if let Principal::Peer { server_id, .. } = &caller {
            if !crate::connected_computers::owner_issued(server_id)
                || parts
                    .headers
                    .get(crate::coordinators::RELAYED_MANAGEMENT_HEADER)
                    .is_none_or(|v| v.as_bytes() != b"1")
            {
                return crate::connected_computers::peer_refusal(
                    "forbidden",
                    "Run this from your own device on a connected computer.".into(),
                    request_id,
                );
            }
        }
        if matches!(caller, Principal::LocalAgent) && !caller.is_users_own_caller() {
            return crate::connected_computers::peer_refusal(
                "forbidden",
                "Use the chat's own credentials.".into(),
                request_id,
            );
        }
    }
    drop_unrelayed_user_send(&caller, &parts.headers, &mut body_json);
    drop_unrelayed_card_answer(&caller, &parts.headers, &mut body_json);
    crate::accounts::named_by::mark(&caller, &endpoint.path, &parts.headers, &mut body_json);
    crate::machine_extensions::mark_relayed_from_user(
        &caller,
        &endpoint.path,
        &parts.headers,
        &mut body_json,
    );
    crate::coordinators::mark_relayed_rename_authority(
        &caller,
        &endpoint.path,
        &parts.headers,
        &mut body_json,
    );
    crate::coordinators::main_import_confirm::mark_relayed_import_authority(
        &caller,
        &endpoint.path,
        &parts.headers,
        &mut body_json,
    );
    // A session moved to another project keeps answering to its old project + session pair
    // (no_project/moved_refs.rs). The ids a connected computer names for its own sessions (a
    // thread's note, the coordinator of a rename, the sender of a check) are that computer's,
    // which this computer's moves say nothing about (security review of #996, finding 5).
    crate::no_project::follow_moved_refs(
        &mut body_json,
        peer_foreign_ref_keys(&caller, &endpoint.path),
    );
    // A connected computer starts threads here only for its own coordinators (launch_env.rs).
    if let Principal::Peer { server_id, .. } = &caller {
        if crate::coordinators::SESSION_CREATE_ENDPOINTS.contains(&endpoint.path.as_str()) {
            if let Some(message) = crate::coordinators::peer_create_refusal(server_id, &body_json) {
                return routed_json(
                    Some(endpoint.path.clone()),
                    StatusCode::FORBIDDEN,
                    rpc_error("forbidden", message, Some(request_id)),
                );
            }
        }
    }
    // Which session on another computer opened this one, only from that computer.
    if crate::coordinators::SESSION_CREATE_ENDPOINTS.contains(&endpoint.path.as_str()) {
        crate::agents::subworker_links::clean_create_marks(&caller, &mut body_json);
    }
    // An agent's start passes the user's rule for this computer, and is marked with the computer
    // it came from (free_computers/start.rs, slow.rs).
    if crate::coordinators::SESSION_CREATE_ENDPOINTS.contains(&endpoint.path.as_str()) {
        crate::free_computers::mark_started_from(&caller, &endpoint.path, &mut body_json);
        let (checked, asked_by, body) = (state.clone(), caller.clone(), body_json.clone());
        let refused = tokio::task::spawn_blocking(move || {
            crate::free_computers::check_create(&checked, &asked_by, &body)
        })
        .await
        .ok()
        .flatten();
        if let Some(message) = refused {
            return routed_json(
                Some(endpoint.path.clone()),
                StatusCode::CONFLICT,
                rpc_error(
                    crate::free_computers::NOT_FREE_CODE,
                    message,
                    Some(request_id),
                ),
            );
        }
    }

    if endpoint.requires_protocol_version && token_extension_id.is_none() {
        let protocol_version = read_protocol_version(&parts.headers, &parts.uri, Some(&body_json));
        if !is_expected_protocol_version(protocol_version.as_ref()) {
            return routed_json(
                Some(endpoint.path),
                StatusCode::UPGRADE_REQUIRED,
                protocol_mismatch_error(protocol_version, Some(request_id)),
            );
        }
    }

    if !is_remote_endpoint_allowed(ListenerKind::Local, endpoint.permission) {
        return routed_json(
            Some(endpoint.path.clone()),
            StatusCode::FORBIDDEN,
            rpc_error(
                "forbidden",
                format!(
                    "{} is not available on the remote gxserver listener.",
                    endpoint.path
                ),
                Some(request_id),
            ),
        );
    }

    // An answer that waited out its Undo (held_answers.rs), and the endpoint that keeps its copy.
    if let Some(response) =
        super::super::held_answers::claim(&parts.headers, &endpoint.path, &mut body_json).await
    {
        return response;
    }
    if endpoint.path == super::super::held_answers::HOLD_ANSWER_ENDPOINT {
        // This one reads the database, or writes to it.
        if body_json["params"]["op"] == "check" {
            let (state, headers) = (Arc::clone(&state), parts.headers.clone());
            let check = move || {
                super::super::held_answers::handle(&state, &headers, request_id, &body_json)
            };
            return super::super::blocking_section(check).await;
        }
        return super::super::held_answers::handle(&state, &parts.headers, request_id, &body_json);
    }
    if let Some(response) =
        super::super::held_answers::answered_elsewhere(&endpoint.path, &request_id, &mut body_json)
    {
        return response;
    }

    // The Collab component's own calls carry the host token gxserver gave it at start, which only
    // this handler checks (server/src/collab_shim/http.rs).
    if endpoint.path == ghostex_gx_protocol::collab_component::COLLAB_HOST_ENDPOINT {
        return crate::collab_shim::http::handle_host_http(
            &state,
            &parts.headers,
            request_id,
            &body_json,
        )
        .await;
    }

    if let Some(share) = share {
        if let Some(response) = crate::collab_shim::http::route_guest(
            &state,
            share,
            &parts.headers,
            &endpoint.path,
            request_id.clone(),
            &body_json,
        )
        .await
        {
            return response;
        }
    }

    // An agent another computer starts here gets its hook first (agent_hooks/peer_start.rs).
    if let Some(PeerAuthorization::Allowed { name, .. }) = &peer {
        crate::agent_hooks::install_for_peer_agent_start(&state, &endpoint.path, &body_json, name)
            .await;
    }
    // The exchange needs to know which computer's token asked, which no area handler sees.
    // Only your own devices (owner, paired phones, paired computers, and the local CLI outside a
    // Ghostex session) may sync settings; agents' session tokens, the CLI inside a session, guests,
    // extensions, and anonymous callers are refused.
    // CDXC:Security 2026-11-29 DECISION: Coordinator, on the user's behalf (review of #841): the
    // exchange writes every synced setting, owner-only ones included, so the token file counts as
    // the user here only from a terminal that names no Ghostex session, the rule
    // `updateSettingsPatch` uses (zmx_http.rs). An agent that drops its session token and sends
    // the token file still names its session and is refused; paired phones and computers, which
    // never name one, keep syncing.
    if endpoint.path == crate::settings_sync::EXCHANGE_ENDPOINT {
        let names_session =
            matches!(caller, Principal::LocalAgent) && crate::audit::token_file_names_session();
        if !caller.is_user_device() || names_session {
            crate::audit::record(
                crate::audit::Action::new(
                    "settings.syncRefused",
                    "Tried to sync settings, which only your own devices may do",
                ),
                crate::audit::Actor::current(),
                crate::audit::Outcome::Refused("Only your own devices can sync settings.".into()),
                None,
            );
            return routed_json(
                Some(endpoint.path),
                StatusCode::FORBIDDEN,
                rpc_error(
                    "forbidden",
                    "Only your own devices can sync settings.",
                    Some(request_id),
                ),
            );
        }
        let peer_server_id = match &peer {
            Some(PeerAuthorization::Allowed { server_id, .. }) => Some(server_id.clone()),
            _ => None,
        };
        let caller_is_phone = matches!(caller, Principal::Device { .. });
        return crate::settings_sync::handle_settings_sync_exchange(
            state,
            peer_server_id,
            caller_is_phone,
            body_json,
            request_id,
        )
        .await;
    }
    // Push registration needs to know which paired phone's own token (if any) authorized the
    // request, settled at the auth gate above.
    if endpoint.path == crate::live_activity::REGISTER_LIVE_ACTIVITY_ENDPOINT {
        return crate::live_activity::handle_register_live_activity_http(
            &state,
            endpoint.path,
            request_id,
            &body_json,
            caller_token_hash,
        )
        .await;
    }
    if endpoint.path == crate::push::REGISTER_PUSH_TOKEN_ENDPOINT {
        return crate::push::handle_register_push_token_http(
            &state,
            endpoint.path,
            request_id,
            &body_json,
            caller_token_hash,
        )
        .await;
    }
    if endpoint.path == crate::client_presence::REPORT_CLIENT_ACTIVITY_ENDPOINT {
        return crate::client_presence::handle_report_client_activity_http(
            &state,
            &caller,
            endpoint.path,
            request_id,
            &body_json,
        );
    }
    if let Some(response) = super::super::security_http::route_security_http(
        &state,
        &caller,
        &endpoint.path,
        &request_id,
        &body_json,
    ) {
        return response;
    }
    if let Some(refusal) =
        crate::flow_agent::refused_request(&state, &caller, &endpoint.path, &body_json)
    {
        return crate::connected_computers::peer_refusal("forbidden", refusal.into(), request_id);
    }
    // A coordinator on its way to another computer isn't changed here any more.
    if let Some(error) = crate::coordinator_move::refused(&state, &endpoint.path, &body_json) {
        return domain_error_response(endpoint.path, request_id, error);
    }
    if let Some(error) = crate::session_delete::refused(&endpoint.path, &body_json) {
        return domain_error_response(endpoint.path, request_id, error);
    }
    // Route capabilities and the owner's signed approval for sensitive actions (#495).
    if let Some(response) =
        super::super::security_gates::gate(&state, &caller, &endpoint.path, &request_id, &body_json)
    {
        return response;
    }
    // Before the areas: an answer given in the Inbox of every project goes out with the headers it
    // came with (inbox_http.rs), which no area sees.
    // Boxed, so every other request's future stays as small as it was.
    if let Some(response) = Box::pin(super::super::inbox_http::route(
        &state,
        &caller,
        &parts.headers,
        &endpoint.path,
        &request_id,
        &body_json,
    ))
    .await
    {
        return response;
    }
    if endpoint.path == "/api/health/server" {
        if let Principal::Device { device_id } = &caller {
            let link = query_value(&parts.uri, "netLink");
            crate::phone_net_log::endpoint_confirmed(&state.paths, device_id, link);
        }
    }
    if let Err(error) = stop_all_agents::resume(&state, &caller, &endpoint.path, &body_json).await {
        return domain_error_response(endpoint.path, request_id, error);
    }
    let request = RouteHttpRequest {
        state,
        endpoint,
        request_id,
        body_json,
        token_extension_id,
        caller,
    };
    // Every area matches distinct literal endpoint paths, so the order the areas are tried in
    // never changes which arm answers.
    let request = match route_projects_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_sessions_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_sidebar_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_prompts_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_agents_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_chat_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_git_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_control_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_work_mode_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_team_sync_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_team_slack_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_work_links_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_browser_tabs_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_session_links_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_workspaces_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_work_tickets_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_work_items_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_work_tracker_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_work_cloud_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_claude_cloud_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_gbots_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_theme_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_connectors_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_agents_hub_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_ghostex_tools_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_library_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_media_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_secrets_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_grokbot_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let request = match route_ghostex_apps_http(request).await {
        Ok(response) => return response,
        Err(request) => request,
    };
    let RouteHttpRequest {
        endpoint,
        request_id,
        ..
    } = request;
    routed_json(
        Some(endpoint.path.clone()),
        StatusCode::NOT_IMPLEMENTED,
        rpc_error(
            "notImplemented",
            format!(
                "{} is defined but not implemented in this milestone.",
                endpoint.path
            ),
            Some(request_id),
        ),
    )
}

/// The project-id keys of a connected computer's request that name its own sessions, not this
/// computer's: left out of the moved-session lookup.
fn peer_foreign_ref_keys(caller: &Principal, path: &str) -> &'static [&'static str] {
    if !matches!(caller, Principal::Peer { .. }) {
        return &[];
    }
    match path {
        crate::coordinators::THREAD_NOTE_ENDPOINT => &["projectId"],
        crate::coordinators::RENAME_THREAD_ENDPOINT
        | crate::coordinators::RENAME_REMOTE_SESSION_ENDPOINT
        | crate::coordinators::READ_REMOTE_THREAD_WAIT_ENDPOINT => &["coordinatorProjectId"],
        crate::coordinators::REPOINT_REMOTE_THREAD_ENDPOINT => {
            &["coordinatorProjectId", "previousCoordinatorProjectId"]
        }
        "/api/checkAgentSessionWrite" | crate::session_chat_send::HELD_WITH_NEXT_ENDPOINT => {
            &["senderProjectId"]
        }
        path if crate::session_chat_send::sender_mark::MESSAGE_ROUTES.contains(&path) => {
            &["senderProjectId"]
        }
        _ => &[],
    }
}

/// Drops `params.userSend` from a connected computer's request unless it carries the header only
/// an up-to-date relay sets (`RELAYED_USER_SEND_HEADER`, session_chat_send/sender_mark.rs), so an
/// older sending computer cannot pass an agent's own mark on as the user's.
pub(in crate::server) fn drop_unrelayed_user_send(
    caller: &Principal,
    headers: &axum::http::HeaderMap,
    body: &mut Value,
) {
    if !matches!(caller, Principal::Peer { .. })
        || headers
            .get(crate::session_chat_send::sender_mark::RELAYED_USER_SEND_HEADER)
            .is_some_and(|value| value.as_bytes() == b"1")
    {
        return;
    }
    if let Some(params) = body.get_mut("params").and_then(Value::as_object_mut) {
        params.remove(crate::session_chat_send::sender_mark::RELAYED_USER_SEND);
    }
}

/// Drops `params.peerRelay` (an answer the user picked on a thread's card in a coordinator's chat
/// on another computer, coordinators/remote_relay.rs) unless a connected computer sent it with the
/// header only that computer's gxserver sets on its own call (`RELAYED_CARD_ANSWER_HEADER`), so
/// neither an agent there, through its relay, nor any caller here can pass an answer on as the
/// user's click.
pub(in crate::server) fn drop_unrelayed_card_answer(
    caller: &Principal,
    headers: &axum::http::HeaderMap,
    body: &mut Value,
) {
    if matches!(caller, Principal::Peer { .. })
        && headers
            .get(crate::coordinators::RELAYED_CARD_ANSWER_HEADER)
            .is_some_and(|value| value.as_bytes() == b"1")
    {
        return;
    }
    if let Some(params) = body.get_mut("params").and_then(Value::as_object_mut) {
        params.remove(crate::coordinators::PEER_RELAY_PARAM);
    }
}

/*
CDXC:Security 2026-11-08 WHY:
One principal per request, settled from the same checks the gate just made, in the order the gate trusts them: the main token, then a session's or the owner's own token, an extension's, a paired phone's, a connected computer's, a Collab guest's. Until Phase 2 of #495 mints session tokens and the desktop's owner session, the main token resolves to `LocalAgent` (the agent level the token file is being downgraded to), and a phone is its paired device (pairing v2 tokens name it; a token loaded without a device, in tests, keeps its hash's first 12 characters).
*/
fn resolve_caller(
    main_token: bool,
    token_principal: Option<Principal>,
    extension_id: Option<&str>,
    device: Option<(&str, Option<&str>)>,
    peer: Option<&PeerAuthorization>,
    share: Option<&ghostex_gx_protocol::collab_component::ShareScope>,
) -> Principal {
    if main_token {
        return Principal::LocalAgent;
    }
    if let Some(principal) = token_principal {
        return principal;
    }
    if let Some(extension_id) = extension_id {
        return Principal::Extension {
            extension_id: extension_id.to_string(),
        };
    }
    // Pairing v2 tokens name their device; a bare hash (tests) keeps the hash-derived id.
    if let Some((hash, device_id)) = device {
        return Principal::Device {
            device_id: device_id.map_or_else(
                || format!("token:{}", &hash[..hash.len().min(12)]),
                str::to_string,
            ),
        };
    }
    if let Some(PeerAuthorization::Allowed { server_id, name }) = peer {
        return Principal::Peer {
            server_id: server_id.clone(),
            name: name.clone(),
            // `user_acted::told_by` reads it from the request.
            user_acted: None,
        };
    }
    if let Some(share) = share {
        return Principal::Guest {
            share_id: share.share_id.clone(),
        };
    }
    Principal::Anonymous
}
