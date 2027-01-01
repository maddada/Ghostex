use std::{fs, io::Write, sync::Mutex};

use serde_json::{json, Value};

use crate::server::{AppState, RoutedResponse};

#[derive(Clone)]
pub(crate) struct SendFailureReason {
    pub code: String,
    pub message: String,
}

static WRITER: Mutex<()> = Mutex::new(());

/// CDXC:SessionChat 2026-09-16 DECISION:
/// User: always log the reason a send failed and the terminal's last page so a reported local time can identify the failure.
/// Keep this content-bearing diagnostic separate from the redacted support log; draft-save failures also prevent Send from reaching the terminal.
/// CDXC:SessionChat 2026-10-29 WHY: GitHub #350: a refused question answer was logged nowhere, so the Windows screen whose highlight could not be read was lost; answers are logged with the screen like sends.
/// CDXC:SessionChat 2026-11-03 WHY: GitHub #400: a Claude session sat in `vi` (its external editor, opened by a draft move between the terminal and Chat whose editor handshake was never answered) and every later send was held, but the failed move was logged nowhere, so the report could not say what opened the editor. Draft moves are logged with the screen like sends.
pub(crate) async fn record_response(
    state: &AppState,
    request_id: &str,
    body: &Value,
    response: &mut RoutedResponse,
) {
    if !matches!(
        response.endpoint_path.as_deref(),
        Some(
            "/api/sendSessionChatMessage"
                | "/api/setSessionChatDraft"
                | "/api/queueSessionChatPrompt"
                | "/api/sendSessionChatQueuedPrompt"
                | "/api/answerSessionChatPrompt"
                | "/api/handoffSessionChatDraft"
                | "/api/replaceSessionChatDraft"
        )
    ) {
        return;
    }
    let Some(reason) = response.response.extensions().get::<SendFailureReason>() else {
        return;
    };
    if reason.code == "sendCancelled" {
        return;
    }
    let params = crate::domain::read_domain_rpc_params(body).unwrap_or_default();
    let mut entry = json!({
        "ts": chrono::Utc::now().to_rfc3339(),
        "event": "sessionChatSendFailure",
        "requestId": request_id,
        "sendRequestId": response
            .response
            .extensions()
            .get::<crate::session_chat_send_requests::SendRequestIdExtension>()
            .map(|id| id.0.clone()),
        "serverId": state.metadata.server_id,
        "endpoint": response.endpoint_path,
        "statusCode": response.response.status().as_u16(),
        "projectId": params.get("projectId"),
        "sessionId": params.get("sessionId"),
        "code": reason.code,
        "message": reason.message,
        "draftVersion": params.get("draftVersion"),
        "submitted": params.get("text").and_then(Value::as_str)
            .map(crate::session_chat_draft_diagnostics::fingerprint),
    });
    // Persist the reason before doing any capture, including when capture itself fails.
    persist(state, &entry);
    entry["event"] = json!("sessionChatSendFailureTerminal");
    match crate::session_chat_send::resolve_session_chat_send_target(
        state,
        &params,
        "sendDiagnostics",
    ) {
        Ok(target) => {
            entry["zmxName"] = json!(target.zmx_name);
            entry["agentSessionId"] = target
                .session
                .get("agentSessionId")
                .cloned()
                .unwrap_or(Value::Null);
            let name = target.zmx_name;
            match tokio::task::spawn_blocking(move || {
                crate::zmx::read_zmx_session_screen_capture(&name)
            })
            .await
            {
                Ok(Ok(capture)) => {
                    entry["terminal"] = json!({
                        "capturedAt": chrono::Utc::now().to_rfc3339(),
                        "captured": true,
                        "truncated": capture.truncated,
                        "text": capture.text,
                    });
                }
                Ok(Err(error)) => entry["captureError"] = json!(error),
                Err(error) => entry["captureError"] = json!(error.to_string()),
            }
        }
        Err(error) => entry["captureError"] = json!(error.message),
    }
    persist(state, &entry);
}

/// CDXC:SessionChat 2026-09-25 DECISION:
/// User: log every break in sending with the terminal screen, so a problem they report can be diagnosed from the log alone. A send that had to clear something first (close a Claude panel with Escape, wake a sleeping session, hold a message for an agent still starting) writes one line here next to the failures, with the screen tail it acted on.
pub(crate) fn record_send_recovery(
    state: &AppState,
    event: &str,
    project_id: &str,
    session_id: &str,
    reason: &str,
    screen_tail: &[String],
) {
    let mut entry = recovery_entry(event, project_id, session_id, reason, screen_tail);
    entry["serverId"] = json!(state.metadata.server_id);
    persist(state, &entry);
}

