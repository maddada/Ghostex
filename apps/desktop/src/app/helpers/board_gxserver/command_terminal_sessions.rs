// C1 wave-1 deferred split: apps/desktop/src/app/helpers/board_gxserver.rs
// (~4.3k lines) further divided into responsibility-scoped submodules (pure
// move, no logic changes). This file holds command-pane (Commands surface) gxserver session
// create/close/rename/surface-transfer and attach-plan helpers, plus the
// URI-encoding and random UUID utilities they depend on.
// See docs/2026-08-22/repo-restructure/SPLITS.md C1.

use std::{collections::HashSet, fs, io::Read, thread, time::Duration};

#[cfg(target_os = "windows")]
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
};

use crate::app::consts::*;
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::*;
use crate::app::helpers::board_gxserver::projects_and_previous_sessions::*;
use crate::app::helpers::board_gxserver::typed_operations::*;
use crate::app::helpers::os_cli::process_and_constants::*;
use crate::app::helpers::project::attach_terminal::*;
use crate::app::helpers::remote::attach::*;
use crate::app::helpers::remote::sidebar_bridge::request_allowlist::*;
use crate::app::model::command_terminal_attach::*;
use crate::app::model::local_workspace_attach::*;
use crate::app::window::agent_update_password_modal::*;
use crate::app::window::hey_ghostex_setup_modal::*;
use crate::prelude::*;

pub(crate) fn gpui_create_command_terminal_gxserver_session(
    input: &GpuiCommandTerminalCreateInput,
) -> Result<GpuiLocalWorkspaceSessionKey, String> {
    let result = gpui_gxserver_rpc_result(
        "/api/createSession",
        &gpui_command_terminal_create_session_params(input),
        Duration::from_secs(15),
    )?;
    let session = result
        .get("session")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| "gxserver did not create a command terminal session.".to_string())?;
    let project_id = gpui_trimmed_json_string_field(session, "projectId")
        .ok_or_else(|| "gxserver did not return a command terminal project id.".to_string())?
        .to_string();
    let session_id = gpui_trimmed_json_string_field(session, "sessionId")
        .ok_or_else(|| "gxserver did not return a command terminal session id.".to_string())?
        .to_string();
    if !gpui_remote_sidebar_project_id_allowed(project_id.as_str())
        || !gpui_remote_sidebar_session_id_allowed(session_id.as_str())
    {
        return Err("gxserver returned an invalid command terminal session id.".to_string());
    }
    Ok(GpuiLocalWorkspaceSessionKey {
        project_id,
        session_id,
    })
}

pub(crate) fn gpui_close_command_terminal_gxserver_session(
    key: &GpuiLocalWorkspaceSessionKey,
) -> bool {
    let _ = gpui_gxserver_rpc_result(
        "/api/transitionSession",
        &serde_json::json!({
            "action": "close",
            "projectId": key.project_id.as_str(),
            "reason": "closeTerminal",
            "sessionId": key.session_id.as_str(),
        }),
        Duration::from_secs(30),
    );
    if gpui_gxserver_rpc_result(
        "/api/removeSession",
        &serde_json::json!({
            "projectId": key.project_id.as_str(),
            "reason": "closeTerminal",
            "sessionId": key.session_id.as_str(),
        }),
        Duration::from_secs(10),
    )
    .is_ok()
    {
        return true;
    }
    /*
    CDXC:StateSync 2026-09-01:
    This is only asking whether the closed row is still live, after the
    `close` transition already ran, so it wants the project's active rows —
    not the project's entire stopped agent history, which on a working
    machine is thousands of rows and megabytes of JSON per close. A row the
    transition successfully stopped is closed for this check's purposes,
    which is exactly what `includeStopped: false` reports.
    */
    gpui_gxserver_rpc_result(
        "/api/listSessions",
        &serde_json::json!({
            "includeStopped": false,
            "projectId": key.project_id.as_str(),
            "slim": true,
        }),
        Duration::from_secs(10),
    )
    .ok()
    .and_then(|result| {
        result
            .get("sessions")
            .and_then(serde_json::Value::as_array)
            .cloned()
    })
    .is_some_and(|sessions| {
        !sessions.iter().any(|session| {
            session.get("projectId").and_then(serde_json::Value::as_str)
                == Some(key.project_id.as_str())
                && session.get("sessionId").and_then(serde_json::Value::as_str)
                    == Some(key.session_id.as_str())
        })
    })
}

