//! `/api/computers/<serverId>/relay/api/...`: an agent's request for another computer, forwarded
//! over the connection this computer already has to it.

use crate::session_chat_send::sender_mark::AsUserLog;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::{
    body::{to_bytes, Body},
    http::{header, HeaderMap, HeaderValue, Method, Response, StatusCode},
};
use serde_json::json;

use crate::{
    constants::GXSERVER_PROTOCOL_HEADER,
    logging::{DiagnosticLogScenario, GxserverLogInput, LogLevel},
    protocol::rpc_error,
    security::Principal,
    server::{json_response, routed_json, AppState, RoutedResponse},
};

use super::registry;
use super::relay_watch::{self, CompletedRelayCall};
use super::user_acted;

pub(crate) const RELAY_ROUTE_PREFIX: &str = "/api/computers/";
const RELAY_SEGMENT: &str = "/relay";
const RELAY_BODY_LIMIT_BYTES: usize = 64 * 1024 * 1024;
/// A relayed call that took this long is logged even when routine request logging is off.
const SLOW_RELAY_CALL_WARN_MS: u128 = 5_000;

/// The computer and the request path of a relay URL, or `None` when the path is not one.
pub(crate) fn parse_relay_path(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix(RELAY_ROUTE_PREFIX)?;
    let (server_id, forwarded) = rest.split_once(RELAY_SEGMENT)?;
    (registry::is_server_id(server_id)
        && forwarded.starts_with("/api/")
        && !forwarded.contains(".."))
    .then_some((server_id, forwarded))
}

/// Whether the relay forwards `forwarded`: only the endpoints another computer's agents may use,
/// and never another relay, so a request never chains from A through B to C.
///
/// `/api/gbotsRemote` names the session asking by its ids, which only this computer's gxserver
/// may vouch for, so it is sent by gxserver itself (gbots/computer/home.rs) and never relayed.
/// `/api/connectorsRemote` runs connector tools on the main computer's sign-ins after this
/// computer's own card and rules (connectors/main_computer/), so only gxserver itself sends it.
/// `/api/accountTokenRemote` puts a Claude login on the other computer or takes one away, which only
/// the user decides, in Settings here (accounts/long_token/), so an agent here never may.
/// `/api/settingsSyncExchange` writes the other computer's synced settings, owner-only ones
/// included, under this computer's peer token; gxserver's own sync sends it straight to the
/// other computer (settings_sync/exchange.rs), so an agent here never may (CDXC:Security
/// 2026-11-29 in server/route_http/dispatch.rs).
/// `/api/sendCoordinatorThreadNote` names the thread sending the note by its ids, which only the
/// gxserver of the computer it runs on vouches for (server/coordinator_remote_note.rs), so it is
/// never relayed either.
/// `/api/readRemoteThreadWait` hands back a thread's card (its question, screen notice and the
/// saved account names it offers) and makes the other computer watch that thread's screen; only
/// the coordinator's own gxserver reads it, for the coordinator's chat
/// (server/coordinator_remote_runtime.rs), so an agent here never may.
/// `/api/outsideAppCall` says which app outside Ghostex asks and what the user gave it, which only
/// this computer's gxserver may vouch for (outside_apps/elsewhere.rs).
/// `/api/repointRemoteCoordinatorThread` updates a remote thread's stored coordinator ref after a
/// coordinator handover on this computer; sent only by gxserver itself, never relayed by an agent.
pub(crate) fn relay_forwards(forwarded: &str) -> bool {
    !forwarded.starts_with(RELAY_ROUTE_PREFIX)
        && forwarded != super::probe::ENDPOINT
        && forwarded != crate::gbots::GBOTS_REMOTE_ENDPOINT
        && forwarded != crate::connectors::CONNECTORS_REMOTE_ENDPOINT
        && forwarded != crate::media::MEDIA_REMOTE_ENDPOINT
        && forwarded != crate::outside_apps::OUTSIDE_APP_CALL_ENDPOINT
        && forwarded != crate::accounts::long_token::ENDPOINT
        && forwarded != crate::settings_sync::EXCHANGE_ENDPOINT
        && forwarded != crate::coordinators::THREAD_NOTE_ENDPOINT
        && forwarded != crate::coordinators::READ_REMOTE_THREAD_WAIT_ENDPOINT
        && forwarded != crate::coordinators::REPOINT_REMOTE_THREAD_ENDPOINT
        && forwarded != crate::agents::subworker_links::SUBWORKER_SESSIONS_ENDPOINT
        && forwarded != crate::coordinators::FINISHED_WORKERS_ENDPOINT
        && super::scope::is_peer_allowed(forwarded)
}

/// Records the subworker another computer just made for an agent here, and republishes its opener.
fn note_subworker(
    opener: Option<&(crate::coordinators::SessionKey, crate::paths::GxserverPaths)>,
    call: &RelayCall,
    status: u16,
    body: &[u8],
) {
    let (Some((opener, paths)), Some(created)) = (
        opener,
        relay_watch::created_session(&call.forwarded, &call.server_id, status, body),
    ) else {
        return;
    };
    let Ok(db) = crate::storage::open_gxserver_database(paths) else {
        return;
    };
    let _ = crate::agents::subworker_links::add_subworker_link(
        &db,
        &call.server_id,
        &created.key(),
        opener,
        "",
    );
    let repository =
        crate::domain::DomainRepository::new(&db, call.state.metadata.server_id.as_str());
    let _ = crate::server::schedule_presentation_session_delta(
        &call.state,
        &db,
        &repository,
        &opener.0,
        &opener.1,
    );
}

/// The relay base a CLI sends every request of that computer to.
pub(crate) fn relay_base_url(local_base_url: &str, server_id: &str) -> String {
    format!("{local_base_url}{RELAY_ROUTE_PREFIX}{server_id}{RELAY_SEGMENT}")
}

/// Whether every currently available relay route (`Direct` and/or approved `Pair`/mesh) for
/// `(server_id, forwarded)` is in offline transport cooldown. Returns `false` if at least one
/// usable route is not in cooldown, so a direct-only failure never blocks callers that can still
/// reach the peer over a healthy approved pair/mesh link.
pub(crate) fn relay_in_cooldown(server_id: &str, forwarded: &str) -> bool {
    let direct = registry::find(server_id);
    let direct_ready = direct
        .as_ref()
        .is_some_and(|d| d.agent_access && d.waiting.is_none() && !d.base_url.is_empty());
    let direct_blocks_pair = direct
        .as_ref()
        .is_some_and(|d| !d.agent_access || d.waiting.is_some());
    let pair_ready = !direct_blocks_pair
        && super::pairs::allowed(forwarded)
        && registry::approved_links()
            .into_iter()
            .any(|p| p.server_id == server_id && p.agent_access);
    match (direct_ready, pair_ready) {
        (true, true) => {
            super::reachability::in_cooldown(server_id, super::reachability::Route::Direct)
                && super::reachability::in_cooldown(server_id, super::reachability::Route::Pair)
        }
        (true, false) => {
            super::reachability::in_cooldown(server_id, super::reachability::Route::Direct)
        }
        (false, true) => {
            super::reachability::in_cooldown(server_id, super::reachability::Route::Pair)
        }
        (false, false) => false,
    }
}

