//! Reads what Codex prints and turns it into the chat's live state.

use super::*;

/// Extract every mutated path (including `kind.move_path` / `kind.movePath`) from a Codex
/// `fileChange` `changes` payload. Never falls back to `grantRoot`, so `grantRoot` can never mask
/// the actual changed file paths during `Auto-edits` evaluation.
/// What a file-change approval's card shows: every file the edit changes, one a line.
///
/// CDXC:NativeApprovals 2026-11-30 DECISION:
/// User (Q294, "List every file"): "Codex edit cards list every file the edit changes." The card named only the first file of a patch, so a person, and Autopilot, which judges an edit by the paths its card names (server/src/server/autopilot_write_reach.rs), saw `src/a.rs` on a patch that also changed a file outside the project.
fn codex_file_change_summary(locations: &[Value], reason: Option<&str>) -> String {
    let paths: Vec<&str> = locations
        .iter()
        .filter_map(|location| location.get("path").and_then(Value::as_str))
        .collect();
    if paths.is_empty() {
        // No file is named: the reason is the agent's own words, shown as words, so nothing
        // reads them as the file the edit changes (server/autopilot_write_reach.rs).
        match reason.map(str::trim).filter(|reason| !reason.is_empty()) {
            Some(reason) => format!("File changes: {reason}"),
            None => "file changes".to_string(),
        }
    } else {
        paths.join("\n")
    }
}

fn extract_codex_change_locations(changes: &Value) -> Vec<Value> {
    let mut locations = Vec::new();
    let push_path = |locs: &mut Vec<Value>, raw: &str| {
        let trimmed = raw.trim();
        if !trimmed.is_empty()
            && !locs
                .iter()
                .any(|l| l.get("path").and_then(Value::as_str) == Some(trimmed))
        {
            locs.push(json!({ "path": trimmed }));
        }
    };
    if let Some(arr) = changes.as_array() {
        for c in arr {
            if let Some(path) = c
                .get("path")
                .or_else(|| c.get("filePath"))
                .and_then(Value::as_str)
            {
                push_path(&mut locations, path);
            }
            if let Some(kind_obj) = c.get("kind").and_then(Value::as_object) {
                for move_key in ["move_path", "movePath"] {
                    if let Some(mp) = kind_obj.get(move_key).and_then(Value::as_str) {
                        push_path(&mut locations, mp);
                    }
                }
            }
            for move_key in ["move_path", "movePath"] {
                if let Some(mp) = c.get(move_key).and_then(Value::as_str) {
                    push_path(&mut locations, mp);
                }
            }
        }
    } else if let Some(obj) = changes.as_object() {
        for (key, val) in obj {
            push_path(&mut locations, key);
            if let Some(kind_obj) = val.get("kind").and_then(Value::as_object) {
                for move_key in ["move_path", "movePath"] {
                    if let Some(mp) = kind_obj.get(move_key).and_then(Value::as_str) {
                        push_path(&mut locations, mp);
                    }
                }
            }
            for move_key in ["move_path", "movePath"] {
                if let Some(mp) = val.get(move_key).and_then(Value::as_str) {
                    push_path(&mut locations, mp);
                }
            }
        }
    }
    locations
}

fn is_about_a_conversation(message: &Value) -> bool {
    ["threadId", "conversationId", "thread"]
        .iter()
        .any(|name| message["params"].get(name).is_some())
}

