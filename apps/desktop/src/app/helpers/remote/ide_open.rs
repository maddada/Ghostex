// C1 wave-1 deferred split: apps/desktop/src/app/helpers/remote.rs (~8.2k
// lines) further divided into responsibility-scoped submodules (pure move,
// no logic changes). This file holds remote typed-operation posting, project
// path lookup, and opening remote projects/files/PRs in the IDE or browser.
// See docs/2026-08-22/repo-restructure/SPLITS.md C1.

use std::{
    collections::HashSet,
    io::{ErrorKind, Write},
    net::TcpStream,
    sync::Mutex,
    time::{Duration, Instant},
};

use crate::app::consts::*;
use crate::app::helpers::board_gxserver::git_actions_and_project_paths::*;
use crate::app::helpers::board_gxserver::keep_alive::*;
use crate::app::helpers::board_gxserver::typed_operations::*;
use crate::app::helpers::browser::*;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::app::helpers::os_cli::attention_and_menu_bar::*;
use crate::app::helpers::os_cli::open_target::*;
use crate::app::helpers::os_cli::process_and_constants::*;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::app::helpers::os_cli::spawn_reaped::*;
use crate::app::helpers::project::editor_launch::*;
use crate::app::helpers::remote::command_action::*;
use crate::app::helpers::remote::ssh_exec::*;
use crate::app::helpers::remote::tunnel_liveness::*;
use crate::app::helpers::remote::types::*;
use crate::app::helpers::remote::websocket_presentation::*;
#[cfg(windows)]
use crate::app::helpers::remote::windows_client::*;
use crate::app::helpers::sidebar::native_action_types::*;
use crate::app::model::json_helpers::*;
use crate::app::model::runtime_state::*;
use crate::prelude::*;
use crate::shared_settings;

pub(crate) fn gpui_remote_gxserver_post_typed_operation(
    target: &GpuiRemoteGxserverRequestTarget,
    path: &str,
    params: &serde_json::Value,
    timeout: Duration,
) -> Result<(u16, String), String> {
    if let Some(sid) = target.linked_server()? {
        // The desktop polls these even with no related panel open. They need a
        // full connection, so avoid a stream of rejected requests in the relay log.
        if matches!(
            path,
            "/api/sessionReplyDrafts"
                | "/api/holdSessionChatGrid"
                | "/api/projectView"
                | "/api/agentAccounts"
                | "/api/holdSessionsAwake"
                | "/api/readSessionChatSkills"
                | "/api/readSessionAgentNote"
                | "/api/listStashedPrompts"
                | "/api/draftWorktree"
                | "/api/draftRunLocation"
                | "/api/sessionForkBranches"
                | "/api/claimSessionChatLaunchDraft"
        ) {
            return Ok((403, serde_json::json!({
                "ok":false, "error":"forbidden", "message":"Connect this computer for full access."
            }).to_string()));
        }
        // Let the relay report that a timed-out message may still arrive.
        // Its own send deadline is 16 minutes (connected_computers/relay.rs).
        let timeout = if path == "/api/sendSessionChatMessage" {
            timeout + Duration::from_secs(60)
        } else {
            timeout
        };
        return gxserver_post_typed_operation_across_restart(
            &format!("/api/computers/{sid}/relay{path}"),
            params,
            timeout,
            Duration::ZERO,
        );
    }
    // The user's own Stop, answer or typing there waits for this app to be approved as the owner
    // there, instead of asking on its own (CDXC:Security 2026-11-08 in app/owner_security/mod.rs).
    if let Some(message) = crate::app::owner_security::steer_needs_owner(target, path) {
        let body = serde_json::json!({
            "ok": false,
            "error": crate::app::owner_security::OWNER_APPROVAL_NEEDED_ERROR,
            "message": message,
        });
        return Ok((403, body.to_string()));
    }
    let transport = crate::app::owner_security::Transport::Remote(target.clone());
    if let Some(refused) =
        crate::app::owner_security::page_click_needs_owner(&transport, path, params)
    {
        return Ok(refused);
    }
    // A remote gxserver still starting is waited out like the local one (typed_operations.rs), and
    // a read whose answer the link cut off is asked again on a fresh connection.
    let mut answer = gpui_remote_post_riding_out_cuts(target, path, params, timeout);
    /*
    CDXC:RemoteMachines 2026-11-09 WHY:
    GitHub #520: a command from this computer to a connected one "doesn't arrive", and that
    computer's log had a 401 right after this computer reached it. An owner session there ends
    when its gxserver restarts; the 401 dropped it here (`forget_owner_token`) but still answered
    the call with the 401, so that command was lost. The same call now goes once more, with that
    computer's token file, as every call does until an owner session opens there again.
    */
    if matches!(answer, Ok((401, _))) {
        answer = gpui_remote_gxserver_post_typed_operation_once(target, path, params, timeout);
    }
    // The app's own sensitive click on that computer: the system prompt now, then the same call
    // with its approval (CDXC:Security 2026-11-08 in app/owner_security/mod.rs).
    if let Ok((status, body)) = &answer {
        if let Some(params) = crate::app::owner_security::approve_own_call(
            &transport, *status, body,
        )
        .and_then(|approval_id| crate::app::owner_security::with_approval_id(params, &approval_id))
        {
            return gpui_wait_out_gxserver_starting(
                std::time::Instant::now() + timeout,
                |remaining| {
                    gpui_remote_gxserver_post_typed_operation_once(target, path, &params, remaining)
                },
            );
        }
    }
    answer
}

/// Fresh connections a read gets after the link cut its answer off, before the cut is shown.
const REMOTE_CUT_READ_RETRIES: u32 = 2;