/// The two requests about a relayed call rather than for the other computer (relay_watch.rs).
fn relay_control(path: &str) -> Option<(&str, &str)> {
    let (server_id, control) = path
        .strip_prefix(RELAY_ROUTE_PREFIX)?
        .split_once(RELAY_SEGMENT)?;
    (registry::is_server_id(server_id) && matches!(control, "/status" | "/watchStart"))
        .then_some((server_id, control))
}

/// One relayed call, for its log line and its entry in relay_watch.rs.
///
/// CDXC:RemoteMachines 2026-11-28 WHY:
/// GitHub #789: relayed calls left no trace of how long they took or where they waited. A call the CLI stopped waiting for wrote nothing at all, because the request's own log line (`apiRequest`, server/http_dispatch.rs) is written by a future that ends with the connection. Each call now writes a `computerRelay` line when the other computer's answer arrives, from the thread that waited for it, which outlives the caller: the endpoint, the computer by its server id, the time taken and the outcome. A call that never got an answer, or took [`SLOW_RELAY_CALL_WARN_MS`], is always kept; a quick one (answered or refused) is routine, since `apiRequest` already records a failed status.
#[derive(Clone)]
struct RelayCall {
    state: Arc<AppState>,
    method: Method,
    forwarded: String,
    server_id: String,
    request_id: String,
    started_at: Instant,
    /// A chat read that waits on the other computer on purpose (`--wait-ms`).
    long_poll: bool,
    /// Whether relay_watch.rs holds an entry for it under `request_id`.
    tracked: bool,
}

impl RelayCall {
    fn finish(
        &self,
        status: u16,
        outcome: &'static str,
        code: Option<&str>,
        error: Option<String>,
        created_session: Option<relay_watch::CreatedSessionInfo>,
    ) {
        let duration_ms = self.started_at.elapsed().as_millis();
        let slow = !self.long_poll && duration_ms >= SLOW_RELAY_CALL_WARN_MS;
        let (level, log_error) = match outcome {
            "ok" | "remoteError" | "refused" if slow => (LogLevel::Warn, None),
            "ok" | "remoteError" | "refused" | "answeredHere" | "unreachableCooldown" => {
                (LogLevel::Info, None)
            }
            _ => (LogLevel::Error, code),
        };
        let _ = self.state.logger.log_routine(
            DiagnosticLogScenario::ApiRequests,
            GxserverLogInput {
                level,
                event: "computerRelay".to_string(),
                server_id: Some(self.state.metadata.server_id.clone()),
                request_id: Some(self.request_id.clone()),
                client: None,
                duration_ms: Some(duration_ms),
                error: log_error.map(str::to_string),
                details: Some(json!({
                    "method": self.method.as_str(),
                    "route": self.forwarded,
                    "targetServerId": self.server_id,
                    "outcome": outcome,
                    "statusCode": status,
                    "errorCode": code,
                })),
            },
        );
        if self.tracked {
            relay_watch::complete(
                &self.state,
                &self.request_id,
                CompletedRelayCall {
                    status,
                    outcome,
                    error,
                    created_session,
                },
            );
        }
    }

    /// A refusal made here, before anything left for the other computer.
    fn refuse(&self, status: StatusCode, code: &str, message: String) -> RoutedResponse {
        self.finish(
            status.as_u16(),
            "refused",
            Some(code),
            Some(message.clone()),
            None,
        );
        refusal(status, code, message, self.request_id.clone())
    }

    /// The other computer answered, or the call to it failed: what the caller is told, by the
    /// same code as before (`computerUnreachable`, which clients hold a send on:
    /// gx-chat-core session/computer.rs `holds_refusal`, held_sends.rs), now saying which side.
    fn finish_forward(
        &self,
        name: &str,
        result: &Result<(u16, Option<String>, Vec<u8>), ureq::Error>,
    ) -> Option<String> {
        let forwarded = &self.forwarded;
        match result {
            Ok((status, _, body)) => {
                let error = relay_watch::remote_error_message(*status, body);
                self.finish(
                    *status,
                    if error.is_some() { "remoteError" } else { "ok" },
                    error.as_ref().map(|_| "remoteError"),
                    error,
                    relay_watch::created_session(forwarded, &self.server_id, *status, body),
                );
                None
            }
            Err(error) => {
                let timed_out = matches!(error, ureq::Error::Timeout(_));
                let (outcome, message) = if crate::http_agent::never_connected(error) {
                    ("unreachable", unreachable_message(name))
                } else if timed_out {
                    (
                        "computerTimeout",
                        format!(
                            "{name} took {forwarded} but did not finish it in time. It may still be working on it, so check there before trying again."
                        ),
                    )
                } else {
                    (
                        "connectionLost",
                        format!(
                            "The connection to {name} dropped before it answered {forwarded}. It may still have done it, so check there before trying again."
                        ),
                    )
                };
                self.finish(
                    StatusCode::BAD_GATEWAY.as_u16(),
                    outcome,
                    Some("computerUnreachable"),
                    Some(message.clone()),
                    None,
                );
                Some(message)
            }
        }
    }
}