pub(crate) fn gpui_update_command_terminal_gxserver_session_title(
    key: &GpuiLocalWorkspaceSessionKey,
    title: &str,
) -> Result<(), String> {
    /*
    CDXC:Workarea 2026-07-04:
    Command-pane renames update the gxserver session row directly so restart
    and sidebar projections use the same title as the local tab. Send only the
    validated title plus gxserver ids; no terminal input, command text, cwd,
    attach command, or renderer payload is part of this update.
    */
    let title = title.trim();
    if title.is_empty()
        || title.chars().count() > GPUI_PROJECT_CONTRACT_STRING_MAX_CHARS
        || title.contains('\0')
        || title.chars().any(char::is_control)
    {
        return Err("The command terminal title is invalid.".to_string());
    }
    let result = gpui_gxserver_rpc_result(
        "/api/updateSession",
        &serde_json::json!({
            "projectId": key.project_id.as_str(),
            "sessionId": key.session_id.as_str(),
            "title": title,
        }),
        Duration::from_secs(10),
    )?;
    if result
        .get("session")
        .and_then(serde_json::Value::as_object)
        .is_some()
    {
        Ok(())
    } else {
        Err("gxserver returned an invalid command terminal rename result.".to_string())
    }
}

pub(crate) fn gpui_update_command_terminal_gxserver_session_surface(
    key: &GpuiLocalWorkspaceSessionKey,
    surface: &str,
) -> Result<(), String> {
    /*
    CDXC:Workarea 2026-08-01:
    A command tab dragged into the Agents workspace keeps its live daemon
    session, so the gxserver row has to change surfaces with it. This is not
    cosmetic: the sidebar only projects `workspace` sessions, and an Agents tab
    missing from that projection is reconciled away along with its shell
    session. Send only the fixed surface enum plus gxserver ids; no terminal
    input, command text, cwd, attach command, or renderer payload.
    */
    if surface != "workspace" && surface != "commands" {
        return Err("The command terminal surface is invalid.".to_string());
    }
    let result = gpui_gxserver_rpc_result(
        "/api/updateSession",
        &serde_json::json!({
            "projectId": key.project_id.as_str(),
            "sessionId": key.session_id.as_str(),
            "surface": surface,
        }),
        Duration::from_secs(10),
    )?;
    if result
        .get("session")
        .and_then(serde_json::Value::as_object)
        .is_some()
    {
        Ok(())
    } else {
        Err("gxserver returned an invalid command terminal surface update result.".to_string())
    }
}

/// `live_snapshot`: this machine's snapshot from the app's live store
/// (`GhostexGpuiApp::gx_store_local_snapshot_value`), searched before gxserver is asked.
pub(crate) fn gpui_prepare_command_terminal_attach_plan(
    input: GpuiCommandTerminalCreateInput,
    closing_sessions: HashSet<GpuiLocalWorkspaceSessionKey>,
    live_snapshot: Option<serde_json::Value>,
) -> Result<GpuiCommandTerminalAttachPlan, String> {
    let reusable_key = gpui_reusable_command_terminal_gxserver_session_key(
        &input,
        &closing_sessions,
        live_snapshot.as_ref(),
    )?;
    // CDXC:CommandPane 2026-09-13 WHY:
    // A recovered live daemon discards provider startup text, so an explicit Action rerun must reach its shell through the existing-terminal input path.
    if let Some(key) = reusable_key {
        return gpui_prepare_existing_command_terminal_attach_plan(key, input.startup_text);
    }
    let key = gpui_create_command_terminal_gxserver_session(&input)?;
    match gpui_prepare_command_terminal_attach_plan_for_key(
        key.clone(),
        input.startup_text.as_deref(),
        None,
    ) {
        Ok(plan) => {
            // The plan started the shell, so the text can wait for its prompt here, before the
            // terminal opens on it.
            if let Some(text) = input.typed_text.as_deref() {
                gpui_type_at_new_shell_prompt(
                    |path, params| gpui_gxserver_rpc_result(path, params, Duration::from_secs(10)),
                    &key.project_id,
                    &key.session_id,
                    text,
                );
            }
            Ok(plan)
        }
        Err(message) => {
            gpui_close_command_terminal_gxserver_session(&key);
            Err(message)
        }
    }
}