/*
CDXC:RemoteMachines 2026-11-11 WHY:
A user who "can barely talk to the remote computer" saw "invalid JSON errors all the time": every
answer a dropping link cut off was read as a whole one, failed to parse, and showed "gxserver
returned invalid JSON." Each attempt now says whether its answer arrived whole
(`gxserver_http_answer`). A cut one, or a connection that closed or reset before any answer, is a
dropped link: a request that is safe to repeat (`gxserver_request_is_safe_to_repeat`: a read, or a
chat send named by its `sendRequestId`, which that computer's send ledger answers once) is asked
again on a fresh connection up to twice, within its time limit, before anything is shown; any other
request is never repeated blindly and says its answer did not arrive, so what was asked may or may
not have happened there. A request that only timed out is not repeated here: the chat's own reads
already ask again, and a slow link is not a dropped one (GitHub #361).
*/
fn gpui_remote_post_riding_out_cuts(
    target: &GpuiRemoteGxserverRequestTarget,
    path: &str,
    params: &serde_json::Value,
    timeout: Duration,
) -> Result<(u16, String), String> {
    let deadline = std::time::Instant::now() + timeout;
    let repeatable = gxserver_request_is_safe_to_repeat(path, params);
    let mut retries_left = if repeatable {
        REMOTE_CUT_READ_RETRIES
    } else {
        0
    };
    loop {
        let mut dropped = false;
        let answer = gpui_wait_out_gxserver_starting(deadline, |remaining| {
            gpui_remote_gxserver_post_attempt(target, path, params, remaining, repeatable).map_err(
                |failure| {
                    dropped = matches!(failure, RemotePostFailure::Dropped);
                    failure.into_message(repeatable)
                },
            )
        });
        if !dropped || retries_left == 0 || std::time::Instant::now() >= deadline {
            return answer;
        }
        retries_left -= 1;
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// Why one attempt to a remote gxserver got no answer to use.
enum RemotePostFailure {
    /// The link dropped: the answer was cut off, or the connection closed or reset before it came.
    /// That computer may have run the request.
    Dropped,
    Other(String),
}

impl RemotePostFailure {
    fn into_message(self, repeatable: bool) -> String {
        match self {
            Self::Dropped => remote_cut_off_message(repeatable).to_string(),
            Self::Other(message) => message,
        }
    }
}

impl From<String> for RemotePostFailure {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

/// What this app says when a remote computer's answer did not arrive whole.
pub(crate) fn remote_cut_off_message(repeatable: bool) -> &'static str {
    if repeatable {
        "The answer from the remote computer was cut off: the connection to it dropped. Try again."
    } else {
        "The answer from the remote computer didn't arrive: the connection to it dropped, so what you asked may or may not have happened there. Check, then try again if it didn't."
    }
}

fn gpui_remote_gxserver_post_typed_operation_once(
    target: &GpuiRemoteGxserverRequestTarget,
    path: &str,
    params: &serde_json::Value,
    timeout: Duration,
) -> Result<(u16, String), String> {
    let repeatable = gxserver_request_is_safe_to_repeat(path, params);
    gpui_remote_gxserver_post_attempt(target, path, params, timeout, repeatable)
        .map_err(|failure| failure.into_message(repeatable))
}

/// Kept HTTP/1.1 connections to remote gxserver tunnels, keyed by `(local_port, machine_id)`.
///
/// Reuses the keep-alive pattern from `board_gxserver/keep_alive.rs`: every remote RPC used to
/// send `Connection: close`, paying a fresh loopback connect + SSH channel open + remote TCP
/// handshake per call. Reusing open sockets over the tunnel cuts repeat RPCs to one round trip;
/// a stale or closed kept socket is dropped on peek or retried once on a fresh connection.
static REMOTE_IDLE: Mutex<Vec<RemoteIdleConnection>> = Mutex::new(Vec::new());
const REMOTE_MAX_IDLE_PER_PORT: usize = 4;
const REMOTE_MAX_IDLE_TOTAL: usize = 16;
const REMOTE_IDLE_LIMIT: Duration = Duration::from_secs(30);

struct RemoteIdleConnection {
    stream: TcpStream,
    port: u16,
    machine_id: String,
    since: Instant,
}

fn remote_take_kept_connection(port: u16, machine_id: &str) -> Option<TcpStream> {
    let mut idle = REMOTE_IDLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    idle.retain(|kept| kept.since.elapsed() < REMOTE_IDLE_LIMIT);
    while let Some(index) = idle
        .iter()
        .rposition(|kept| kept.port == port && kept.machine_id == machine_id)
    {
        let kept = idle.swap_remove(index);
        if remote_connection_is_quiet(&kept.stream) {
            return Some(kept.stream);
        }
    }
    None
}

fn remote_keep_connection(stream: TcpStream, port: u16, machine_id: &str) {
    let mut idle = REMOTE_IDLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    idle.retain(|kept| kept.since.elapsed() < REMOTE_IDLE_LIMIT);
    let per_port = idle
        .iter()
        .filter(|kept| kept.port == port && kept.machine_id == machine_id)
        .count();
    if per_port >= REMOTE_MAX_IDLE_PER_PORT {
        if let Some(oldest) = idle
            .iter()
            .position(|kept| kept.port == port && kept.machine_id == machine_id)
        {
            idle.remove(oldest);
        }
    }
    if idle.len() >= REMOTE_MAX_IDLE_TOTAL {
        idle.remove(0);
    }
    idle.push(RemoteIdleConnection {
        stream,
        port,
        machine_id: machine_id.to_string(),
        since: Instant::now(),
    });
}

/// Drops any idle kept HTTP/1.1 sockets for a remote tunnel port being torn down.
pub(crate) fn gpui_remote_drop_kept_connections(port: u16) {
    let mut idle = REMOTE_IDLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    idle.retain(|kept| kept.port != port);
}

fn remote_connection_is_quiet(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return false;
    }
    let mut byte = [0u8; 1];
    let quiet =
        matches!(stream.peek(&mut byte), Err(error) if error.kind() == ErrorKind::WouldBlock);
    stream.set_nonblocking(false).is_ok() && quiet
}

fn remote_read_error_is_dropped(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::BrokenPipe
            | ErrorKind::UnexpectedEof
            | ErrorKind::NotConnected
    )
}

