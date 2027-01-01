use super::*;
use crate::auth::{authenticate_socket, bearer_token, DeviceSocket};
use crate::session_chat_follower::{
    subscribe_session_chat_follower, unsubscribe_session_chat_follower,
};
use std::sync::RwLock;

pub(crate) async fn handle_events(
    State(state): State<Arc<AppState>>,
    ws: std::result::Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
) -> Response<Body> {
    let arrived = std::time::Instant::now();
    let request_id = request_id(&headers);
    let Ok(ws) = ws else {
        let message = if method == Method::OPTIONS {
            format!("{} is not a gxserver HTTP endpoint.", uri.path())
        } else {
            format!(
                "No gxserver endpoint for {} {}.",
                method.as_str(),
                uri.path()
            )
        };
        let mut response = json_response(
            StatusCode::NOT_FOUND,
            rpc_error("notFound", message, Some(request_id)),
        );
        apply_cors_headers(&headers, &mut response, &state.config);
        return response;
    };
    /*
    CDXC:StateSync 2026-06-14-20:37:
    Browser WebSocket clients cannot set Authorization headers, so Rust keeps the TypeScript authToken query option and protocolVersion query/header gate for /api/events.

    CDXC:ServerApi 2026-06-22-04:10:
    Plain HTTP requests to the WebSocket-only event path must keep the TypeScript JSON `notFound` envelope. Do not expose Axum WebSocket extractor rejection bodies because clients rely on gxserver's product/protocol/requestId error shape.
    */
    let query_token = query_value(&uri, "authToken");
    let authentication = bearer_token(&headers)
        .into_iter()
        .chain(query_token.as_deref())
        .find_map(|token| {
            authenticate_socket(
                token,
                &state.auth_token,
                &state.device_api_tokens,
                &state.security.session_tokens,
            )
            .ok()
        });
    let authorized = authentication.is_some();
    // A Ghostex Collab share token opens one chat's stream and nothing else
    // (server/src/collab_shim/registry.rs); the Collab component is the only holder.
    let share_scope = (!authorized)
        .then(|| {
            query_token
                .as_deref()
                .and_then(crate::collab_shim::registry::authorize_token)
        })
        .flatten()
        .map(|share| (share.project_id, share.session_id));
    if !authorized && share_scope.is_none() {
        return json_response(
            StatusCode::UNAUTHORIZED,
            rpc_error(
                "unauthorized",
                "gxserver auth token is required for this endpoint.",
                Some(request_id),
            ),
        );
    }
    let protocol_version = read_protocol_version(&headers, &uri, None);
    if !is_expected_protocol_version(protocol_version.as_ref()) {
        return json_response(
            StatusCode::UPGRADE_REQUIRED,
            protocol_mismatch_error(protocol_version, Some(request_id)),
        );
    }
    let mode = EventStreamMode::from_query(query_value(&uri, "stream").as_deref());
    if share_scope.is_some() && mode != EventStreamMode::SessionChat {
        return json_response(
            StatusCode::FORBIDDEN,
            rpc_error(
                "forbidden",
                "A guest can only follow the chat that was shared.",
                Some(request_id),
            ),
        );
    }
    // Deflated frames only for a client that asked (`linkCompression`, link_compression.rs).
    let deflate = query_value(&uri, "encoding").as_deref() == Some("deflate");
    // The lineup the client already holds, so the socket need not start with it (agent_model_catalog.rs).
    let catalog_revision = query_value(&uri, "catalogRevision");
    // Long tool outputs cut for a phone that asked (session_chat_tool_outputs.rs).
    let cut_outputs = query_value(&uri, "toolOutputs").as_deref() == Some("cut");
    // Project icons by ref on the sessions list for a phone that asked (sessions/icon_refs.rs).
    let asks = |key: &str| query_value(&uri, key).as_deref() == Some("1");
    let list_shape = super::sessions_list_stream::SummaryShape {
        icon_refs: asks("iconRefs"),
        chosen_icon_refs: asks("chosenIconRefs"),
        recent_preview: asks("recentPreview"),
        flow_lanes: asks("flowLanes"),
    };
    // The list the phone still holds, so it gets only what changed (sessions_list_history.rs).
    let list_position = query_value(&uri, "listPosition")
        .and_then(|value| super::sessions_list_history::ListPosition::from_query(&value));
    let first_messages = first_messages(query_value(&uri, "first").as_deref());
    // The sign-in page's address and its sign-in id go to sockets on the main token or the owner's
    // session from outside a Ghostex pane, and to the owner's paired phones (a device token that
    // names its phone), Q216 in gx-chat-core questions/sign_in.rs. That includes the owner's other
    // desktop over an SSH tunnel, whose chat core hides the link itself. Collab guests, agent
    // sessions and connected computers' agents don't get it.
    let paired_phone = authentication
        .as_ref()
        .and_then(Option::as_ref)
        .is_some_and(|device| !device.device_id().is_empty());
    let sign_in_link = share_scope.is_none()
        && (paired_phone
            || bearer_token(&headers)
                .into_iter()
                .chain(query_token.as_deref())
                .any(|token| {
                    crate::auth::is_expected_gxserver_auth_token(token, &state.auth_token)
                        || state.security.session_tokens.is_owner_session(token)
                }))
        && !headers.contains_key(crate::audit::CALLER_SESSION_HEADER);
    // A phone that logs its connections names each one (phone_net_log/timings.rs).
    let net_link = authentication
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|device| {
            crate::phone_net_log::PhoneLinkTimings::new(
                &state.paths,
                device.device_id(),
                query_value(&uri, "netLink"),
                super::phone_link_log::stream_name(mode),
                arrived,
            )
        })
        .map(Arc::new);
    if let Some(link) = &net_link {
        link.signed_in();
    }
    ws.on_upgrade(move |socket| {
        handle_event_socket_scoped(
            socket,
            state,
            mode,
            share_scope,
            SocketOptions {
                deflate,
                catalog_revision,
                cut_outputs,
                list_shape,
                list_position,
                first_messages,
                sign_in_link,
                net_link,
            },
            authentication.flatten(),
        )
    })
}