/// Forwards the request. The caller has already checked it carries this gxserver's own token: a
/// token another computer was given never relays onward. The other computer is reached with the
/// token it gave this one, which its gxserver limits to the same allowlist.
#[allow(clippy::too_many_arguments)]
#[crate::one_copy]
pub(crate) async fn relay(
    state: Arc<AppState>,
    method: Method,
    path: &str,
    query: Option<&str>,
    headers: HeaderMap,
    body: Body,
    request_id: String,
    caller: &Principal,
) -> RoutedResponse {
    match relay_control(path) {
        Some((server_id, "/status")) => {
            return relay_watch::handle_status(&method, caller, server_id, query, request_id).await;
        }
        Some((server_id, _)) => {
            return relay_watch::handle_watch_start(
                state, &method, caller, server_id, body, request_id,
            )
            .await;
        }
        None => {}
    }
    let paths = &state.paths;
    let server_id_here = state.metadata.server_id.as_str();
    let endpoint_path = Some(RELAY_ROUTE_PREFIX.to_string());
    let Some((server_id, forwarded)) = parse_relay_path(path) else {
        return refusal(
            StatusCode::NOT_FOUND,
            "notFound",
            format!("{path} is not a relay path."),
            request_id,
        );
    };
    let mut call = RelayCall {
        state: state.clone(),
        method: method.clone(),
        forwarded: forwarded.to_string(),
        server_id: server_id.to_string(),
        request_id: request_id.clone(),
        started_at: Instant::now(),
        long_poll: false,
        tracked: false,
    };
    if let Some(refusal) = crate::flow_agent::refused_elsewhere(&state, caller, forwarded) {
        return call.refuse(StatusCode::FORBIDDEN, "forbidden", refusal.into());
    }
    // A coordinator's calls about its own thread there are answered from this computer's record of
    // it, and nothing leaves (coordinator_calls.rs).
    if super::coordinator_calls::ANSWERED_HERE.contains(&forwarded) {
        if method != Method::POST {
            return call.refuse(
                StatusCode::METHOD_NOT_ALLOWED,
                "methodNotAllowed",
                format!("{forwarded} requires POST."),
            );
        }
        return answer_here(&call, caller, body, &request_id).await;
    }
    let board = forwarded == super::BOARD_ENDPOINT;
    if board {
        // The shared token file is also readable by local tools. Require a real
        // app session or paired device, even when no session header was supplied.
        if !matches!(caller, Principal::Owner { .. } | Principal::Device { .. }) {
            return call.refuse(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Ghostex couldn't verify your identity. Reopen the card and try again.".into(),
            );
        }
    } else if !relay_forwards(forwarded) {
        return call.refuse(
            StatusCode::FORBIDDEN,
            "forbidden",
            format!("Agents can't use {forwarded} on another computer."),
        );
    }
    // Capture the direct route's recovery epoch before looking up its current direct registration
    // so a late failure against a superseded tunnel cannot reopen direct cooldown after a fresh
    // registration.
    let direct_started_epoch =
        super::reachability::route_recovery_epoch(server_id, super::reachability::Route::Direct);
    let direct = registry::find(server_id);
    let pair = registry::approved_links()
        .into_iter()
        .find(|p| p.server_id == server_id);
    if pair.as_ref().is_some_and(|p| !p.agent_access) {
        return call.refuse(
            StatusCode::FORBIDDEN,
            "agentAccessOff",
            if super::mesh::checking(server_id) && !super::mesh::off(server_id) {
                super::mesh::CHECKING.into()
            } else {
                "Agent access is off for that computer in Settings › Devices.".into()
            },
        );
    }
    if pair.is_some() && direct.is_none() && !super::pairs::allowed(forwarded) {
        return call.refuse(
            StatusCode::FORBIDDEN,
            "notOverMesh",
            "Agents can only list, read, message and start chats on that computer. Do this on it, or connect it in Settings › Devices.".into(),
        );
    }
    let pair_allowed =
        pair.as_ref().is_some_and(|p| p.agent_access) && super::pairs::allowed(forwarded);
    let direct_ready = direct
        .as_ref()
        .is_some_and(|d| d.agent_access && d.waiting.is_none() && !d.base_url.is_empty());
    // Prefer a live direct SSH keep-alive tunnel over unpooled pair-route (which opens a fresh
    // TCP + mTLS 1.3 handshake on every call), falling back cleanly to pair-route if direct is
    // absent or fails to connect. If direct is registered as waiting or access-off, keep direct so
    // its refusal wording wins.
    let mut use_pair = !direct_ready
        && direct
            .as_ref()
            .is_none_or(|d| d.agent_access && d.waiting.is_none())
        && pair_allowed;
    let mut fallback_pair = direct_ready && pair_allowed;
    let Some(computer) = (if use_pair { pair } else { direct }) else {
        // Linked, but off just now: nothing for the user to set up.
        if let Some(name) = crate::remote_access::server_link_dialer::linked_name(paths, server_id)
        {
            return call.refuse(
                StatusCode::BAD_GATEWAY,
                "computerUnreachable",
                unreachable_message(&name),
            );
        }
        return call.refuse(
            StatusCode::NOT_FOUND,
            "computerNotConnected",
            "That computer isn't connected to this one. Open Settings > Devices (`ghostex settings open --tab remote`) so the user can connect it, then try again.".to_string(),
        );
    };
    call.tracked = relay_watch::track(&request_id, caller, server_id, &computer.name, forwarded);
    if let Some(message) = computer.waiting_message() {
        return call.refuse(StatusCode::FORBIDDEN, "approvalPending", message);
    }
    if !computer.agent_access {
        return call.refuse(
            StatusCode::FORBIDDEN,
            "agentAccessOff",
            access_off_message(&computer),
        );
    }
    if method != Method::POST && !(method == Method::GET && forwarded == "/api/health/server") {
        return call.refuse(
            StatusCode::METHOD_NOT_ALLOWED,
            "methodNotAllowed",
            format!("{forwarded} requires POST."),
        );
    }
    let bytes = match to_bytes(body, RELAY_BODY_LIMIT_BYTES).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return call.refuse(
                StatusCode::PAYLOAD_TOO_LARGE,
                "payloadTooLarge",
                format!(
                    "A request to another computer can be at most {RELAY_BODY_LIMIT_BYTES} bytes."
                ),
            );
        }
    };
    if board && !forwarded_body(&bytes).is_ok_and(|body| super::board_action(&body)) {
        return call.refuse(
            StatusCode::FORBIDDEN,
            "forbidden",
            "This action needs a full connection to the other computer.".into(),
        );
    }
    // Whose thread a session is only this computer knows (thread_scope.rs).
    let refused = {
        let db = crate::storage::open_gxserver_database(paths).ok();
        super::thread_scope::refusal(db.as_deref(), caller, server_id, forwarded, &bytes).or_else(
            || {
                super::thread_scope::create_marker_refusal(
                    caller,
                    server_id_here,
                    forwarded,
                    &bytes,
                )
            },
        )
    };
    if let Some(message) = refused {
        return call.refuse(StatusCode::FORBIDDEN, "forbidden", message.to_string());
    }
    // An agent's start asks for no more there than that computer would let it have.
    if !caller.is_users_own_caller() {
        let started = forwarded_body(&bytes).ok().and_then(|body| {
            crate::acp::approval::start_raise_refusal(
                forwarded,
                body.get("params")?.as_object()?,
                || user_acted::agents_start_refusal(&computer.name),
            )
        });
        if let Some(message) = started {
            return call.refuse(StatusCode::FORBIDDEN, "forbidden", message);
        }
    }
    let bypass_cooldown = !super::reachability::is_background_read_route(forwarded)
        || is_explicit_probe_request(forwarded, &bytes);
    if !bypass_cooldown {
        let direct_cooling =
            super::reachability::in_cooldown(server_id, super::reachability::Route::Direct);
        let pair_cooling =
            super::reachability::in_cooldown(server_id, super::reachability::Route::Pair);
        if use_pair {
            if pair_cooling {
                let message = unreachable_message(&computer.name);
                call.finish(
                    StatusCode::BAD_GATEWAY.as_u16(),
                    "unreachableCooldown",
                    Some("computerUnreachable"),
                    Some(message.clone()),
                    None,
                );
                return refusal(
                    StatusCode::BAD_GATEWAY,
                    "computerUnreachable",
                    message,
                    request_id,
                );
            }
        } else if direct_cooling {
            if fallback_pair && !pair_cooling {
                // Direct tunnel is in cooldown (e.g. from a direct-only Tray or Live Activity
                // poll failure), while an approved pair/mesh link is not: try pair directly
                // instead of fast-failing with 502.
                use_pair = true;
                fallback_pair = false;
            } else {
                let message = unreachable_message(&computer.name);
                call.finish(
                    StatusCode::BAD_GATEWAY.as_u16(),
                    "unreachableCooldown",
                    Some("computerUnreachable"),
                    Some(message.clone()),
                    None,
                );
                return refusal(
                    StatusCode::BAD_GATEWAY,
                    "computerUnreachable",
                    message,
                    request_id,
                );
            }
        } else if pair_cooling {
            // Direct is not in cooldown, while pair is: skip falling back to a cooling-down pair
            // route on a background read.
            fallback_pair = false;
        }
    }
    let bytes = match crate::free_computers::prepare_relay(
        &state,
        caller,
        server_id,
        &computer.name,
        forwarded,
        &bytes,
    )
    .await
    {
        Ok(Some(clean)) => clean.into(),
        Ok(None) => bytes,
        Err(message) => {
            return call.refuse(
                StatusCode::CONFLICT,
                crate::free_computers::NOT_FREE_CODE,
                message,
            )
        }
    };
    call.long_poll = is_long_poll(forwarded, &bytes);
    // An agent's message to another computer says who sent it before it leaves; the other
    // computer passes it on as it came (session_chat_send/sender_mark.rs). One of the user's own
    // callers' messages leaves marked as the user's (`userSend`), so the other computer records it
    // as theirs (quotes of earlier messages, chat_message_numbers.rs); nobody else's carries it.
    // The security log entry of a send as the user, written once the other computer took it.
    let mut as_user_log = None;
    let bytes = if forwarded == crate::session_chat_send::HELD_WITH_NEXT_ENDPOINT {
        // Who lists or withdraws a held note there is the session calling here, or no session.
        match stamped_sender(caller, &bytes) {
            Ok(stamped) => stamped.into(),
            Err(message) => {
                return call.refuse(StatusCode::BAD_REQUEST, "badRequest", message.to_string());
            }
        }
    } else if crate::session_chat_send::sender_mark::MESSAGE_ROUTES.contains(&forwarded) {
        match marked_message_body_logged(paths, server_id_here, server_id, caller, &bytes) {
            Ok((marked, log)) => {
                as_user_log = log;
                marked.into()
            }
            Err(message) => {
                return call.refuse(StatusCode::BAD_REQUEST, "badRequest", message.to_string());
            }
        }
    } else if forwarded == "/api/createAgentSession" {
        match marked_create_body(paths, server_id_here, server_id, caller, &bytes) {
            Ok((marked, log)) => {
                as_user_log = log;
                marked.into()
            }
            Err(message) => {
                return call.refuse(StatusCode::BAD_REQUEST, "badRequest", message.to_string());
            }
        }
    } else {
        bytes
    };
    // A session an agent here opens there is its subworker (agents/subworker_links/remote.rs).
    let mut subworker_opener = None;
    let bytes = {
        let marked = crate::storage::open_gxserver_database(paths)
            .ok()
            .and_then(|db| {
                crate::agents::subworker_links::mark_relayed_create(
                    &db,
                    server_id_here,
                    forwarded,
                    caller,
                    &bytes,
                )
            });
        match marked {
            Some((marked, opener)) => {
                subworker_opener = Some((opener, paths.clone()));
                marked.into()
            }
            None => bytes,
        }
    };
    // A message to a done thread of a coordinator here reopens it once the other computer took it
    // (coordinators/remote_threads.rs `reopen_messaged_remote_thread`), and a message from a local
    // lead to one of its remote linked workers arms `owedSince` (`agents/lead_links/remote.rs`).
    let reopen_target = (forwarded == "/api/sendSessionChatMessage" && is_chat_message(&bytes))
        .then(|| super::thread_scope::session_ids(&bytes))
        .flatten()
        .map(|(project_id, session_id)| {
            (
                (server_id.to_string(), project_id, session_id),
                crate::coordinators::now_iso(),
            )
        });
    let remote_lead_send_target = ((forwarded == "/api/sendSessionChatMessage"
        && is_chat_message(&bytes))
        || forwarded == "/api/queueSessionChatPrompt")
        .then(|| {
            let with_next = serde_json::from_slice::<serde_json::Value>(&bytes)
                .ok()
                .and_then(|body| {
                    body.pointer("/params/withNext")
                        .and_then(serde_json::Value::as_bool)
                })
                == Some(true);
            (!with_next)
                .then(|| super::thread_scope::session_ids(&bytes))
                .flatten()
        })
        .flatten()
        .map(|(project_id, session_id)| (server_id.to_string(), project_id, session_id));
    // The mark rides in a header only this relay sets, so an older sender's body can't pass it.
    let user_send = crate::session_chat_send::sender_mark::MESSAGE_ROUTES.contains(&forwarded)
        && crate::session_chat_send::sender_mark::is_users_caller(caller);
    let user_acted = caller.is_users_own_caller();
    let user_header = if board {
        Some(super::scope::BOARD_USER_HEADER)
    } else {
        relayed_user_header(forwarded, caller, user_send)
    };
    let protocol = header_text(&headers, GXSERVER_PROTOCOL_HEADER);
    let content_type = header_text(&headers, header::CONTENT_TYPE.as_str());
    let url = format!("{}{forwarded}", computer.base_url);
    let token = computer.token().to_string();
    let name = computer.name.clone();
    let blocking_call = call.clone();
    let blocking_name = name.clone();
    // Armed in the forwarding thread, so a caller that hangs up while the other computer takes
    // the message still leaves the Lead owed its report.
    let lead_send_note = remote_lead_send_target
        .clone()
        .map(|target| (target, paths.clone(), caller.clone()));
    // This thread waits for the other computer whether or not the caller still does, so the
    // call's log line and its watch (relay_watch.rs) are settled here, not in the request's
    // future, which ends when the caller hangs up.
    let outcome = tokio::task::spawn_blocking(move || {
        let call = blocking_call;
        let finish_pair = |call: &RelayCall,
                           bytes: &[u8],
                           subworker_opener: Option<&(
            crate::coordinators::SessionKey,
            crate::paths::GxserverPaths,
        )>,
                           lead_send_note: Option<(
            (String, String, String),
            crate::paths::GxserverPaths,
            Principal,
        )>| {
            if call.tracked {
                relay_watch::mark_forwarding(&call.request_id, true);
            }
            let result = send_over_link(&call.server_id, &call.forwarded, bytes, user_acted);
            if let Ok((status, _, body)) = &result {
                note_subworker(subworker_opener, call, *status, body);
            }
            match &result {
                Ok((status, _, body)) => {
                    let error = relay_watch::remote_error_message(*status, body);
                    call.finish(
                        *status,
                        if error.is_none() { "ok" } else { "remoteError" },
                        error.as_ref().map(|_| "remoteError"),
                        error,
                        relay_watch::created_session(
                            &call.forwarded,
                            &call.server_id,
                            *status,
                            body,
                        ),
                    );
                }
                Err(e) => call.finish(
                    502,
                    "unreachable",
                    Some("computerUnreachable"),
                    Some(e.to_string()),
                    None,
                ),
            }
            if let (Ok((status, _, _)), Some(((sid, pid, sess_id), paths, caller))) =
                (&result, lead_send_note)
            {
                if (200..300).contains(status) {
                    if let Ok(db) = crate::storage::open_gxserver_database(&paths) {
                        crate::agents::lead_links::note_remote_lead_send(
                            &db, &caller, &sid, &pid, &sess_id,
                        );
                    }
                }
            }
            Ok(result.map_err(|e| e.to_string()))
        };
        // The grant goes only to a listener of this account: the tunnel's port, once freed, could
        // be someone else's (ghostex_paths::loopback_owner).
        if use_pair {
            return finish_pair(&call, &bytes, subworker_opener.as_ref(), lead_send_note);
        }
        if let Err(foreign) = computer.check_listener(&url) {
            if fallback_pair {
                crate::remote_access::server_link_dialer::renew_early(&call.server_id);
                return finish_pair(&call, &bytes, subworker_opener.as_ref(), lead_send_note);
            }
            let message = foreign.to_string();
            call.finish(
                StatusCode::BAD_GATEWAY.as_u16(),
                "foreignListener",
                Some(ghostex_paths::loopback_owner::FOREIGN_LISTENER_CODE),
                Some(message.clone()),
                None,
            );
            return Err(message);
        }
        if call.tracked {
            relay_watch::mark_forwarding(&call.request_id, false);
        }
        let safe_read = is_safe_idempotent_read(&call.method, &call.forwarded);
        let timeout_override =
            direct_timeout_override(&call.forwarded, fallback_pair, safe_read, call.long_poll);
        let result = forward_with_timeout(
            &call.method,
            &url,
            &token,
            protocol.as_deref(),
            content_type.as_deref(),
            &call.request_id,
            user_header,
            Some(user_acted),
            bytes.to_vec(),
            timeout_override,
        );
        // A grant the other computer no longer knows (it restarted) or a tunnel that didn't answer:
        // a server link renews now, not at its next minute.
        if !matches!(&result, Ok((status, _, _)) if *status != 401) {
            crate::remote_access::server_link_dialer::renew_early(&call.server_id);
        }
        match &result {
            Ok((401, _, _)) if fallback_pair => {
                // Any HTTP reply proves the peer is reachable, and 401 fails before execution
                // (e.g. a restarted remote gxserver wiped in-memory grants), so falling back to
                // pair-route is safe even for writes.
                super::reachability::record_success(
                    &call.server_id,
                    super::reachability::Route::Direct,
                );
                return finish_pair(&call, &bytes, subworker_opener.as_ref(), lead_send_note);
            }
            Ok(_) => {
                // Any HTTP reply (including 4xx/5xx) proves the peer is reachable.
                super::reachability::record_success(
                    &call.server_id,
                    super::reachability::Route::Direct,
                );
            }
            Err(error) if crate::http_agent::never_connected(error) => {
                super::reachability::record_transport_failure(
                    &call.server_id,
                    super::reachability::Route::Direct,
                    direct_started_epoch,
                );
                if fallback_pair {
                    // Direct never connected (nothing was sent), so falling back to pair-route
                    // cannot double-deliver even a write.
                    return finish_pair(&call, &bytes, subworker_opener.as_ref(), lead_send_note);
                }
            }
            Err(_) if fallback_pair && safe_read => {
                // Direct accepted TCP but stalled or dropped mid-reply: safe to fall back to
                // pair-route because this endpoint is a pure, idempotent read (writes stay
                // strictly limited to `never_connected` + `401` so they never double-deliver).
                return finish_pair(&call, &bytes, subworker_opener.as_ref(), lead_send_note);
            }
            Err(_) => {}
        }
        match result {
            Ok(reply) => {
                // Apply the same snapshot privacy stripping (private sessionNote and credentials
                // in gitRemoteOriginUrl) regardless of whether direct or pair-route carried it.
                let reply = match super::link_reply::for_the_other_computer(&call.forwarded, reply)
                {
                    Ok(cleaned) => cleaned,
                    Err(error) => {
                        let message = error.to_string();
                        call.finish(
                            StatusCode::BAD_GATEWAY.as_u16(),
                            "remoteError",
                            Some("computerUnreachable"),
                            Some(message.clone()),
                            None,
                        );
                        return Ok(Err(message));
                    }
                };
                let (status, _, body) = &reply;
                note_subworker(subworker_opener.as_ref(), &call, *status, body);
                let error = relay_watch::remote_error_message(*status, body);
                call.finish(
                    *status,
                    if error.is_none() { "ok" } else { "remoteError" },
                    error.as_ref().map(|_| "remoteError"),
                    error,
                    relay_watch::created_session(&call.forwarded, &call.server_id, *status, body),
                );
                if let Some(((sid, pid, sess_id), paths, caller)) = lead_send_note {
                    if (200..300).contains(status) {
                        if let Ok(db) = crate::storage::open_gxserver_database(&paths) {
                            crate::agents::lead_links::note_remote_lead_send(
                                &db, &caller, &sid, &pid, &sess_id,
                            );
                        }
                    }
                }
                Ok(Ok(reply))
            }
            Err(error) => {
                let failure = call.finish_forward(&blocking_name, &Err(error));
                Ok(Err(failure.unwrap_or_default()))
            }
        }
    })
    .await;
    match outcome {
        Ok(Err(foreign)) => refusal(
            StatusCode::BAD_GATEWAY,
            ghostex_paths::loopback_owner::FOREIGN_LISTENER_CODE,
            foreign,
            request_id,
        ),
        Ok(Ok(Ok((status, content_type, body)))) => {
            // A rejected peer token isn't a failed sign-in on this desktop.
            if board && status == 401 {
                return refusal(
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "Reconnect the other computer and try again.".into(),
                    request_id,
                );
            }
            // Older peers reject the route with an agent-only explanation.
            if board
                && matches!(status, 403 | 404)
                && serde_json::from_slice::<serde_json::Value>(&body).is_ok_and(|v| {
                    v["message"]
                        .as_str()
                        .is_some_and(|m| m.contains(super::BOARD_ENDPOINT))
                })
            {
                return refusal(
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "Update Ghostex on the other computer or connect to it directly to change this card.".into(),
                    request_id,
                );
            }
            if let Some(log) = as_user_log {
                log.record(relayed_send_outcome(&name, status, &body));
            }
            if let Some((key, sent_at)) = reopen_target.filter(|_| (200..300).contains(&status)) {
                let (paths, caller) = (paths.clone(), caller.clone());
                let _ = tokio::task::spawn_blocking(move || {
                    let db = crate::storage::open_gxserver_database(&paths).ok()?;
                    crate::coordinators::reopen_messaged_remote_thread(&db, &key, &caller, &sent_at)
                        .ok()
                })
                .await;
            }
            let mut response = Response::new(Body::from(body));
            *response.status_mut() =
                StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
            if let Some(value) = content_type.and_then(|value| HeaderValue::from_str(&value).ok()) {
                response.headers_mut().insert(header::CONTENT_TYPE, value);
            }
            RoutedResponse {
                endpoint_path,
                response,
            }
        }
        Ok(Ok(Err(message))) => refusal(
            StatusCode::BAD_GATEWAY,
            "computerUnreachable",
            message,
            request_id,
        ),
        // The forwarding thread itself failed, so nothing above settled the call.
        Err(_) => {
            let message = format!(
                "This computer's Ghostex failed while passing {forwarded} on to {name}. Try again in a moment."
            );
            call.finish(
                StatusCode::BAD_GATEWAY.as_u16(),
                "internalError",
                Some("computerUnreachable"),
                Some(message.clone()),
                None,
            );
            refusal(
                StatusCode::BAD_GATEWAY,
                "computerUnreachable",
                message,
                request_id,
            )
        }
    }
}