pub(super) fn spawn_codex_stdout_reader(
    stdout: impl std::io::Read + Send + 'static,
    t_out: Arc<CodexTransport>,
    st_out: Arc<Mutex<CodexState>>,
    act_out: CodexActivityReporter,
    gen_out: Arc<AtomicU64>,
    my_gen: u64,
) {
    thread::spawn(move || {
        let _exit_guard = CodexExitGuard {
            state: st_out.clone(),
            process_gen: gen_out.clone(),
            my_gen,
        };
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if gen_out.load(Ordering::Acquire) != my_gen {
                break;
            }
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    return;
                }
                let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                    return;
                };
                t_out.spool_reply(&msg);
                super::screen_input::watch(&msg);
                if gen_out.load(Ordering::Acquire) != my_gen {
                    return;
                }
                let has_method = msg.get("method").and_then(Value::as_str).is_some();
                let has_id = msg.get("id").is_some();
                // CDXC:AgentProviders 2026-12-28 WHY: what a shared Codex says about the account reaches every chat in it, so while one worked none of the others ever counted as idle (they were not released, session_native_release.rs) or as stuck. Only an answer to this chat, or word of a conversation, is a sign of this chat.
                {
                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                    if s.shared_agent.is_none() || !has_method || is_about_a_conversation(&msg) {
                        s.last_event_at_ms = now_ms();
                    }
                }

                // RPC response to our call.
                if !has_method && has_id {
                    if let Some(id) = msg.get("id").and_then(Value::as_u64) {
                        if let Some(tx) = t_out
                            .pending
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .remove(&id)
                        {
                            let _ = tx.send(msg);
                        }
                    }
                    return;
                }

                // Server-initiated request requiring a response (approvals / questions).
                if has_method && has_id {
                    let method = msg
                        .get("method")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let rpc_id = msg.get("id").cloned().unwrap_or(Value::Null);
                    let params = msg.get("params").cloned().unwrap_or(Value::Null);
                    let allow_opts = vec![
                        AcpPermissionOption {
                            option_id: "accept".to_string(),
                            name: "Allow".to_string(),
                            kind: "allow_once".to_string(),
                        },
                        AcpPermissionOption {
                            option_id: "decline".to_string(),
                            name: "Deny".to_string(),
                            kind: "reject_once".to_string(),
                        },
                    ];

                    match method {
                        "item/commandExecution/requestApproval" => {
                            // A managed-network ask enforces the user's (or their admin's)
                            // network allowlist: it asks even at Full access, never auto-accepted.
                            let network_host = params
                                .pointer("/networkApprovalContext/host")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|h| !h.is_empty());
                            let network_ask = params
                                .get("networkApprovalContext")
                                .is_some_and(|v| !v.is_null())
                                || params
                                    .get("proposedNetworkPolicyAmendments")
                                    .and_then(Value::as_array)
                                    .is_some_and(|a| !a.is_empty());
                            let command = match params.get("command").and_then(Value::as_str) {
                                Some(c) if !c.trim().is_empty() => c.to_string(),
                                _ if network_ask => match network_host {
                                    Some(host) => {
                                        let protocol = params
                                            .pointer("/networkApprovalContext/protocol")
                                            .and_then(Value::as_str)
                                            .unwrap_or("network");
                                        format!("Network access to {host} ({protocol})")
                                    }
                                    None => "Network access".to_string(),
                                },
                                _ if params.get("kind").and_then(Value::as_str)
                                    == Some("writeStdin") =>
                                {
                                    "Input to a running command".to_string()
                                }
                                _ => "shell command".to_string(),
                            };
                            let tool_use_id = params
                                .get("itemId")
                                .and_then(Value::as_str)
                                .map(str::to_string);
                            let (level, roots, cwd) = {
                                let s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                (s.approval_level, s.writable_roots.clone(), s.cwd.clone())
                            };
                            let synthetic = json!({
                                "toolCall": {
                                    "name": "Bash",
                                    "kind": "execute",
                                    "rawInput": { "command": command },
                                }
                            });
                            let decision = if network_ask {
                                PermissionDecision::AskUser {
                                    reason: Some(super::CODEX_NETWORK_ASK_REASON.to_string()),
                                }
                            } else {
                                evaluate_permission(level, &synthetic, &allow_opts, &roots, &cwd)
                            };
                            let reason = match decision {
                                PermissionDecision::AutoApprove { .. } => {
                                    println!(
                                        "\r\n[Codex Native] Auto-approved ({}): Bash ({})",
                                        level.label(),
                                        command
                                    );
                                    let _ = std::io::stdout().flush();
                                    let _ = t_out.respond(rpc_id, json!({ "decision": "accept" }));
                                    return;
                                }
                                PermissionDecision::AskUser { reason } => reason,
                            };
                            let pending = PendingCodexRequest {
                                rpc_id,
                                kind: CodexRequestKind::CommandApproval,
                                tool_name: "Bash".to_string(),
                                summary: command,
                                tool_use_id,
                                reason,
                                thread_id: params
                                    .get("threadId")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                            };
                            let was_empty = {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                let empty = s.pending_requests.is_empty();
                                s.pending_requests.push_back(pending);
                                empty
                            };
                            if was_empty {
                                act_out.sync();
                            }
                        }
                        "item/fileChange/requestApproval" => {
                            let tool_use_id = params
                                .get("itemId")
                                .and_then(Value::as_str)
                                .map(str::to_string);
                            // Always consult the full cached `item/started` `changes` payload
                            // first (never letting `grantRoot` hide actual changed paths or
                            // `kind.move_path`), falling back to `params.changes` / `params.files`
                            // only when no cached item exists. If neither is present, fail
                            // closed (`locations: []`, `rawInput: {}`) so `evaluate_permission`
                            // asks the user.
                            let (cached_changes, level, roots, cwd) = {
                                let s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                let cached = tool_use_id
                                    .as_deref()
                                    .and_then(|id| s.file_change_items.get(id))
                                    .cloned();
                                (
                                    cached,
                                    s.approval_level,
                                    s.writable_roots.clone(),
                                    s.cwd.clone(),
                                )
                            };
                            let changes_val = cached_changes
                                .or_else(|| params.get("changes").cloned())
                                .or_else(|| params.get("files").cloned());
                            let locations = changes_val
                                .as_ref()
                                .map(extract_codex_change_locations)
                                .unwrap_or_default();
                            let raw_input = match changes_val {
                                Some(c) if !c.is_null() => json!({ "changes": c }),
                                _ => json!({}),
                            };
                            let summary = codex_file_change_summary(
                                &locations,
                                params.get("reason").and_then(Value::as_str),
                            );
                            let synthetic = json!({
                                "toolCall": {
                                    "name": "Edit",
                                    "kind": "edit",
                                    "rawInput": raw_input,
                                    "locations": locations,
                                }
                            });
                            let reason = match evaluate_permission(
                                level,
                                &synthetic,
                                &allow_opts,
                                &roots,
                                &cwd,
                            ) {
                                PermissionDecision::AutoApprove { .. } => {
                                    println!(
                                        "\r\n[Codex Native] Auto-approved ({}): Edit ({})",
                                        level.label(),
                                        summary.replace('\n', ", ")
                                    );
                                    let _ = std::io::stdout().flush();
                                    let _ = t_out.respond(rpc_id, json!({ "decision": "accept" }));
                                    return;
                                }
                                PermissionDecision::AskUser { reason } => reason,
                            };
                            let pending = PendingCodexRequest {
                                rpc_id,
                                kind: CodexRequestKind::FileChangeApproval,
                                tool_name: "Edit".to_string(),
                                summary,
                                tool_use_id,
                                reason,
                                thread_id: params
                                    .get("threadId")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                            };
                            let was_empty = {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                let empty = s.pending_requests.is_empty();
                                s.pending_requests.push_back(pending);
                                empty
                            };
                            if was_empty {
                                act_out.sync();
                            }
                        }
                        "item/permissions/requestApproval" => {
                            let level = st_out
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .approval_level;
                            let permissions =
                                params.get("permissions").cloned().unwrap_or(json!({}));
                            if level == AcpApprovalLevel::FullAccess {
                                // Always scope `"turn"` (never `"session"`).
                                let _ = t_out.respond(
                                    rpc_id,
                                    json!({ "permissions": permissions, "scope": "turn" }),
                                );
                                return;
                            }
                            let summary = params
                                .get("reason")
                                .and_then(Value::as_str)
                                .unwrap_or("Additional permissions requested")
                                .to_string();
                            let tool_use_id = params
                                .get("itemId")
                                .and_then(Value::as_str)
                                .map(str::to_string);
                            let pending = PendingCodexRequest {
                                rpc_id,
                                kind: CodexRequestKind::PermissionsApproval { permissions },
                                tool_name: "Permissions".to_string(),
                                summary,
                                tool_use_id,
                                reason: None,
                                thread_id: params
                                    .get("threadId")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                            };
                            let was_empty = {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                let empty = s.pending_requests.is_empty();
                                s.pending_requests.push_back(pending);
                                empty
                            };
                            if was_empty {
                                act_out.sync();
                            }
                        }
                        "item/tool/requestUserInput" => {
                            let questions = params
                                .get("questions")
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            let tool_use_id = params
                                .get("itemId")
                                .and_then(Value::as_str)
                                .map(str::to_string);
                            let summary = questions
                                .first()
                                .and_then(|q| q.get("question"))
                                .and_then(Value::as_str)
                                .unwrap_or("Question")
                                .to_string();
                            let pending = PendingCodexRequest {
                                rpc_id,
                                kind: CodexRequestKind::UserInput { questions },
                                tool_name: "requestUserInput".to_string(),
                                summary,
                                tool_use_id,
                                reason: None,
                                thread_id: params
                                    .get("threadId")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                            };
                            let was_empty = {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                let empty = s.pending_requests.is_empty();
                                s.pending_requests.push_back(pending);
                                empty
                            };
                            if was_empty {
                                act_out.sync();
                            }
                        }
                        "mcpServer/elicitation/request" => {
                            let skip = {
                                let state = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                skip_codex_mcp_approval(&state, &params)
                            };
                            if skip {
                                // One call only. Persisting would also silence later Ask chats.
                                let _ = t_out.respond(rpc_id, json!({ "action": "accept" }));
                                return;
                            }
                            let (fields, questions) = build_mcp_elicitation_questions(&params);
                            let server_name = params
                                .get("serverName")
                                .and_then(Value::as_str)
                                .unwrap_or("MCP server");
                            let message = params
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("Input requested");
                            let url = params
                                .get("url")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty());
                            let summary = match url {
                                Some(u) => format!("{server_name}: {message} ({u})"),
                                None => format!("{server_name}: {message}"),
                            };
                            let tool_use_id = params
                                .get("elicitationId")
                                .or_else(|| params.get("itemId"))
                                .and_then(Value::as_str)
                                .map(str::to_string);
                            let pending = PendingCodexRequest {
                                rpc_id,
                                kind: CodexRequestKind::McpElicitation { fields, questions },
                                tool_name: format!("MCP ({server_name})"),
                                summary,
                                tool_use_id,
                                reason: None,
                                thread_id: params
                                    .get("threadId")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                            };
                            let was_empty = {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                let empty = s.pending_requests.is_empty();
                                s.pending_requests.push_back(pending);
                                empty
                            };
                            if was_empty {
                                act_out.sync();
                            }
                        }
                        other => {
                            t_out.respond_error(
                                rpc_id,
                                -32601,
                                &format!("Unsupported Codex client method: {other}"),
                            );
                        }
                    }
                    return;
                }

                // Notifications from Codex app-server.
                let method = msg
                    .get("method")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let params = msg.get("params").unwrap_or(&Value::Null);
                if method == super::codex_share::GOODBYE {
                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                    s.goodbye = params["why"].as_str().map(str::to_string);
                    return;
                }
                // Codex settled one of its requests itself (the turn moved on, the item was
                // cancelled, another client answered): drop its card, for any thread, so a stale
                // Allow cannot answer a request Codex no longer waits for.
                if method == "serverRequest/resolved" {
                    if let Some(request_id) = params.get("requestId") {
                        let removed = {
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            let before = s.pending_requests.len();
                            s.pending_requests.retain(|p| &p.rpc_id != request_id);
                            s.pending_requests.len() != before
                        };
                        if removed {
                            act_out.sync();
                        }
                    }
                    return;
                }
                /*
                CDXC:AgentProviders 2026-11-28 WHY:
                GitHub #791: one `codex app-server` runs the lead thread and every sub-agent thread
                it spawns, and sends each thread's turn, item, delta, token-usage and name
                notifications on the same stream, told apart only by `threadId`. Read as the lead's,
                three sub-agents' replies streamed into the parent's live message, spliced mid-word
                on a long job; a child's `turn/started` also took over the lead's active turn id.
                The lead keeps only its own thread's notifications. A sub-agent's text reaches the
                chat through its own rollout (the Subagents card and viewer). Requests that need an
                answer (a child's approval) were handled above and still surface.
                */
                if let Some(event_thread) = params.get("threadId").and_then(Value::as_str) {
                    let own_thread = st_out
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .thread_id
                        .clone();
                    if own_thread.is_some_and(|own| own != event_thread) {
                        return;
                    }
                }
                if method == "mcpServer/startupStatus/updated" {
                    if let Err(error) = crate::connectors::codex_mcp::record(params) {
                        eprintln!("Could not update Codex MCP status: {error}");
                    }
                    return;
                }
                if notices::CodexNotices::handles(method) {
                    let changed = st_out
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .notices
                        .on_notification(method, params, &now_iso_rfc3339());
                    if changed {
                        act_out.sync();
                    }
                    return;
                }
                match method {
                    "turn/started" => {
                        let tid = params
                            .pointer("/turn/id")
                            .or_else(|| params.get("turnId"))
                            .and_then(Value::as_str);
                        let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                        if let Some(tid_str) = tid {
                            if s.ignored_turn_ids.iter().any(|id| id == tid_str) {
                                return;
                            }
                            if s.completed_turn_ids.iter().any(|id| id == tid_str) {
                                return;
                            }
                            if s.recovery.as_ref().is_some_and(|r| r.waiting()) {
                                s.recovery = None;
                            }
                            s.active_turn_id = Some(tid_str.to_string());
                        }
                        s.awaiting_turn_start = false;
                        s.working = true;
                        drop(s);
                        act_out.sync();
                    }
                    "turn/completed" => {
                        let completed_tid = params
                            .pointer("/turn/id")
                            .or_else(|| params.get("turnId"))
                            .and_then(Value::as_str);
                        let turn_status = params
                            .pointer("/turn/status")
                            .or_else(|| params.get("status"))
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        let turn_interrupted = matches!(
                            turn_status.as_str(),
                            "interrupted" | "cancelled" | "canceled" | "aborted"
                        );
                        let turn_error = params
                            .pointer("/turn/error")
                            .or_else(|| params.get("error"))
                            .filter(|v| !v.is_null())
                            .and_then(|err| {
                                let msg = codex_error_text(err)?;
                                let code = codex_error_info_code(err.get("codexErrorInfo"));
                                Some((code, msg))
                            });
                        let turn_failed = turn_status == "failed" || turn_error.is_some();
                        let (retrying, orphaned) = {
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            if let Some(id) = completed_tid {
                                if s.completed_turn_ids.iter().any(|done| done == id) {
                                    return;
                                }
                                push_capped_turn_id(&mut s.completed_turn_ids, id.to_string());
                                if remove_turn_id(&mut s.ignored_turn_ids, id)
                                    || s.active_turn_id
                                        .as_deref()
                                        .is_some_and(|active| active != id)
                                {
                                    return;
                                }
                            }
                            if (s.awaiting_turn_start && s.active_turn_id.is_none())
                                || s.recovery.as_ref().is_some_and(|r| r.waiting())
                            {
                                return;
                            }
                            let interrupted = turn_interrupted || s.last_turn_interrupted;
                            // Some releases only send the native error code on the preceding error event.
                            let previous = s.last_error.take();
                            let failure = match (turn_error, previous) {
                                (Some((None, message)), Some((code, _))) if turn_failed => {
                                    Some((code, message))
                                }
                                (Some(error), _) => Some(error),
                                (None, previous) => previous,
                            };
                            let retrying = !interrupted
                                && turn_status == "failed"
                                && s.working
                                && !s.compacting
                                && !s.pending_profile_reload
                                && completed_tid.is_some()
                                && completed_tid == s.active_turn_id.as_deref()
                                && failure.as_ref().is_some_and(|(code, msg)| {
                                    s.recovery.as_mut().is_some_and(|r| {
                                        r.schedule(code.as_deref().unwrap_or_default(), msg)
                                    })
                                });
                            s.working = retrying;
                            if !retrying {
                                s.recovery = None;
                            }
                            s.compacting = false;
                            s.compacting_started_at = None;
                            if interrupted || retrying {
                                s.last_turn_interrupted = interrupted;
                                s.last_error = None;
                                s.last_turn_stop_error = None;
                            } else if let Some((code, msg)) = failure {
                                s.last_turn_stop_error =
                                    Some(code.clone().unwrap_or_else(|| "error".to_string()));
                                s.last_error = Some((code, msg));
                            } else if turn_failed && s.last_turn_stop_error.is_none() {
                                s.last_turn_stop_error = Some("error".to_string());
                            }
                            s.awaiting_turn_start = false;
                            s.active_turn_id = None;
                            s.file_change_items.clear();
                            s.clear_live_turn_output();
                            (retrying, take_own_thread_requests(&mut s))
                        };
                        for req in orphaned {
                            match req.kind {
                                CodexRequestKind::CommandApproval
                                | CodexRequestKind::FileChangeApproval => {
                                    let _ =
                                        t_out.respond(req.rpc_id, json!({ "decision": "cancel" }));
                                }
                                CodexRequestKind::PermissionsApproval { .. } => {
                                    let _ = t_out.respond(req.rpc_id, json!({ "permissions": {} }));
                                }
                                CodexRequestKind::UserInput { .. } => {
                                    let _ = t_out.respond(req.rpc_id, json!({ "answers": {} }));
                                }
                                CodexRequestKind::McpElicitation { .. } => {
                                    let _ =
                                        t_out.respond(req.rpc_id, json!({ "action": "cancel" }));
                                }
                            }
                        }
                        if retrying {
                            println!("[Codex Native] Retrying on the same thread...");
                        } else {
                            println!("[Codex Native] Turn finished.");
                        }
                        let _ = std::io::stdout().flush();
                        act_out.sync();
                    }
                    "item/agentMessage/delta" => {
                        if let Some(delta) = params.get("delta").and_then(Value::as_str) {
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            s.retry_started_at = None;
                            s.retry_message = None;
                            if s.live_stream_started_at.is_none() {
                                s.live_stream_started_at = Some(now_iso_rfc3339());
                            }
                            append_bounded(&mut s.live_stream_text, delta, LIVE_STREAM_MAX_CHARS);
                            s.live_tool_label = None;
                            s.live_tool_detail = None;
                            s.live_tool_started_at = None;
                        }
                    }
                    "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                        if let Some(delta) = params.get("delta").and_then(Value::as_str) {
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            if s.live_thought_started_at.is_none() {
                                s.live_thought_started_at = Some(now_iso_rfc3339());
                            }
                            append_bounded(&mut s.live_thought_text, delta, LIVE_STREAM_MAX_CHARS);
                        }
                    }
                    "item/started" => {
                        {
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            s.retry_started_at = None;
                            s.retry_message = None;
                        }
                        if let Some(item) = params.get("item") {
                            let itype =
                                item.get("type").and_then(Value::as_str).unwrap_or_default();
                            // Each agent message and reasoning item is a row of its own in the
                            // rollout; the live message and thought start over with it.
                            if itype == "agentMessage" {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                s.live_stream_text.clear();
                                s.live_stream_started_at = None;
                            } else if itype == "reasoning" {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                s.live_thought_text.clear();
                                s.live_thought_started_at = None;
                            }
                            if matches!(itype, "commandExecution" | "fileChange" | "mcpToolCall") {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                end_live_segment!(s);
                                if itype == "fileChange" {
                                    if let Some(item_id) = item.get("id").and_then(Value::as_str) {
                                        if let Some(changes) = item.get("changes") {
                                            s.file_change_items
                                                .insert(item_id.to_string(), changes.clone());
                                        }
                                    }
                                }
                                let tool = item.get("tool").and_then(Value::as_str);
                                s.live_tool_label = Some(tool.unwrap_or(itype).to_string());
                                s.live_tool_detail = item
                                    .get("command")
                                    .and_then(Value::as_str)
                                    .or(tool)
                                    .map(str::to_string);
                                s.live_tool_started_at = Some(now_iso_rfc3339());
                            }
                        }
                    }
                    "item/completed" => {
                        let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                        if params.pointer("/item/type").and_then(Value::as_str)
                            == Some("userMessage")
                            && s.active_turn_id.is_some()
                            && params.get("turnId").and_then(Value::as_str)
                                == s.active_turn_id.as_deref()
                        {
                            if let Some(r) = s.recovery.as_mut() {
                                r.record_input();
                            }
                        }
                        if let Some(item_id) = params
                            .pointer("/item/id")
                            .or_else(|| params.get("itemId"))
                            .and_then(Value::as_str)
                        {
                            s.file_change_items.remove(item_id);
                        }
                        s.live_tool_label = None;
                        s.live_tool_detail = None;
                        s.live_tool_started_at = None;
                    }
                    "account/rateLimits/updated" => {
                        super::live_rate_limits::codex_notification(params);
                    }
                    "thread/tokenUsage/updated" => {
                        if let Some(tu) = params.get("tokenUsage") {
                            let used = tu
                                .pointer("/last/totalTokens")
                                .or_else(|| tu.pointer("/total/totalTokens"))
                                .and_then(Value::as_u64);
                            let window = tu.get("modelContextWindow").and_then(Value::as_u64);
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            if let Some(u) = used.filter(|v| *v > 0) {
                                s.usage_used_tokens = Some(u);
                            }
                            if let Some(w) = window.filter(|v| *v > 0) {
                                s.usage_window_size = Some(w);
                            }
                        }
                    }
                    "error" => {
                        if let Some(id) = params.get("turnId").and_then(Value::as_str) {
                            let s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            if s.completed_turn_ids.iter().any(|done| done == id)
                                || s.active_turn_id
                                    .as_deref()
                                    .is_some_and(|active| active != id)
                            {
                                return;
                            }
                        }
                        let will_retry = params
                            .get("willRetry")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if will_retry {
                            // Codex retries a dropped stream or an overloaded API by itself, with
                            // no limit. Each notice refreshes `lastEventAtMs`, so no stall check
                            // ever fires; the poll loop ends the turn after `CODEX_RETRY_BUDGET`.
                            let err_obj = params.get("error").unwrap_or(params);
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            if s.working {
                                s.retry_started_at.get_or_insert_with(Instant::now);
                                s.retry_message = codex_error_text(err_obj);
                            }
                        } else {
                            let err_obj = params.get("error").unwrap_or(params);
                            let msg = codex_error_text(err_obj);
                            let code = codex_error_info_code(err_obj.get("codexErrorInfo"));
                            if let Some(msg) = msg {
                                eprintln!("[Codex Native] API error: {msg}");
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                s.last_turn_stop_error =
                                    Some(code.clone().unwrap_or_else(|| "error".to_string()));
                                s.last_error = Some((code, msg));
                            }
                        }
                    }
                    "thread/compacted" => {
                        let should_sync = {
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            s.compacting = false;
                            s.compacting_started_at = None;
                            if s.working && s.active_turn_id.is_none() && s.recovery.is_none() {
                                s.working = false;
                                true
                            } else {
                                false
                            }
                        };
                        if should_sync {
                            act_out.sync();
                        }
                    }
                    "thread/name/updated" => {
                        if let Some(name) = params
                            .get("threadName")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|v| !v.is_empty())
                        {
                            st_out
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .session_title = Some(name.to_string());
                        }
                    }
                    _ => {}
                }
            }));
            if res.is_err() {
                eprintln!("[Codex Native] Warning: recovered from panic in stdout reader.");
            }
        }
        // stdout closed (Codex exited) or this process generation was replaced: no reply can
        // come any more. Dropping the waiters' senders makes every pending `call` return at
        // once instead of waiting out its full timeout.
        if gen_out.load(Ordering::Acquire) == my_gen {
            t_out.set_ended();
        }
        t_out
            .pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
    });
}
