use std::{
    collections::HashMap,
    io::Read,
    net::TcpListener,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use ghostex_agent_tools::session_token::{self, Held};
use serde_json::{json, Map, Value};

use crate::ghostex_cli::{
    args::{js_number, parse_json_value, Flags},
    tailcat_tunnel::{
        create_cli_tailcat_forward_plan, start_tailcat_tunnel, TailcatForwardPlan, TailcatTunnel,
    },
};
use crate::server::request_once::REQUEST_ONCE_HEADER;

pub const GXSERVER_PRODUCT: &str = "gxserver";
pub const GXSERVER_PROTOCOL_VERSION: u64 = 1;
pub const GXSERVER_PROTOCOL_HEADER: &str = "x-gxserver-protocol-version";
pub const GXSERVER_LOCAL_API_HOST: &str = "127.0.0.1";
pub const GXSERVER_LOCAL_API_PORT: u16 = 58744;
const GXSERVER_SSH_FORWARD_DEFAULT_PORT: u16 = GXSERVER_LOCAL_API_PORT + 1;
const GXSERVER_SSH_FORWARD_PORT_SCAN_LIMIT: u16 = 25;
const GXSERVER_SSH_TUNNEL_READY_TIMEOUT_MS: u64 = 8_000;
const GXSERVER_TAILCAT_TUNNEL_READY_TIMEOUT_MS: u64 = 30_000;
const GXSERVER_SSH_COMMAND_TIMEOUT_MS: u64 = 12_000;
const GXSERVER_SSH_TUNNEL_IDLE_KILL_MS: u64 = 500;
/// The tailcat transport reaches the remote's gxserver API port, which is the
/// same loopback port the daemon binds locally unless the profile overrides it.
const GXSERVER_TAILCAT_DEFAULT_REMOTE_PORT: u16 = GXSERVER_LOCAL_API_PORT;

/*
CDXC:Cli 2026-07-13:
Faithful port of the Node CLI's gxserver RPC layer: local target via
the resolved Ghostex state directory, named connection profiles from
the resolved Ghostex config directory (direct/tailscale URL or ssh:// with a
check→start→forward plan), global S:P:G refs routed by serverId, and
CLI-owned `ssh -N -L` tunnel children that are torn down after the request
burst. Error message text matches the Node CLI so scripts and humans see the
same guidance after the cutover.
*/

pub fn ghostex_home() -> PathBuf {
    storage_paths().state_dir
}

pub fn ghostex_config_home() -> PathBuf {
    storage_paths().config_dir
}

pub fn ghostex_data_home() -> PathBuf {
    storage_paths().data_dir
}

pub fn ghostex_logs_home() -> PathBuf {
    storage_paths().logs_dir
}

pub fn ghostex_runtime_home() -> PathBuf {
    storage_paths().runtime_dir
}

pub fn storage_paths() -> ghostex_paths::GhostexPaths {
    ghostex_paths::GhostexPaths::resolve()
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn gxserver_root() -> PathBuf {
    storage_paths().gxserver_state_dir()
}

pub fn gxserver_auth_token_path() -> PathBuf {
    gxserver_root().join("auth").join("token")
}

pub fn gxserver_connections_path() -> PathBuf {
    storage_paths().clients_dir().join("connections.json")
}

#[derive(Debug)]
pub enum CliError {
    /// GxserverCliConnectionError — connection/setup guidance.
    Connection(String),
    /// GxserverCliRpcError — failed RPC response body preserved.
    Rpc { message: String, response: Value },
    /// gxserver took the request but had not answered when the CLI stopped waiting; it may still
    /// finish.
    Timeout {
        message: String,
        /// The id of a call relayed to another computer (`x-request-id`), by which this
        /// computer's gxserver still knows it (connected_computers/relay_watch.rs).
        request_id: Option<String>,
        /// A create call's own answer, when it finished just as the wait ended.
        created: Option<Value>,
    },
    /// GxserverCliUnsupportedError and every other CLI error.
    Other(String),
}

impl std::fmt::Display for CliError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CliError::Connection(message) => write!(formatter, "{message}"),
            CliError::Rpc { message, .. } => write!(formatter, "{message}"),
            CliError::Timeout { message, .. } => write!(formatter, "{message}"),
            CliError::Other(message) => write!(formatter, "{message}"),
        }
    }
}

impl std::error::Error for CliError {}

impl From<anyhow::Error> for CliError {
    fn from(error: anyhow::Error) -> Self {
        CliError::Other(error.to_string())
    }
}

impl From<std::io::Error> for CliError {
    fn from(error: std::io::Error) -> Self {
        CliError::Other(error.to_string())
    }
}

pub type CliResult<T> = Result<T, CliError>;

pub fn rpc_error(response: Value) -> CliError {
    let message = if response.get("error").and_then(Value::as_str) == Some("notImplemented") {
        format!(
            "{} Update Ghostex/gxserver when that endpoint lands; the macOS app bridge is no longer a fallback.",
            response
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("gxserver endpoint is not implemented.")
        )
    } else {
        response
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| response.get("error").and_then(Value::as_str))
            .unwrap_or("gxserver request failed.")
            .to_string()
    };
    // The raw error gxserver kept out of a person's toast (`plain_error_message`).
    let message = match response.get("details").and_then(Value::as_str) {
        Some(details) if !details.is_empty() => format!("{message} ({details})"),
        _ => message,
    };
    CliError::Rpc { message, response }
}

pub fn unsupported_action_error(action: &str) -> CliError {
    CliError::Other(format!(
        "Ghostex CLI action \"{action}\" requires a gxserver API endpoint that is not available in this cutover. Update Ghostex/gxserver when that endpoint lands; the macOS app bridge is no longer a fallback."
    ))
}