fn unreachable_message(name: &str) -> String {
    format!("{name} didn't answer. Ghostex reconnects it on its own, so try again in a moment.")
}

/// One of [`super::coordinator_calls::ANSWERED_HERE`], answered on this computer.
async fn answer_here(
    call: &RelayCall,
    caller: &Principal,
    body: Body,
    request_id: &str,
) -> RoutedResponse {
    use super::coordinator_calls::{answer, Answer};
    let Ok(bytes) = to_bytes(body, 1024 * 1024).await else {
        return call.refuse(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payloadTooLarge",
            "This request is too large.".to_string(),
        );
    };
    let (state, caller) = (call.state.clone(), caller.clone());
    let (server_id, forwarded) = (call.server_id.clone(), call.forwarded.clone());
    let answered = tokio::task::spawn_blocking(move || {
        let db = crate::storage::open_gxserver_database(&state.paths).ok();
        answer(
            db.as_deref(),
            state.metadata.server_id.as_str(),
            &caller,
            &server_id,
            &forwarded,
            &bytes,
        )
    })
    .await;
    match answered {
        Ok(Answer::Result(result)) => {
            call.finish(StatusCode::OK.as_u16(), "answeredHere", None, None, None);
            routed_json(
                Some(RELAY_ROUTE_PREFIX.to_string()),
                StatusCode::OK,
                crate::protocol::rpc_success(request_id.to_string(), result),
            )
        }
        Ok(Answer::Refused(message)) => {
            call.refuse(StatusCode::FORBIDDEN, "forbidden", message.to_string())
        }
        Err(_) => call.refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internalError",
            "This computer's Ghostex failed while answering this request. Try again in a moment."
                .to_string(),
        ),
    }
}