/// What a client asked of its event socket in the query: deflated frames (`encoding=deflate`), the
/// model catalog it holds (`catalogRevision=`), cut tool outputs (`toolOutputs=cut`), project icons
/// by ref on the sessions list (`iconRefs=1`) and what else that list has, and whether the socket gets a chat's sign-in page
/// address and sign-in id (`sign_in_link`).
#[derive(Default)]
pub(crate) struct SocketOptions {
    pub(crate) deflate: bool,
    pub(crate) catalog_revision: Option<String>,
    pub(crate) cut_outputs: bool,
    pub(crate) list_shape: super::sessions_list_stream::SummaryShape,
    pub(crate) list_position: Option<super::sessions_list_history::ListPosition>,
    /// What the client would send as soon as the socket is open (`first=`).
    pub(crate) first_messages: std::collections::VecDeque<Message>,
    pub(crate) sign_in_link: bool,
    pub(crate) net_link: Option<Arc<crate::phone_net_log::PhoneLinkTimings>>,
}

/// The most messages and characters `first=` may bring; a client sends the rest once it is open.
const MAX_FIRST_MESSAGES: usize = 16;
const MAX_FIRST_CHARS: usize = 8 * 1024;

/// The client's first messages out of the socket's own request, a JSON array, so a chat is
/// subscribed one round trip sooner than by a message sent once the socket is open. They are
/// handled exactly as if they had come over the socket, a Collab guest's limits included.
fn first_messages(value: Option<&str>) -> std::collections::VecDeque<Message> {
    let Some(value) = value.filter(|value| value.len() <= MAX_FIRST_CHARS) else {
        return Default::default();
    };
    match serde_json::from_str::<Value>(value) {
        Ok(Value::Array(messages)) if messages.len() <= MAX_FIRST_MESSAGES => messages
            .iter()
            .filter(|message| message.is_object())
            .map(|message| Message::Text(message.to_string().into()))
            .collect(),
        _ => Default::default(),
    }
}

/// What one `/api/events` socket carries, picked by its `stream` query value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EventStreamMode {
    /// The whole hub plus the subscription commands (sidebar, presentation, renderers).
    Full,
    /// Subscribed session chat frames and the model catalog (CDXC:StateSync 2026-09-13 below).
    SessionChat,
    /// Feed changes, approval and switch requests, meter invalidations and lifecycle.
    Notifications,
    /// The phone's sessions list, pushed (sessions_list_stream.rs), and the daemon's start and stop.
    SessionsList,
    /// Freefall live state updates (`freefallStateChanged`) and the daemon's start and stop.
    Freefall,
}

impl EventStreamMode {
    pub(crate) fn from_query(stream: Option<&str>) -> Self {
        match stream {
            Some(ghostex_gx_protocol::GXSERVER_EVENTS_STREAM_SESSION_CHAT) => Self::SessionChat,
            Some(ghostex_gx_protocol::GXSERVER_EVENTS_STREAM_NOTIFICATIONS) => Self::Notifications,
            Some(ghostex_gx_protocol::GXSERVER_EVENTS_STREAM_SESSIONS_LIST) => Self::SessionsList,
            Some(crate::freefall::EVENTS_STREAM_FREEFALL) => Self::Freefall,
            _ => Self::Full,
        }
    }

    /// Whether a client on this stream can have a chat on screen, so Auto Sleep reckons with it
    /// (`GxserverEventHub::viewer_count`). Notification and Freefall sockets carry no chat and no
    /// list: a phone keeps a notification socket per paired computer just to hear about news, and
    /// a Freefall socket carries only Freefall state while the voice drawer is open.
    pub(crate) fn can_show_chats(self) -> bool {
        !matches!(self, Self::Notifications | Self::Freefall)
    }
}

