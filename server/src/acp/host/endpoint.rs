//! The host's calls to gxserver.

use ghostex_agent_tools::session_token::{self, Held};

use super::*;

#[derive(Clone)]
pub(in crate::acp) struct GxserverEndpoint {
    pub(in crate::acp) base_url: String,
    pub(in crate::acp) token: String,
    pub(in crate::acp) channel_secret: Option<String>,
    pub(in crate::acp) session_ref: String,
    pub(in crate::acp) project_id: String,
    pub(in crate::acp) session_id: String,
    pub(in crate::acp) instance: String,
    saw_working: Arc<AtomicBool>,
    /// Whether the turn that just ended ran no model reply (CDXC:Notifications 2026-12-05 in
    /// agents/command_turns.rs).
    pub(in crate::acp) no_model_turn: Arc<AtomicBool>,
    held_id: super::held_id::HeldId,
}

impl GxserverEndpoint {
    pub(in crate::acp) fn from_env_or_secret_file(secret_file: Option<&str>) -> Option<Self> {
        // Consume and unlink any one-shot secret file immediately, even if session_ref is absent.
        let file_secret = secret_file
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|p| super::channel::read_and_remove_channel_secret_file(Path::new(p)));
        let session_ref = env::var("GHOSTEX_GLOBAL_SESSION_REF")
            .ok()?
            .trim()
            .to_string();
        if session_ref.is_empty() {
            return None;
        }
        let (project_id, session_id) =
            match crate::agent_hooks::probing::parse_global_session_ref(&session_ref) {
                (Some(p), Some(s)) => (p, s),
                _ => return None,
            };
        let paths = crate::paths::get_gxserver_paths(None);
        let base_url = env::var("GHOSTEX_GXSERVER_BASE_URL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| {
                let port = crate::config::read_selected_local_api_port()
                    .unwrap_or_else(|_| crate::config::default_local_api_port());
                format!("http://{GXSERVER_LOCAL_API_HOST}:{port}")
            })
            .trim_end_matches('/')
            .to_string();
        let token = match session_token::held() {
            Held::Token { token, .. } => token,
            // Never the token file for a session that ended.
            Held::Ended => String::new(),
            Held::None => fs::read_to_string(&paths.auth_token_file)
                .map(|s| s.trim().to_string())
                .unwrap_or_default(),
        };
        // The value itself only in a terminal an older gxserver started.
        let channel_secret = file_secret.or_else(|| {
            env::var(super::channel::ACP_CHANNEL_SECRET_ENV)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });
        let instance = format!("acp-{}-{}", std::process::id(), now_ms());
        let endpoint = Self {
            base_url,
            token,
            channel_secret,
            session_ref,
            project_id,
            session_id,
            instance,
            saw_working: Arc::new(AtomicBool::new(false)),
            no_model_turn: Arc::new(AtomicBool::new(false)),
            held_id: Default::default(),
        };
        super::screen_input::install(&endpoint);
        Some(endpoint)
    }

    pub(in crate::acp) fn post_json(
        &self,
        path: &str,
        body: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let url = format!("{}{path}", self.base_url);
        // CDXC:ServerDaemon 2026-12-08 WHY: a new agent per call opened (and on drop closed) one TCP
        // connection per report and per chat-channel poll, about one a second per running session:
        // ~11 new loopback connections a second on a busy computer, 2,000 sockets in TIME_WAIT and a
        // /proc/net/tcp of 2,800 lines for every client's listener-owner check to read. One shared
        // agent keeps its connections alive between calls; the time limit is set per request.
        let mut req = crate::http_agent::answering_agent()
            .post(&url)
            .config()
            .timeout_global(Some(timeout))
            .build()
            .header("Content-Type", "application/json")
            .header(
                GXSERVER_PROTOCOL_HEADER,
                &GXSERVER_PROTOCOL_VERSION.to_string(),
            )
            .header("X-Ghostex-Session-Ref", &self.session_ref);
        if !self.token.is_empty() {
            req = req.header("Authorization", &format!("Bearer {}", self.token));
        }
        let response = req.send_json(&body).map_err(|error| error.to_string())?;
        let status = response.status().as_u16();
        let parsed: Value = crate::http_agent::read_json(response).unwrap_or(Value::Null);
        if !(200..300).contains(&status) {
            return Err(format!("HTTP {status}: {parsed}"));
        }
        Ok(parsed)
    }

    pub(in crate::acp) fn report_activity(
        &self,
        family: &str,
        activity: &str,
        native_session_id: Option<&str>,
        pending_permission: Option<&PendingPermission>,
        interrupted: bool,
    ) -> bool {
        self.report_activity_with_path(
            family,
            activity,
            native_session_id,
            None,
            pending_permission,
            interrupted,
        )
    }

    pub(in crate::acp) fn report_activity_with_path(
        &self,
        family: &str,
        activity: &str,
        native_session_id: Option<&str>,
        explicit_transcript_path: Option<&str>,
        pending_permission: Option<&PendingPermission>,
        interrupted: bool,
    ) -> bool {
        self.report_activity_with_error(
            family,
            activity,
            native_session_id,
            explicit_transcript_path,
            pending_permission,
            interrupted,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::acp) fn report_activity_with_error(
        &self,
        family: &str,
        activity: &str,
        native_session_id: Option<&str>,
        explicit_transcript_path: Option<&str>,
        pending_permission: Option<&PendingPermission>,
        interrupted: bool,
        stop_error: Option<&str>,
    ) -> bool {
        let event_name = match activity {
            "working" => {
                self.saw_working.store(true, Ordering::Relaxed);
                "UserPromptSubmit"
            }
            "attention" => {
                self.saw_working.store(true, Ordering::Relaxed);
                "PermissionRequest"
            }
            // A failed turn settles as `StopFailure` (idle, no blue dot, wakes account recovery
            // and failure notifications) rather than `Stop`.
            _ if stop_error.is_some() => "StopFailure",
            // An interrupted/cancelled turn settles as `Interrupt` (idle), never `Stop`, so
            // gxserver never treats a user-stopped Non-CLI turn as finished.
            _ if interrupted => "Interrupt",
            // Initial startup idle before any turn has run must report `SessionStart` (not `Stop`),
            // so brand-new Non-CLI drafts are not promoted out of draft status on boot.
            _ if self.saw_working.load(Ordering::Relaxed) => "Stop",
            _ => "SessionStart",
        };
        let mut params = json!({
            "projectId": self.project_id,
            "sessionId": self.session_id,
            "agentName": family,
            "eventName": event_name,
            "status": activity,
            "timestamp": now_ms(),
        });
        if event_name == "SessionStart" {
            // This reports activity only. Native Claude requests context through its own hook.
            params[crate::agents::activity::ACCEPTS_ADDITIONAL_CONTEXT] = json!(false);
        }
        if event_name == "StopFailure" {
            if let Some(code) = stop_error.filter(|s| !s.trim().is_empty()) {
                params["stopError"] = json!(code);
            }
        }
        if event_name == "Stop" && self.no_model_turn.load(Ordering::Relaxed) {
            params[crate::agents::command_turns::NO_MODEL_TURN_PARAM] = json!(true);
        }
        if let Some(sid) = native_session_id.filter(|s| !s.is_empty()) {
            params["agentSessionId"] = json!(sid);
            if let Some(path) = explicit_transcript_path
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| {
                    transcript_path_for_session(family, sid)
                        .map(|p| p.to_string_lossy().to_string())
                })
            {
                params["agentSessionPath"] = json!(path);
            }
        }
        if let Some(perm) = pending_permission {
            let prompt = perm.to_ghostex_prompt();
            if perm.is_question || prompt.get("kind").and_then(Value::as_str) == Some("question") {
                // `/api/ingestAgentHookEvent` derives the stored question card from
                // `(toolName, toolInput)` via `derive_session_chat_prompt`; sending
                // `"AskUserQuestion"` + `{ "questions": [...] }` ensures every agent family
                // (Claude `AskUserQuestion`, Codex `request_user_input`, Antigravity) stores a
                // real `kind: "question"` card rather than falling back to `kind: "approval"`.
                params["toolName"] = json!("AskUserQuestion");
                params["toolInput"] = json!({
                    "questions": prompt.get("questions").cloned().unwrap_or_else(|| json!([])),
                });
            } else {
                params["toolName"] = json!(perm.tool_name);
                params["toolInput"] = json!({ "command": perm.summary });
            }
            if let Some(tool_use_id) = perm.tool_use_id.as_deref().filter(|s| !s.is_empty()) {
                params["toolUseId"] = json!(tool_use_id);
            }
            if let Some(reason) = perm.reason.as_deref().filter(|s| !s.trim().is_empty()) {
                params["approvalReason"] = json!(reason);
            }
            params["sessionChatPrompt"] = prompt;
        }
        self.held_id
            .report(params, super::signals::told_to_end, |params| {
                let body = json!({
                    "requestId": format!("acp-act-{}", now_ms()),
                    "params": params,
                });
                self.post_json("/api/ingestAgentHookEvent", body, Duration::from_secs(5))
            })
    }

    pub(in crate::acp) fn ack(&self, id: &str, ok: bool, result: Value, error: Option<&str>) {
        let mut params = json!({
            "action": "ack",
            "sessionRef": self.session_ref,
            "id": id,
            "ok": ok,
            "result": result,
        });
        if let Some(secret) = self.channel_secret.as_deref() {
            params["channelSecret"] = json!(secret);
        }
        if let Some(err) = error {
            params["error"] = json!(err);
        }
        let body = json!({
            "requestId": format!("acp-ack-{}", now_ms()),
            "params": params,
        });
        let _ = self.post_json("/api/agentChatChannel", body, Duration::from_secs(5));
    }

    /// Defer any remaining commands drained in the same poll batch before a slow post-abort
    /// subprocess restart so stale commands neither run against a dead process nor time out
    /// waiting on a restart. `send` / `steer` map `"ACP_AGENT_RESTARTING"` to
    /// `SESSION_CHAT_SESSION_STARTING` in `acp/channel.rs` and retry once the host resumes.
    pub(in crate::acp) fn defer_batched_commands_on_restart<I>(&self, remaining: I)
    where
        I: Iterator<Item = Value>,
    {
        for rem in remaining {
            let rem_id = rem.get("id").and_then(Value::as_str).unwrap_or_default();
            let rem_kind = rem.get("kind").and_then(Value::as_str).unwrap_or_default();
            if rem_id.is_empty() {
                continue;
            }
            if rem_kind == "abort" {
                self.ack(rem_id, true, json!({ "aborted": true }), None);
            } else {
                self.ack(rem_id, false, Value::Null, Some("ACP_AGENT_RESTARTING"));
            }
        }
    }

    /// The files and folders this session's coordinator handed it to read, as `(path, is a
    /// folder)` (coordinators/read_grants.rs). Empty when gxserver does not answer.
    pub(in crate::acp) fn read_grants(&self, family: &str) -> Vec<(PathBuf, bool)> {
        let mut params = json!({
            "action": "readGrants",
            "sessionRef": self.session_ref,
            "agent": format!("acp:{family}"),
        });
        if let Some(secret) = self.channel_secret.as_deref() {
            params["channelSecret"] = json!(secret);
        }
        let body = json!({
            "requestId": format!("acp-read-grants-{}", now_ms()),
            "params": params,
        });
        let Ok(response) = self.post_json("/api/agentChatChannel", body, Duration::from_secs(3))
        else {
            return Vec::new();
        };
        response
            .pointer("/result/grants")
            .or_else(|| response.get("grants"))
            .and_then(Value::as_array)
            .map(|grants| {
                grants
                    .iter()
                    .filter_map(|grant| {
                        let path = PathBuf::from(grant.get("path")?.as_str()?);
                        path.is_absolute().then(|| {
                            (
                                path,
                                grant.get("folder").and_then(Value::as_bool) == Some(true),
                            )
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(in crate::acp) fn close_channel(&self) {
        let mut params = json!({
            "action": "close",
            "sessionRef": self.session_ref,
            "instance": self.instance,
        });
        if let Some(secret) = self.channel_secret.as_deref() {
            params["channelSecret"] = json!(secret);
        }
        let body = json!({
            "requestId": format!("acp-close-{}", now_ms()),
            "params": params,
        });
        let _ = self.post_json("/api/agentChatChannel", body, Duration::from_secs(3));
    }

    /// Tells gxserver the agent refused to start because it is updating, and the host is waiting
    /// to start it again (acp/agent_updating.rs).
    pub(in crate::acp) fn report_agent_updating(&self, family: &str) {
        let mut params = json!({
            "action": "agentUpdating",
            "sessionRef": self.session_ref,
            "family": family,
        });
        if let Some(secret) = self.channel_secret.as_deref() {
            params["channelSecret"] = json!(secret);
        }
        let body = json!({
            "requestId": format!("acp-agent-updating-{}", now_ms()),
            "params": params,
        });
        let _ = self.post_json("/api/agentChatChannel", body, Duration::from_secs(3));
    }

    /// Tells gxserver Linux ended the agent because memory ran out (acp/out_of_memory.rs).
    #[cfg(target_os = "linux")]
    pub(in crate::acp) fn report_out_of_memory(
        &self,
        family: &str,
        was_working: bool,
        started_again: bool,
    ) {
        let mut params = json!({
            "action": "outOfMemory",
            "sessionRef": self.session_ref,
            "family": family,
            "wasWorking": was_working,
            "startedAgain": started_again,
        });
        if let Some(secret) = self.channel_secret.as_deref() {
            params["channelSecret"] = json!(secret);
        }
        let body = json!({
            "requestId": format!("acp-out-of-memory-{}", now_ms()),
            "params": params,
        });
        let _ = self.post_json("/api/agentChatChannel", body, Duration::from_secs(3));
    }

    pub(in crate::acp) fn report_startup_error(&self, family: &str, message: &str, is_auth: bool) {
        let trimmed = message.trim();
        if trimmed.is_empty() {
            return;
        }
        let mut params = json!({
            "action": "startupError",
            "sessionRef": self.session_ref,
            "family": family,
            "message": trimmed,
            "isAuth": is_auth,
        });
        if let Some(secret) = self.channel_secret.as_deref() {
            params["channelSecret"] = json!(secret);
        }
        let body = json!({
            "requestId": format!("acp-startup-err-{}", now_ms()),
            "params": params,
        });
        let _ = self.post_json("/api/agentChatChannel", body, Duration::from_secs(3));
    }
}

/// ACP's JSON-RPC error code for "the agent needs the user to sign in first" (`auth_required`).
pub(super) const ACP_AUTH_REQUIRED_CODE: i64 = -32000;

pub(in crate::acp) fn extract_jsonrpc_error_message(error: &Value, fallback: &str) -> String {
    error
        .pointer("/data/message")
        .and_then(Value::as_str)
        // OMP puts its own words under `data.details` and only "Internal error" in `message`.
        .or_else(|| error.pointer("/data/details").and_then(Value::as_str))
        .or_else(|| error.get("data").and_then(Value::as_str))
        .or_else(|| error.get("message").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

pub(in crate::acp) fn report_driver_startup_error(
    endpoint: Option<&GxserverEndpoint>,
    family: &str,
    message: &str,
    is_auth: bool,
) {
    if let Some(ep) = endpoint {
        ep.report_startup_error(family, message, is_auth);
    }
}