enum RemotePostAttempt {
    Failed(RemotePostFailure),
    /// The reused kept socket failed before any request bytes were written (or closed with an
    /// empty response on a request proven safe to repeat).
    KeptConnectionGone,
}

impl From<RemotePostFailure> for RemotePostAttempt {
    fn from(failure: RemotePostFailure) -> Self {
        Self::Failed(failure)
    }
}

impl From<String> for RemotePostAttempt {
    fn from(message: String) -> Self {
        Self::Failed(message.into())
    }
}

fn gpui_remote_gxserver_post_attempt(
    target: &GpuiRemoteGxserverRequestTarget,
    path: &str,
    params: &serde_json::Value,
    timeout: Duration,
    repeatable: bool,
) -> Result<(u16, String), RemotePostFailure> {
    match gpui_remote_gxserver_post_on_connection(target, path, params, timeout, true, repeatable) {
        // Retry once on a fresh TCP connection only when the kept socket failed before writing or
        // the request is explicitly safe to repeat.
        Err(RemotePostAttempt::KeptConnectionGone) => gpui_remote_gxserver_post_on_connection(
            target, path, params, timeout, false, repeatable,
        ),
        answer => answer,
    }
    .map_err(|attempt| match attempt {
        RemotePostAttempt::Failed(failure) => failure,
        RemotePostAttempt::KeptConnectionGone => RemotePostFailure::Dropped,
    })
}

fn gpui_remote_gxserver_post_on_connection(
    target: &GpuiRemoteGxserverRequestTarget,
    path: &str,
    params: &serde_json::Value,
    timeout: Duration,
    use_kept: bool,
    repeatable: bool,
) -> Result<(u16, String), RemotePostAttempt> {
    /*
    CDXC:RemoteMachines 2026-06-24-16:48:
    Remote gxserver RPCs use the live SSH tunnel target and in-memory token captured by Rust after Keychain storage. Keep this helper transport-only and response-unlogged: callers own endpoint allowlists and user-facing generic errors, while tokens, URLs, remote paths, params, stdout/stderr, and daemon bodies are never persisted or copied to renderer globals.
    */
    if !path.starts_with("/api/") {
        return Err("Invalid remote gxserver API path.".to_string().into());
    }
    let address = format!("127.0.0.1:{}", target.local_port);
    let kept = use_kept
        .then(|| remote_take_kept_connection(target.local_port, &target.machine_id))
        .flatten();
    let reused = kept.is_some();
    let mut stream = match kept {
        Some(stream) => stream,
        None => {
            ghostex_paths::loopback_owner::check_host_port("127.0.0.1", target.local_port)
                .map_err(|error| error.to_string())?;
            let stream = ghostex_paths::loopback_connect::connect(&address)
                .map_err(|_| "Remote gxserver tunnel is not reachable.".to_string())?;
            let _ = stream.set_nodelay(true);
            stream
        }
    };
    if stream
        .set_read_timeout(Some(timeout))
        .and_then(|()| stream.set_write_timeout(Some(timeout)))
        .is_err()
    {
        if reused {
            return Err(RemotePostAttempt::KeptConnectionGone);
        }
        return Err("Could not configure remote gxserver timeout."
            .to_string()
            .into());
    }

    let body = serde_json::json!({
        "protocolVersion": GPUI_GXSERVER_PROTOCOL_VERSION,
        "params": params,
    })
    .to_string();
    // The app's owner session on that computer once it is open (GitHub #495), its token file
    // until then. A pairing code or an Approve goes with the owner session opened for them
    // (CDXC:Security 2026-11-16 at `owner_security::is_door_call`). `/api/approvedComputerPair`
    // requires both full server auth and the active owner session header.
    let is_pair_endpoint = crate::app::owner_security::is_computer_link_path(path);
    let owner_token = match crate::app::owner_security::remote_door_token(target, path, params) {
        Some(Ok(token)) => Some(token),
        Some(Err(refusal)) => return Err(RemotePostFailure::from(refusal).into()),
        None => crate::app::owner_security::cached_remote_owner_token(target),
    };
    let (auth_token, owner_header_line) = if is_pair_endpoint {
        let header = owner_token
            .as_deref()
            .map(|value| format!("x-ghostex-owner-session: {value}\r\n"))
            .unwrap_or_default();
        (target.token.as_str(), header)
    } else {
        (
            owner_token.as_deref().unwrap_or(target.token.as_str()),
            String::new(),
        )
    };
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {auth_token}\r\n{owner_header_line}Content-Type: application/json\r\nx-gxserver-compress: gzip\r\nAccept-Encoding: gzip\r\n{GPUI_GXSERVER_PROTOCOL_HEADER}: {GPUI_GXSERVER_PROTOCOL_VERSION}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let write_error = stream.write_all(request.as_bytes()).err();

    let GxserverHttpRead {
        bytes: response,
        error: read_error,
        reusable,
    } = gxserver_read_http_response(&mut stream);
    if reused
        && response.is_empty()
        && (write_error.is_some()
            || read_error
                .as_ref()
                .map_or(true, remote_read_error_is_dropped))
    {
        // Once `write_all` has been attempted, an empty EOF on a reused socket does not prove the
        // remote daemon never received the POST: only replay requests proven safe to repeat, and
        // surface `Dropped` for non-repeatable mutations (such as `/api/createAgentSession`).
        if repeatable {
            return Err(RemotePostAttempt::KeptConnectionGone);
        }
        return Err(RemotePostFailure::Dropped.into());
    }
    if reusable {
        remote_keep_connection(stream, target.local_port, &target.machine_id);
    }
    // A read that stopped waiting is a slow link, not a dropped one (GitHub #361).
    let timed_out = read_error.as_ref().is_some_and(|error| {
        matches!(
            error.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        )
    });
    if !response.windows(4).any(|window| window == b"\r\n\r\n") {
        if let Some(error) = write_error {
            return Err(format!("Could not send remote gxserver request: {error}").into());
        }
        if timed_out {
            // Say which layer failed (GitHub #361): silence past the timeout is a slow link, not a
            // broken tunnel, and the chat treats both as "not answering" and retries.
            return Err(
                "Remote gxserver did not answer in time over a slow connection."
                    .to_string()
                    .into(),
            );
        }
    }
    if !response.is_empty() {
        // Any answer through the tunnel proves it to the watchdog (tunnel_liveness.rs).
        gpui_remote_tunnel_note_answer(target.local_port);
    }
    let (status_code, body) = match gxserver_http_answer(&response) {
        GxserverHttpAnswer::Whole(status, body) => (status, body),
        GxserverHttpAnswer::CutOff if timed_out => {
            return Err(
                "Remote gxserver did not answer in time over a slow connection."
                    .to_string()
                    .into(),
            );
        }
        // Nothing, part of the headers, or part of the body: the link dropped.
        GxserverHttpAnswer::CutOff => return Err(RemotePostFailure::Dropped.into()),
        GxserverHttpAnswer::Unreadable => {
            return Err("The remote computer's answer couldn't be read. Try again."
                .to_string()
                .into());
        }
    };
    if status_code == 401
        || (is_pair_endpoint && status_code == 403 && body.contains("Only a signed-in owner"))
    {
        if let Some(token) = owner_token.as_deref() {
            crate::app::owner_security::forget_owner_token(token);
        }
    }
    Ok((status_code, body))
}

