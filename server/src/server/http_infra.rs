use super::*;

pub(crate) fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub(crate) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub(crate) fn broadcast_server_stopping(state: &AppState) {
    // Every stop path passes here first, a stop-all before it ends the daemons on purpose.
    crate::session_self_heal::note_server_stopping();
    state.event_hub.broadcast(json!({
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "serverId": state.metadata.server_id.clone(),
        "type": "serverStopping",
    }));
}

pub(crate) fn value_text(
    value: &Value,
    key: &str,
) -> std::result::Result<String, DomainStateError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| {
            DomainStateError::corrupt_state(format!("{key} missing from gxserver response state."))
        })
}

pub(crate) fn create_authenticated_health(state: &AppState) -> ServerHealthResponse {
    let minimal = MinimalHealthResponse::new(&state.version);
    ServerHealthResponse {
        ok: minimal.ok,
        product: minimal.product,
        protocol_version: minimal.protocol_version,
        version: minimal.version,
        build_identity: reported_build_identity(state),
        capabilities: GXSERVER_CAPABILITIES
            .iter()
            .map(|capability| (*capability).to_string())
            .collect(),
        listeners: state.config.listeners.clone(),
        migration: state.migration.clone(),
        pid: state.metadata.pid,
        port: state.metadata.port,
        server_id: state.metadata.server_id.clone(),
        started_at: state.metadata.started_at.clone(),
        tools: get_gxserver_tool_statuses(),
        #[cfg(windows)]
        launch_context: Some(crate::platform::launch_context::current().report()),
        #[cfg(not(windows))]
        launch_context: None,
        open_files: open_files_report(),
        blocking_pool_full_ms: super::stall_watch::blocking_pool_full_for()
            .map(|waited| waited.as_millis() as u64),
    }
}

#[cfg(unix)]
fn open_files_report() -> Option<crate::protocol::OpenFilesReport> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit only writes `limit`.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
        return None;
    }
    let fd_dir = if cfg!(target_os = "linux") {
        "/proc/self/fd"
    } else {
        "/dev/fd"
    };
    // Listing the folder holds one descriptor of its own.
    let open = std::fs::read_dir(fd_dir)
        .ok()
        .map(|entries| (entries.count() as u64).saturating_sub(1));
    Some(crate::protocol::OpenFilesReport {
        soft_limit: limit.rlim_cur as u64,
        open,
    })
}

#[cfg(not(unix))]
fn open_files_report() -> Option<crate::protocol::OpenFilesReport> {
    None
}

/// The identity clients compare with the installed build. A daemon still running a replaced image
/// must not claim the build that replaced it, or the app keeps it (see `running_image_superseded`).
fn reported_build_identity(state: &AppState) -> String {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    if crate::platform::process::running_image_superseded() {
        return format!("{}:superseded", state.build_identity);
    }
    state.build_identity.clone()
}

/*
CDXC:Clipboard 2026-08-01:
saveSessionChatImage is the one endpoint whose JSON body legitimately
exceeds the general RPC limit (a pasted screenshot as base64), so the body
limit is per-endpoint instead of a single global constant.
*/
pub(crate) fn json_body_limit_bytes(endpoint_path: &str) -> usize {
    if endpoint_path == "/api/saveSessionChatImage" {
        crate::constants::GXSERVER_IMAGE_BODY_LIMIT_BYTES
    } else if endpoint_path == "/api/saveSessionChatAttachment" {
        crate::constants::GXSERVER_ATTACHMENT_BODY_LIMIT_BYTES
    } else if endpoint_path == "/api/sendFeedback"
        || endpoint_path == crate::feedback::FEEDBACK_COMMENT_ENDPOINT
        || endpoint_path == "/api/startFeedbackAgent"
        || endpoint_path == crate::feedback::FEEDBACK_BRIEF_ENDPOINT
    {
        crate::constants::GXSERVER_FEEDBACK_BODY_LIMIT_BYTES
    } else if endpoint_path == "/api/setProjectIcon" {
        // A picture of up to 8 MB, base64; what is stored of it is a few kilobytes.
        12 * 1024 * 1024
    } else if endpoint_path == crate::phone_net_log::ENDPOINT {
        crate::phone_net_log::BODY_LIMIT_BYTES
    } else if endpoint_path == "/api/runProjectDocsAction" {
        3 * 1024 * 1024
    } else if endpoint_path == crate::theme::THEME_SUBMIT_ENDPOINT {
        // `communitySubmit` carries a screenshot of the window (up to 8 MB, base64). Only this
        // path takes that much; `/api/theme` keeps the usual limit for every other op.
        12 * 1024 * 1024
    } else if endpoint_path == crate::settings_sync::EXCHANGE_ENDPOINT {
        // Synced skills carry their files (up to 8 MB together, base64 in the entries).
        32 * 1024 * 1024
    } else if endpoint_path == crate::joined_chat::computer::UNPACK_ENDPOINT
        || endpoint_path == crate::coordinator_move::ENDPOINT
    {
        // A whole chat with its pictures and files (joined_chat/computer.rs).
        crate::joined_chat::computer::PACK_MAX_BYTES + 1024 * 1024
    } else if endpoint_path == crate::visual_pages::IMPORT_VISUAL_PAGE_ANSWERS_ENDPOINT {
        crate::visual_pages::IMPORT_VISUAL_PAGE_ANSWERS_BODY_LIMIT_BYTES
    } else if endpoint_path == crate::visual_pages::PUBLISH_VISUAL_PAGE_ENDPOINT {
        crate::visual_pages::PUBLISH_VISUAL_PAGE_BODY_LIMIT_BYTES
    } else if endpoint_path == crate::ghostex_cli::visual_page_check::CHECK_VISUAL_PAGE_ENDPOINT {
        crate::ghostex_cli::visual_page_check::CHECK_VISUAL_PAGE_BODY_LIMIT_BYTES
    } else if endpoint_path == crate::ghostex_apps::PUBLISH_GHOSTEX_APP_ENDPOINT {
        crate::ghostex_apps::PUBLISH_GHOSTEX_APP_BODY_LIMIT_BYTES
    } else {
        GXSERVER_JSON_BODY_LIMIT_BYTES
    }
}