#[derive(Clone, Debug)]
pub struct SshForwardPlan {
    pub base_url: String,
    pub check_command: Vec<String>,
    pub install_guidance: String,
    pub local_port: u16,
    pub port_forward_command: Vec<String>,
    pub remote_local_port: u16,
    pub start_command: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Target {
    pub base_url: String,
    pub forward_plan: Option<SshForwardPlan>,
    pub kind: String,
    pub profile_id: Option<String>,
    pub server_id: Option<String>,
    pub tailcat_plan: Option<TailcatForwardPlan>,
    pub token: String,
}

impl Target {
    fn profile_suffix(&self) -> String {
        self.profile_id
            .as_ref()
            .map(|id| format!(" \"{id}\""))
            .unwrap_or_default()
    }
}

pub fn is_local_gxserver_target(target: &Target) -> bool {
    if target.kind == "local" {
        return true;
    }
    // A relay target is this computer's address, but the session runs on the other computer.
    if target.kind == "computer" {
        return false;
    }
    let Ok(url) = url::Url::parse(&target.base_url) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    match url.host() {
        Some(url::Host::Domain(domain)) => domain == "localhost",
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

/// Whether `target` is the gxserver of the computer this CLI runs on, so a path relative to this
/// shell's folder means the same file there. An `ssh` or `tailcat` target reaches another
/// computer through a forward on this one's loopback, so its URL alone would read as local.
pub fn targets_this_computer(target: &Target) -> bool {
    !matches!(target.kind.as_str(), "ssh" | "tailcat") && is_local_gxserver_target(target)
}

pub fn is_gxserver_global_session_ref(value: &str) -> bool {
    let mut parts = value.split(':');
    let (Some(s), Some(p), Some(g), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    fn segment_ok(segment: &str, prefix: char) -> bool {
        let mut chars = segment.chars();
        chars.next() == Some(prefix)
            && matches!(chars.next(), Some(c) if c.is_ascii_digit())
            && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    }
    segment_ok(s, 'S') && segment_ok(p, 'P') && segment_ok(g, 'G')
}

pub fn project_id_from_global_ref(value: &str) -> Option<String> {
    if is_gxserver_global_session_ref(value) {
        value.split(':').nth(1).map(str::to_string)
    } else {
        None
    }
}

fn find_global_ref_candidate(params: &Value) -> Option<String> {
    if let Some(text) = params.as_str() {
        if is_gxserver_global_session_ref(text) {
            return Some(text.to_string());
        }
    }
    if let Some(object) = params.as_object() {
        for key in ["globalRef", "sessionId", "target", "selector"] {
            if let Some(value) = object.get(key).and_then(Value::as_str) {
                if is_gxserver_global_session_ref(value) {
                    return Some(value.to_string());
                }
            }
        }
    }
    None
}

/// Whether the session another computer's ref names is a chat that moved to this computer since
/// (joined_chat/computer.rs), so an old link reads the chat where it goes on.
fn moved_here(local: &Target, global_ref: &str, flags: &Flags) -> bool {
    static ASKED: std::sync::Mutex<Vec<(String, bool)>> = std::sync::Mutex::new(Vec::new());
    let known = |asked: &Vec<(String, bool)>| {
        asked
            .iter()
            .find(|(asked, _)| asked == global_ref)
            .map(|(_, here)| *here)
    };
    if let Some(here) = ASKED.lock().ok().and_then(|asked| known(&asked)) {
        return here;
    }
    let here = request_gxserver_rpc(
        local,
        "/api/findSessions",
        &json!({ "selector": global_ref }),
        flags,
    )
    .is_ok_and(|found| {
        found
            .get("sessions")
            .and_then(Value::as_array)
            .is_some_and(|sessions| !sessions.is_empty())
    });
    if let Ok(mut asked) = ASKED.lock() {
        asked.push((global_ref.to_string(), here));
    }
    here
}

pub fn call_gxserver_rpc(pathname: &str, params: &Value, flags: &Flags) -> CliResult<Value> {
    let target = resolve_gxserver_server_target(flags, params)?;
    request_gxserver_rpc(&target, pathname, params, flags)
}

/// Like `call_gxserver_rpc`, but posts `body` as-is instead of wrapping it in
/// the `{"params", "protocolVersion"}` envelope. For the few endpoints that read
/// a flat body, such as `/api/recordClientEvent`.
pub fn call_gxserver_flat_body(pathname: &str, body: &Value, flags: &Flags) -> CliResult<Value> {
    let target = resolve_gxserver_server_target(flags, body)?;
    request_gxserver_body(&target, pathname, body, flags)
}

pub fn request_gxserver_rpc(
    target: &Target,
    pathname: &str,
    params: &Value,
    flags: &Flags,
) -> CliResult<Value> {
    let body = json!({
        "params": params,
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
    });
    request_gxserver_body(target, pathname, &body, flags)
}

fn request_gxserver_body(
    target: &Target,
    pathname: &str,
    body: &Value,
    flags: &Flags,
) -> CliResult<Value> {
    let body = match request_gxserver_envelope(target, pathname, body, flags) {
        Err(CliError::Rpc { message, response })
            if response.get("error").and_then(Value::as_str)
                == Some(ghostex_gx_protocol::approval::APPROVAL_REQUIRED_ERROR)
                && !flags.truthy("no-wait") =>
        {
            let approval_id = wait_for_approval(target, &message, &response, flags)?;
            let mut retry = body.clone();
            match retry.get_mut("params").and_then(Value::as_object_mut) {
                Some(params) => {
                    params.insert(
                        ghostex_gx_protocol::approval::APPROVAL_ID_PARAM.to_string(),
                        Value::String(approval_id),
                    );
                }
                None => return Err(CliError::Rpc { message, response }),
            }
            request_gxserver_envelope(target, pathname, &retry, flags)?
        }
        other => other?,
    };
    let mut merged = Map::new();
    merged.insert("ok".to_string(), Value::Bool(true));
    if let Some(result) = body.get("result").and_then(Value::as_object) {
        for (key, value) in result {
            merged.insert(key.clone(), value.clone());
        }
    }
    merged.insert(
        "requestId".to_string(),
        body.get("requestId").cloned().unwrap_or(Value::Null),
    );
    Ok(Value::Object(merged))
}

/// Where this computer's asks are approved, from its `/api/securityStatus` answer (`approvesHere`,
/// CDXC:Security 2026-11-17 at `approvers_here` in server/src/server/security_http.rs): "in
/// Ghostex on Mohamads-MacBook-Pro-2 or on your phone (Pixel 9)". `None` from a gxserver that
/// doesn't say, or when nothing can approve there yet.
pub(crate) fn where_to_approve(status: &Value) -> Option<String> {
    let mut entries: Vec<&Value> = status.get("approvesHere")?.as_array()?.iter().collect();
    // The user's other computers and phones first: this computer's own screen is the one a
    // headless user doesn't look at.
    entries.sort_by_key(|entry| entry.get("kind").and_then(Value::as_str) == Some("thisApp"));
    let places: Vec<String> = entries
        .into_iter()
        .filter_map(|entry| {
            let name = entry.get("name")?.as_str()?;
            Some(match entry.get("kind").and_then(Value::as_str) {
                Some("thisApp") => "in the Ghostex app on this computer".to_string(),
                Some("phone") => format!("on your phone ({name})"),
                _ => format!("in Ghostex on {name}"),
            })
        })
        .collect();
    match places.as_slice() {
        [] => None,
        [one] => Some(one.clone()),
        [rest @ .., last] => Some(format!("{} or {last}", rest.join(", "))),
    }
}

/*
CDXC:Security 2026-11-08 WHY:
An agent or the user's own terminal can only ask for a sensitive action (GitHub #495): gxserver answers `approvalRequired` and shows the request on the computer and phone. The CLI says so on stderr, waits for the answer (`--no-wait` returns at once), and repeats the same call with the approval id, which gxserver spends only on that exact change.
*/
pub fn wait_for_approval(
    target: &Target,
    message: &str,
    response: &Value,
    flags: &Flags,
) -> CliResult<String> {
    let id = response
        .pointer("/approval/id")
        .and_then(Value::as_str)
        .ok_or_else(|| CliError::Other(message.to_string()))?
        .to_string();
    let expires_at_ms = response
        .pointer("/approval/expiresAtMs")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let summary = response
        .pointer("/approval/summary")
        .and_then(Value::as_str)
        .unwrap_or("this change");
    let executor_setup = matches!(
        response.pointer("/approval/action").and_then(Value::as_str),
        Some("installExecutor" | "useLocalExecutor")
    );
    let made_on_approval = response
        .pointer("/approval/action")
        .cloned()
        .and_then(|action| {
            serde_json::from_value::<ghostex_gx_protocol::approval::SensitiveAction>(action).ok()
        })
        .is_some_and(|action| action.is_made_on_approval());
    let status = request_gxserver_envelope(
        target,
        crate::security::SECURITY_STATUS_ENDPOINT,
        &json!({ "params": {}, "protocolVersion": GXSERVER_PROTOCOL_VERSION }),
        flags,
    )
    .ok()
    .and_then(|envelope| envelope.get("result").cloned());
    match status.as_ref().and_then(where_to_approve) {
        _ if executor_setup => eprintln!("Waiting for the owner to approve in the Ghostex app on an owner computer or a paired phone. {summary} Ctrl+C only stops waiting."),
        Some(place) => eprintln!(
            "Waiting for your approval: {summary}. Approve it {place}, where it shows as a card while Ghostex is open. (Ctrl+C to stop waiting.)"
        ),
        None => eprintln!(
            "Waiting for your approval on your computer or phone: {summary}. (Ghostex shows it there; Ctrl+C to stop waiting.)"
        ),
    }
    loop {
        std::thread::sleep(Duration::from_secs(2));
        let read = request_gxserver_envelope(
            target,
            crate::security::APPROVALS_READ_ENDPOINT,
            &json!({ "params": { "id": id }, "protocolVersion": GXSERVER_PROTOCOL_VERSION }),
            flags,
        )?;
        let status = read
            .pointer("/result/request/status")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match status {
            "approved" if !made_on_approval => return Ok(id),
            // gxserver made the change itself, which "approved" doesn't say yet.
            "consumed" if made_on_approval => return Ok(id),
            // The user allowed it another way, such as a higher limit set in Settings.
            "expired" if read.pointer("/result/request/notNeeded") == Some(&Value::Bool(true)) => {
                return Ok(id)
            }
            "denied" if executor_setup => {
                return Err(CliError::Other(
                    "The Executor request was denied or cancelled.".into(),
                ))
            }
            "consumed" if executor_setup => {
                return Err(CliError::Other(
                    "This Executor request was already used. Check status.".into(),
                ))
            }
            "denied" => return Err(CliError::Other(format!("You denied this: {summary}."))),
            "expired" | "consumed" => {
                return Err(CliError::Other(format!(
                    "Nobody approved this in time: {summary}. Run the command again to ask again."
                )));
            }
            _ => {}
        }
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as u64)
            .unwrap_or(0);
        if expires_at_ms > 0 && now_ms > expires_at_ms + 5_000 {
            return Err(CliError::Other(format!(
                "Nobody approved this in time: {summary}. Run the command again to ask again."
            )));
        }
    }
}

/// CDXC:Coordinators 2026-11-05 DECISION:
/// User: a thread's approval card relayed to its coordinator's chat is answered only by the user's
/// own click there, never by the coordinator ("It must never approve on the user's behalf"). The
/// chat sends that answer with `relayedFrom`; the CLI, which agents run, never sends one, whatever
/// command or raw RPC asks for it.
/// SEE-ALSO: server/src/coordinators/relay.rs, server/src/session_chat_send/answer_http.rs.
fn refuse_relayed_answer(body: &Value) -> CliResult<()> {
    if body.pointer("/params/relayedFrom").is_some() || body.get("relayedFrom").is_some() {
        return Err(CliError::Other(
            "Only the user can answer a thread's approval relayed to a coordinator's chat, with a click on its card in Ghostex. Tell the user it is waiting there.".into(),
        ));
    }
    Ok(())
}

/// An answer sent from inside an agent session says so (`agentCaller`), so gxserver refuses it
/// for a thread whose approval card waits on the user in its coordinator's chat
/// (coordinators/relay.rs `refuse_agent_answer`): the coordinator could otherwise answer the
/// thread's card directly instead of through the relay.
fn with_agent_caller(pathname: &str, body: &Value) -> Option<Value> {
    if pathname != "/api/answerSessionChatPrompt" {
        return None;
    }
    let caller = caller_session_from_env()?;
    let mut body = body.clone();
    body.get_mut("params")?
        .as_object_mut()?
        .insert("agentCaller".to_string(), Value::String(caller));
    Some(body)
}

/// The session this CLI runs in, from the variables Ghostex sets in every session, only when
/// proven by a `gxs_` session token or by running inside a Ghostex session pane.
pub fn caller_session_from_env() -> Option<String> {
    let env_session = [
        "GHOSTEX_GLOBAL_SESSION_REF",
        "GHOSTEX_NATIVE_SESSION_ID",
        "GHOSTEX_SESSION_ID",
        "ZMX_SESSION",
    ]
    .into_iter()
    .find_map(|key| {
        std::env::var(key)
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    });
    if session_token::held().is_of_a_session() {
        return env_session;
    }
    // CDXC:SessionIdentity 2026-12-07 WHY (GitHub #1356):
    // Without the session's `gxs_` token, an inherited `ZMX_SESSION` (or `GHOSTEX_*` id) outside a
    // Ghostex session pane is not proof of being that session (e.g. a menu-bar app opened from an
    // agent pane). Inside a session pane (`in_session_pane`), keep naming the session so
    // `env -u GHOSTEX_SESSION_TOKEN_FILE` inside a pane still sets `x-ghostex-caller-session` and
    // cannot bypass gxserver's token-file gates (`token_file_names_session`).
    if env_session.is_some() && crate::agent_hooks::caller_ancestry().in_session_pane {
        return env_session;
    }
    None
}

/// The gxserver response envelope (`{ok, result, requestId, ...}`) exactly as the daemon sent it,
/// for a caller that needs `result` untouched rather than spread into the top level.
///
/// A refusal is still an `Err`: [`CliError::Rpc`] keeps the daemon's body, so its `error` code
/// survives for the caller.
pub fn request_gxserver_envelope(
    target: &Target,
    pathname: &str,
    body: &Value,
    flags: &Flags,
) -> CliResult<Value> {
    let mut answer = send_gxserver_envelope(target, pathname, body, flags);
    // This command outlived a restart of its chat: gxserver refused the call before running it.
    if matches!(&answer, Err(CliError::Rpc { response, .. }) if response["error"] == "unauthorized")
    {
        if let Some(token) = present_session_token(&target.token) {
            let target = Target {
                token,
                ..target.clone()
            };
            answer = send_gxserver_envelope(&target, pathname, body, flags);
        }
    }
    // Marked once the request is answered, so a summary read that started before it is not reused.
    crate::ghostex_cli::sessions::note_gxserver_request(pathname);
    answer
}

fn send_gxserver_envelope(
    target: &Target,
    pathname: &str,
    body: &Value,
    flags: &Flags,
) -> CliResult<Value> {
    refuse_relayed_answer(body)?;
    super::flow_limits::refuse_for_flow_chat(target, pathname)?;
    let marked = with_agent_caller(pathname, body);
    let body = marked.as_ref().unwrap_or(body);
    let _tunnel = ensure_gxserver_tunnel_for_rpc(target, flags)?;
    let explicit_timeout_ms = flags
        .number("timeout")
        .or_else(|| flags.number("timeoutMs"));
    let timeout_ms = explicit_timeout_ms.unwrap_or(15_000.0);
    let body_text = body.to_string();
    let request_id = uuid::Uuid::new_v4().to_string();
    // The security log names the session a sensitive request came from (server/src/audit/caller.rs).
    let caller_session = caller_session_from_env();
    // The token goes only to a listener of this account (ghostex_paths::loopback_owner).
    ghostex_paths::loopback_owner::check_url(&target.base_url)
        .map_err(|error| CliError::Other(error.to_string()))?;
    let attempt = |limit: Duration| {
        // A gxserver still starting is waited out within the same time limit (packages/gx-protocol/src/starting.rs).
        crate::http_client::wait_out_server_starting(
            Instant::now() + limit,
            |remaining| {
                let mut request = crate::http_agent::answering_agent()
                    .post(format!("{}{}", target.base_url, pathname))
                    .header("authorization", format!("Bearer {}", target.token))
                    .header("content-type", "application/json")
                    .header("x-request-id", &request_id)
                    .header(
                        GXSERVER_PROTOCOL_HEADER,
                        GXSERVER_PROTOCOL_VERSION.to_string(),
                    );
                // Its card goes away with its caller, so it doesn't run on without one.
                if pathname != "/api/callGhostexTool" {
                    request = request.header(REQUEST_ONCE_HEADER, &request_id);
                }
                if let Some(session) = &caller_session {
                    request = request.header(crate::audit::CALLER_SESSION_HEADER, session.as_str());
                }
                request
                    .config()
                    .timeout_global(Some(remaining.max(Duration::from_millis(1))))
                    .build()
                    .send(body_text.as_str())
                    .map(status_and_json_body)
            },
            starting_retry_after,
        )
    };
    let started = Instant::now();
    let mut outcome = attempt(Duration::from_millis(timeout_ms.max(0.0) as u64));
    // A caller that set its own time limit keeps it; a relayed call has its own slow-side report.
    if explicit_timeout_ms.is_none() && target.kind != "computer" {
        outcome = retry_while_busy(target, pathname, started, outcome, &attempt);
    }
    let (status_ok, status, response_body) = match outcome {
        Ok(answer) => answer,
        Err(error) if timed_out_after_connecting(&error) => {
            return Err(timeout_error(
                target,
                pathname,
                body,
                &request_id,
                (started.elapsed().as_millis() as f64).max(timeout_ms),
                flags.text("computer").as_deref(),
            ));
        }
        Err(error) => {
            return Err(connection_error_for_target(target, &error.to_string()));
        }
    };
    if let Some(body) = &response_body {
        if body.get("product").and_then(Value::as_str) == Some(GXSERVER_PRODUCT) {
            if let Some(protocol_version) = body.get("protocolVersion") {
                if protocol_version.as_u64() != Some(GXSERVER_PROTOCOL_VERSION) {
                    return Err(rpc_error(json!({
                        "error": "protocolMismatch",
                        "message": format!(
                            "gxserver protocol mismatch. Expected protocol {GXSERVER_PROTOCOL_VERSION}, got {}. Update Ghostex and gxserver so their protocol versions match.",
                            js_value_to_string(protocol_version)
                        ),
                        "ok": false,
                    })));
                }
            }
        }
    }
    let body_not_ok = response_body
        .as_ref()
        .map(|body| body.get("ok") == Some(&Value::Bool(false)))
        .unwrap_or(false);
    if !status_ok || body_not_ok {
        if let Some(copy) = other_copy_that_refused(target, status) {
            return Err(rpc_error(copy));
        }
        return Err(rpc_error(response_body.unwrap_or_else(|| {
            json!({
                "error": format!("http-{status}"),
                "message": format!("gxserver HTTP {status}"),
                "ok": false,
            })
        })));
    }
    Ok(response_body.unwrap_or_else(|| json!({})))
}

/// The error when another copy of Ghostex, which has this one's port, refused this one's token.
fn other_copy_that_refused(target: &Target, status: u16) -> Option<Value> {
    if status != 401 || target.kind != "local" {
        return None;
    }
    let port = url::Url::parse(&target.base_url).ok()?.port()?;
    let copy = ghostex_paths::port_conflict::other_copy(port)?;
    Some(json!({
        "error": ghostex_paths::port_conflict::OTHER_COPY_CODE,
        "message": copy.to_string(),
        "ok": false,
    }))
}

type EnvelopeOutcome = Result<(bool, u16, Option<Value>), ureq::Error>;

/// How long the CLI keeps retrying a gxserver that is running but busy, or briefly gone.
const BUSY_RETRY_TOTAL: Duration = Duration::from_secs(5 * 60);
/// Each retry waits this long for its answer (a repeat joins the run still going on gxserver).
const BUSY_RETRY_ATTEMPT: Duration = Duration::from_secs(30);
/// A gxserver that refuses connections for this long is not restarting: it is gone.
const REFUSED_RETRY_TOTAL: Duration = Duration::from_secs(20);

/// CDXC:Cli 2026-12-08 DECISION:
/// User, after coordinator updates were lost while a rebuild kept the computer busy: "yea retry
/// when he's back and available". A request gxserver accepted but did not answer in time is sent
/// again, with the same once key, until it answers or [`BUSY_RETRY_TOTAL`] has passed; a refused
/// connection (gxserver restarting) is retried for [`REFUSED_RETRY_TOTAL`]. A write is repeated
/// only when gxserver's health lists `requestOnce`, so the repeat joins the first run instead of
/// applying twice (server/src/server/request_once.rs); against an older gxserver only reads are
/// retried. One line on stderr says the CLI is waiting, so an agent knows not to give up.
fn retry_while_busy(
    target: &Target,
    pathname: &str,
    started: Instant,
    mut outcome: EnvelopeOutcome,
    attempt: &dyn Fn(Duration) -> EnvelopeOutcome,
) -> EnvelopeOutcome {
    let local = is_local_gxserver_target(target);
    let mut said_busy = false;
    let mut timed_out = false;
    let mut repeat_safe: Option<bool> = None;
    let mut pause = Duration::from_millis(500);
    loop {
        let refused = match &outcome {
            Err(error) if timed_out_after_connecting(error) => false,
            Err(error) if local && refused_connection(error) => true,
            _ => return outcome,
        };
        // Refused after a timeout: gxserver restarted, and the run it lost may have applied.
        if refused && timed_out {
            return outcome;
        }
        timed_out |= !refused;
        let limit = if refused {
            REFUSED_RETRY_TOTAL
        } else {
            BUSY_RETRY_TOTAL
        };
        let left = limit.saturating_sub(started.elapsed());
        if left.is_zero() {
            return outcome;
        }
        if !refused && repeat_safe.is_none() {
            // Ask once whether this gxserver answers a repeat from the first run. A health check
            // that does not answer either means it is still busy: wait and ask again with backoff.
            match fetch_gxserver_health_typed(target, 5_000) {
                Ok(Some(health)) => {
                    repeat_safe = Some(answers_repeats(&health) || reads_only(pathname))
                }
                Ok(None) => repeat_safe = Some(reads_only(pathname)),
                Err(HealthFetchError::Refused(_)) if local && timed_out => {
                    // Refused after a timeout means gxserver restarted; the lost run may already
                    // have applied, so do not spin or retry.
                    return outcome;
                }
                Err(_) => {}
            }
            if repeat_safe == Some(false) {
                return outcome;
            }
        }
        if !said_busy {
            eprintln!(
                "gxserver is busy, retrying until it answers (up to {} min)...",
                limit.as_secs() / 60
            );
            said_busy = true;
        }
        if refused || repeat_safe.is_none() {
            std::thread::sleep(pause.min(left));
            pause = (pause * 2).min(Duration::from_secs(4));
        }
        let left = limit.saturating_sub(started.elapsed());
        if left.is_zero() {
            return outcome;
        }
        if refused || repeat_safe == Some(true) {
            outcome = attempt(BUSY_RETRY_ATTEMPT.min(left));
        }
    }
}

fn refused_connection(error: &ureq::Error) -> bool {
    matches!(error, ureq::Error::Io(io) if io.kind() == std::io::ErrorKind::ConnectionRefused)
        || matches!(error, ureq::Error::ConnectionFailed)
}

fn answers_repeats(health: &Value) -> bool {
    health
        .get("capabilities")
        .and_then(Value::as_array)
        .is_some_and(|capabilities| {
            capabilities.iter().any(|capability| {
                capability.as_str() == Some(crate::server::request_once::REQUEST_ONCE_CAPABILITY)
            })
        })
}

/// A route that only reads, safe to send twice to a gxserver without once keys.
fn reads_only(pathname: &str) -> bool {
    let name = pathname.strip_prefix("/api/").unwrap_or(pathname);
    ["list", "get", "read", "find", "search", "health"]
        .iter()
        .any(|verb| name.starts_with(verb))
}

/// The advised wait when an answer is a starting gxserver's.
fn starting_retry_after(
    answer: &Result<(bool, u16, Option<Value>), ureq::Error>,
) -> Option<Duration> {
    match answer {
        Ok((false, 503, Some(body))) => {
            ghostex_gx_protocol::server_starting_retry_after_value(body)
        }
        _ => None,
    }
}

/// Whether the status is a success, the status, and the JSON body.
pub(super) fn status_and_json_body(
    response: ureq::http::Response<ureq::Body>,
) -> (bool, u16, Option<Value>) {
    let status = response.status().as_u16();
    (
        (200..400).contains(&status),
        status,
        read_json_body(response),
    )
}

fn read_json_body(response: ureq::http::Response<ureq::Body>) -> Option<Value> {
    let mut text = String::new();
    response
        .into_body()
        .into_reader()
        .take(32 * 1024 * 1024)
        .read_to_string(&mut text)
        .ok()?;
    parse_json_value(&text)
}

/// A request gxserver accepted but did not answer in time. A refused connection is an `Io` error
/// and an unresolvable name `HostNotFound`; only a timeout outside the resolve and connect steps
/// counts. The time limit is the request's global one, so a connect that hangs until the limit
/// also reads as a timeout (on loopback, where gxserver listens, a connect never hangs).
fn timed_out_after_connecting(error: &ureq::Error) -> bool {
    matches!(error, ureq::Error::Timeout(_)) && !crate::http_agent::never_connected(error)
}

/// CDXC:Cli 2026-10-05 WHY:
/// A request that timed out while gxserver was running said "Could not connect to local gxserver … Start it with gx server start", which sent callers off to start a server that was up and, for a send, hid that gxserver keeps typing the message after the CLI stops waiting. A timeout now says so, and a send's says the message may still arrive and to retry only with the same request id, which gxserver delivers at most once (session_chat_send_requests.rs). A refused connection keeps the start-it-first message.
fn timeout_error(
    target: &Target,
    pathname: &str,
    body: &Value,
    request_id: &str,
    timeout_ms: f64,
    computer: Option<&str>,
) -> CliError {
    if target.kind == "computer" {
        return super::computers::relayed_timeout_error(
            target, pathname, body, request_id, timeout_ms, computer,
        );
    }
    let mut message = format!(
        "gxserver at {} did not answer {} within {} ms. It is running but did not finish in time; the request may still complete.",
        target.base_url,
        pathname,
        timeout_ms.max(0.0) as u64
    );
    append_send_retry_hint(&mut message, pathname, body);
    CliError::Timeout {
        message,
        request_id: None,
        created: None,
    }
}

pub(super) fn append_send_retry_hint(message: &mut String, pathname: &str, body: &Value) {
    if matches!(
        pathname,
        "/api/sendSessionChatMessage"
            | "/api/queueSessionChatPrompt"
            | "/api/answerSessionChatPrompt"
            | "/api/sendSessionChatQueuedPrompt"
    ) {
        message.push_str(" The message may still be delivered: read the chat before sending it again, and retry only with the same request id");
        if let Some(id) = body
            .pointer("/params/sendRequestId")
            .and_then(Value::as_str)
        {
            message.push_str(&format!(" ({id})"));
        }
        message.push_str(" (--request-id for ghostex agents send, --send-request-id for the chat commands) so it is never delivered twice.");
    }
}

fn connection_error_for_target(target: &Target, _detail: &str) -> CliError {
    let message = if target.kind == "tailcat" {
        format!(
            "Could not connect to tailcat gxserver profile{} at {}. Check that the remote Ghostex has tailcat enabled and is serving port {}, that the profile's tailcatToken is that host's current address, and that the tailcat binary is installed locally.",
            target.profile_suffix(),
            target.base_url,
            target
                .tailcat_plan
                .as_ref()
                .map(|plan| plan.remote_port)
                .unwrap_or(GXSERVER_TAILCAT_DEFAULT_REMOTE_PORT)
        )
    } else if target.kind == "ssh" {
        format!(
            "Could not connect to SSH gxserver profile{} at {}. Check SSH access, remote gxserver status, and the local tunnel, then retry.",
            target.profile_suffix(),
            target.base_url
        )
    } else if is_local_gxserver_target(target) && super::codex_shell::in_sandbox_without_network() {
        super::codex_shell::sandbox_error(&target.base_url)
    } else if is_local_gxserver_target(target) {
        format!(
            "Could not connect to local gxserver at {}. Start it with \"gx server start\" and retry.",
            target.base_url
        )
    } else {
        format!(
            "Could not connect to remote gxserver at {}. Start gxserver on that host and retry.",
            target.base_url
        )
    };
    CliError::Connection(message)
}

fn js_value_to_string(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// CDXC:Cli 2026-10-04 WHY:
/// A global ref is this machine's when its server id is the one in the local gxserver's `identity.json`, beside the auth token the local target already reads. Deciding it only by a 1-second `/api/health/server` probe failed whenever gxserver answered slowly (just after a restart): `ghostex agents send` then resolved its own sender ref `S8g:…` as a remote server with no connection profile and refused the send. The probe stays for a state folder without the file.
pub fn local_gxserver_server_id() -> Option<String> {
    let text = std::fs::read_to_string(gxserver_root().join("identity.json")).ok()?;
    let identity = parse_json_value(&text)?;
    identity
        .get("serverId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

pub fn resolve_gxserver_server_target(flags: &Flags, params: &Value) -> CliResult<Target> {
    let server = flags
        .text("server")
        .or_else(|| std::env::var("GHOSTEX_GXSERVER_SERVER").ok())
        .unwrap_or_else(|| "local".to_string());
    let server = {
        let trimmed = server.trim().to_string();
        if trimmed.is_empty() {
            "local".to_string()
        } else {
            trimmed
        }
    };
    /*
    CDXC:RemotePairing 2026-10-17 WHY:
    A global ref (`S8g:P46v4:G7kuo`) used to pick its server before an explicit `--server` was read,
    so a CLI talking to another machine through `--server http://…` or a profile was refused with
    "no gxserver connection profile exists" for that machine's own refs, while `P46v4:G7kuo` worked.
    An explicit server now wins; the ref only has to belong to it, which its health check confirms
    when it reports a server id.
    */
    /*
    CDXC:RemoteMachines 2026-11-03 WHY:
    `--computer <name>` and a session ref of a connected computer go to this computer's own gxserver, which relays them over the connection the desktop app already has (connected_computers/relay.rs). The CLI never holds the other computer's token, and every verb that reaches gxserver through here works on the other computer unchanged.
    */
    if flags.contains("computer") {
        let wanted = flags
            .text("computer")
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty() && value != "true")
            .ok_or_else(|| {
                CliError::Other("--computer requires a computer name or server id.".to_string())
            })?;
        if server != "local" {
            return Err(CliError::Other(
                "Use --computer or --server, not both.".to_string(),
            ));
        }
        let local = resolve_local_gxserver_target()?;
        let Some(target) = super::computers::computer_flag_target(&local, &wanted)? else {
            return Ok(local);
        };
        if let Some(global_ref) = find_global_ref_candidate(params) {
            let ref_server = global_ref.split(':').next().unwrap_or_default();
            if Some(ref_server) != target.server_id.as_deref() {
                return Err(CliError::Other(format!(
                    "{global_ref} is a session on another computer than --computer {wanted}; leave out --computer, the ref says where it runs."
                )));
            }
        }
        return Ok(target);
    }
    if let Some(global_ref) = find_global_ref_candidate(params) {
        let server_id = global_ref.split(':').next().unwrap_or_default().to_string();
        if server != "local" {
            let target = resolve_named_gxserver_target(&server, flags)?;
            if let Ok(Some(health)) = fetch_gxserver_health(&target, 2_000) {
                if let Some(answered) = health.get("serverId").and_then(Value::as_str) {
                    if answered != server_id {
                        return Err(CliError::Other(format!(
                            "Global session ref {global_ref} targets {server_id}, but --server {server} is {answered}."
                        )));
                    }
                }
            }
            return Ok(target);
        }
        let local = resolve_local_gxserver_target()?;
        if local_gxserver_server_id().as_deref() == Some(server_id.as_str()) {
            return Ok(local);
        }
        if let Ok(Some(health)) = fetch_gxserver_health(&local, 1_000) {
            if health.get("serverId").and_then(Value::as_str) == Some(server_id.as_str()) {
                return Ok(local);
            }
        }
        if moved_here(&local, &global_ref, flags) {
            return Ok(local);
        }
        if let Some(target) = super::computers::ref_target(&local, &server_id)? {
            return Ok(target);
        }
        let Some(profile) = find_gxserver_connection_profile_by_server_id(&server_id) else {
            return Err(CliError::Other(format!(
                "{global_ref} is a session on a computer this one isn't connected to. Open Settings > Devices (`ghostex settings open --tab remote`) so the user can connect it, or list connected sessions with `ghostex sessions --computer <name>`."
            )));
        };
        return resolve_gxserver_profile_target(&profile, flags);
    }
    resolve_named_gxserver_target(&server, flags)
}

/// The gxserver `--server` names: `local`, an `ssh://` URL, `tailcat:<address>`, an `http(s)://`
/// URL, or a connection profile.
fn resolve_named_gxserver_target(server: &str, flags: &Flags) -> CliResult<Target> {
    let server = server.to_string();
    if server == "local" {
        return resolve_local_gxserver_target();
    }
    if server.starts_with("ssh://") {
        let profile = json!({
            "id": server,
            "name": server,
            "sshUrl": server,
            "transport": "ssh",
        });
        return resolve_gxserver_profile_target(&profile, flags);
    }
    /*
    CDXC:RemotePairing 2026-09-01:
    The inline form requires the explicit `tailcat:` prefix. Address blobs
    start with "tc" and are otherwise opaque, so sniffing a bare blob would
    make any connection profile whose name starts with "tc" unreachable.
    */
    if let Some(address_blob) = server.strip_prefix("tailcat:") {
        let address_blob = address_blob.trim();
        if address_blob.is_empty() {
            return Err(CliError::Other(
                "--server tailcat:<address> needs the remote host's tailcat address.".to_string(),
            ));
        }
        let profile = json!({
            "id": server,
            "name": server,
            "tailcatToken": address_blob,
            "transport": "tailcat",
        });
        return resolve_gxserver_profile_target(&profile, flags);
    }
    if server.starts_with("http://") || server.starts_with("https://") {
        return Ok(Target {
            base_url: server.trim_end_matches('/').to_string(),
            forward_plan: None,
            kind: "direct".to_string(),
            profile_id: None,
            server_id: None,
            tailcat_plan: None,
            token: read_gxserver_credential_secret_from_flags(flags)?,
        });
    }
    let Some(profile) = read_gxserver_connection_profile(&server) else {
        return Err(CliError::Other(format!(
            "gxserver profile \"{server}\" was not found in {}.",
            gxserver_connections_path().display()
        )));
    };
    resolve_gxserver_profile_target(&profile, flags)
}

/*
CDXC:ServerDaemon 2026-08-20:
The daemon already lets a compat/dev run move its loopback listener with
GHOSTEX_GXSERVER_DEV_PORT (see `config::read_selected_local_api_port`). The CLI
hardcoded 58744, so `gx` against such a daemon silently talked to the packaged
one on the default port and failed on its auth token. Read the same variable so
one setting describes one daemon; unset or unparseable keeps the product port.
*/
pub fn local_gxserver_api_port() -> u16 {
    std::env::var(crate::constants::GXSERVER_DEV_LOCAL_API_PORT_ENV)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .and_then(|value| value.parse::<u16>().ok())
        .filter(|port| *port != 0)
        .or_else(|| ghostex_paths::portable::ports().map(|ports| ports.gxserver))
        .unwrap_or_else(crate::config::default_local_api_port)
}

pub fn resolve_local_gxserver_target() -> CliResult<Target> {
    let token = read_local_gxserver_auth_token()?;
    Ok(Target {
        base_url: format!(
            "http://{GXSERVER_LOCAL_API_HOST}:{}",
            local_gxserver_api_port()
        ),
        forward_plan: None,
        kind: "local".to_string(),
        profile_id: None,
        server_id: None,
        tailcat_plan: None,
        token,
    })
}

/*
CDXC:Security 2026-11-08 WHY:
Inside a Ghostex session the CLI speaks as that session, with the `gxs_` token gxserver gave it at start (in the file `GHOSTEX_SESSION_TOKEN_FILE` names, crate::security), so gxserver knows which session asked, a coordinator manages only its own threads, and the token dies with the session. Outside a session it falls back to the token file, which now carries agent-level powers only (plus thread management, user decision 3A of #495).
CDXC:Secrets 2026-11-18: a Codex whose environment policy hides `GHOSTEX_SESSION_TOKEN_FILE` from its commands still speaks as its session: the CLI takes it, as it starts, from the `codex` process of the pane that owns its process tree, before this function runs (agent_hooks/ancestor_session.rs `adopt_ancestor_session_for_cli`).
*/
pub fn read_local_gxserver_auth_token() -> CliResult<String> {
    match session_token::held() {
        Held::Token { token, .. } => return Ok(present_session_token(&token).unwrap_or(token)),
        // Never the token file: a command an ended session left running would act as the user.
        Held::Ended => return Err(ended_session()),
        Held::None => {}
    }
    let token = std::fs::read_to_string(gxserver_auth_token_path())
        .unwrap_or_default()
        .trim()
        .to_string();
    if token.is_empty() {
        return Err(CliError::Connection(format!(
            "Could not read local gxserver auth token at {}. Start gxserver with \"gx server start\" and retry.",
            gxserver_auth_token_path().display()
        )));
    }
    Ok(token)
}

/// Why a command whose session's key file is gone stops.
pub fn ended_session() -> CliError {
    CliError::Other("The Ghostex session this command belongs to has ended (GHOSTEX_SESSION_TOKEN_FILE names no key any more), so it can't speak for it. Run it from an open session, or from your own terminal outside Ghostex.".into())
}

/// The token this process's session holds now, when `held` is no longer any session's: a script a
/// chat started before its terminal was started again keeps the ended one in its environment, when
/// an older gxserver started that chat; later ones read it from a file
/// (CDXC:Security 2026-12-26 in security/session_tokens.rs). Never the token file, which may do
/// more than the session may.
fn present_session_token(held: &str) -> Option<String> {
    if !session_token::is_token(held) {
        return None;
    }
    let session = std::env::var("GHOSTEX_GLOBAL_SESSION_REF").ok()?;
    let (Some(project_id), Some(session_id)) =
        crate::agent_hooks::probing::parse_global_session_ref(&session)
    else {
        return None;
    };
    let file = crate::security::persist::security_file(gxserver_auth_token_path().parent()?);
    let saved = crate::security::persist::load(&file).ok()?.session_tokens;
    if saved.iter().any(|entry| entry.token == held) {
        return None;
    }
    saved
        .into_iter()
        .find(|entry| entry.project_id == project_id && entry.session_id == session_id)
        .map(|entry| entry.token)
}

enum HealthFetchError {
    Refused(String),
    Other(String),
}

fn fetch_gxserver_health_typed(
    target: &Target,
    timeout_ms: u64,
) -> Result<Option<Value>, HealthFetchError> {
    ghostex_paths::loopback_owner::check_url(&target.base_url)
        .map_err(|error| HealthFetchError::Other(error.to_string()))?;
    let outcome = crate::http_client::wait_out_server_starting(
        Instant::now() + Duration::from_millis(timeout_ms),
        |remaining| {
            crate::http_agent::answering_agent()
                .get(format!(
                    "{}/api/health/server?protocolVersion={GXSERVER_PROTOCOL_VERSION}",
                    target.base_url
                ))
                .header("authorization", format!("Bearer {}", target.token))
                .header(
                    GXSERVER_PROTOCOL_HEADER,
                    GXSERVER_PROTOCOL_VERSION.to_string(),
                )
                .config()
                .timeout_global(Some(remaining.max(Duration::from_millis(1))))
                .build()
                .call()
                .map(status_and_json_body)
        },
        starting_retry_after,
    );
    match outcome {
        Ok((true, _, body)) => Ok(body),
        Ok((false, _, _)) => Ok(None),
        Err(error) if refused_connection(&error) => {
            Err(HealthFetchError::Refused(error.to_string()))
        }
        Err(error) => Err(HealthFetchError::Other(error.to_string())),
    }
}

/// The target's health, waiting out a gxserver that is still starting within `timeout_ms`, as a
/// request in its listen backlog used to.
pub fn fetch_gxserver_health(target: &Target, timeout_ms: u64) -> CliResult<Option<Value>> {
    fetch_gxserver_health_typed(target, timeout_ms).map_err(|error| match error {
        HealthFetchError::Refused(message) | HealthFetchError::Other(message) => {
            CliError::Other(message)
        }
    })
}

fn read_connections_file() -> Option<Value> {
    let text = std::fs::read_to_string(gxserver_connections_path()).ok()?;
    let parsed = parse_json_value(&text)?;
    parsed.is_object().then_some(parsed)
}

pub fn read_gxserver_connection_profile(name: &str) -> Option<Value> {
    let parsed = read_connections_file()?;
    if let Some(profiles) = parsed.get("profiles").and_then(Value::as_array) {
        return profiles
            .iter()
            .find(|profile| {
                profile.get("name").and_then(Value::as_str) == Some(name)
                    || profile.get("id").and_then(Value::as_str) == Some(name)
            })
            .cloned();
    }
    parsed.get(name).cloned()
}

pub fn find_gxserver_connection_profile_by_server_id(server_id: &str) -> Option<Value> {
    let parsed = read_connections_file()?;
    let profiles: Vec<Value> = match parsed.get("profiles").and_then(Value::as_array) {
        Some(profiles) => profiles.clone(),
        None => parsed
            .as_object()
            .map(|object| object.values().cloned().collect())
            .unwrap_or_default(),
    };
    profiles
        .into_iter()
        .find(|profile| profile.get("serverId").and_then(Value::as_str) == Some(server_id))
}

pub fn resolve_gxserver_profile_target(profile: &Value, flags: &Flags) -> CliResult<Target> {
    let transport = profile
        .get("transport")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| {
            if profile.get("sshUrl").and_then(Value::as_str).is_some() {
                "ssh".to_string()
            } else if profile
                .get("tailcatToken")
                .and_then(Value::as_str)
                .is_some()
            {
                "tailcat".to_string()
            } else {
                "direct".to_string()
            }
        });
    let token = read_gxserver_connection_profile_token(profile, flags)?;
    let profile_id = profile
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_string);
    let server_id = profile
        .get("serverId")
        .and_then(Value::as_str)
        .map(str::to_string);
    if transport == "ssh" {
        let local_port = select_cli_forward_local_port(explicit_cli_forward_local_port(flags))?;
        let remote_local_port = flags
            .number("remotePort")
            .map(|port| port as u16)
            .unwrap_or(GXSERVER_LOCAL_API_PORT);
        let forward_plan = create_cli_ssh_forward_plan(profile, local_port, remote_local_port)?;
        return Ok(Target {
            base_url: flags
                .text("baseUrl")
                .unwrap_or_else(|| forward_plan.base_url.clone()),
            forward_plan: Some(forward_plan),
            kind: "ssh".to_string(),
            profile_id,
            server_id,
            tailcat_plan: None,
            token,
        });
    }
    if transport == "tailcat" {
        let local_port = select_cli_forward_local_port(explicit_cli_forward_local_port(flags))?;
        let remote_port = flags
            .number("remotePort")
            .or_else(|| profile.get("remotePort").and_then(Value::as_f64))
            .map(|port| port as u16)
            .filter(|port| *port != 0)
            .unwrap_or(GXSERVER_TAILCAT_DEFAULT_REMOTE_PORT);
        let tailcat_plan = create_cli_tailcat_forward_plan(profile, local_port, remote_port)?;
        return Ok(Target {
            base_url: flags
                .text("baseUrl")
                .unwrap_or_else(|| tailcat_plan.base_url.clone()),
            forward_plan: None,
            kind: "tailcat".to_string(),
            profile_id,
            server_id,
            tailcat_plan: Some(tailcat_plan),
            token,
        });
    }
    let base_url = profile
        .get("baseUrl")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim_end_matches('/')
        .to_string();
    if base_url.is_empty() {
        let label = profile
            .get("name")
            .or_else(|| profile.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("undefined");
        return Err(CliError::Other(format!(
            "gxserver profile \"{label}\" is missing baseUrl."
        )));
    }
    Ok(Target {
        base_url,
        forward_plan: None,
        kind: if transport == "tailscale" {
            "tailscale".to_string()
        } else {
            "direct".to_string()
        },
        profile_id,
        server_id,
        tailcat_plan: None,
        token,
    })
}

/// Both forwarding transports honour the same local-port overrides, so the
/// ssh and tailcat arms read them through one helper.
fn explicit_cli_forward_local_port(flags: &Flags) -> Option<u16> {
    flags
        .number("localPort")
        .or_else(|| flags.number("forwardPort"))
        .or_else(|| {
            flags
                .text("baseUrl")
                .and_then(|base_url| local_port_from_base_url(&base_url))
        })
        .map(|port| port as u16)
        .filter(|port| *port != 0)
}

fn local_port_from_base_url(base_url: &str) -> Option<f64> {
    let rest = base_url
        .strip_prefix("http://")
        .or_else(|| base_url.strip_prefix("https://"))?;
    let host_port = rest.split('/').next()?;
    let (host, port) = host_port.rsplit_once(':')?;
    if host == "127.0.0.1" || host == "localhost" {
        js_number(port)
    } else {
        None
    }
}

fn select_cli_forward_local_port(explicit_local_port: Option<u16>) -> CliResult<u16> {
    if let Some(port) = explicit_local_port {
        return Ok(port);
    }
    for port in GXSERVER_SSH_FORWARD_DEFAULT_PORT
        ..GXSERVER_SSH_FORWARD_DEFAULT_PORT + GXSERVER_SSH_FORWARD_PORT_SCAN_LIMIT
    {
        if TcpListener::bind((GXSERVER_LOCAL_API_HOST, port)).is_ok() {
            return Ok(port);
        }
    }
    let listener = TcpListener::bind((GXSERVER_LOCAL_API_HOST, 0)).map_err(|_| {
        CliError::Other(
            "Could not reserve an ephemeral local port for the gxserver tunnel.".to_string(),
        )
    })?;
    let port = listener
        .local_addr()
        .map_err(|_| {
            CliError::Other(
                "Could not reserve an ephemeral local port for the gxserver tunnel.".to_string(),
            )
        })?
        .port();
    Ok(port)
}

pub fn read_gxserver_connection_profile_token(profile: &Value, flags: &Flags) -> CliResult<String> {
    if flags.truthy("token") || flags.truthy("tokenStdin") || flags.truthy("tokenFromStdin") {
        return read_gxserver_credential_secret_from_flags(flags);
    }
    if profile.get("token").and_then(Value::as_str).is_some() {
        let label = profile
            .get("name")
            .or_else(|| profile.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("undefined");
        return Err(CliError::Other(format!(
            "gxserver profile \"{label}\" contains a plaintext token. Move it to the OS credential store and keep only tokenSecretRef in {}.",
            gxserver_connections_path().display()
        )));
    }
    let Some(token_secret_ref) = profile.get("tokenSecretRef") else {
        return read_gxserver_credential_secret_from_flags(flags);
    };
    read_gxserver_credential_secret(token_secret_ref)
}

pub fn read_gxserver_credential_secret_from_flags(flags: &Flags) -> CliResult<String> {
    if flags.truthy("tokenStdin") || flags.truthy("tokenFromStdin") {
        let token = read_gxserver_one_shot_token_from_stdin()?
            .trim()
            .to_string();
        if token.is_empty() {
            return Err(CliError::Other(
                "Remote gxserver --token-stdin did not receive a token.".to_string(),
            ));
        }
        return Ok(token);
    }
    if let Some(token) = flags.text("token").filter(|token| !token.is_empty()) {
        return Ok(token);
    }
    Err(CliError::Other(
        "Remote gxserver profiles require an auth token stored in the OS credential store. Add tokenSecretRef to the profile. For temporary one-shot use, pass --token-stdin; --token remains available for legacy scripts but can expose the token in shell history and process listings.".to_string(),
    ))
}

fn read_gxserver_one_shot_token_from_stdin() -> CliResult<String> {
    // stdin can only be drained once, but target resolution runs per RPC call
    // and a verb may issue several; cache the token for the process lifetime.
    static STDIN_TOKEN: OnceLock<String> = OnceLock::new();
    if let Some(token) = STDIN_TOKEN.get() {
        return Ok(token.clone());
    }
    #[cfg(unix)]
    {
        let is_tty = unsafe { libc::isatty(0) == 1 };
        if is_tty {
            return Err(CliError::Other(
                "Remote gxserver --token-stdin requires a token piped on stdin.".to_string(),
            ));
        }
    }
    let mut text = String::new();
    std::io::stdin()
        .read_to_string(&mut text)
        .map_err(|error| CliError::Other(error.to_string()))?;
    Ok(STDIN_TOKEN.get_or_init(|| text).clone())
}

pub fn read_gxserver_credential_secret(secret_ref: &Value) -> CliResult<String> {
    let service = secret_ref
        .get("service")
        .and_then(Value::as_str)
        .unwrap_or("ghostex.gxserver");
    let account = secret_ref
        .get("account")
        .and_then(Value::as_str)
        .unwrap_or("");
    if account.is_empty() {
        return Err(CliError::Other(
            "gxserver credential secret ref is missing account.".to_string(),
        ));
    }
    let output = if cfg!(target_os = "macos") {
        Command::new("security")
            .args(["find-generic-password", "-s", service, "-a", account, "-w"])
            .output()
    } else if cfg!(target_os = "linux") {
        Command::new("secret-tool")
            .args(["lookup", "service", service, "account", account])
            .output()
    } else {
        return Err(CliError::Other(
            "This platform needs a gxserver OS credential-store integration before remote tokens can be read.".to_string(),
        ));
    };
    let output = output.map_err(|error| CliError::Other(error.to_string()))?;
    if !output.status.success() {
        return Err(CliError::Other(format!(
            "Could not read gxserver credential secret for service \"{service}\" account \"{account}\"."
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub fn create_cli_ssh_forward_plan(
    profile: &Value,
    local_port: u16,
    remote_local_port: u16,
) -> CliResult<SshForwardPlan> {
    let ssh_url = profile
        .get("sshUrl")
        .or_else(|| profile.get("id"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let target = parse_cli_ssh_url(ssh_url)?;
    let target_args = cli_ssh_target_args(&target);
    let mut check_command = vec!["ssh".to_string()];
    check_command.extend(target_args.clone());
    check_command.push("command -v gxserver >/dev/null && gxserver status --json".to_string());
    let mut start_command = vec!["ssh".to_string()];
    start_command.extend(target_args.clone());
    start_command.push("gxserver start --background".to_string());
    let mut port_forward_command = vec![
        "ssh".to_string(),
        "-N".to_string(),
        "-o".to_string(),
        "ExitOnForwardFailure=yes".to_string(),
        "-L".to_string(),
        // Bound to 127.0.0.1 explicitly, the address the probe and base_url use, so ssh cannot succeed
        // on ::1 alone while another account holds 127.0.0.1:<port>.
        format!("127.0.0.1:{local_port}:127.0.0.1:{remote_local_port}"),
    ];
    port_forward_command.extend(target_args);
    Ok(SshForwardPlan {
        base_url: format!("http://127.0.0.1:{local_port}"),
        check_command,
        install_guidance: "gxserver is not installed on the remote host. Install the Ghostex server package there, then retry; the SSH helper does not install software silently.".to_string(),
        local_port,
        port_forward_command,
        remote_local_port,
        start_command,
    })
}

struct CliSshUrlTarget {
    host: String,
    port: Option<u16>,
    user: Option<String>,
}

fn parse_cli_ssh_url(value: &str) -> CliResult<CliSshUrlTarget> {
    let error = || CliError::Other("SSH gxserver profiles must use ssh://user@host.".to_string());
    let rest = value.strip_prefix("ssh://").ok_or_else(error)?;
    let rest = rest.split('/').next().unwrap_or_default();
    let (user, host_port) = match rest.rsplit_once('@') {
        Some((user, host_port)) => (Some(user.to_string()), host_port),
        None => (None, rest),
    };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((host, port)) if port.chars().all(|c| c.is_ascii_digit()) && !port.is_empty() => {
            (host.to_string(), port.parse::<u16>().ok())
        }
        _ => (host_port.to_string(), None),
    };
    if host.is_empty() {
        return Err(error());
    }
    let user = user.map(|user| percent_decode(&user));
    // ssh reads a destination starting with `-` as an option (`ssh://-oProxyCommand=…` would run a
    // command), and control characters corrupt it: both are refused, as the desktop does
    // (apps/desktop/src/app/helpers/remote/ssh_exec.rs, review 2026-11-05).
    let refused = |value: &str| value.starts_with('-') || value.chars().any(char::is_control);
    if refused(&host)
        || host.chars().any(char::is_whitespace)
        || user.as_deref().is_some_and(refused)
    {
        return Err(CliError::Other(
            "An SSH gxserver profile's user and host may not start with '-' or hold control characters."
                .to_string(),
        ));
    }
    Ok(CliSshUrlTarget { host, port, user })
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                output.push(byte);
                index += 3;
                continue;
            }
        }
        output.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&output).to_string()
}

fn cli_ssh_target_args(target: &CliSshUrlTarget) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(port) = target.port {
        args.push("-p".to_string());
        args.push(port.to_string());
    }
    args.push(match &target.user {
        Some(user) => format!("{user}@{}", target.host),
        None => target.host.clone(),
    });
    args
}

/* ----------------------------------------------- ssh and tailcat tunnels */

/// One registry entry per live forwarder. The ssh transport owns an `ssh -N -L`
/// child; the tailcat transport owns a loopback listener plus its per-connection
/// children, so a record carries whichever of the two it started.
struct TunnelRecord {
    child: Option<Child>,
    tailcat: Option<TailcatTunnel>,
}

fn active_tunnels() -> &'static Mutex<HashMap<String, TunnelRecord>> {
    static TUNNELS: OnceLock<Mutex<HashMap<String, TunnelRecord>>> = OnceLock::new();
    TUNNELS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Guard released after the RPC completes; the last release schedules the
/// idle kill exactly like the Node CLI's 500ms idle timer.
pub struct TunnelGuard {
    key: Option<String>,
    idle_kill_ms: u64,
}

impl Drop for TunnelGuard {
    fn drop(&mut self) {
        let Some(key) = self.key.take() else {
            return;
        };
        let idle_kill_ms = self.idle_kill_ms;
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(idle_kill_ms));
            if let Ok(mut tunnels) = active_tunnels().lock() {
                if let Some(mut record) = tunnels.remove(&key) {
                    stop_tunnel_record(&mut record);
                }
            }
        });
    }
}

pub fn stop_all_gxserver_tunnels() {
    if let Ok(mut tunnels) = active_tunnels().lock() {
        for (_, mut record) in tunnels.drain() {
            stop_tunnel_record(&mut record);
        }
    }
}

fn stop_tunnel_record(record: &mut TunnelRecord) {
    stop_tunnel_child(record.child.as_mut());
    if let Some(tunnel) = record.tailcat.take() {
        tunnel.stop();
    }
}

fn stop_tunnel_child(child: Option<&mut Child>) {
    if let Some(child) = child {
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn gxserver_ssh_tunnel_cache_key(target: &Target, plan: &SshForwardPlan) -> String {
    let mut parts = vec![
        target.profile_id.clone().unwrap_or_default(),
        target.server_id.clone().unwrap_or_default(),
        target.base_url.clone(),
        plan.local_port.to_string(),
        plan.remote_local_port.to_string(),
    ];
    parts.extend(plan.port_forward_command.clone());
    parts.join("\0")
}

pub fn ensure_gxserver_tunnel_for_rpc(
    target: &Target,
    flags: &Flags,
) -> CliResult<Option<TunnelGuard>> {
    if target.kind == "tailcat" {
        return ensure_gxserver_tailcat_tunnel_for_rpc(target, flags);
    }
    let Some(plan) = &target.forward_plan else {
        return Ok(None);
    };
    if target.kind != "ssh" {
        return Ok(None);
    }
    if let Ok(Some(health)) = fetch_gxserver_health(target, 600) {
        if is_expected_gxserver_health(Some(&health), target) {
            return Ok(None);
        }
    }
    let key = gxserver_ssh_tunnel_cache_key(target, plan);
    let already_running = active_tunnels()
        .lock()
        .map(|tunnels| tunnels.contains_key(&key))
        .unwrap_or(false);
    if !already_running {
        let child = start_gxserver_ssh_tunnel(target, plan, flags)?;
        if let Ok(mut tunnels) = active_tunnels().lock() {
            tunnels.insert(
                key.clone(),
                TunnelRecord {
                    child: Some(child),
                    tailcat: None,
                },
            );
        }
    }
    Ok(Some(TunnelGuard {
        key: Some(key),
        idle_kill_ms: gxserver_tunnel_idle_kill_ms(flags),
    }))
}

fn gxserver_tunnel_idle_kill_ms(flags: &Flags) -> u64 {
    flags
        .number("sshTunnelIdleKillMs")
        .map(|value| value as u64)
        .unwrap_or(GXSERVER_SSH_TUNNEL_IDLE_KILL_MS)
}

fn gxserver_tailcat_tunnel_cache_key(target: &Target, plan: &TailcatForwardPlan) -> String {
    [
        target.profile_id.clone().unwrap_or_default(),
        target.server_id.clone().unwrap_or_default(),
        target.base_url.clone(),
        plan.local_port.to_string(),
        plan.remote_port.to_string(),
        plan.address_blob.clone(),
    ]
    .join("\0")
}

fn ensure_gxserver_tailcat_tunnel_for_rpc(
    target: &Target,
    flags: &Flags,
) -> CliResult<Option<TunnelGuard>> {
    let Some(plan) = &target.tailcat_plan else {
        return Ok(None);
    };
    // A live listener still dials the remote per connection (~0.75s warm), so
    // this probe needs more than the ssh arm's 600ms; a dead port refuses
    // instantly either way.
    if let Ok(Some(health)) = fetch_gxserver_health(target, 3_000) {
        if is_expected_gxserver_health(Some(&health), target) {
            return Ok(None);
        }
    }
    let key = gxserver_tailcat_tunnel_cache_key(target, plan);
    let already_running = active_tunnels()
        .lock()
        .map(|tunnels| tunnels.contains_key(&key))
        .unwrap_or(false);
    if !already_running {
        let tunnel = start_gxserver_tailcat_tunnel(target, plan, flags)?;
        if let Ok(mut tunnels) = active_tunnels().lock() {
            tunnels.insert(
                key.clone(),
                TunnelRecord {
                    child: None,
                    tailcat: Some(tunnel),
                },
            );
        }
    }
    Ok(Some(TunnelGuard {
        key: Some(key),
        idle_kill_ms: gxserver_tunnel_idle_kill_ms(flags),
    }))
}

/*
CDXC:RemotePairing 2026-09-01:
The ssh arm can check and start the remote daemon because ssh gives it a shell.
tailcat gives only a TCP pipe, so this arm brings up the forwarder and waits for
health on the same schedule as ssh; a remote gxserver that is down stays a
connection error the user resolves on that host.
*/
fn start_gxserver_tailcat_tunnel(
    target: &Target,
    plan: &TailcatForwardPlan,
    flags: &Flags,
) -> CliResult<TailcatTunnel> {
    let Some(binary_path) = crate::tailcat::resolve_client_tailcat_binary() else {
        return Err(tailcat_missing_error(target));
    };
    // gxserver's own key for this computer once it registered one there, `client-default` until then
    // (CDXC:RemotePairing 2026-11-10 in remote_access/computer_link_keys.rs).
    let mut plan = plan.clone();
    if plan.client_key.is_none() {
        plan.client_key = crate::remote_access::computer_link_keys::computer_link_key(
            &crate::paths::get_gxserver_paths(None),
            &plan.address_blob,
            crate::remote_access::computer_link_keys::LINK_KEY_PURPOSE_SERVER,
            Some(plan.remote_port),
        );
    }
    let tunnel = start_tailcat_tunnel(&binary_path, &plan)?;
    /*
    Unlike an ssh -L forward (whose local socket answers in milliseconds once
    sshd is up), every probe here dials the remote through a fresh tailcat
    child: ~0.75s warm, and up to ~10s on the first-ever dial while tailcat
    waits out path discovery against the DERP relay. The ssh probe schedule
    (600ms probes, 8s window) can therefore never succeed. Each probe must
    outlive a warm dial, and the window must outlive a cold one.
    */
    let timeout_ms = flags
        .number("sshTunnelReadyTimeoutMs")
        .map(|value| value as u64)
        .unwrap_or(GXSERVER_TAILCAT_TUNNEL_READY_TIMEOUT_MS);
    let poll_ms = flags
        .number("sshTunnelPollMs")
        .map(|value| value as u64)
        .unwrap_or(500);
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    while Instant::now() < deadline {
        if let Ok(Some(health)) = fetch_gxserver_health(target, 3_000) {
            if is_expected_gxserver_health(Some(&health), target) {
                return Ok(tunnel);
            }
        }
        std::thread::sleep(Duration::from_millis(poll_ms));
    }
    tunnel.stop();
    Err(CliError::Connection(format!(
        "tailcat tunnel for gxserver profile{} did not become healthy on {}. Check that the remote Ghostex has tailcat enabled and is serving port {}, and that the profile's tailcatToken is that host's current address.",
        target.profile_suffix(),
        target.base_url,
        plan.remote_port
    )))
}

fn tailcat_missing_error(target: &Target) -> CliError {
    CliError::Connection(format!(
        "Could not set up tailcat gxserver profile{} because no \"tailcat\" {} or newer was found. Install it in Settings › Devices › Ways to connect, or point GHOSTEX_TAILCAT_BIN at one.",
        target.profile_suffix(),
        ghostex_paths::tailcat::TAILCAT_MIN_VERSION
    ))
}

fn start_gxserver_ssh_tunnel(
    target: &Target,
    plan: &SshForwardPlan,
    flags: &Flags,
) -> CliResult<Child> {
    let before = run_gxserver_ssh_status_command(target, plan, flags)?;
    let running = before
        .as_ref()
        .and_then(|status| status.get("state"))
        .and_then(Value::as_str)
        == Some("running");
    if !running {
        run_gxserver_ssh_command(&plan.start_command, flags)
            .map_err(|error| format_ssh_setup_error("start", target, plan, &error))?;
        let after = run_gxserver_ssh_status_command(target, plan, flags)?;
        let after_state = after
            .as_ref()
            .and_then(|status| status.get("state"))
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        if after_state != "running" {
            return Err(CliError::Connection(format!(
                "SSH gxserver profile{} started remote gxserver, but status is still {after_state}. Run {} on the remote profile to inspect it.",
                target.profile_suffix(),
                format_command(&plan.check_command)
            )));
        }
    }
    let mut command = Command::new(&plan.port_forward_command[0]);
    command
        .args(&plan.port_forward_command[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = command.spawn().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            ssh_missing_error(target)
        } else {
            CliError::Other(error.to_string())
        }
    })?;
    crate::platform::process::end_with_server(child.id());
    let timeout_ms = flags
        .number("sshTunnelReadyTimeoutMs")
        .map(|value| value as u64)
        .unwrap_or(GXSERVER_SSH_TUNNEL_READY_TIMEOUT_MS);
    let poll_ms = flags
        .number("sshTunnelPollMs")
        .map(|value| value as u64)
        .unwrap_or(100);
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    while Instant::now() < deadline {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(CliError::Connection(format!(
                "SSH tunnel for gxserver profile{} exited before it became ready (code {}, signal null). Check SSH forwarding permissions and port {}.",
                target.profile_suffix(),
                status
                    .code()
                    .map(|code| code.to_string())
                    .unwrap_or_else(|| "null".to_string()),
                plan.local_port
            )));
        }
        if let Ok(Some(health)) = fetch_gxserver_health(target, 600) {
            if is_expected_gxserver_health(Some(&health), target) {
                return Ok(child);
            }
        }
        std::thread::sleep(Duration::from_millis(poll_ms));
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(CliError::Connection(format!(
        "SSH tunnel for gxserver profile{} did not become healthy on {}. Check that {} can connect and that the remote gxserver token is valid.",
        target.profile_suffix(),
        target.base_url,
        format_command(&plan.port_forward_command)
    )))
}

fn run_gxserver_ssh_status_command(
    target: &Target,
    plan: &SshForwardPlan,
    flags: &Flags,
) -> CliResult<Option<Value>> {
    let result = run_gxserver_ssh_command(&plan.check_command, flags)
        .map_err(|error| format_ssh_setup_error("check", target, plan, &error))?;
    let parsed = parse_json_value(&result.0);
    Ok(parsed
        .filter(|value| value.get("product").and_then(Value::as_str) == Some(GXSERVER_PRODUCT)))
}

struct SshCommandFailure {
    not_found: bool,
    stderr: String,
    stdout: String,
}

fn run_gxserver_ssh_command(
    command: &[String],
    flags: &Flags,
) -> Result<(String, String), SshCommandFailure> {
    const MAX_SSH_OUTPUT_BYTES: u64 = 16 * 1024 * 1024;
    let timeout_ms = flags
        .number("sshCommandTimeoutMs")
        .map(|value| value as u64)
        .unwrap_or(GXSERVER_SSH_COMMAND_TIMEOUT_MS);
    let mut child = match Command::new(&command[0])
        .args(&command[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            return Err(SshCommandFailure {
                not_found: error.kind() == std::io::ErrorKind::NotFound,
                stderr: String::new(),
                stdout: String::new(),
            });
        }
    };
    // Drain stdout and stderr concurrently while waiting so >64 KiB output cannot deadlock the
    // SSH child on a full OS pipe buffer until the timeout kills it. Keep up to
    // MAX_SSH_OUTPUT_BYTES in memory and discard any excess so a noisy child still never blocks.
    let stdout_handle = child.stdout.take().map(|mut reader| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = reader
                .by_ref()
                .take(MAX_SSH_OUTPUT_BYTES)
                .read_to_end(&mut buf);
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
            String::from_utf8_lossy(&buf).into_owned()
        })
    });
    let stderr_handle = child.stderr.take().map(|mut reader| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = reader
                .by_ref()
                .take(MAX_SSH_OUTPUT_BYTES)
                .read_to_end(&mut buf);
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
            String::from_utf8_lossy(&buf).into_owned()
        })
    });
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    // On timeout or wait failure, detach the reader threads rather than joining: a grandchild
    // (ProxyCommand, ControlMaster, ssh-askpass) that inherited stdout/stderr keeps the pipe open
    // after ssh is killed and would block join() indefinitely.
    let Some(status) = status else {
        return Err(SshCommandFailure {
            not_found: false,
            stderr: String::new(),
            stdout: String::new(),
        });
    };
    let stdout = stdout_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let stderr = stderr_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    if status.success() {
        Ok((stdout, stderr))
    } else {
        Err(SshCommandFailure {
            not_found: false,
            stderr,
            stdout,
        })
    }
}