pub(crate) fn gpui_remote_gxserver_project_path_by_id(
    target: &GpuiRemoteGxserverRequestTarget,
    project_id: &str,
) -> Result<String, String> {
    /*
    CDXC:RemoteMachines 2026-06-24-19:25:
    Remote project path copy must resolve the path from the owning remote gxserver immediately before writing the local clipboard. React may identify only the saved machine and project id; it must not provide or authorize the remote path string.

    CDXC:RemoteMachines 2026-06-24-20:26:
    Remote IDE opens reuse this resolver so project and changed-file editor launches also receive remote paths only from the owning gxserver, never from React payloads, DOM labels, cached presentation text, or renderer-built URI strings.
    */
    gpui_remote_gxserver_project_path_by_id_from_endpoint(
        target,
        "/api/listProjects",
        "projects",
        project_id,
    )?
    .or_else(|| {
        gpui_remote_gxserver_project_path_by_id_from_endpoint(
            target,
            "/api/listRecentProjects",
            "recentProjects",
            project_id,
        )
        .ok()
        .flatten()
    })
    .ok_or_else(|| "Ghostex couldn't resolve that remote project path.".to_string())
}

pub(crate) fn gpui_remote_gxserver_project_path_by_id_from_endpoint(
    target: &GpuiRemoteGxserverRequestTarget,
    endpoint: &str,
    array_key: &str,
    project_id: &str,
) -> Result<Option<String>, String> {
    let result = gpui_remote_gxserver_rpc_result(
        target,
        endpoint,
        &serde_json::json!({"omitHistory":true,"onlyProjectId":project_id}),
        Duration::from_secs(10),
    )?;
    Ok(result
        .get(array_key)
        .and_then(serde_json::Value::as_array)
        .and_then(|projects| {
            projects
                .iter()
                .filter_map(serde_json::Value::as_object)
                .find_map(|project| {
                    (json_string_field(project, "projectId") == Some(project_id))
                        .then(|| gpui_remote_project_path_from_gxserver_row(project))
                        .flatten()
                })
        }))
}

pub(crate) fn gpui_remote_project_path_from_gxserver_row(
    project: &serde_json::Map<String, serde_json::Value>,
) -> Option<String> {
    let path = json_string_field(project, "path")?.trim();
    if path.is_empty()
        || path.chars().count() > GPUI_PROJECT_CONTRACT_PATH_MAX_CHARS
        || path.contains('\0')
        || path.chars().any(char::is_control)
    {
        return None;
    }
    Some(path.to_string())
}

pub(crate) fn gpui_open_remote_existing_project_pull_request_in_browser(
    target: &GpuiRemoteGxserverRequestTarget,
    project_id: &str,
) -> Result<(), String> {
    /*
    CDXC:RemoteMachines 2026-06-24-19:25:
    Remote PR/MR browser opens must re-run `prView` through the saved-machine gxserver tunnel and open only a validated HTTPS PR/MR URL. Renderer URLs, cached PR payloads, Browser titles, command text, SSH details, tokens, and daemon bodies are not launch authority.
    */
    let result = gpui_remote_gxserver_rpc_result(
        target,
        "/api/runGitHubAction",
        &serde_json::json!({
            "action": "prView",
            "projectId": project_id,
        }),
        Duration::from_secs(15),
    )?;
    let provider = result
        .get("provider")
        .and_then(serde_json::Value::as_str)
        .and_then(ghostex_gx_protocol::git_provider::GitHostProvider::from_wire_name)
        .unwrap_or_default();
    let terms = provider.terms();
    if gpui_typed_operation_exit_code(&result) != Some(0) {
        return Err(terms.no_open_remote_for_project.to_string());
    }
    let url = gpui_trusted_pull_request_url_from_pr_view_stdout(
        gpui_typed_operation_stdout(&result),
        provider,
    )
    .ok_or_else(|| terms.no_open_remote_for_project.to_string())?;
    gpui_spawn_os_open(std::ffi::OsStr::new(&url))
        .map_err(|_| terms.could_not_open_remote.to_string())
}

