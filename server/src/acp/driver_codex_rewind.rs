//! Rewind for a Native Codex chat: `thread/revert` on the app-server's own thread.

use super::*;

/// How many turns one `thread/turns/list` page asks for while looking for the target.
const TURN_PAGE_SIZE: u32 = 50;
/// Full pages carry every item of a turn (tool output included), so they are asked for in fewer turns.
const FULL_TURN_PAGE_SIZE: u32 = 10;
/// Ceiling on pages walked, so a malformed cursor can never spin the host.
const TURN_PAGE_LIMIT: usize = 400;

/// CDXC:SessionChat 2026-11-24 WHY:
/// Codex 0.172's app-server no longer has `thread/rollback`; it reverts a paginated thread with `thread/revert { threadId, beforeTurnId }`, which writes a replacement rollout under the same thread id (its `session_meta.history_base` points into the old file) and leaves files alone. The chat names a user message (a Codex item id), so the turn is found through `thread/turns/list`, and a message that is not the first of its turn (a steer) is refused like the Terminal rewind refuses it, because Codex can only drop whole turns.
pub(super) fn rewind_codex_thread(
    transport: &CodexTransport,
    state: &Mutex<CodexState>,
    message_id: &str,
) -> Result<Value, String> {
    let thread_id = {
        let s = state.lock().unwrap_or_else(|p| p.into_inner());
        if s.working || !s.pending_requests.is_empty() {
            return Err("ACP_AGENT_BUSY".to_string());
        }
        s.thread_id
            .clone()
            .ok_or_else(|| "Codex thread not initialized.".to_string())?
    };
    // The summary view lists only the first user message of each turn, which is the only kind
    // that can be reverted to; only a miss pays for the full view, to tell a steer apart.
    let before_turn_id = match find_turn_starting_with(transport, &thread_id, message_id, "summary")
    {
        Err(missing) if missing == "REWIND_NOT_FOUND" => {
            find_turn_starting_with(transport, &thread_id, message_id, "full")?
        }
        found => found?,
    };
    let reverted = transport
        .call(
            "thread/revert",
            json!({ "threadId": thread_id, "beforeTurnId": before_turn_id }),
            CODEX_RPC_TIMEOUT,
        )
        .map_err(|err| {
            if err.contains("unknown variant") {
                format!("REWIND_UNSUPPORTED: {err}")
            } else {
                format!("REWIND_FAILED: {err}")
            }
        })?;
    let path = reverted
        .pointer("/thread/path")
        .and_then(Value::as_str)
        .map(str::to_string);
    let child_pid = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        if path.is_some() {
            s.thread_path = path.clone();
        }
        // The context meter described the dropped turns; the next turn reports it again.
        s.usage_used_tokens = None;
        // CDXC:SessionChat 2026-12-28 WHY:
        // Rewinding drops the failed turn (for example an audio tool result Codex rejected), so
        // its error is no longer current. Leaving `last_error` set kept the error card stuck on
        // screen until another message was sent; `/clear` (driver_codex_clear.rs) already clears
        // these three fields.
        s.last_turn_interrupted = false;
        s.last_turn_stop_error = None;
        s.last_error = None;
        s.child_pid
    };
    Ok(json!({
        "threadId": thread_id,
        "transcriptPath": path,
        "beforeTurnId": before_turn_id,
        "childPid": child_pid,
    }))
}

/// The id of the turn whose first user message is `message_id`, newest turns first.
fn find_turn_starting_with(
    transport: &CodexTransport,
    thread_id: &str,
    message_id: &str,
    items_view: &str,
) -> Result<String, String> {
    let mut cursor: Option<String> = None;
    for _ in 0..TURN_PAGE_LIMIT {
        let page = transport.call(
            "thread/turns/list",
            json!({
                "threadId": thread_id,
                "cursor": cursor,
                "limit": if items_view == "full" { FULL_TURN_PAGE_SIZE } else { TURN_PAGE_SIZE },
                "sortDirection": "desc",
                "itemsView": items_view,
            }),
            CODEX_RPC_TIMEOUT,
        )?;
        for turn in page
            .get("data")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let users: Vec<&str> = turn
                .get("items")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|item| item.get("type").and_then(Value::as_str) == Some("userMessage"))
                .filter_map(|item| item.get("id").and_then(Value::as_str))
                .collect();
            let Some(position) = users.iter().position(|id| *id == message_id) else {
                continue;
            };
            let turn_id = turn.get("id").and_then(Value::as_str).unwrap_or_default();
            let root = turn
                .get("rootTurnId")
                .and_then(Value::as_str)
                .unwrap_or(turn_id);
            if position != 0 || root != turn_id || turn_id.is_empty() {
                return Err("REWIND_STEER".to_string());
            }
            return Ok(turn_id.to_string());
        }
        match page.get("nextCursor").and_then(Value::as_str) {
            Some(next) if Some(next) != cursor.as_deref() => cursor = Some(next.to_string()),
            _ => break,
        }
    }
    Err("REWIND_NOT_FOUND".to_string())
}