fn ssh_missing_error(target: &Target) -> CliError {
    CliError::Connection(format!(
        "Could not set up SSH gxserver profile{} because the \"ssh\" executable was not found on PATH. Install OpenSSH, or use a direct/Tailscale gxserver profile instead.",
        target.profile_suffix()
    ))
}

fn format_ssh_setup_error(
    phase: &str,
    target: &Target,
    plan: &SshForwardPlan,
    failure: &SshCommandFailure,
) -> CliError {
    if failure.not_found {
        return ssh_missing_error(target);
    }
    let stderr = failure.stderr.trim();
    let stdout = failure.stdout.trim();
    let output: String = [stderr, stdout]
        .iter()
        .filter(|part| !part.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .take(1200)
        .collect();
    let command = if phase == "start" {
        &plan.start_command
    } else {
        &plan.check_command
    };
    let guidance = if phase == "check" {
        format!(" {}", plan.install_guidance)
    } else {
        String::new()
    };
    let output_section = if output.is_empty() {
        String::new()
    } else {
        format!("\nSSH output:\n{output}")
    };
    CliError::Connection(format!(
        "Could not {phase} remote gxserver for SSH profile{} with {}.{guidance}{output_section}",
        target.profile_suffix(),
        format_command(command)
    ))
}

pub fn is_expected_gxserver_health(health: Option<&Value>, target: &Target) -> bool {
    let Some(health) = health else {
        return false;
    };
    health.get("product").and_then(Value::as_str) == Some(GXSERVER_PRODUCT)
        && health.get("protocolVersion").and_then(Value::as_u64) == Some(GXSERVER_PROTOCOL_VERSION)
        && (target.server_id.is_none()
            || health.get("serverId").and_then(Value::as_str) == target.server_id.as_deref())
}

pub fn shell_quote(value: &str) -> String {
    if !value.is_empty()
        && value.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ':' | '@' | '=' | '+')
        })
    {
        return value.to_string();
    }
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub fn format_command(command: &[String]) -> String {
    command
        .iter()
        .map(|part| shell_quote(part))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn compact_object(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .filter(|(_, entry)| !entry.is_null())
                .collect(),
        ),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_session_ref_pattern_matches_js_regex() {
        assert!(is_gxserver_global_session_ref("S1abc:P2def:G3xyz"));
        assert!(is_gxserver_global_session_ref("S0:P0:G0"));
        assert!(!is_gxserver_global_session_ref("S1:P2"));
        assert!(!is_gxserver_global_session_ref("s1:P2:G3"));
        assert!(!is_gxserver_global_session_ref("S1:P2:G3:X4"));
        assert!(!is_gxserver_global_session_ref("SA:P2:G3"));
        assert_eq!(
            project_id_from_global_ref("S1abc:P2def:G3xyz"),
            Some("P2def".to_string())
        );
    }

    #[test]
    fn ssh_url_parsing_matches_node_url_semantics() {
        let target = parse_cli_ssh_url("ssh://madda@example.com:2222").expect("parse");
        assert_eq!(target.host, "example.com");
        assert_eq!(target.port, Some(2222));
        assert_eq!(target.user, Some("madda".to_string()));
        assert_eq!(
            cli_ssh_target_args(&target),
            vec!["-p", "2222", "madda@example.com"]
        );
        assert!(parse_cli_ssh_url("https://example.com").is_err());
    }

    #[test]
    fn forward_plan_matches_node_command_shapes() {
        let profile = json!({ "sshUrl": "ssh://madda@host" });
        let plan = create_cli_ssh_forward_plan(&profile, 58745, 58744).expect("plan");
        assert_eq!(plan.base_url, "http://127.0.0.1:58745");
        assert_eq!(
            plan.check_command,
            vec![
                "ssh",
                "madda@host",
                "command -v gxserver >/dev/null && gxserver status --json"
            ]
        );
        assert_eq!(
            plan.port_forward_command,
            vec![
                "ssh",
                "-N",
                "-o",
                "ExitOnForwardFailure=yes",
                "-L",
                "127.0.0.1:58745:127.0.0.1:58744",
                "madda@host"
            ]
        );
    }
}

#[cfg(test)]
mod relayed_answer_tests {
    use super::*;

    #[test]
    fn the_cli_never_sends_a_relayed_answer() {
        let relayed = json!({"params": {"kind": "approval", "relayedFrom": {"key": "k"}}});
        assert!(refuse_relayed_answer(&relayed).is_err());
        let own = json!({"params": {"kind": "approval", "approvalSend": "1"}});
        assert!(refuse_relayed_answer(&own).is_ok());
    }
}