/// CDXC:Notifications 2026-10-31 WHY:
/// The phone keeps one socket open per paired computer only to learn when to reread the notification feed; on the full hub it would receive every presentation delta and catalog frame over its SSH forward. A notification socket gets the handshake, `notificationFeedChanged` and the daemon's start and stop, and its client commands are ignored, so a subscription cannot start a presentation snapshot or a chat follower on it. It shares the bounded client queue and overflow disconnect of every event socket.
/// SEE-ALSO: `GXSERVER_EVENTS_STREAM_NOTIFICATIONS` in packages/gx-protocol/src/lib.rs, `ENDPOINT_CAPABILITIES` in server/src/cli.rs.
/// CDXC:Security 2026-11-20 FIX: an approval request made, approved, denied or lapsed here (`approvalRequestsChanged`) passes too, so the phone shows a live card for it (apps/mobile/app/src/security/approvalAlerts.ts) instead of only on that computer's Approvals page; every full event socket gets the same frame already. A phone from before it ignores frames it doesn't know.
fn notification_event_matches(event: &Value) -> bool {
    // Only a computer answers these, and a phone reads its own on its page
    // (CDXC:RemotePairing 2026-12-25 in connected_computers/mesh/requests.rs).
    if event["request"]["action"] == "meshChange" {
        return false;
    }
    matches!(
        event.get("type").and_then(Value::as_str),
        Some(
            crate::notification_feed::NOTIFICATION_FEED_CHANGED_EVENT_TYPE
                // The phone reads the Inbox of every project again.
                | crate::inbox_list::INBOX_CHANGED_EVENT_TYPE
                | crate::server::security_http::APPROVALS_CHANGED_EVENT_TYPE
                | ghostex_gx_protocol::SWITCH_REQUEST_EVENT_TYPE
                // The phone refreshes visible meters without receiving any login data.
                | "accountMetersChanged"
                // Additive: lets Devices/Computer screens follow Remote screen state without
                // opening the unfiltered hub (`remoteScreenStatePush`); older phones ignore it.
                | "remoteScreenStateChanged"
                | "serverStarted"
                | "serverStopping"
        )
    )
}

/// Narrows `remoteScreenStateChanged` on `/api/events?stream=notifications` to its type and
/// standard frame header (`protocolVersion`, `serverId`), matching `notificationFeedChanged` and
/// `accountMetersChanged`. Notification-feed listeners re-read `/api/remoteScreenStatus` when
/// interested, so viewer names, allowed devices and window titles never travel on the background
/// feed socket. Full event sockets still receive the complete status payload.
fn notification_stream_event(event: crate::events::EventPayload) -> crate::events::EventPayload {
    if event.get("type").and_then(Value::as_str) != Some("remoteScreenStateChanged") {
        return event;
    }
    let mut minimal = Map::new();
    minimal.insert("type".to_string(), Value::from("remoteScreenStateChanged"));
    if let Some(protocol_version) = event.get("protocolVersion").cloned() {
        minimal.insert("protocolVersion".to_string(), protocol_version);
    }
    if let Some(server_id) = event.get("serverId").cloned() {
        minimal.insert("serverId".to_string(), server_id);
    }
    Value::Object(minimal).into()
}

/// The daemon's start and stop, which every narrow stream passes so a client redials in time.
fn daemon_lifecycle_event(event: &Value) -> bool {
    matches!(
        event.get("type").and_then(Value::as_str),
        Some("serverStarted" | "serverStopping")
    )
}

fn freefall_event_matches(event: &Value) -> bool {
    matches!(
        event.get("type").and_then(Value::as_str),
        Some(crate::freefall::STATE_CHANGED_EVENT_TYPE | "serverStarted" | "serverStopping")
    )
}

pub(crate) async fn handle_terminal(
    State(state): State<Arc<AppState>>,
    ws: std::result::Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
) -> Response<Body> {
    let Ok(ws) = ws else {
        let request_id = request_id(&headers);
        let message = if method == Method::OPTIONS {
            format!("{} is not a gxserver HTTP endpoint.", uri.path())
        } else {
            format!(
                "No gxserver endpoint for {} {}.",
                method.as_str(),
                uri.path()
            )
        };
        let mut response = json_response(
            StatusCode::NOT_FOUND,
            rpc_error("notFound", message, Some(request_id)),
        );
        apply_cors_headers(&headers, &mut response, &state.config);
        return response;
    };
    let terminal_state = TerminalWsState {
        auth_token: state.auth_token.clone(),
        device_api_tokens: state.device_api_tokens.clone(),
        owner_sessions: state.security.session_tokens.clone(),
        base_url: format!(
            "http://{}:{}",
            state.config.listeners.local.host, state.config.listeners.local.port
        ),
        paths: state.paths.clone(),
        server_id: state.metadata.server_id.clone(),
        client_presence: state.client_presence.clone(),
    };
    ws.on_upgrade(move |socket| handle_terminal_socket(socket, uri, terminal_state))
}

pub(crate) async fn handle_event_socket(
    socket: WebSocket,
    state: Arc<AppState>,
    mode: EventStreamMode,
) {
    handle_event_socket_scoped(socket, state, mode, None, SocketOptions::default(), None).await
}