/// A chat read that waits on the other computer on purpose (`read-session-chat --wait-ms`), so a
/// long one is not logged as slow.
fn is_long_poll(forwarded: &str, body: &[u8]) -> bool {
    forwarded == "/api/readSessionChat"
        && body.len() <= 64 * 1024
        && serde_json::from_slice::<serde_json::Value>(body)
            .ok()
            .and_then(|body| {
                body.pointer("/params/waitMs")
                    .and_then(|wait| wait.as_u64())
            })
            .is_some_and(|wait_ms| wait_ms > 0)
}

/// An explicit user- or wake-initiated liveness probe (`checkOnly: true` from chat Retry,
/// `probe: true` from desktop link selection or wake-check) that bypasses offline cooldown.
fn is_explicit_probe_request(forwarded: &str, body: &[u8]) -> bool {
    if body.len() > 64 * 1024 {
        return false;
    }
    let Ok(body) = serde_json::from_slice::<serde_json::Value>(body) else {
        return false;
    };
    match forwarded {
        "/api/listProjects" => body.pointer("/params/checkOnly") == Some(&json!(true)),
        "/api/readPresentationSnapshot" | crate::free_computers::READ_ENDPOINT => {
            body.pointer("/params/probe") == Some(&json!(true))
        }
        _ => false,
    }
}