/// How many of the screen's last lines a styled tail keeps, and how much of each.
const STYLED_TAIL_LINES: usize = 20;
const STYLED_TAIL_LINE_CHARS: usize = 2_000;

/// The end of a styled capture with its colours, for a log line about an input box Ghostex read
/// wrongly: GitHub #2347's example text could only be told from a draft by its colour, and the log
/// had none.
pub(crate) fn styled_screen_tail(screen: &str) -> Vec<String> {
    let lines: Vec<&str> = screen
        .lines()
        .filter(|line| {
            !crate::session_chat_options::strip_ansi_sgr(line)
                .trim()
                .is_empty()
        })
        .collect();
    lines[lines.len().saturating_sub(STYLED_TAIL_LINES)..]
        .iter()
        .map(|line| {
            line.trim_end()
                .chars()
                .take(STYLED_TAIL_LINE_CHARS)
                .collect()
        })
        .collect()
}

/// A model change that failed or kept failing, with the reason and the terminal screen it met, so
/// the red sidebar dot it raised can be explained from the log alone.
pub(crate) async fn record_model_selection_failure(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    zmx_name: Option<String>,
    details: Value,
) {
    let mut entry = json!({
        "ts": chrono::Utc::now().to_rfc3339(),
        "event": "sessionChatModelSelectionFailed",
        "serverId": state.metadata.server_id,
        "projectId": project_id,
        "sessionId": session_id,
        "zmxName": zmx_name,
        "selection": details,
    });
    match zmx_name {
        Some(name) => match tokio::task::spawn_blocking(move || {
            crate::zmx::read_zmx_session_screen_capture(&name)
        })
        .await
        {
            Ok(Ok(capture)) => {
                entry["terminal"] = json!({
                    "capturedAt": chrono::Utc::now().to_rfc3339(),
                    "captured": true,
                    "truncated": capture.truncated,
                    "text": capture.text,
                });
            }
            Ok(Err(error)) => entry["captureError"] = json!(error),
            Err(error) => entry["captureError"] = json!(error.to_string()),
        },
        None => entry["captureError"] = json!("The session has no terminal name."),
    }
    persist(state, &entry);
}

/// The same line from inside the send worker, which has no `AppState`.
pub(crate) fn record_send_recovery_from_worker(
    event: &str,
    project_id: &str,
    session_id: &str,
    reason: &str,
    screen_tail: &[String],
) {
    let entry = recovery_entry(event, project_id, session_id, reason, screen_tail);
    if let Err(error) = append(&crate::paths::get_gxserver_paths(None).logs_dir, &entry) {
        eprintln!("session chat send diagnostic could not be written: {error}");
    }
}

fn recovery_entry(
    event: &str,
    project_id: &str,
    session_id: &str,
    reason: &str,
    screen_tail: &[String],
) -> Value {
    json!({
        "ts": chrono::Utc::now().to_rfc3339(),
        "event": event,
        "projectId": project_id,
        "sessionId": session_id,
        "reason": reason,
        "terminal": { "tail": screen_tail.join("\n") },
    })
}

fn persist(state: &AppState, entry: &Value) {
    if let Err(error) = append(&state.paths.logs_dir, entry) {
        eprintln!("session chat send diagnostic could not be written: {error}");
        let _ = state.logger.log(crate::logging::GxserverLogInput {
            level: crate::logging::LogLevel::Error,
            event: "sessionChatSendDiagnosticWriteFailed".into(),
            server_id: Some(state.metadata.server_id.clone()),
            request_id: entry
                .get("requestId")
                .and_then(Value::as_str)
                .map(str::to_string),
            client: None,
            duration_ms: None,
            error: Some(error.to_string()),
            details: Some(json!({ "code": entry.get("code"), "message": entry.get("message") })),
        });
    }
}

fn append(directory: &std::path::Path, entry: &Value) -> std::io::Result<()> {
    let _guard = WRITER.lock().unwrap_or_else(|error| error.into_inner());
    fs::create_dir_all(directory)?;
    let path = directory.join("session-chat-send-failures.jsonl");
    let line = serde_json::to_string(entry)?;
    if fs::metadata(&path).map(|m| m.len()).unwrap_or(0) + line.len() as u64 > 5 * 1024 * 1024 {
        for index in (1..=3).rev() {
            let source = if index == 1 {
                path.clone()
            } else {
                path.with_extension(format!("jsonl.{}", index - 1))
            };
            let destination = path.with_extension(format!("jsonl.{index}"));
            if destination.exists() {
                fs::remove_file(&destination)?;
            }
            if source.exists() {
                fs::rename(source, destination)?;
            }
        }
    }
    let mut options = fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path)?;
    crate::platform::owner_only::restrict_file(&path);
    writeln!(file, "{line}")
}