pub(crate) fn gpui_open_remote_project_in_ide(
    config: &GpuiRemoteMachineConfig,
    target: &GpuiRemoteGxserverRequestTarget,
    action: GpuiSidebarNativeProjectPathAction,
    project_id: &str,
) -> Result<(), String> {
    /*
    CDXC:RemoteMachines 2026-06-24-20:26:
    Remote project IDE opens are native-owned fixed editor launches. Resolve the remote path from the owning gxserver immediately before launch, derive SSH targeting from saved Settings, and support only reviewed VS Code/Insiders argv or Zed/Zeditor URI paths so custom Settings text, renderer paths, local Finder, and local filesystem paths never become remote-open authority.

    CDXC:RemoteMachines 2026-06-24-21:33:
    Posix-host Zed/Zeditor opens use Zed's documented SSH URI CLI form.
    Windows-host WSL opens instead execute the fixed editor CLI inside the
    retained distribution, matching each editor's documented WSL integration.
    The launcher still rejects custom command text, renderer URI strings, and
    local Finder paths.
    */
    let editor_target = match action {
        GpuiSidebarNativeProjectPathAction::OpenRemoteWorkspaceProjectInVscode => {
            GPUI_WORKSPACE_EDITOR_VSCODE_TARGET
        }
        GpuiSidebarNativeProjectPathAction::OpenRemoteWorkspaceProjectInZed => {
            GPUI_WORKSPACE_EDITOR_ZED_TARGET
        }
        GpuiSidebarNativeProjectPathAction::OpenRemoteWorkspaceProjectInIde => {
            gpui_remote_workspace_editor_target_from_default_settings()?
        }
        _ => {
            return Err("Configured editor is not supported for GPUI remote IDE open.".to_string());
        }
    };
    let project_path = gpui_remote_gxserver_project_path_by_id(target, project_id)?;
    gpui_open_remote_path_in_editor(
        config,
        &target.execution_target,
        editor_target,
        project_path.as_str(),
        GpuiRemoteIdePathKind::Folder,
    )
}

/// The fixed remote opener for an Open In target that can open a folder on another computer
/// (`ghostex_gx_core::REMOTE_SSH_OPEN_TARGET_IDS`): the VS Code family through Remote-SSH, Zed
/// through its `ssh://` address. `None` for every other target.
pub(crate) fn gpui_remote_open_target_editor(target_id: &str) -> Option<GpuiWorkspaceEditorTarget> {
    let vscode_family = |command, app_names| GpuiWorkspaceEditorTarget {
        command,
        app_names,
        launch_kind: GpuiWorkspaceEditorLaunchKind::VscodeCompatible,
    };
    match target_id {
        "vscode" => Some(GPUI_WORKSPACE_EDITOR_VSCODE_TARGET),
        "vscode-insiders" => Some(vscode_family(
            "code-insiders",
            GPUI_WORKSPACE_EDITOR_VSCODE_INSIDERS_APP_NAMES,
        )),
        "vscodium" => Some(vscode_family(
            "codium",
            GPUI_WORKSPACE_EDITOR_CODIUM_APP_NAMES,
        )),
        "cursor" => Some(vscode_family(
            "cursor",
            GPUI_WORKSPACE_EDITOR_CURSOR_APP_NAMES,
        )),
        "windsurf" => Some(vscode_family(
            "windsurf",
            GPUI_WORKSPACE_EDITOR_WINDSURF_APP_NAMES,
        )),
        "trae" => Some(vscode_family("trae", &["Trae"])),
        "antigravity" => Some(vscode_family("agy-ide", &["Antigravity"])),
        "zed" => Some(GPUI_WORKSPACE_EDITOR_ZED_TARGET),
        _ => None,
    }
}

/// Opens remote project `project_id`'s folder in Open In target `target_id` over SSH.
/// `resolved_command` is the target's command line as Open In detected it, used when the plain
/// command is not on PATH (a macOS app whose CLI was never installed into the shell).
///
/// CDXC:RemoteMachines 2026-10-27 DECISION:
/// User (Q630): Open In apps that can work over SSH open a remote project's folder that way. The
/// VS Code family (VS Code, Insiders, VSCodium, Cursor, Windsurf, Trae, Antigravity) shares VS
/// Code's `--remote ssh-remote+host path` command line and Zed takes its `ssh://` address, so they
/// go through the reviewed Remote-SSH and Zed openers. Supersedes the 2026-06-24 note that kept
/// Cursor, Windsurf and VSCodium unsupported.
pub(crate) fn gpui_open_remote_project_in_open_target(
    config: &GpuiRemoteMachineConfig,
    target: &GpuiRemoteGxserverRequestTarget,
    project_id: &str,
    target_id: &str,
    resolved_command: Option<&str>,
) -> Result<(), String> {
    let editor = gpui_remote_open_target_editor(target_id)
        .ok_or_else(|| "This app can't open a remote project.".to_string())?;
    let project_path = gpui_remote_gxserver_project_path_by_id(target, project_id)?;
    let windows_wsl = matches!(
        target.execution_target,
        GpuiRemoteExecutionTarget::WindowsWsl { .. }
    );
    if editor.launch_kind == GpuiWorkspaceEditorLaunchKind::VscodeCompatible && !windows_wsl {
        #[cfg(not(windows))]
        let command = if gpui_command_exists_on_path(editor.command) {
            editor.command
        } else {
            resolved_command
                .filter(|command| {
                    gpui_command_exists_on_path(command) || std::path::Path::new(command).is_file()
                })
                .ok_or_else(|| {
                    "The app's command line tool is not installed, so it can't open the remote folder."
                        .to_string()
                })?
        };
        #[cfg(windows)]
        let command = resolved_command.unwrap_or(editor.command);
        return gpui_open_remote_path_in_vscode_remote_ssh_with_command(
            config,
            command,
            project_path.as_str(),
        );
    }
    gpui_open_remote_path_in_editor(
        config,
        &target.execution_target,
        editor,
        project_path.as_str(),
        GpuiRemoteIdePathKind::Folder,
    )
}