/// Whether a relayed request is a pure, side-effect-free read that is safe to retry over an
/// approved pair/mesh link even after bytes may have been sent on a stalled or dropped direct
/// tunnel. Non-idempotent writes (`create*`, `send*`, `queue*`, `start*`, `watch*`, etc.) MUST
/// return `false` so they only fall back when direct never connected or returned HTTP 401.
fn is_safe_idempotent_read(method: &Method, forwarded: &str) -> bool {
    *method == Method::GET
        || forwarded == "/api/health/server"
        || forwarded == "/api/checkAgentSessionWrite"
        || forwarded == "/api/listCoordinators"
        || forwarded == crate::coordinators::agent_room::THREAD_ROOM_ENDPOINT
        || super::reachability::is_background_read_route(forwarded)
}

/// Tighter direct-tunnel timeout used only when an approved pair/mesh fallback is available for a
/// safe, non-long-poll read, so a direct tunnel that accepts TCP and stalls fails over to
/// pair-route within callers' 5 s budgets (`free_computers::peers::ANSWER_WITHIN`,
/// `accounts::reset_asks::peers::ANSWER_WITHIN`, desktop `linked.rs::TIMEOUT`).
fn direct_timeout_override(
    forwarded: &str,
    fallback_pair: bool,
    safe_read: bool,
    long_poll: bool,
) -> Option<Duration> {
    if !fallback_pair || !safe_read || long_poll {
        return None;
    }
    match forwarded {
        crate::free_computers::READ_ENDPOINT
        | crate::coordinators::agent_room::THREAD_ROOM_ENDPOINT
        | crate::accounts::reset_asks::READ_ENDPOINT
        | "/api/readPresentationSnapshot"
        | "/api/health/server" => Some(Duration::from_secs(2)),
        _ => Some(Duration::from_secs(10)),
    }
}

/// A chat message, not a raw key (`params.key`, send_http.rs), which never reopens a thread.
fn is_chat_message(body: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .is_some_and(|body| {
            body.pointer("/params/key")
                .is_none_or(serde_json::Value::is_null)
        })
}

/// Why nothing reaches `computer` while its Agent access is off, naming whose switch it is.
pub(crate) fn access_off_message(computer: &super::ConnectedComputer) -> String {
    match computer.off_by {
        Some(super::registry::OffBy::ThisComputer) | None => format!(
            "Agent access to {name} is off. Click {name} in Settings > Devices and turn on Agents can use it.",
            name = computer.name
        ),
        Some(super::registry::OffBy::OtherComputer) => format!(
            "{name} has Agent access for this computer turned off. It is turned back on in {name}'s Settings > Devices: click this computer there and turn on Agents can use it.",
            name = computer.name
        ),
    }
}