#[cfg(all(test, unix))]
mod standin_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// End-to-end proof against a stand-in `codex app-server --stdio` script (no real Codex CLI,
    /// no sign-in, no network):
    /// 1. First turn fails with OpenAI's `subscription_sharing_unsupported_capability` JSON.
    /// 2. Ghostex surfaces `inputRejected` with the supported input types and full verbatim
    ///    details, blocks queued follow-ups, keeps manual input open, and never auto-retries.
    /// 3. Rewinding the poisoned turn clears `lastError` immediately and removes the error card.
    /// 4. A follow-up turn on the reverted thread completes cleanly.
    #[test]
    fn standin_codex_audio_rejection_classifies_and_recovers_after_rewind() {
        let dir = std::env::temp_dir().join(format!(
            "ghostex-codex-standin-{}-{}",
            std::process::id(),
            now_ms()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let script_path = dir.join("fake-codex.sh");
        let rollout_v1 = dir.join("rollout-v1.jsonl");
        let rollout_v2 = dir.join("rollout-v2.jsonl");
        let script = format!(
            r#"#!/bin/sh
turn_n=0
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"serverInfo":{{"name":"codex-standin","version":"0.178.0"}}}}}}\n' "$id"
      ;;
    *'"method":"account/read"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"account":{{"type":"chatgpt"}},"requiresOpenaiAuth":false}}}}\n' "$id"
      ;;
    *'"method":"model/list"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"data":[{{"id":"gpt-6.3-astra","displayName":"GPT-6.3 Astra"}}]}}}}\n' "$id"
      ;;
    *'"method":"thread/start"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"thread":{{"id":"thr-standin-1","path":"{r1}"}}}}}}\n' "$id"
      ;;
    *'"method":"turn/start"'*)
      turn_n=$((turn_n + 1))
      if [ "$turn_n" -eq 1 ]; then
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"turn":{{"id":"turn-1"}}}}}}\n' "$id"
        printf '{{"jsonrpc":"2.0","method":"turn/started","params":{{"threadId":"thr-standin-1","turn":{{"id":"turn-1"}}}}}}\n'
        printf '{{"jsonrpc":"2.0","method":"error","params":{{"threadId":"thr-standin-1","turnId":"turn-1","willRetry":false,"error":{{"codexErrorInfo":"badRequest","message":"{{\\"error\\":{{\\"message\\":\\"User subscription sharing supports text, image, and file input. Remove unsupported content or use an API key instead.\\",\\"type\\":\\"invalid_request_error\\",\\"param\\":\\"input\\",\\"code\\":\\"subscription_sharing_unsupported_capability\\"}}}}"}}}}}}\n'
        printf '{{"jsonrpc":"2.0","method":"turn/completed","params":{{"threadId":"thr-standin-1","turn":{{"id":"turn-1","status":"failed","error":{{"codexErrorInfo":"badRequest","message":"{{\\"error\\":{{\\"message\\":\\"User subscription sharing supports text, image, and file input. Remove unsupported content or use an API key instead.\\",\\"type\\":\\"invalid_request_error\\",\\"param\\":\\"input\\",\\"code\\":\\"subscription_sharing_unsupported_capability\\"}}}}"}}}}}}}}\n'
      else
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"turn":{{"id":"turn-2"}}}}}}\n' "$id"
        printf '{{"jsonrpc":"2.0","method":"turn/started","params":{{"threadId":"thr-standin-1","turn":{{"id":"turn-2"}}}}}}\n'
        printf '{{"jsonrpc":"2.0","method":"item/agentMessage/delta","params":{{"threadId":"thr-standin-1","delta":"Recovered cleanly."}}}}\n'
        printf '{{"jsonrpc":"2.0","method":"turn/completed","params":{{"threadId":"thr-standin-1","turn":{{"id":"turn-2","status":"completed"}}}}}}\n'
      fi
      ;;
    *'"method":"thread/turns/list"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"data":[{{"id":"turn-1","rootTurnId":"turn-1","items":[{{"id":"msg-audio-1","type":"userMessage"}}]}}],"nextCursor":null}}}}\n' "$id"
      ;;
    *'"method":"thread/revert"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"thread":{{"id":"thr-standin-1","path":"{r2}"}}}}}}\n' "$id"
      ;;
    *)
      if [ -n "$id" ]; then
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      fi
      ;;
  esac