/// Types `text` at a just-started shell's prompt without pressing Enter, through `rpc` (this
/// computer's gxserver or a remote one). It waits up to 5 s for the screen to show something, the
/// prompt of a plain shell: text typed before the shell reads its line is echoed above it too.
/// Blocks, so only for callers off the main thread. A failure leaves the terminal at its prompt.
///
/// CDXC:SessionChat 2026-12-03 DECISION: User, of a Needs you command's Paste in terminal on Windows: "when i click on this button to run a terminal command i always see the terminal show up empty ... also i see that we're running the command right away, we should actually just paste it in terminal and then user needs to hit enter so he can edit it if he wants". A new Commands panel tab took the command as its session's startup command, which runs before the shell shows any prompt and is never echoed, so the pane stayed blank until the command printed, and it had run. Paste now starts a plain shell and types the command at its prompt, the steps `ghostex run-in-terminal --paste` and the phone take; Run keeps the startup command.
/// SEE-ALSO: server/src/ghostex_cli/run_in_terminal.rs (`wait_for_prompt`), apps/desktop/src/app/gx_store/create/command_terminal.rs, apps/mobile/app/src/chat/native/sessionShell.ts.
pub(crate) fn gpui_type_at_new_shell_prompt(
    rpc: impl Fn(&str, &serde_json::Value) -> Result<serde_json::Value, String>,
    project_id: &str,
    session_id: &str,
    text: &str,
) {
    const PROMPT_POLLS: usize = 33;
    const PROMPT_POLL: Duration = Duration::from_millis(150);
    let ids = serde_json::json!({ "projectId": project_id, "sessionId": session_id });
    for _ in 0..PROMPT_POLLS {
        let shown = rpc("/api/readSessionText", &ids).ok().and_then(|read| {
            read.get("text")
                .and_then(serde_json::Value::as_str)
                .map(|text| !text.trim().is_empty())
        });
        if shown == Some(true) {
            break;
        }
        thread::sleep(PROMPT_POLL);
    }
    let mut typed = ids;
    typed["text"] = serde_json::json!(text);
    let _ = rpc("/api/sendSessionText", &typed);
}

pub(crate) fn gpui_reusable_command_terminal_gxserver_session_key(
    input: &GpuiCommandTerminalCreateInput,
    closing_sessions: &HashSet<GpuiLocalWorkspaceSessionKey>,
    live_snapshot: Option<&serde_json::Value>,
) -> Result<Option<GpuiLocalWorkspaceSessionKey>, String> {
    let Some(command_id) = input.command_id.as_deref() else {
        return Ok(None);
    };
    /*
    CDXC:CommandPane 2026-08-09:
    Command-pane layout is client state, but the zmx-backed command session is
    daemon state and survives a GPUI rebuild/relaunch. When the local tab was
    not restored, reclaim the live command-surface session with the same stable
    Action id instead of creating a second daemon session and losing the old
    pane's terminal history.
    */
    /*
    CDXC:CommandPane 2026-11-05 DECISION:
    User (Q1244): the live store's rows are searched first (gx_store/live_snapshot.rs). A session
    found there is live and reclaimed; finding none asks gxserver, so a store that has not caught up
    yet can never make the pane start a second session for the same Action.
    */
    let reusable_in = |sessions: &[serde_json::Value]| {
        sessions.iter().find_map(|session| {
            let object = session.as_object()?;
            let same_action = gpui_trimmed_json_string_field(object, "projectId")
                == Some(input.project_id.as_str())
                && gpui_trimmed_json_string_field(object, "commandId") == Some(command_id)
                && gpui_trimmed_json_string_field(object, "kind") == Some("terminal")
                && gpui_trimmed_json_string_field(object, "surface") == Some("commands");
            if !same_action {
                return None;
            }
            let lifecycle = gpui_trimmed_json_string_field(object, "lifecycleState")?;
            if !matches!(lifecycle, "running" | "sleeping") {
                return None;
            }
            let session_id = gpui_trimmed_json_string_field(object, "sessionId")?;
            let key = GpuiLocalWorkspaceSessionKey {
                project_id: input.project_id.clone(),
                session_id: session_id.to_string(),
            };
            (gpui_remote_sidebar_session_id_allowed(session_id) && !closing_sessions.contains(&key))
                .then_some(key)
        })
    };
    if let Some(key) = live_snapshot
        .and_then(|snapshot| snapshot.get("sessions"))
        .and_then(serde_json::Value::as_array)
        .and_then(|sessions| reusable_in(sessions))
    {
        return Ok(Some(key));
    }
    let result = gpui_gxserver_rpc_result(
        "/api/readPresentationSnapshot",
        &serde_json::json!({}),
        Duration::from_secs(15),
    )?;
    let sessions = result
        .get("snapshot")
        .and_then(|snapshot| snapshot.get("sessions"))
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "gxserver did not return command terminal sessions.".to_string())?;
    Ok(reusable_in(sessions))
}