/// `only` keeps the socket to one chat: a Ghostex Collab guest's stream.
#[crate::one_copy]
pub(crate) async fn handle_event_socket_scoped(
    socket: WebSocket,
    state: Arc<AppState>,
    mode: EventStreamMode,
    only: Option<(String, String)>,
    options: SocketOptions,
    device_socket: Option<DeviceSocket>,
) {
    let SocketOptions {
        deflate,
        catalog_revision,
        cut_outputs,
        list_shape,
        list_position,
        mut first_messages,
        sign_in_link,
        net_link,
    } = options;
    if let Some(link) = &net_link {
        link.socket_open();
    }
    let sender_net_link = net_link.clone();
    let guest = only.is_some();
    let (mut socket_sender, mut socket_receiver) = socket.split();
    let (outbound_tx, mut outbound_rx) = state.event_hub.client_channel();
    let mut broadcast_rx = state.event_hub.subscribe();
    let _client_socket = state.event_hub.client_socket_opened();
    let _viewer = mode
        .can_show_chats()
        .then(|| state.event_hub.viewer_opened());
    let chat_filter =
        (mode == EventStreamMode::SessionChat).then(|| Arc::new(RwLock::new(HashSet::new())));
    if outbound_tx
        .try_send(json!({
            "protocolVersion": GXSERVER_PROTOCOL_VERSION,
            "serverId": state.metadata.server_id.clone(),
            "type": "eventStreamReady",
        }))
        .is_err()
    {
        return;
    }
    // The connecting client gets the effective lineup from boot, not only
    // after the first poll succeeds (agent_model_catalog.rs).
    if !matches!(
        mode,
        EventStreamMode::Notifications | EventStreamMode::SessionsList | EventStreamMode::Freefall
    ) {
        if let Some(event) = crate::agent_model_catalog::connect_event(
            &state.metadata.server_id,
            catalog_revision.as_deref(),
        ) {
            if outbound_tx.try_send(event).is_err() {
                return;
            }
        }
    }
    let _freefall_watcher =
        (mode == EventStreamMode::Freefall).then(|| state.event_hub.freefall_opened());
    if mode == EventStreamMode::Freefall {
        let snapshot = crate::freefall::current_state_frame(&state).await;
        if outbound_tx.try_send(snapshot).is_err() {
            return;
        }
    }
    /*
    Direct client events (including the subscription snapshot) and hub
    broadcasts must enter one FIFO before socket delivery. A separate unbiased
    select over two ready receivers can send revision R+1 before an already
    queued snapshot R. Forward broadcasts into the client queue instead; while
    a snapshot is built they wait in `forward_broadcast`, so a later revision
    cannot enter this queue first.
    */
    let broadcast_outbound_tx = outbound_tx.clone();
    let broadcast_filter = chat_filter.clone();
    let mut broadcast_shutdown_rx = state.shutdown_tx.subscribe();
    let broadcast_task = tokio::spawn(async move {
        let forward_event = |event: crate::events::EventPayload| -> bool {
            if let Some(filter) = &broadcast_filter {
                if !chat_event_matches(filter, &event) {
                    return true;
                }
            }
            if mode == EventStreamMode::Notifications && !notification_event_matches(&event) {
                return true;
            }
            if mode == EventStreamMode::SessionsList && !daemon_lifecycle_event(&event) {
                return true;
            }
            if mode == EventStreamMode::Freefall && !freefall_event_matches(&event) {
                return true;
            }
            let event = if mode == EventStreamMode::Notifications {
                notification_stream_event(event)
            } else {
                event
            };
            broadcast_outbound_tx.forward_broadcast(event).is_ok()
        };
        loop {
            let received = tokio::select! {
                biased;
                received = broadcast_rx.recv() => received,
                _ = broadcast_shutdown_rx.recv() => {
                    while let Ok(event) = broadcast_rx.try_recv() {
                        if !forward_event(event) {
                            break;
                        }
                    }
                    break;
                }
            };
            match received {
                Ok(event) => {
                    if !forward_event(event) {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    /*
                    A lagged hub receiver has already lost ordered events.
                    Trigger the same explicit disconnect as a full client FIFO
                    so the client resubscribes from an authoritative snapshot.
                    */
                    broadcast_outbound_tx.signal_overflow();
                    break;
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    let thread_patches = super::chat_frame_dedupe::ThreadPatchOptIn::default();
    let sender_thread_patches = thread_patches.clone();
    // Bounded pending control queue for `unsubscribeSessionChat` -> `ChatFrameMemory::prune`.
    // Matches the bounded event queue so a stalled reader flooding unsubscribe commands cannot
    // accumulate unbounded strings in RAM; overflow terminates via the existing overflow path.
    const CHAT_FRAME_PRUNE_QUEUE_CAPACITY: usize = 256;
    let (chat_frame_prune_tx, mut chat_frame_prune_rx) =
        tokio::sync::mpsc::channel::<(String, String)>(CHAT_FRAME_PRUNE_QUEUE_CAPACITY);
    // A paired phone's socket is pinged and its end logged (phone_link_log.rs).
    let phone = device_socket.is_some();
    let opened_at = std::time::Instant::now();
    let send_failed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let sender_send_failed = send_failed.clone();
    let send_events = async move {
        // Unchanged heavy side fields stay out of state frames, and a client that asked gets thread
        // list patches (chat_frame_dedupe.rs).
        let mut chat_frames = super::chat_frame_dedupe::ChatFrameMemory::new(sender_thread_patches);
        let mut deflater = deflate.then(super::link_compression::FrameDeflater::new);
        let mut ping = phone.then(|| {
            let every = super::phone_link_log::PHONE_PING_EVERY;
            tokio::time::interval_at(tokio::time::Instant::now() + every, every)
        });
        let mut prune_open = true;
        loop {
            let event = tokio::select! {
                biased;
                event = outbound_rx.recv() => match event {
                    Some(event) => event,
                    None => {
                        let _ = socket_sender.send(Message::Close(None)).await;
                        break;
                    }
                },
                pruned = chat_frame_prune_rx.recv(), if prune_open => match pruned {
                    Some(chat) => {
                        chat_frames.prune(&chat);
                        continue;
                    }
                    None => {
                        prune_open = false;
                        continue;
                    }
                },
                _ = async {
                    match ping.as_mut() {
                        Some(ping) => {
                            ping.tick().await;
                        }
                        None => std::future::pending::<()>().await,
                    }
                } => {
                    if socket_sender.send(Message::Ping(Default::default())).await.is_err() {
                        sender_send_failed.store(true, std::sync::atomic::Ordering::Relaxed);
                        break;
                    }
                    continue;
                }
            };
            let event = if cut_outputs {
                crate::session_chat_tool_outputs::cut_frame(event)
            } else {
                event
            };
            let event = if sign_in_link {
                event
            } else {
                crate::session_chat_agent_sign_in::frame_without_link(event)
            };
            let event = if guest {
                let event = crate::session_chat_agent_sign_in::frame_for_guest(event);
                crate::owner_asks::frame_for_guest(crate::secret_requests::frame_for_guest(event))
            } else {
                event
            };
            let event = chat_frames.pass(event);
            let timed = sender_net_link.as_ref().map(|link| {
                let kind = event
                    .get("type")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                (link, kind, event.text().len())
            });
            let mut left = timed.as_ref().map_or(0, |(_, _, bytes)| *bytes);
            let sent = match deflater.as_mut() {
                Some(deflater) => match deflater.frame(&event.text()) {
                    Some(bytes) => {
                        left = bytes.len();
                        socket_sender.send(Message::Binary(bytes.into())).await
                    }
                    None => break,
                },
                None => send_event_message(&mut socket_sender, event).await,
            };
            if sent.is_err() {
                sender_send_failed.store(true, std::sync::atomic::Ordering::Relaxed);
                break;
            }
            if let Some((link, kind, bytes)) = timed {
                link.frame_sent(kind.as_deref(), bytes, left);
            }
        }
    };
    let sender_revoked = DeviceSocket::revoked(device_socket.as_ref());
    let sender_task = tokio::spawn(async move {
        tokio::select! {
            biased;
            _ = sender_revoked => {},
            _ = send_events => {},
        }
    });
    let mut renderer_client_id: Option<String> = None;
    let mut session_chat_subscriptions: HashSet<(String, String)> = HashSet::new();
    let sessions_list = (mode == EventStreamMode::SessionsList).then(|| {
        super::sessions_list_stream::SessionsListStream::start(
            state.clone(),
            outbound_tx.clone(),
            list_shape,
            list_position,
        )
    });
    use super::phone_link_log::PhoneLinkEnd;
    let mut last_heard_at = opened_at;
    let mut phone_closed = false;
    let mut shutting_down = false;
    let mut shutdown_rx = state.shutdown_tx.subscribe();
    let end = loop {
        let silent_until = tokio::time::Instant::from_std(
            last_heard_at + super::phone_link_log::PHONE_SILENT_LIMIT,
        );
        let message = tokio::select! {
            biased;
            _ = shutdown_rx.recv() => {
                shutting_down = true;
                break PhoneLinkEnd::Cut { error: None };
            }
            _ = DeviceSocket::revoked(device_socket.as_ref()) => break PhoneLinkEnd::Revoked,
            _ = outbound_tx.wait_for_overflow() => break PhoneLinkEnd::Overflow,
            _ = tokio::time::sleep_until(silent_until), if phone => break PhoneLinkEnd::NoAnswer,
            message = async {
                match first_messages.pop_front() {
                    Some(message) => Some(Ok(message)),
                    None => socket_receiver.next().await,
                }
            } => message,
        };
        let Some(message) = message else {
            break if phone_closed {
                PhoneLinkEnd::ClosedByPhone
            } else {
                PhoneLinkEnd::Cut { error: None }
            };
        };
        let message = match message {
            Ok(message) => message,
            Err(error) => {
                break PhoneLinkEnd::Cut {
                    error: Some(error.to_string()),
                }
            }
        };
        last_heard_at = std::time::Instant::now();
        if matches!(message, Message::Close(_)) {
            phone_closed = true;
        }
        if matches!(
            mode,
            EventStreamMode::Notifications | EventStreamMode::Freefall
        ) {
            continue;
        }
        if let Some(stream) = &sessions_list {
            if let Some(parsed) = parse_event_client_message(message) {
                stream.client_message(&Value::Object(parsed));
            }
            continue;
        }
        if let Some(only) = &only {
            let Some(parsed) = parse_event_client_message(message.clone()) else {
                continue;
            };
            let kind = parsed.get("type").and_then(Value::as_str);
            let allowed = matches!(
                kind,
                Some("subscribeSessionChat" | "unsubscribeSessionChat")
            ) && event_message_session_ids(&parsed).as_ref() == Some(only);
            if !allowed {
                continue;
            }
        }
        if let Message::Text(text) = &message {
            if let Some(link) = &net_link {
                if text.contains("\"subscribeSessionChat\"") {
                    link.chat_asked();
                }
            }
            super::chat_frame_dedupe::note_client_message(text, &thread_patches);
        }
        if !handle_event_client_message(
            &state,
            &outbound_tx,
            &mut renderer_client_id,
            &mut session_chat_subscriptions,
            chat_filter.as_deref(),
            &chat_frame_prune_tx,
            list_shape.icon_refs,
            message,
        )
        .await
        {
            break PhoneLinkEnd::Refused;
        }
    };
    if let Some(device) = device_socket.as_ref() {
        let end = match end {
            PhoneLinkEnd::NoAnswer | PhoneLinkEnd::Cut { .. }
                if send_failed.load(std::sync::atomic::Ordering::Relaxed) =>
            {
                PhoneLinkEnd::SendFailed
            }
            end => end,
        };
        super::phone_link_log::record_phone_link_end(
            &state,
            device.device_id(),
            mode,
            &end,
            opened_at,
            last_heard_at,
        );
    }
    if let Some(client_id) = renderer_client_id {
        state.event_hub.unregister_renderer_client(&client_id).await;
        let state = state.clone();
        tokio::spawn(async move { crate::freefall::on_renderer_disconnected(&state).await });
    }
    // A socket that disappears without unsubscribing must release its
    // session-chat follower refcounts, or followers would tail forever.
    for (project_id, session_id) in session_chat_subscriptions.drain() {
        unsubscribe_session_chat_follower(&state, &project_id, &session_id);
    }
    drop(sessions_list);
    drop(chat_frame_prune_tx);
    drop(outbound_tx);
    if shutting_down {
        // Let broadcast_task drain any queued serverStopping frame and sender_task write it plus a
        // Close frame so axum's graceful shutdown exits in milliseconds instead of waiting out the
        // 3 s HTTP_DRAIN_LIMIT.
        let mut broadcast_task = broadcast_task;
        let mut sender_task = sender_task;
        let drain_budget = Duration::from_millis(75);
        if tokio::time::timeout(drain_budget, &mut broadcast_task)
            .await
            .is_err()
        {
            broadcast_task.abort();
            let _ = broadcast_task.await;
        }
        if tokio::time::timeout(drain_budget, &mut sender_task)
            .await
            .is_err()
        {
            sender_task.abort();
            let _ = sender_task.await;
        }
    } else {
        sender_task.abort();
        broadcast_task.abort();
        let _ = broadcast_task.await;
        let _ = sender_task.await;
    }
}

pub(crate) async fn send_event_message(
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    event: crate::events::EventPayload,
) -> std::result::Result<(), axum::Error> {
    sender.send(Message::Text(event.text())).await
}

pub(crate) async fn handle_event_client_message(
    state: &AppState,
    outbound_tx: &EventClientSender,
    renderer_client_id: &mut Option<String>,
    session_chat_subscriptions: &mut HashSet<(String, String)>,
    chat_filter: Option<&RwLock<HashSet<(String, String)>>>,
    chat_frame_prune_tx: &tokio::sync::mpsc::Sender<(String, String)>,
    socket_icon_refs: bool,
    message: Message,
) -> bool {
    let Some(parsed) = parse_event_client_message(message) else {
        return true;
    };
    match parsed.get("type").and_then(Value::as_str) {
        Some("rendererCommandResult") => {
            state
                .event_hub
                .handle_renderer_command_result(&parsed)
                .await;
            true
        }
        Some("subscribePresentation") => {
            if parsed.get("rendererCommands").and_then(Value::as_bool) == Some(true)
                && renderer_client_id.is_none()
            {
                let client_id = format!("renderer-client-{}", Uuid::new_v4());
                *renderer_client_id = Some(
                    state
                        .event_hub
                        .register_renderer_client(client_id, outbound_tx.clone())
                        .await,
                );
                let state = state.clone();
                tokio::spawn(async move { crate::freefall::on_renderer_connected(&state).await });
            }
            let snap_state = state.clone();
            let snap_tx = outbound_tx.clone();
            crate::server::blocking_section(move || {
                send_presentation_snapshot_for_subscription(
                    &snap_state,
                    &snap_tx,
                    &parsed,
                    socket_icon_refs,
                )
            })
            .await
        }
        Some("subscribeSessionChat") => {
            if let Some((project_id, session_id)) = event_message_session_ids(&parsed) {
                let limit = parsed
                    .get("limit")
                    .and_then(Value::as_i64)
                    .map(|value| {
                        value.clamp(0, crate::session_chat::SESSION_CHAT_MAX_LIMIT as i64) as usize
                    })
                    .unwrap_or(crate::session_chat::SESSION_CHAT_INITIAL_LIMIT);
                // A duplicate subscribe on the same socket is not a new
                // subscriber, but still gets a fresh authoritative snapshot
                // (and can still raise the follower's window).
                let new_subscriber =
                    session_chat_subscriptions.insert((project_id.clone(), session_id.clone()));
                // A client holding a position of the current generation gets only what it missed
                // (CDXC:SessionChat 2026-11-12 in session_chat_stream.rs).
                let resume = parsed.get("resume").and_then(|resume| {
                    let server = resume.get("serverId").and_then(Value::as_str)?;
                    (server == state.metadata.server_id).then_some(())?;
                    Some((
                        resume.get("epoch").and_then(Value::as_i64)?,
                        resume.get("seq").and_then(Value::as_i64)?,
                    ))
                });
                if resume.is_some() || new_subscriber {
                    let resumed = crate::session_chat_follower::resume_session_chat_follower(
                        state,
                        &project_id,
                        &session_id,
                        limit,
                        new_subscriber,
                        resume,
                        |current_seq| {
                            let Some(position) = resume else {
                                return;
                            };
                            let _ = outbound_tx.try_send(json!({
                                "type": "sessionChatResumed",
                                "projectId": project_id.clone(),
                                "sessionId": session_id.clone(),
                                "serverId": state.metadata.server_id.clone(),
                                "epoch": position.0,
                                "seq": current_seq,
                                "protocolVersion": GXSERVER_PROTOCOL_VERSION,
                            }));
                        },
                        |frame| {
                            let _ = outbound_tx.try_send(frame);
                        },
                        || {
                            if let Some(filter) = chat_filter {
                                if let Ok(mut subscriptions) = filter.write() {
                                    subscriptions.insert((project_id.clone(), session_id.clone()));
                                }
                            }
                        },
                    );
                    if resumed {
                        return true;
                    }
                }
                if let Some(filter) = chat_filter {
                    let Ok(mut subscriptions) = filter.write() else {
                        return false;
                    };
                    subscriptions.insert((project_id.clone(), session_id.clone()));
                }
                subscribe_session_chat_follower(
                    state,
                    &project_id,
                    &session_id,
                    limit,
                    new_subscriber,
                );
            }
            true
        }
        Some("unsubscribeSessionChat") => {
            if let Some((project_id, session_id)) = event_message_session_ids(&parsed) {
                if let Some(filter) = chat_filter {
                    let Ok(mut subscriptions) = filter.write() else {
                        return false;
                    };
                    subscriptions.remove(&(project_id.clone(), session_id.clone()));
                }
                if session_chat_subscriptions.remove(&(project_id.clone(), session_id.clone())) {
                    unsubscribe_session_chat_follower(state, &project_id, &session_id);
                }
                match chat_frame_prune_tx.try_send((project_id, session_id)) {
                    Ok(()) => {}
                    Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                        outbound_tx.signal_overflow();
                    }
                    Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                        return false;
                    }
                }
            }
            true
        }
        _ => true,
    }
}

/// CDXC:StateSync 2026-09-13 WHY:
/// Dedicated chat brokers opt into `stream=sessionChat` so unrelated transcripts and presentation events never enter their socket queue.
/// Legacy event sockets retain their full stream; a chat filter is installed before starting its snapshot-first follower.
fn chat_event_matches(filter: &RwLock<HashSet<(String, String)>>, event: &Value) -> bool {
    // The catalog is not a session's frame, and a chat-only socket is exactly
    // the client that renders model pickers.
    if event.get("type").and_then(Value::as_str)
        == Some(crate::agent_model_catalog::AGENT_MODEL_CATALOG_CHANGED_EVENT_TYPE)
    {
        return true;
    }
    if !matches!(
        event.get("type").and_then(Value::as_str),
        Some(
            "sessionChatSnapshot"
                | "sessionChatReplaced"
                | "sessionChatAppended"
                | "sessionChatState"
                | crate::session_chat_view::CHAT_VIEW_CHANGED_EVENT_TYPE
        )
    ) {
        return false;
    }
    let Some(ids) = event.as_object().and_then(event_message_session_ids) else {
        return false;
    };
    filter
        .read()
        .is_ok_and(|subscriptions| subscriptions.contains(&ids))
}

pub(crate) fn event_message_session_ids(parsed: &Map<String, Value>) -> Option<(String, String)> {
    let project_id = parsed
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    let session_id = parsed
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    Some((project_id.to_string(), session_id.to_string()))
}

pub(crate) fn parse_event_client_message(message: Message) -> Option<Map<String, Value>> {
    let text = match message {
        Message::Text(text) => text.to_string(),
        Message::Binary(bytes) => String::from_utf8(bytes.to_vec()).ok()?,
        Message::Close(_) => return None,
        Message::Ping(_) | Message::Pong(_) => return Some(Map::new()),
    };
    serde_json::from_str::<Value>(&text)
        .ok()?
        .as_object()
        .cloned()
}

pub(crate) fn send_presentation_snapshot_for_subscription(
    state: &AppState,
    outbound_tx: &EventClientSender,
    parsed: &Map<String, Value>,
    socket_icon_refs: bool,
) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return true;
    };
    /*
    CDXC:StateSync 2026-09-01:
    Every client fetches `/api/readPresentationSnapshot` over HTTP and *then*
    opens this socket quoting the revision it just applied, so the snapshot
    this handler used to build unconditionally was, in the overwhelmingly
    common case, a second full projection of state the client already had —
    paid for on every reconnect, including the flap-y ones.

    A subscriber that names the exact revision the daemon is on has missed
    nothing, so answer it with the revision alone. Anything else takes the
    full-snapshot path unchanged: no `lastRevision`, a malformed one, a client
    that is behind (it missed deltas), and a client that is somehow ahead.

    The revision is read while holding the producer sequencer: once this "you
    are current at R" acknowledgement is in the client's FIFO, producers may
    publish R+1 into that same FIFO, never ahead of it.
    */
    if let Some(last_revision) = parsed
        .get("lastRevision")
        .and_then(Value::as_i64)
        .filter(|revision| *revision > 0)
    {
        if let Ok(_event_sequence) = lock_presentation_event_sequence(state) {
            if crate::presentation::read_presentation_revision(&db).ok() == Some(last_revision) {
                let mut event = Map::new();
                if let Some(client_id) = parsed.get("clientId").and_then(Value::as_str) {
                    event.insert("clientId".to_string(), Value::String(client_id.to_string()));
                }
                event.insert(
                    "protocolVersion".to_string(),
                    Value::Number(serde_json::Number::from(GXSERVER_PROTOCOL_VERSION)),
                );
                event.insert(
                    "revision".to_string(),
                    Value::Number(serde_json::Number::from(last_revision)),
                );
                event.insert(
                    "serverId".to_string(),
                    Value::String(state.metadata.server_id.clone()),
                );
                event.insert(
                    "type".to_string(),
                    Value::String("presentationSnapshotCurrent".to_string()),
                );
                return outbound_tx.try_send(Value::Object(event)).is_ok();
            }
        }
    }
    // Opt-in icon deduplication (`?iconRefs=1` on the WS URL or `"iconRefs": true` in
    // `subscribePresentation`). Legacy callers and older phones (`>= 11.2.1`) omit both and
    // receive unchanged inline `discoveredIconDataUrl` payloads.
    let use_icon_refs =
        socket_icon_refs || parsed.get("iconRefs").and_then(Value::as_bool) == Some(true);
    let client_id = parsed.get("clientId").and_then(Value::as_str);
    /*
    Answer from the in-memory revision cache (or build once if cold) instead of blocking subscribe
    on sidecar/zmx repair passes. This client's revisioned events wait from before the revision is
    read until the snapshot is queued (CDXC:StateSync on `hold_revisions`). Once snapshot R enters
    the client's FIFO, any row changed by the async post-subscribe repair publishes an ordered R+1
    delta into the same FIFO.
    */
    let server_id = state.metadata.server_id.as_str();
    let hold = outbound_tx.hold_revisions();
    let Ok(mut cached) = read_cached_full_presentation_snapshot_in_sequence(state, &db, server_id)
    else {
        return true;
    };
    let mut event_sequence = None;
    if !hold.fits_after(cached.revision()) {
        // More changed during the build than the client's queue can take, and disconnecting it
        // would only repeat that. Nothing can change while the sequencer is held, so this list is
        // the newest one, and stays so until it is queued below.
        let Ok(sequence) = lock_presentation_event_sequence(state) else {
            return true;
        };
        event_sequence = Some(sequence);
        let Ok(newest) = read_cached_full_presentation_snapshot_in_sequence(state, &db, server_id)
        else {
            return true;
        };
        cached = newest;
    }
    let sent = hold.deliver(
        cached.ws_event(server_id, client_id, use_icon_refs),
        cached.revision(),
    );
    drop(event_sequence);
    drop(db);
    if sent {
        spawn_post_subscribe_repair(state);
    }
    sent
}

fn spawn_post_subscribe_repair(state: &AppState) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static RUNNING: AtomicBool = AtomicBool::new(false);

    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    if RUNNING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let state = state.clone();
    runtime.spawn_blocking(move || {
        struct Reset<'a>(&'a AtomicBool);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _reset = Reset(&RUNNING);
        let Ok(db) = open_gxserver_database(&state.paths) else {
            return;
        };
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let clean_before = (db.is_autocommit() && crate::domain::sessions_active_writers() == 0)
            .then(|| {
                crate::presentation::read_presentation_revision(&db)
                    .ok()
                    .map(|rev| (crate::domain::sessions_write_generation(), rev))
            })
            .flatten();
        let Ok(sessions) = repository.list_presentation_sessions() else {
            return;
        };
        let _ = run_due_full_repair_passes(
            &state,
            &db,
            &repository,
            &sessions,
            "presentation-subscribe",
            clean_before,
        );
    });
}