/// The header that tells the other computer one of the user's own callers here sent `forwarded`,
/// if any: a message's `userSend` mark (`user_send`), or a built-in extension switch the user
/// flips there (CDXC:Extensions 2026-12-03 in machine_extensions.rs) or a CLIProxyAPI hub setup or
/// Remote screen switch the user runs there (accounts/hub/setup/, remote_screen/switch.rs). Only this relay sets either.
pub(crate) fn relayed_user_header(
    forwarded: &str,
    caller: &Principal,
    user_send: bool,
) -> Option<&'static str> {
    if user_send {
        return Some(crate::session_chat_send::sender_mark::RELAYED_USER_SEND_HEADER);
    }
    if caller.is_users_own_caller()
        && matches!(
            forwarded,
            "/api/roleHandoff"
                | "/api/roleAddresses"
                | "/api/cleanup"
                | "/api/importCoordinatorWork"
        )
    {
        return Some(crate::coordinators::RELAYED_MANAGEMENT_HEADER);
    }
    if forwarded == crate::coordinators::RENAME_REMOTE_SESSION_ENDPOINT {
        if caller.is_users_own_caller() {
            return Some(crate::coordinators::RELAYED_RENAME_OWNER_HEADER);
        }
        if matches!(
            caller,
            Principal::Session {
                role: crate::security::SessionRole::Head,
                ..
            }
        ) {
            return Some(crate::coordinators::RELAYED_RENAME_CHIEF_HEADER);
        }
    }
    if crate::accounts::named_by::makes_chats(forwarded) {
        return caller
            .is_users_own_caller()
            .then_some(crate::accounts::named_by::RELAYED_HEADER);
    }
    (crate::machine_extensions::takes_relayed_user(forwarded)
        && crate::machine_extensions::may_switch(caller))
    .then_some(crate::machine_extensions::RELAYED_FROM_USER_HEADER)
}

/// Sends one call over the approved link to `server_id`. One link per call: a call that may have
/// arrived is never sent again another way (only a read is asked twice, older_link.rs).
pub(super) fn send_over_link(
    server_id: &str,
    path: &str,
    body: &[u8],
    user_acted: bool,
) -> anyhow::Result<super::pairs::Reply> {
    let name = || {
        super::find(server_id).map_or_else(
            || "the other computer".to_string(),
            |computer| computer.name,
        )
    };
    super::older_link::send_or_ask_for_update(path, body, name, |path, body| {
        if super::mesh::usable_link(server_id) {
            super::mesh::send(server_id, path, body, user_acted)
        } else {
            super::pairs::send(server_id, path, body, user_acted)
        }
    })
}

/// The `result` of a read over the approved link to `server_id`; `None` when it isn't linked, didn't
/// answer or refused.
pub(crate) fn read_over_link(
    server_id: &str,
    path: &str,
    params: serde_json::Value,
) -> Option<serde_json::Value> {
    let version = crate::constants::GXSERVER_PROTOCOL_VERSION;
    let body = serde_json::json!({ "params": params, "protocolVersion": version }).to_string();
    let (status, _, answer) = send_over_link(server_id, path, body.as_bytes(), false).ok()?;
    let mut answer: serde_json::Value = serde_json::from_slice(&answer).ok()?;
    (status == 200).then(|| answer["result"].take())
}

// A busy agent can take three five-minute waits to accept a message.
// Keep the extra minute the native chat client budgets for the answer.
fn post_timeout(url: &str) -> Duration {
    Duration::from_secs(if url.ends_with("/api/sendSessionChatMessage") {
        16 * 60
    } else {
        15 * 60
    })
}