pub(crate) fn gpui_prepare_existing_command_terminal_attach_plan(
    key: GpuiLocalWorkspaceSessionKey,
    initial_input: Option<String>,
) -> Result<GpuiCommandTerminalAttachPlan, String> {
    /*
    CDXC:Workarea 2026-08-13:
    A local rebuild restarts gxserver before opening the replacement app. Shell
    restoration can reach this worker before the daemon has rebound its port or
    republished its token; that is startup readiness, not evidence that the
    persisted command session is gone. Keep the restored tab while retrying only
    those transport-readiness failures, then let authoritative attach metadata
    decide whether the session is valid.
    */
    const STARTUP_ATTEMPTS: usize = 61;
    const STARTUP_RETRY_DELAY: Duration = Duration::from_millis(250);

    let mut last_error = None;
    for attempt in 0..STARTUP_ATTEMPTS {
        match gpui_prepare_command_terminal_attach_plan_for_key(
            key.clone(),
            None,
            initial_input.clone(),
        ) {
            Ok(plan) => return Ok(plan),
            Err(message)
                if attempt + 1 < STARTUP_ATTEMPTS
                    && gpui_command_terminal_attach_startup_not_ready(&message) =>
            {
                last_error = Some(message);
                thread::sleep(STARTUP_RETRY_DELAY);
            }
            Err(message) => return Err(message),
        }
    }
    Err(last_error.unwrap_or_else(|| "gxserver is not ready.".to_string()))
}

pub(crate) fn gpui_command_terminal_attach_startup_not_ready(message: &str) -> bool {
    matches!(
        message,
        "gxserver auth token is unavailable."
            | "gxserver auth token is empty."
            | "Could not send gxserver request."
    ) || message.starts_with(GXSERVER_READ_FAILURE_PREFIX)
        || message == GXSERVER_UNREACHABLE_MESSAGE
        || message.starts_with("gxserver is still starting")
        || message
            == format!(
                "gxserver is not reachable on {GPUI_GXSERVER_LOCAL_API_HOST}:{}.",
                gpui_local_gxserver_api_port()
            )
}

pub(crate) fn gpui_prepare_command_terminal_attach_plan_for_key(
    key: GpuiLocalWorkspaceSessionKey,
    startup_text: Option<&str>,
    initial_input: Option<String>,
) -> Result<GpuiCommandTerminalAttachPlan, String> {
    let plan = gpui_prepare_local_workspace_attach_terminal_plan_with_startup_text(
        &key,
        startup_text,
        GpuiLocalWorkspaceAttachIntent::Wake,
    )?;
    Ok(GpuiCommandTerminalAttachPlan {
        attach_command: plan.attach_command,
        command_id: plan.command_id,
        initial_input,
        key,
        title: plan.title,
        working_directory: plan.working_directory,
        zmx_name: plan.zmx_name,
    })
}

pub(crate) fn gpui_encode_uri_component(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'~'
            | b'!'
            | b'*'
            | b'\''
            | b'('
            | b')' => encoded.push(byte as char),
            _ => {
                encoded.push('%');
                encoded.push(HEX[(byte >> 4) as usize] as char);
                encoded.push(HEX[(byte & 0x0f) as usize] as char);
            }
        }
    }
    encoded
}

pub(crate) fn gpui_random_uuid_string() -> Result<String, String> {
    let mut bytes = [0_u8; 16];
    #[cfg(target_os = "windows")]
    {
        let status = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                bytes.as_mut_ptr(),
                bytes.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if status != 0 {
            return Err("Could not generate a project identity.".to_string());
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let mut file = fs::File::open("/dev/urandom")
            .map_err(|_| "Could not generate a project identity.".to_string())?;
        file.read_exact(&mut bytes)
            .map_err(|_| "Could not generate a project identity.".to_string())?;
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(format!(
        "{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    ))
}