done
"#,
            r1 = rollout_v1.display(),
            r2 = rollout_v2.display(),
        );
        std::fs::write(&script_path, script).expect("write stand-in script");
        std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755))
            .expect("chmod stand-in script");

        let spool_id = format!("test-codex-standin-{}", std::process::id());
        let cfg = CodexSpawnConfig {
            prog: script_path.to_string_lossy().to_string(),
            argv: vec!["app-server".to_string(), "--stdio".to_string()],
            acp_envs: Vec::new(),
            cwd: dir.to_string_lossy().to_string(),
            spool_session_id: spool_id.clone(),
            record_target: None,
            deny: None,
        };
        let state = Arc::new(Mutex::new(CodexState::new(
            AcpApprovalLevel::Ask,
            false,
            false,
            CodexDenyMode::None,
            None,
            None,
            dir.clone(),
            vec![dir.clone()],
            Some("gpt-6.3-astra".to_string()),
            None,
        )));
        let activity = CodexActivityReporter { tx: None };
        let child_pid = Arc::new(AtomicU32::new(0));
        let active_transport = Arc::new(Mutex::new(None));
        let process_gen = Arc::new(AtomicU64::new(1));

        let mut proc = spawn_and_init_codex(
            &cfg,
            None,
            false,
            OpenReason::Continue,
            AcpApprovalLevel::Ask,
            false,
            false,
            None,
            &state,
            &activity,
            &child_pid,
            &active_transport,
            &process_gen,
            1,
        )
        .expect("stand-in codex should initialize");

        // 1. Trigger poisoned turn.
        let mut turn1 = Map::new();
        turn1.insert("threadId".to_string(), json!("thr-standin-1"));
        turn1.insert(
            "input".to_string(),
            json!([{ "type": "text", "text": "Inspect the attached clip" }]),
        );
        recovery::start(&proc, &state, &activity, turn1, false).expect("turn 1 starts");

        let deadline = Instant::now() + Duration::from_secs(5);
        while state.lock().unwrap().working && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            !state.lock().unwrap().working,
            "turn 1 should finish failed"
        );

        let snapshot = state.lock().unwrap().snapshot_json();
        assert!(
            snapshot["authError"].is_null(),
            "subscription sharing rejection must not misclassify as authError"
        );
        let notice = crate::session_chat_options::acp_terminal_notice(Some(&snapshot), None)
            .expect("inputRejected notice should appear");
        assert_eq!(
            notice.kind,
            crate::session_chat_notice::SESSION_CHAT_NOTICE_INPUT_REJECTED
        );
        assert_eq!(notice.title, "Codex rejected an input");
        assert!(notice
            .detail
            .as_deref()
            .unwrap_or_default()
            .contains("User subscription sharing supports text, image, and file input."));
        assert!(notice
            .details
            .as_deref()
            .unwrap_or_default()
            .contains("subscription_sharing_unsupported_capability"));
        assert!(!notice.blocks_input());
        assert!(notice.blocks_queued_delivery());
        assert!(!crate::accounts::recovery::retryable(&notice));
        assert_eq!(
            notice
                .actions
                .first()
                .map(|a| (a.id.as_str(), a.label.as_str())),
            Some((
                crate::session_chat_notice::SESSION_CHAT_NOTICE_ACTION_REWIND_LAST_MESSAGE,
                "Rewind last message",
            ))
        );

        // 2. Rewind the poisoned turn and verify the stale notice clears immediately.
        let rewound =
            rewind_codex_thread(&proc.transport, &state, "msg-audio-1").expect("rewind succeeds");
        assert_eq!(rewound["beforeTurnId"], "turn-1");
        let after_rewind = state.lock().unwrap().snapshot_json();
        assert!(
            after_rewind["lastError"].is_null(),
            "rewind must clear lastError: {after_rewind}"
        );
        assert!(
            crate::session_chat_options::acp_terminal_notice(Some(&after_rewind), None).is_none(),
            "notice must clear immediately after rewind"
        );

        // 3. Send a follow-up turn on the reverted thread and verify clean recovery.
        let mut turn2 = Map::new();
        turn2.insert("threadId".to_string(), json!("thr-standin-1"));
        turn2.insert(
            "input".to_string(),
            json!([{ "type": "text", "text": "Continue without audio" }]),
        );
        recovery::start(&proc, &state, &activity, turn2, false).expect("turn 2 starts");
        let deadline = Instant::now() + Duration::from_secs(5);
        while state.lock().unwrap().working && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let after_turn2 = state.lock().unwrap().snapshot_json();
        assert!(!after_turn2["working"].as_bool().unwrap_or(true));
        assert!(after_turn2["lastError"].is_null());

        stop_codex_gracefully(
            &proc.transport,
            &mut proc.child,
            &mut proc.lifetime,
            &child_pid,
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(
            crate::paths::get_gxserver_paths(None)
                .root_dir
                .join("acp-spool")
                .join(format!("{spool_id}.jsonl")),
        );
    }
}