pub(crate) fn gpui_open_remote_sidebar_git_changed_file_in_ide(
    config: &GpuiRemoteMachineConfig,
    target: &GpuiRemoteGxserverRequestTarget,
    project_id: &str,
    file_path: &str,
) -> Result<(), String> {
    /*
    CDXC:RemoteMachines 2026-06-24-19:25:
    Remote changed-file opens still revalidate the project-relative candidate against current remote gxserver Git state before any editor side effect. Never open a local path for a remote file and never accept renderer-controlled SSH, path, or URI fallback data.

    CDXC:RemoteMachines 2026-06-24-20:26:
    Remote changed-file opens now use the same Rust-owned fixed editor path as remote project opens after revalidating the relative file candidate against fresh remote Git state. Keep custom editors, local remote paths, renderer URI strings, and unreviewed editor protocols unsupported.
    */
    let relative_file_path = gpui_normalized_relative_git_file_path(file_path)
        .ok_or_else(|| "Choose a changed file from the current remote Git review.".to_string())?;
    let changed_files = gpui_remote_project_git_changed_file_paths(target, project_id)?;
    if !changed_files.contains(&relative_file_path) {
        return Err("Choose a changed file from the current remote Git state.".to_string());
    }
    let project_path = gpui_remote_gxserver_project_path_by_id(target, project_id)?;
    let remote_file_path =
        gpui_join_remote_project_relative_path(project_path.as_str(), relative_file_path.as_str())
            .ok_or_else(|| {
                "Choose a changed file from the current remote Git state.".to_string()
            })?;
    let editor_target = gpui_remote_workspace_editor_target_from_default_settings()?;
    gpui_open_remote_path_in_editor(
        config,
        &target.execution_target,
        editor_target,
        remote_file_path.as_str(),
        GpuiRemoteIdePathKind::File,
    )
}

pub(crate) fn gpui_remote_workspace_editor_target_from_default_settings()
-> Result<GpuiWorkspaceEditorTarget, String> {
    let settings = shared_settings::shared_sidebar_settings_snapshot().external_editor_settings();
    match settings.default_editor_command() {
        shared_settings::SharedDefaultEditorCommand::Code => {
            Ok(GPUI_WORKSPACE_EDITOR_VSCODE_TARGET)
        }
        shared_settings::SharedDefaultEditorCommand::CodeInsiders => {
            Ok(GpuiWorkspaceEditorTarget {
                command: "code-insiders",
                app_names: GPUI_WORKSPACE_EDITOR_VSCODE_INSIDERS_APP_NAMES,
                launch_kind: GpuiWorkspaceEditorLaunchKind::VscodeCompatible,
            })
        }
        shared_settings::SharedDefaultEditorCommand::Zed => Ok(GPUI_WORKSPACE_EDITOR_ZED_TARGET),
        shared_settings::SharedDefaultEditorCommand::Zeditor => Ok(GpuiWorkspaceEditorTarget {
            command: "zeditor",
            app_names: GPUI_WORKSPACE_EDITOR_ZED_APP_NAMES,
            launch_kind: GpuiWorkspaceEditorLaunchKind::ZedCompatible,
        }),
        shared_settings::SharedDefaultEditorCommand::Other
            if settings.editor_command().trim()
                == shared_settings::DEFAULT_DEFAULT_EDITOR_COMMAND =>
        {
            Ok(GPUI_WORKSPACE_EDITOR_VSCODE_TARGET)
        }
        _ => Err("Configured editor is not supported for GPUI remote IDE open.".to_string()),
    }
}