pub(crate) async fn read_json_body(
    headers: &HeaderMap,
    body: Body,
    limit_bytes: usize,
) -> std::result::Result<Value, ReadBodyError> {
    let declared = content_length(headers);
    if let Some(length) = declared.filter(|length| *length > limit_bytes as u64) {
        return Err(ReadBodyError::TooLarge {
            size_bytes: Some(length),
        });
    }
    let idle = std::time::Duration::from_secs(crate::constants::GXSERVER_BODY_IDLE_TIMEOUT_SECS);
    let mut stream = body.into_data_stream();
    // Wiped when dropped: a body can hold a password (agent_cli/password_prompt.rs), and freed
    // memory would keep it.
    let mut bytes = zeroize::Zeroizing::new(Vec::with_capacity(
        declared
            .unwrap_or(0)
            .min(GXSERVER_JSON_BODY_LIMIT_BYTES as u64) as usize,
    ));
    loop {
        match tokio::time::timeout(idle, stream.next()).await {
            Ok(None) => break,
            Ok(Some(Ok(chunk))) => {
                if bytes.len() + chunk.len() > limit_bytes {
                    return Err(ReadBodyError::TooLarge { size_bytes: None });
                }
                bytes.extend_from_slice(&chunk);
            }
            // The link stalled or dropped while the client sent the body.
            Err(_) | Ok(Some(Err(_))) => {
                return Err(ReadBodyError::Incomplete {
                    received_bytes: bytes.len() as u64,
                })
            }
        }
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| ReadBodyError::InvalidJson)?
        .trim();
    if text.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(text).map_err(|_| ReadBodyError::InvalidJson)
}

/*
CDXC:VoiceMode 2026-11-11 WHY:
A user on an iPhone with constant reconnects reported "transcribe still does not work. I get invalid JSON errors all the time." A dictation reaches gxserver in pieces of about 700 KB each; when the link drops while a piece is being sent, the body stops before its declared length. That used to be answered "Request body exceeds the 1048576 byte limit.", and the phone showed it as why the recording could not be sent. A cut body now says the request did not arrive whole, which is what happened and what the client can fix by sending again.
*/
pub(crate) enum ReadBodyError {
    InvalidJson,
    TooLarge {
        size_bytes: Option<u64>,
    },
    /// The body ended before its end: the connection dropped or stalled while the client sent it.
    Incomplete {
        received_bytes: u64,
    },
}

#[derive(Clone)]
pub(crate) struct BodySizeLimit {
    pub(crate) size_bytes: Option<u64>,
    pub(crate) limit_bytes: usize,
}

/// Why a request body could not be read, for the `apiRequest` log line.
#[derive(Clone)]
pub(crate) struct BodyReadFailure {
    pub(crate) code: &'static str,
    pub(crate) received_bytes: Option<u64>,
    pub(crate) declared_bytes: Option<u64>,
}

#[derive(Clone)]
pub(crate) struct ImageSizeLimit {
    pub(crate) size_bytes: usize,
    pub(crate) limit_bytes: usize,
}

pub(crate) fn content_length(headers: &HeaderMap) -> Option<u64> {
    headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
}

pub(crate) fn read_protocol_version(
    headers: &HeaderMap,
    uri: &Uri,
    body: Option<&Value>,
) -> Option<Value> {
    if let Some(header) = headers
        .get(HeaderName::from_static(GXSERVER_PROTOCOL_HEADER))
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return Some(parse_protocol_version(header));
    }
    if let Some(value) = body.and_then(|body| body.get("protocolVersion")) {
        return Some(value.clone());
    }
    query_value(uri, "protocolVersion")
        .filter(|value| !value.is_empty())
        .map(|value| parse_protocol_version(&value))
}