#[test]
fn only_message_delivery_gets_the_busy_agent_budget() {
    assert_eq!(
        post_timeout("https://peer/api/sendSessionChatMessage"),
        Duration::from_secs(960)
    );
    assert_eq!(
        post_timeout("https://peer/api/readSessionChat"),
        Duration::from_secs(900)
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn forward(
    method: &Method,
    url: &str,
    token: &str,
    protocol: Option<&str>,
    content_type: Option<&str>,
    request_id: &str,
    user_header: Option<&'static str>,
    user_acted: Option<bool>,
    body: Vec<u8>,
) -> Result<(u16, Option<String>, Vec<u8>), ureq::Error> {
    forward_with_timeout(
        method,
        url,
        token,
        protocol,
        content_type,
        request_id,
        user_header,
        user_acted,
        body,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn forward_with_timeout(
    method: &Method,
    url: &str,
    token: &str,
    protocol: Option<&str>,
    content_type: Option<&str>,
    request_id: &str,
    user_header: Option<&'static str>,
    user_acted: Option<bool>,
    body: Vec<u8>,
    timeout_override: Option<Duration>,
) -> Result<(u16, Option<String>, Vec<u8>), ureq::Error> {
    let agent = crate::http_agent::answering_agent();
    let authorization = format!("Bearer {token}");
    let response = if *method == Method::GET {
        let mut request = agent
            .get(url)
            .header("authorization", &authorization)
            .header("x-request-id", request_id);
        if let Some(protocol) = protocol {
            request = request.header(GXSERVER_PROTOCOL_HEADER, protocol);
        }
        request
            .config()
            .timeout_global(Some(timeout_override.unwrap_or(Duration::from_secs(60))))
            .build()
            .call()?
    } else {
        let mut request = agent
            .post(url)
            .header("authorization", &authorization)
            .header("x-request-id", request_id)
            .header("content-type", content_type.unwrap_or("application/json"));
        if let Some(protocol) = protocol {
            request = request.header(GXSERVER_PROTOCOL_HEADER, protocol);
        }
        if let Some(header) = user_header {
            request = request.header(header, "1");
        }
        if let Some(acted) = user_acted {
            request = request.header(user_acted::HEADER, user_acted::header_value(acted));
        }
        // Long polls (`read-session-chat --wait-ms`) wait on the other computer, so the relay
        // leaves the time limit to the CLI that asked.
        request
            .config()
            .timeout_global(Some(timeout_override.unwrap_or_else(|| post_timeout(url))))
            .build()
            .send(&body[..])?
    };
    let status = response.status().as_u16();
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut response.into_body().into_reader(), &mut bytes)
        .map_err(ureq::Error::Io)?;
    Ok((status, content_type, bytes))
}

fn header_text(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

/// A message route's body as it leaves for the other computer: one of the user's own callers'
/// marked as theirs, an agent's session's signed. Refused unless it is a JSON object with an
/// object `params`, read with the same whitespace rule as the receiving gxserver
/// (`server/http_infra.rs`), so nothing reaches the other computer unmarked.
///
/// CDXC:ServerLinks 2026-11-20 FIX:
/// Fable's review of 809e881f4 found the relay passed a body it could not parse on untouched:
/// serde_json takes only space, tab, LF and CR around a document while the receiver trims every
/// Unicode space first, so an agent's body wrapped in a form feed or NBSP reached the other
/// computer neither signed nor stripped of `userSend`.
#[cfg(test)]
pub(crate) fn marked_message_body(
    paths: &crate::paths::GxserverPaths,
    server_id_here: &str,
    target_server_id: &str,
    caller: &Principal,
    bytes: &[u8],
) -> Result<Vec<u8>, &'static str> {
    marked_message_body_logged(paths, server_id_here, target_server_id, caller, bytes)
        .map(|(body, _)| body)
}

const NOT_A_MESSAGE: &str = "A message must be a JSON object with an object `params`.";

/// A forwarded body read as the receiving gxserver reads it (see `marked_message_body`).
fn forwarded_body(bytes: &[u8]) -> Result<serde_json::Value, &'static str> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| NOT_A_MESSAGE)?
        .trim();
    let body: serde_json::Value = serde_json::from_str(text).map_err(|_| NOT_A_MESSAGE)?;
    if !body.get("params").is_some_and(serde_json::Value::is_object) {
        return Err(NOT_A_MESSAGE);
    }
    Ok(body)
}

/// Whether the other computer's answer to a relayed send says it went through: a success status
/// and not `ok: false`; otherwise why not (its message, or the status).
fn relayed_send_outcome(computer: &str, status: u16, body: &[u8]) -> Result<(), String> {
    let answer = serde_json::from_slice::<serde_json::Value>(body).ok();
    let refused = answer
        .as_ref()
        .is_some_and(|answer| answer.get("ok") == Some(&serde_json::Value::Bool(false)));
    if (200..300).contains(&status) && !refused {
        return Ok(());
    }
    Err(answer
        .as_ref()
        .and_then(|answer| answer.get("message").or_else(|| answer.get("error")))
        .and_then(serde_json::Value::as_str)
        .map(|message| format!("{computer}: {message}"))
        .unwrap_or_else(|| format!("{computer} answered {status}.")))
}

/// `marked_message_body`, with the security log entry of a send as the user, for the relay to
/// write once the other computer took it.
fn marked_message_body_logged(
    paths: &crate::paths::GxserverPaths,
    server_id_here: &str,
    target_server_id: &str,
    caller: &Principal,
    bytes: &[u8],
) -> Result<(Vec<u8>, Option<AsUserLog>), &'static str> {
    let mut body = forwarded_body(bytes)?;
    let params = body
        .get_mut("params")
        .and_then(|params| params.as_object_mut())
        .ok_or(NOT_A_MESSAGE)?;
    crate::session_chat_send::sender_mark::mark_relayed_send(caller, params);
    stamp_sender(caller, params);
    // `--as-user --computer`: the other computer drops `via`, so the label and the security log
    // entry are written here, as for a chat on this computer (Fable's review of 809e881f4).
    let via = params
        .remove("via")
        .and_then(|value| value.as_str().map(str::to_string));
    let log = crate::session_chat_send::sender_mark::label_as_user_send(
        target_server_id,
        caller,
        via.as_deref(),
        params,
    )
    .map(|(_, log)| log);
    if let Principal::Session {
        project_id,
        session_id,
        ..
    } = caller
    {
        crate::session_chat_send::sender_mark::sign_agent_message(
            paths,
            server_id_here,
            project_id,
            session_id,
            params,
        );
    }
    Ok((serde_json::to_vec(&body).map_err(|_| NOT_A_MESSAGE)?, log))
}

/// A coordinator create for another computer: its first request is labelled as the user's, or
/// signed as the calling agent's, here before it leaves
/// (sender_mark.rs `label_coordinator_first_request`), since the other computer strips `via` from
/// a peer and holds no record of this computer's sessions.
///
/// CDXC:Security 2026-11-20 WHY (Fable's review of 4e4dbf7c6): `agents send --as-user
/// --main-coordinator --computer <name> --if-none create` lost its label and log entry, and an
/// agent's create went there unsigned.
fn marked_create_body(
    paths: &crate::paths::GxserverPaths,
    server_id_here: &str,
    target_server_id: &str,
    caller: &Principal,
    bytes: &[u8],
) -> Result<(Vec<u8>, Option<AsUserLog>), &'static str> {
    let mut body = forwarded_body(bytes)?;
    let params = body
        .get_mut("params")
        .and_then(|params| params.as_object_mut())
        .ok_or(NOT_A_MESSAGE)?;
    let log = crate::session_chat_send::sender_mark::label_coordinator_first_request(
        paths,
        server_id_here,
        target_server_id,
        caller,
        params,
    );
    Ok((serde_json::to_vec(&body).map_err(|_| NOT_A_MESSAGE)?, log))
}

/// Names the calling session as the sender (`senderProjectId`, `senderSessionId`) and drops any
/// the request carried: the other computer takes a held note's sender from these
/// (session_chat_send/with_next.rs `HeldSender`), so only the relay may say them.
///
/// CDXC:Security 2026-11-20 WHY (Fable's re-review of #677): an agent here could claim another
/// session here and withdraw its held notes there, or have its "Not delivered" go to that session.
fn stamp_sender(caller: &Principal, params: &mut serde_json::Map<String, serde_json::Value>) {
    params.remove("senderProjectId");
    params.remove("senderSessionId");
    if let Principal::Session {
        project_id,
        session_id,
        ..
    } = caller
    {
        params.insert("senderProjectId".to_string(), json!(project_id));
        params.insert("senderSessionId".to_string(), json!(session_id));
    }
}

/// [`stamp_sender`] on a request that is not a message (`/api/heldWithNext`).
fn stamped_sender(caller: &Principal, bytes: &[u8]) -> Result<Vec<u8>, &'static str> {
    const NOT_A_REQUEST: &str = "A request must be a JSON object with an object `params`.";
    let mut body: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| NOT_A_REQUEST)?;
    let params = body
        .get_mut("params")
        .and_then(|params| params.as_object_mut())
        .ok_or(NOT_A_REQUEST)?;
    stamp_sender(caller, params);
    serde_json::to_vec(&body).map_err(|_| NOT_A_REQUEST)
}

pub(crate) fn refusal(
    status: StatusCode,
    error: &str,
    message: String,
    request_id: String,
) -> RoutedResponse {
    routed_json(
        Some(RELAY_ROUTE_PREFIX.to_string()),
        status,
        rpc_error(error, message, Some(request_id)),
    )
}

/// A refusal for a token another computer holds, written for the agent on that computer.
pub(crate) fn peer_refusal(error: &str, message: String, request_id: String) -> RoutedResponse {
    RoutedResponse {
        endpoint_path: None,
        response: json_response(
            StatusCode::FORBIDDEN,
            json!({
                "ok": false,
                "error": error,
                "message": message,
                "requestId": request_id,
            }),
        ),
    }
}