pub(crate) fn gpui_open_remote_path_in_editor(
    config: &GpuiRemoteMachineConfig,
    execution_target: &GpuiRemoteExecutionTarget,
    target: GpuiWorkspaceEditorTarget,
    remote_path: &str,
    path_kind: GpuiRemoteIdePathKind,
) -> Result<(), String> {
    if !gpui_remote_ide_path_allowed(remote_path) {
        return Err("Remote IDE open could not resolve a valid remote path.".to_string());
    }
    if matches!(
        execution_target,
        GpuiRemoteExecutionTarget::WindowsWsl { .. }
    ) {
        return gpui_open_remote_path_in_windows_wsl_editor(
            config,
            execution_target,
            target,
            remote_path,
            path_kind,
        );
    }
    match target.launch_kind {
        GpuiWorkspaceEditorLaunchKind::VscodeCompatible => {
            gpui_open_remote_path_in_vscode_remote_ssh(config, target, remote_path)
        }
        GpuiWorkspaceEditorLaunchKind::ZedCompatible => {
            if matches!(
                execution_target,
                GpuiRemoteExecutionTarget::WindowsPowerShell
            ) {
                return Err("Zed does not support native Windows SSH servers. Open this project in a VS Code-compatible editor.".into());
            }
            gpui_open_remote_path_in_zed_remote_ssh(config, target, remote_path)
        }
        GpuiWorkspaceEditorLaunchKind::DirectPath => {
            Err("Configured editor is not supported for GPUI remote IDE open.".to_string())
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiRemoteIdePathKind {
    Folder,
    File,
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_open_remote_path_in_windows_wsl_editor(
    config: &GpuiRemoteMachineConfig,
    execution_target: &GpuiRemoteExecutionTarget,
    target: GpuiWorkspaceEditorTarget,
    remote_path: &str,
    path_kind: GpuiRemoteIdePathKind,
) -> Result<(), String> {
    let GpuiRemoteExecutionTarget::WindowsWsl { distribution } = execution_target else {
        return Err("Remote IDE open could not resolve the retained WSL target.".to_string());
    };
    let executable = match (target.launch_kind, target.command) {
        (GpuiWorkspaceEditorLaunchKind::VscodeCompatible, "code" | "code-insiders")
        | (GpuiWorkspaceEditorLaunchKind::ZedCompatible, "zed" | "zeditor") => target.command,
        _ => {
            return Err(
                "Configured editor is not supported for GPUI remote WSL IDE open.".to_string(),
            );
        }
    };
    let quoted_executable = gpui_shell_single_quote(executable);
    let launch_command = match target.launch_kind {
        GpuiWorkspaceEditorLaunchKind::VscodeCompatible => {
            /*
            VS Code's Windows CLI accepts a WSL remote URI. Include the pinned
            distro authority and an explicit folder/file switch so neither the
            Windows host nor filename-extension guessing can reinterpret the
            gxserver-owned Linux path.
            */
            let remote_uri = format!(
                "vscode-remote://wsl+{}{}",
                gpui_percent_encode_remote_ssh_path(distribution),
                gpui_percent_encode_remote_ssh_path(remote_path)
            );
            let uri_switch = match path_kind {
                GpuiRemoteIdePathKind::Folder => "--folder-uri",
                GpuiRemoteIdePathKind::File => "--file-uri",
            };
            format!(
                "{quoted_executable} --reuse-window {uri_switch} {}",
                gpui_shell_single_quote(remote_uri.as_str())
            )
        }
        GpuiWorkspaceEditorLaunchKind::ZedCompatible => {
            /*
            Zed's Windows CLI detects WSL from the invoking environment. Run it
            inside the retained distro rather than sending an SSH URI to the
            native Windows host, which Zed does not support as a remote server.
            */
            format!(
                "{quoted_executable} {}",
                gpui_shell_single_quote(remote_path)
            )
        }
        GpuiWorkspaceEditorLaunchKind::DirectPath => {
            return Err(
                "Configured editor is not supported for GPUI remote WSL IDE open.".to_string(),
            );
        }
    };
    let remote_command = format!(
        "command -v {quoted_executable} >/dev/null 2>&1 || exit 127; exec {launch_command}"
    );
    let result = gpui_run_remote_ssh_in_execution_target(
        config,
        execution_target,
        remote_command.as_str(),
        Duration::from_secs(15),
    );
    match result.exit_code {
        0 => Ok(()),
        127 => {
            Err("Configured editor is not available in the retained remote WSL target.".to_string())
        }
        _ => Err("Configured editor could not open the retained remote WSL target.".to_string()),
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub(crate) fn gpui_open_remote_path_in_windows_wsl_editor(
    _config: &GpuiRemoteMachineConfig,
    _execution_target: &GpuiRemoteExecutionTarget,
    _target: GpuiWorkspaceEditorTarget,
    _remote_path: &str,
    _path_kind: GpuiRemoteIdePathKind,
) -> Result<(), String> {
    Err("Remote IDE open is unavailable on this platform.".to_string())
}

pub(crate) fn gpui_open_remote_path_in_vscode_remote_ssh(
    config: &GpuiRemoteMachineConfig,
    target: GpuiWorkspaceEditorTarget,
    remote_path: &str,
) -> Result<(), String> {
    #[cfg(not(windows))]
    if !gpui_command_exists_on_path(target.command) {
        return Err("Configured editor is not available for GPUI remote IDE open.".to_string());
    }
    gpui_open_remote_path_in_vscode_remote_ssh_with_command(config, target.command, remote_path)
}

/// The Remote-SSH open with the editor's command line as Open In found it: a name on PATH or the
/// CLI's full path inside the app.
pub(crate) fn gpui_open_remote_path_in_vscode_remote_ssh_with_command(
    config: &GpuiRemoteMachineConfig,
    editor_command: &str,
    remote_path: &str,
) -> Result<(), String> {
    if !gpui_remote_ide_path_allowed(remote_path) {
        return Err("Remote IDE open could not resolve a valid remote path.".to_string());
    }
    gpui_remote_ide_open_easy_connect_refusal(config)?;
    let remote_authority = gpui_vscode_remote_ssh_authority(config)?;
    #[cfg(windows)]
    return gpui_launch_windows_remote_editor(
        editor_command,
        &["--reuse-window", "--remote", &remote_authority, remote_path],
    );
    #[cfg(not(windows))]
    {
        let mut command = std::process::Command::new("/usr/bin/env");
        crate::restore_wayland_display_for_process_command(&mut command);
        command
            .arg(editor_command)
            .arg("--reuse-window")
            .arg("--remote")
            .arg(remote_authority)
            .arg(remote_path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn_reaped()
            .map_err(|_| "Configured editor could not open the remote target.".to_string())
    }
}

pub(crate) fn gpui_open_remote_path_in_zed_remote_ssh(
    config: &GpuiRemoteMachineConfig,
    target: GpuiWorkspaceEditorTarget,
    remote_path: &str,
) -> Result<(), String> {
    if !gpui_remote_ide_path_allowed(remote_path) {
        return Err("Remote IDE open could not resolve a valid remote path.".to_string());
    }
    gpui_remote_ide_open_easy_connect_refusal(config)?;
    if config.ssh_identity_file.is_some() {
        return Err(
            "Remote IDE open requires a saved machine that the selected editor can address by host, user, and port."
                .to_string(),
        );
    }
    let remote_uri = gpui_zed_remote_ssh_uri(config, remote_path)?;
    #[cfg(windows)]
    return gpui_launch_windows_remote_editor(target.command, &[&remote_uri]);
    #[cfg(not(windows))]
    {
        if !gpui_command_exists_on_path(target.command) {
            return Err("Configured editor is not available for GPUI remote IDE open.".to_string());
        }
        let mut command = std::process::Command::new("/usr/bin/env");
        crate::restore_wayland_display_for_process_command(&mut command);
        command
            .arg(target.command)
            .arg(remote_uri)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn_reaped()
            .map_err(|_| "Configured editor could not open the remote target.".to_string())
    }
}

/*
CDXC:RemotePairing 2026-09-03:
External editors open remote machines by their own SSH authority. An Easy
Connect machine has none — its endpoint is this app's loopback forwarder,
which lives only while the machine is connected and would point the editor at
127.0.0.1 — so the answer is a plain "not supported" rather than the
host/port-shape rejection an SSH machine gets.
*/
pub(crate) fn gpui_remote_ide_open_easy_connect_refusal(
    config: &GpuiRemoteMachineConfig,
) -> Result<(), String> {
    if config.uses_easy_connect() {
        return Err(
            "Opening a remote project in an external editor is not supported over Easy Connect. Add the machine with SSH details to use this."
                .to_string(),
        );
    }
    Ok(())
}

pub(crate) fn gpui_zed_remote_ssh_uri(
    config: &GpuiRemoteMachineConfig,
    remote_path: &str,
) -> Result<String, String> {
    gpui_remote_ide_open_easy_connect_refusal(config)?;
    let host = gpui_vscode_remote_ssh_authority_part(config.ssh_host.as_str())
        .ok_or_else(|| "Remote IDE open could not resolve the saved machine host.".to_string())?;
    let user = config
        .ssh_user
        .as_deref()
        .and_then(gpui_vscode_remote_ssh_authority_part);
    let mut authority = match user {
        Some(user) => format!("{user}@{host}"),
        None => host,
    };
    if let Some(port) = config.ssh_port {
        authority.push(':');
        authority.push_str(&port.to_string());
    }
    Ok(format!(
        "ssh://{}{}",
        authority,
        gpui_percent_encode_remote_ssh_path(remote_path)
    ))
}

pub(crate) fn gpui_percent_encode_remote_ssh_path(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            encoded.push(byte as char);
        } else {
            encoded.push('%');
            encoded.push_str(&format!("{byte:02X}"));
        }
    }
    encoded
}

pub(crate) fn gpui_vscode_remote_ssh_authority(
    config: &GpuiRemoteMachineConfig,
) -> Result<String, String> {
    gpui_remote_ide_open_easy_connect_refusal(config)?;
    if config.ssh_identity_file.is_some() || config.ssh_port.is_some() {
        return Err(
            "Remote IDE open requires a saved machine that VS Code Remote-SSH can address by host and user."
                .to_string(),
        );
    }
    let host = gpui_vscode_remote_ssh_authority_part(config.ssh_host.as_str())
        .ok_or_else(|| "Remote IDE open could not resolve the saved machine host.".to_string())?;
    let authority = config
        .ssh_user
        .as_deref()
        .and_then(gpui_vscode_remote_ssh_authority_part)
        .map(|user| format!("{user}@{host}"))
        .unwrap_or(host);
    Ok(format!("ssh-remote+{authority}"))
}

pub(crate) fn gpui_vscode_remote_ssh_authority_part(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().count() > GPUI_PROJECT_CONTRACT_STRING_MAX_CHARS
        || !value.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-')
        })
    {
        return None;
    }
    Some(value.to_string())
}

pub(crate) fn gpui_remote_ide_path_allowed(value: &str) -> bool {
    !value.is_empty()
        && (value.starts_with('/') || gpui_is_windows_remote_path(value))
        && value.chars().count() <= GPUI_PROJECT_CONTRACT_PATH_MAX_CHARS
        && !value.contains('\0')
        && !value.chars().any(char::is_control)
}

pub(crate) fn gpui_join_remote_project_relative_path(
    project_path: &str,
    relative_file_path: &str,
) -> Option<String> {
    if !gpui_remote_ide_path_allowed(project_path)
        || gpui_normalized_relative_git_file_path(relative_file_path).as_deref()
            != Some(relative_file_path)
    {
        return None;
    }
    if project_path == "/" {
        return Some(format!("/{relative_file_path}"));
    }
    Some(format!(
        "{}/{}",
        project_path.trim_end_matches('/'),
        relative_file_path
    ))
}

pub(crate) fn gpui_remote_project_git_changed_file_paths(
    target: &GpuiRemoteGxserverRequestTarget,
    project_id: &str,
) -> Result<HashSet<String>, String> {
    let status = gpui_remote_gxserver_git_action_result(target, project_id, "statusPorcelain")?;
    if gpui_typed_operation_exit_code(&status) != Some(0) {
        return Err("Ghostex couldn't refresh remote changed files.".to_string());
    }
    let mut files = HashSet::new();
    gpui_collect_git_status_porcelain_paths(gpui_typed_operation_stdout(&status), &mut files);

    let diff = gpui_remote_gxserver_git_action_result(target, project_id, "diffNumstat")?;
    if gpui_typed_operation_exit_code(&diff) == Some(0) {
        gpui_collect_git_numstat_paths(gpui_typed_operation_stdout(&diff), &mut files);
    }

    let untracked = gpui_remote_gxserver_git_action_result(target, project_id, "listUntracked")?;
    if gpui_typed_operation_exit_code(&untracked) == Some(0) {
        gpui_collect_git_zero_delimited_paths(gpui_typed_operation_stdout(&untracked), &mut files);
    }
    Ok(files)
}

pub(crate) fn gpui_remote_gxserver_git_action_result(
    target: &GpuiRemoteGxserverRequestTarget,
    project_id: &str,
    action: &str,
) -> Result<serde_json::Value, String> {
    gpui_remote_gxserver_rpc_result(
        target,
        "/api/runGitAction",
        &serde_json::json!({
            "action": action,
            "projectId": project_id,
        }),
        Duration::from_secs(15),
    )
}

pub(crate) fn gpui_is_windows_remote_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\'))
        || value.starts_with("\\\\")
}