pub(crate) fn parse_protocol_version(value: &str) -> Value {
    if value.chars().all(|ch| ch.is_ascii_digit()) {
        value
            .parse::<u64>()
            .map(Value::from)
            .unwrap_or_else(|_| Value::String(value.to_string()))
    } else {
        Value::String(value.to_string())
    }
}

pub(crate) fn is_expected_protocol_version(value: Option<&Value>) -> bool {
    value.and_then(Value::as_u64) == Some(GXSERVER_PROTOCOL_VERSION)
}

pub(crate) fn query_value(uri: &Uri, key: &str) -> Option<String> {
    uri.query().and_then(|query| {
        url::form_urlencoded::parse(query.as_bytes())
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.into_owned())
    })
}

pub(crate) fn request_id(headers: &HeaderMap) -> String {
    headers
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| Uuid::new_v4().to_string())
}

/// `{"<key>": value}` with `value` moved in. `json!` serializes its arguments, so
/// `json!({ "projects": projects })` deep copied a whole list before the answer was written.
pub(crate) fn moved_result(key: &str, value: Value) -> Value {
    let mut result = serde_json::Map::with_capacity(1);
    result.insert(key.to_string(), value);
    Value::Object(result)
}

pub(crate) fn routed_json<T: serde::Serialize>(
    endpoint_path: Option<String>,
    status: StatusCode,
    body: T,
) -> RoutedResponse {
    RoutedResponse {
        endpoint_path,
        response: json_response(status, body),
    }
}

pub(crate) fn json_response<T: serde::Serialize>(status: StatusCode, body: T) -> Response<Body> {
    let mut text = serde_json::to_string(&body).unwrap_or_else(|_| {
        format!(
            r#"{{"error":"internalError","message":"Failed to serialize gxserver response.","ok":false,"product":"{GXSERVER_PRODUCT}","protocolVersion":{GXSERVER_PROTOCOL_VERSION}}}"#
        )
    });
    // Pushed, not `format!`ed: a list answer's text is megabytes, and formatting copied it once more.
    text.push('\n');
    let mut response = Response::new(Body::from(text));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    response
}

pub(crate) fn apply_cors_headers(
    request_headers: &HeaderMap,
    response: &mut Response<Body>,
    config: &GxserverConfig,
) {
    let Some(origin) = request_headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    else {
        return;
    };
    append_vary_header(response, "Origin");
    append_vary_header(response, "Access-Control-Request-Private-Network");
    let explicitly_allowed = config
        .cors
        .allowed_origins
        .iter()
        .any(|allowed| allowed == origin);
    if !explicitly_allowed && !is_loopback_web_origin(origin) {
        return;
    }
    if let Ok(value) = HeaderValue::from_str(origin) {
        response
            .headers_mut()
            .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
    }
    response.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static(
            "authorization, content-type, x-gxserver-protocol-version, x-request-id",
        ),
    );
    response.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, OPTIONS"),
    );
    if request_headers
        .get("access-control-request-private-network")
        .and_then(|value| value.to_str().ok())
        == Some("true")
    {
        response.headers_mut().insert(
            "access-control-allow-private-network",
            HeaderValue::from_static("true"),
        );
    }
    response.headers_mut().insert(
        header::ACCESS_CONTROL_MAX_AGE,
        HeaderValue::from_static("600"),
    );
}

pub(crate) fn is_loopback_web_origin(origin: &str) -> bool {
    let Some(authority) = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
    else {
        return false;
    };
    ["127.0.0.1", "localhost", "[::1]"].iter().any(|host| {
        authority == *host
            || authority
                .strip_prefix(&format!("{host}:"))
                .is_some_and(|port| {
                    !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit())
                })
    })
}

pub(crate) fn append_vary_header(response: &mut Response<Body>, value: &str) {
    let mut values = Vec::new();
    for existing in response.headers().get_all(header::VARY) {
        let Ok(text) = existing.to_str() else {
            continue;
        };
        for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            if !values
                .iter()
                .any(|seen: &String| seen.eq_ignore_ascii_case(part))
            {
                values.push(part.to_string());
            }
        }
    }
    if !values
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(value))
    {
        values.push(value.to_string());
    }
    if let Ok(header_value) = HeaderValue::from_str(&values.join(", ")) {
        response.headers_mut().insert(header::VARY, header_value);
    }
}

pub(crate) async fn wait_for_process_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut terminate = signal(SignalKind::terminate()).expect("install SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

#[allow(dead_code)]
pub(crate) fn _permission_name(permission: ApiPermission) -> &'static str {
    match permission {
        ApiPermission::FullLocal => "fullLocal",
        ApiPermission::RemoteAllowed => "remoteAllowed",
        ApiPermission::RemoteBlocked => "remoteBlocked",
    }
}

#[cfg(all(test, unix))]
mod open_files_tests {
    #[test]
    fn reports_the_soft_limit_and_open_descriptors() {
        let report = super::open_files_report().expect("unix reports open files");
        assert!(report.soft_limit > 0);
        let open = report.open.expect("descriptor folder is readable");
        // stdin, stdout and stderr at least.
        assert!(open >= 3 && open <= report.soft_limit);
    }
}
