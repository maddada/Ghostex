//! End-to-end tests for instant, flicker-free optimistic Inbox actions in `ChatCore`.
//!
//! Covers every requirement of W713:
//! - Same-frame disappearance across `workDock`, `coordinatorBoard` (and `pillCounts`),
//!   `openQuestions`, Catch up, relayed approvals, secret cards, and status notes.
//! - Older snapshots arriving after a click never flip items back.
//! - Out-of-order `inboxVersion` updates are ignored while a gxserver restart (higher `epoch`)
//!   resets the watermark cleanly.
//! - Failures roll back to the exact old place with a short clear error and preserve typed text.
//! - Double-click / double-hotkey sends once.
//! - Two quick actions on different items stay independent (including partial failure).
//! - A new version of the same item (`askedAt`, `sentAt`, new page id) shows at once.
//! - No N-second timers (e.g. unsnooze survives >5 min of stale frames until server confirms).
//! - Remote computer with slow link, intermediate stale frames, and reconnect stays flicker-free.

use ghostex_gx_chat_core::{
    ChatContext, ChatCore, ChatFrame, ChatRpcMethod, ChatSnapshotFrame, ChatStateFrame,
    ConnectionUpdate, Effect, Event, RpcOutcome, StorageKey, Tri, UserAction,
};
use serde_json::{json, Value};

const T0: i64 = 1_794_358_800_000;

struct TestHost {
    core: ChatCore,
    now_ms: f64,
    turn: u128,
    epoch: i64,
    seq: i64,
    /// Pending RPCs emitted by the core, held until the test chooses when/how they settle.
    pending_rpcs: Vec<(u64, ChatRpcMethod, Value)>,
    /// All RPCs ever sent, in order.
    all_rpcs: Vec<(u64, ChatRpcMethod, Value)>,
    /// Toasts emitted by the core: (level, message).
    toasts: Vec<(String, String)>,
    /// Host actions emitted by the core: (action, params).
    host_actions: Vec<(String, Value)>,
}

impl TestHost {
    fn new(session_key_prefix: &str) -> Self {
        let mut core = ChatCore::new();
        core.state_mut().identity.project_id = "proj-1".to_string();
        core.state_mut().identity.session_id = "coord-1".to_string();
        core.state_mut().identity.session_key = format!("{session_key_prefix}:proj-1:coord-1");
        core.state_mut().session.agent = Some("claude".into());
        core.state_mut().core.controller_started = true;
        Self {
            core,
            now_ms: T0 as f64,
            turn: 0,
            epoch: 1,
            seq: 0,
            pending_rpcs: Vec::new(),
            all_rpcs: Vec::new(),
            toasts: Vec::new(),
            host_actions: Vec::new(),
        }
    }

    fn context(&mut self) -> ChatContext {
        self.turn += 1;
        ChatContext {
            now_ms: self.now_ms,
            ..Default::default()
        }
        .with_random_ids([0x5000 + self.turn, 0x6000 + self.turn])
    }

    fn drive(&mut self, event: Event) {
        let context = self.context();
        let mut effects = self.core.handle(event, context);
        for _ in 0..40 {
            if effects.is_empty() {
                return;
            }
            let mut next = Vec::new();
            for effect in std::mem::take(&mut effects) {
                let follow = match effect {
                    Effect::WriteStorage { key, .. } => Event::StorageWritten { key, error: None },
                    Effect::FlushStorage { store } => Event::StorageWritten {
                        key: StorageKey {
                            store,
                            suffix: String::new(),
                        },
                        error: None,
                    },
                    Effect::SendRpc {
                        request_id,
                        method,
                        params,
                    } => {
                        let p = (*params).clone();
                        self.all_rpcs.push((request_id, method.clone(), p.clone()));
                        self.pending_rpcs.push((request_id, method, p));
                        continue;
                    }
                    Effect::Toast { level, message } => {
                        self.toasts.push((level, message));
                        continue;
                    }
                    Effect::HostAction { action, params } => {
                        self.host_actions.push((action, *params));
                        continue;
                    }
                    _ => continue,
                };
                let ctx = self.context();
                next.extend(self.core.handle(follow, ctx));
            }
            effects = next;
        }
    }

    fn action(&mut self, value: Value) {
        // Two answers in the same moment are a double click, which answers one row.
        self.now_ms += 500.0;
        let user_action: UserAction = serde_json::from_value(value).expect("valid UserAction");
        self.drive(Event::Action(Box::new(user_action)));
    }

    fn clear_rpcs(&mut self) {
        self.pending_rpcs.clear();
        self.all_rpcs.clear();
    }

    fn settle_rpc_ok(&mut self, request_id: u64, result: Value) {
        self.pending_rpcs.retain(|(id, _, _)| *id != request_id);
        self.drive(Event::RpcSettled {
            request_id,
            outcome: Box::new(RpcOutcome::Ok { result }),
        });
    }

    fn settle_rpc_err(&mut self, request_id: u64, code: Option<&str>, message: &str) {
        self.pending_rpcs.retain(|(id, _, _)| *id != request_id);
        self.drive(Event::RpcSettled {
            request_id,
            outcome: Box::new(RpcOutcome::Err {
                message: message.to_string(),
                code: code.map(str::to_string),
                endpoint: None,
            }),
        });
    }

    fn send_state_frame(&mut self, mut fields: Value) {
        self.seq += 1;
        let obj = fields.as_object_mut().expect("state fields object");
        obj.insert("type".into(), json!("sessionChatState"));
        obj.insert("projectId".into(), json!("proj-1"));
        obj.insert("sessionId".into(), json!("coord-1"));
        obj.insert("epoch".into(), json!(self.epoch));
        obj.insert("seq".into(), json!(self.seq));
        obj.insert("protocolVersion".into(), json!(1));
        obj.insert("serverId".into(), json!("srv-1"));
        obj.entry("status").or_insert_with(|| json!("ready"));
        obj.entry("working").or_insert_with(|| json!(false));
        let frame: ChatStateFrame = serde_json::from_value(fields).expect("valid ChatStateFrame");
        self.drive(Event::Frame(Box::new(ChatFrame::State(Box::new(frame)))));
    }

    fn send_snapshot_frame(
        &mut self,
        epoch: i64,
        agent_session_id: Option<&str>,
        mut fields: Value,
    ) {
        self.epoch = epoch;
        self.seq += 1;
        let obj = fields.as_object_mut().expect("snapshot fields object");
        obj.insert("type".into(), json!("sessionChatSnapshot"));
        obj.insert("projectId".into(), json!("proj-1"));
        obj.insert("sessionId".into(), json!("coord-1"));
        obj.insert("epoch".into(), json!(self.epoch));
        obj.insert("seq".into(), json!(self.seq));
        obj.insert("protocolVersion".into(), json!(1));
        obj.insert("serverId".into(), json!("srv-1"));
        obj.entry("status").or_insert_with(|| json!("ready"));
        obj.entry("working").or_insert_with(|| json!(false));
        obj.entry("agent").or_insert_with(|| json!("claude"));
        if let Some(id) = agent_session_id {
            obj.insert("agentSessionId".into(), json!(id));
        }
        obj.entry("messages").or_insert_with(|| json!([]));
        obj.entry("hasMore").or_insert_with(|| json!(false));
        obj.entry("oldestIndex").or_insert_with(|| json!(0));
        obj.entry("totalMessages").or_insert_with(|| json!(0));
        let frame: ChatSnapshotFrame =
            serde_json::from_value(fields).expect("valid ChatSnapshotFrame");
        self.drive(Event::Frame(Box::new(ChatFrame::Snapshot(Box::new(frame)))));
    }

    fn work_dock(&self) -> Value {
        match &self.core.document().work_dock {
            Tri::Value(v) => (**v).clone(),
            _ => Value::Null,
        }
    }

    fn board(&self) -> Value {
        match &self.core.document().coordinator_board {
            Tri::Value(v) => (**v).clone(),
            _ => Value::Null,
        }
    }

    fn relayed_approvals(&self) -> Value {
        match &self.core.document().relayed_approvals {
            Tri::Value(v) => v.clone(),
            _ => Value::Null,
        }
    }

    fn secret_requests(&self) -> Value {
        match &self.core.document().secret_requests {
            Tri::Value(v) => v.clone(),
            _ => Value::Null,
        }
    }

    fn dock_row_keys(&self) -> Vec<String> {
        self.work_dock()["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row["key"].as_str().map(str::to_string))
            .collect()
    }

    fn status_row_keys(&self) -> Vec<String> {
        self.work_dock()["statuses"]["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row["key"].as_str().map(str::to_string))
            .collect()
    }

    fn snoozed_row_keys(&self) -> Vec<String> {
        self.work_dock()["snoozed"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row["key"].as_str().map(str::to_string))
            .collect()
    }

    /// The user's messages the chat shows, words only.
    fn user_messages(&mut self) -> Vec<String> {
        self.core
            .state_mut()
            .messages
            .composed
            .iter()
            .filter(|message| serde_json::to_value(&message.role).unwrap() == json!("user"))
            .map(|message| {
                let message = serde_json::to_value(&**message).unwrap();
                message["blocks"][0]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string()
            })
            .collect()
    }

    fn ping_count(&self) -> u64 {
        self.work_dock()["pingCount"].as_u64().unwrap_or(0)
    }

    fn board_needs_count(&self) -> u64 {
        self.board()["pillCounts"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|entry| entry[0].as_str() == Some("needs"))
            .and_then(|entry| entry[1].as_u64())
            .unwrap_or(0)
    }
}

fn page_resource(id: &str, title: &str, status: &str, seen_only: bool) -> Value {
    json!({
        "kind": "page",
        "id": id,
        "title": title,
        "url": format!("http://127.0.0.1:58931/visual/{id}"),
        "status": status,
        "linkedFrom": "published",
        "awaitsSeen": seen_only,
        "tags": if seen_only { json!([]) } else { json!(["Q1"]) },
        "atMs": T0 - 30_000,
    })
}

fn work_item_with_ask(num: u64, title: &str, tag: &str, asked_at: &str, open: bool) -> Value {
    json!({
        "key": format!("work:{num}"),
        "ref": format!("W{num}"),
        "kind": "item",
        "title": title,
        "status": if open { "needs" } else { "moving" },
        "at": asked_at,
        "now": "Waiting",
        "today": true,
        "asks": [{
            "tag": tag,
            "open": open,
            "askedAt": asked_at,
            "text": format!("Question {tag}?"),
            "title": format!("Question {tag}?"),
            "options": [
                { "label": "Yes", "recommended": true },
                { "label": "No", "recommended": false }
            ],
        }],
        "threads": [],
        "waits": [],
        "steps": [],
        "owner": { "kind": "coordinator", "label": "Coordinator" },
        "history": [],
    })
}

fn work_payload(items: Vec<Value>) -> Value {
    json!({
        "enabled": true,
        "work": {
            "items": items,
            "threads": [],
            "title": "Work",
            "topicEditable": false,
        },
    })
}

/// 1. Live page submit hides the page in the same frame and never flickers back on older
/// snapshots, queue drains before resourceIndex refresh, or agentSessionId changes on reconnect.
#[test]
fn live_page_submit_survives_stale_snapshots_queue_drain_and_reconnect() {
    let mut host = TestHost::new("local");

    let initial = json!({
        "inboxVersion": 1,
        "resourceIndex": [page_resource("page-alpha", "Rollout check", "waiting", false)],
        "sessionWork": work_payload(vec![work_item_with_ask(
            1,
            "Ship build",
            "Q10",
            "2026-12-20T10:00:00Z",
            true,
        )]),
    });
    host.send_snapshot_frame(1, Some("agent-sess-1"), initial.clone());

    assert!(host
        .dock_row_keys()
        .contains(&"dock-questions:page-alpha".to_string()));
    assert!(host
        .dock_row_keys()
        .contains(&"work-ask:W1:Q10".to_string()));
    assert_eq!(host.ping_count(), 2);

    // Click "Send to agent" on the Live page -> optimistic hide in the exact same frame.
    host.action(json!({
        "type": "pageSubmitPending",
        "pageId": "page-alpha",
        "seenOnly": false,
        "atMs": T0,
    }));
    assert!(!host
        .dock_row_keys()
        .contains(&"dock-questions:page-alpha".to_string()));
    assert!(host
        .dock_row_keys()
        .contains(&"work-ask:W1:Q10".to_string()));
    assert_eq!(host.ping_count(), 1);
    assert_eq!(host.work_dock()["catchUpButton"]["count"].as_u64(), Some(1));

    // Older snapshot (inboxVersion 1) arrives while POST is still in flight -> must NOT reappear.
    host.send_state_frame(initial.clone());
    assert!(!host
        .dock_row_keys()
        .contains(&"dock-questions:page-alpha".to_string()));
    assert_eq!(host.ping_count(), 1);

    // Queue drain frame arrives BEFORE resourceIndex refreshes (the exact pre-fix race!).
    host.send_state_frame(json!({
        "inboxVersion": 2,
        "queue": [],
        "resourceIndex": [page_resource("page-alpha", "Rollout check", "waiting", false)],
        "sessionWork": initial["sessionWork"],
    }));
    assert!(!host
        .dock_row_keys()
        .contains(&"dock-questions:page-alpha".to_string()));
    assert_eq!(host.ping_count(), 1);

    // Reconnect / compaction changes agentSessionId with still-waiting resourceIndex -> must NOT reappear.
    host.send_snapshot_frame(
        1,
        Some("agent-sess-2-compacted"),
        json!({
            "inboxVersion": 3,
            "resourceIndex": [page_resource("page-alpha", "Rollout check", "waiting", false)],
            "sessionWork": initial["sessionWork"],
        }),
    );
    assert!(!host
        .dock_row_keys()
        .contains(&"dock-questions:page-alpha".to_string()));
    assert_eq!(host.ping_count(), 1);

    // POST /answers succeeds -> settled, still protected against a stale waiting frame.
    host.action(json!({
        "type": "pageSubmitSettled",
        "pageId": "page-alpha",
        "seenOnly": false,
    }));
    host.send_state_frame(json!({
        "inboxVersion": 4,
        "resourceIndex": [page_resource("page-alpha", "Rollout check", "waiting", false)],
        "sessionWork": initial["sessionWork"],
    }));
    assert!(!host
        .dock_row_keys()
        .contains(&"dock-questions:page-alpha".to_string()));

    // Finally server confirms status: "answered" -> reconciles cleanly with zero flicker.
    host.send_state_frame(json!({
        "inboxVersion": 5,
        "resourceIndex": [page_resource("page-alpha", "Rollout check", "answered", false)],
        "sessionWork": initial["sessionWork"],
    }));
    assert!(!host
        .dock_row_keys()
        .contains(&"dock-questions:page-alpha".to_string()));
    assert_eq!(host.ping_count(), 1);
}

/// 2. Live page submit failure restores the row in its exact old place and shows a clear error.
#[test]
fn live_page_submit_failure_restores_row_and_emits_error() {
    let mut host = TestHost::new("local");

    host.send_snapshot_frame(
        1,
        Some("agent-1"),
        json!({
            "inboxVersion": 1,
            "resourceIndex": [page_resource("page-beta", "Design sign-off", "waiting", false)],
        }),
    );
    assert_eq!(host.ping_count(), 1);

    host.action(json!({
        "type": "pageSubmitPending",
        "pageId": "page-beta",
        "seenOnly": false,
        "atMs": T0,
    }));
    assert!(!host
        .dock_row_keys()
        .contains(&"dock-questions:page-beta".to_string()));
    assert_eq!(host.ping_count(), 0);

    host.action(json!({
        "type": "pageSubmitFailed",
        "pageId": "page-beta",
        "error": "Ghostex could not be reached.",
    }));
    assert!(host
        .dock_row_keys()
        .contains(&"dock-questions:page-beta".to_string()));
    assert_eq!(host.ping_count(), 1);
    assert!(
        host.toasts
            .iter()
            .any(|(level, msg)| level == "error" && msg.contains("Answers not sent")),
        "failure should emit an error toast, got {:?}",
        host.toasts
    );
}

/// 3. Out-of-order `inboxVersion` updates are rejected, while a gxserver restart (higher `epoch`)
/// resets the watermark and applies the fresh server state.
#[test]
fn out_of_order_inbox_versions_ignored_and_restart_epoch_resets() {
    let mut host = TestHost::new("local");

    // Version 10 arrives first: W1:Q1 is already settled (open: false).
    host.send_snapshot_frame(
        1,
        Some("agent-1"),
        json!({
            "inboxVersion": 10,
            "sessionWork": work_payload(vec![work_item_with_ask(
                1,
                "Release build",
                "Q1",
                "2026-12-20T10:00:00Z",
                false,
            )]),
        }),
    );
    assert_eq!(host.ping_count(), 0);

    // Out-of-order version 9 arrives later in the same epoch with stale open W1:Q1 -> ignored!
    host.send_state_frame(json!({
        "inboxVersion": 9,
        "sessionWork": work_payload(vec![work_item_with_ask(
            1,
            "Release build",
            "Q1",
            "2026-12-20T10:00:00Z",
            true,
        )]),
    }));
    assert!(
        !host.dock_row_keys().contains(&"work-ask:W1:Q1".to_string()),
        "stale inboxVersion 9 must not overwrite inboxVersion 10"
    );
    assert_eq!(host.ping_count(), 0);

    // gxserver restarts: higher epoch (2) resets inboxVersion back to 1 with a genuinely new item W2:Q2.
    host.send_snapshot_frame(
        2,
        Some("agent-1"),
        json!({
            "inboxVersion": 1,
            "sessionWork": work_payload(vec![work_item_with_ask(
                2,
                "Post-restart ask",
                "Q2",
                "2026-12-20T10:05:00Z",
                true,
            )]),
        }),
    );
    assert!(host.dock_row_keys().contains(&"work-ask:W2:Q2".to_string()));
    assert_eq!(host.ping_count(), 1);
}

/// 4. Work ask Reply updates BOTH Inbox and Work panel `pillCounts` in the same frame, deduplicates
/// double-clicks, holds across stale snapshots, and on failure restores row + typed text.
#[test]
fn work_ask_reply_same_frame_dedupe_and_failure_restores_typed_text() {
    let mut host = TestHost::new("local");

    let work = work_payload(vec![work_item_with_ask(
        1,
        "Merge PR",
        "Q1",
        "2026-12-20T10:00:00Z",
        true,
    )]);
    host.send_snapshot_frame(
        1,
        Some("agent-1"),
        json!({
            "inboxVersion": 1,
            "sessionWork": work,
        }),
    );
    host.clear_rpcs();
    assert_eq!(host.ping_count(), 1);
    assert_eq!(host.board_needs_count(), 1);

    let reply_action = json!({
        "type": "coordinatorBoardAnswer",
        "op": "reply",
        "key": "work-ask:W1:Q1",
        "item": "W1",
        "ask": "Q1",
        "label": "Ship after smoke test",
        "text": "W1 Q1: Ship after smoke test",
    });
    host.action(reply_action.clone());
    let rpc_count_after_first = host.all_rpcs.len();
    assert_eq!(rpc_count_after_first, 1);

    // Same frame: BOTH Inbox and Work panel `needs` count drop to 0.
    assert!(!host.dock_row_keys().contains(&"work-ask:W1:Q1".to_string()));
    assert_eq!(host.ping_count(), 0);
    assert_eq!(host.board_needs_count(), 0);

    // Double-click / double-hotkey while in flight -> sends ZERO duplicate RPCs.
    host.action(reply_action);
    assert_eq!(host.all_rpcs.len(), rpc_count_after_first);

    // Older server frame arrives while RPC is in flight -> stays hidden in both Inbox and Work panel.
    host.send_state_frame(json!({
        "inboxVersion": 2,
        "sessionWork": work,
    }));
    assert_eq!(host.ping_count(), 0);
    assert_eq!(host.board_needs_count(), 0);

    // RPC fails -> returns to Inbox AND Work panel, emits `workReplyFailed` preserving typed text.
    let req_id = host.pending_rpcs[0].0;
    host.settle_rpc_err(req_id, Some("refused"), "Coordinator rejected reply");
    assert!(host.dock_row_keys().contains(&"work-ask:W1:Q1".to_string()));
    assert_eq!(host.ping_count(), 1);
    assert_eq!(host.board_needs_count(), 1);
    assert!(
        host.host_actions.iter().any(|(action, params)| {
            action == "workReplyFailed"
                && params["key"] == "work-ask:W1:Q1"
                && params["text"] == "Ship after smoke test"
        }),
        "typed reply text must be restored via workReplyFailed, got {:?}",
        host.host_actions
    );
}

/// 4b. An answer or a Reply given on a card shows in the chat on the press, stays while its record
/// and message are on their way, is one row once the transcript has it, and leaves the chat again
/// when it is refused.
#[test]
fn card_answers_show_in_the_chat_on_the_press() {
    let user_row = |text: &str, at: i64| {
        json!([{
            "id": "row-1", "role": "user", "source": "transcript", "timestamp": at,
            "blocks": [{ "type": "text", "text": text }],
        }])
    };
    let reply = |key: &str, item: &str, tag: &str, words: &str| {
        json!({
            "type": "coordinatorBoardAnswer", "op": "reply", "key": key, "item": item, "ask": tag,
            "label": words, "text": format!("{item} {tag}: {words}"),
        })
    };
    let work = work_payload(vec![
        work_item_with_ask(1, "Task A", "Q1", "2026-12-20T10:00:00Z", true),
        work_item_with_ask(2, "Task B", "Q2", "2026-12-20T10:01:00Z", true),
    ]);
    let start = |work: &Value| {
        let mut host = TestHost::new("local");
        host.send_snapshot_frame(
            1,
            Some("agent-1"),
            json!({
                "inboxVersion": 1,
                "sessionWork": work,
                "resourceIndex": [page_resource("page-q", "Colours", "waiting", false)],
            }),
        );
        host.clear_rpcs();
        host
    };

    // It goes through: shown at once, and never twice.
    let mut host = start(&work);
    host.action(reply("work-ask:W1:Q1", "W1", "Q1", "After the smoke test"));
    let shown = vec!["W1 Q1: After the smoke test".to_string()];
    assert_eq!(host.user_messages(), shown, "on the press");
    let record = host.pending_rpcs[0].0;
    host.settle_rpc_ok(record, json!({}));
    assert_eq!(host.user_messages(), shown, "recorded");
    let message = host.pending_rpcs[0].0;
    host.settle_rpc_ok(message, json!({}));
    assert_eq!(host.user_messages(), shown, "delivered");
    host.now_ms += 5_000.0;
    let at = host.now_ms as i64;
    host.send_snapshot_frame(
        1,
        Some("agent-1"),
        json!({ "messages": user_row(&shown[0], at), "totalMessages": 1 }),
    );
    assert_eq!(host.user_messages(), shown, "one row once recorded");

    // The record or the message is refused: the message leaves the chat, its words go back.
    for refuse_message in [false, true] {
        let mut host = start(&work);
        host.action(reply("work-ask:W1:Q1", "W1", "Q1", "Not yet"));
        if refuse_message {
            let record = host.pending_rpcs[0].0;
            host.settle_rpc_ok(record, json!({}));
        }
        let refused = host.pending_rpcs[0].0;
        host.settle_rpc_err(refused, Some("refused"), "Not now");
        assert!(host.user_messages().is_empty(), "refused");
        assert!(host
            .host_actions
            .iter()
            .any(|(action, params)| action == "workReplyFailed" && params["text"] == "Not yet"));
        // Sent again, it is shown again.
        host.action(reply("work-ask:W1:Q1", "W1", "Q1", "Not yet"));
        assert_eq!(host.user_messages(), vec!["W1 Q1: Not yet".to_string()]);
    }

    // gxserver does not answer: it stays shown while the app sends it again by itself.
    let mut host = start(&work);
    host.action(reply("work-ask:W1:Q1", "W1", "Q1", "Yes please"));
    let lost = host.pending_rpcs[0].0;
    host.settle_rpc_err(lost, Some("unreachable"), "No answer");
    assert_eq!(host.user_messages(), vec!["W1 Q1: Yes please".to_string()]);

    // A Reply on a whole page.
    let mut host = start(&work);
    host.action(json!({
        "type": "questionsReply", "id": "page-q", "text": "Colours (Q1): Use blue", "reply": "Use blue",
    }));
    assert_eq!(host.user_messages(), vec!["Colours (Q1): Use blue"]);
    let refused = host.pending_rpcs[0].0;
    host.settle_rpc_err(refused, Some("error"), "Send failed");
    assert!(host.user_messages().is_empty());

    // Another chat's question is answered there, so nothing shows here.
    let mut other = work.clone();
    other["work"]["items"][0]["asks"][0]["fromThread"] =
        json!({ "projectId": "proj-2", "sessionId": "thread-1" });
    let mut host = start(&other);
    host.action(reply("work-ask:W1:Q1", "W1", "Q1", "Go ahead"));
    assert!(host.user_messages().is_empty());
    let record = host.pending_rpcs[0].0;
    host.settle_rpc_ok(record, json!({ "forwardedToThread": true }));
    assert!(host.user_messages().is_empty());
}

/// 5. Two quick actions on different items stay independent; partial failure restores only the
/// failed item while the succeeded item stays gone.
#[test]
fn two_quick_actions_independent_and_partial_failure() {
    let mut host = TestHost::new("local");

    let work = work_payload(vec![
        work_item_with_ask(1, "Task A", "Q1", "2026-12-20T10:00:00Z", true),
        work_item_with_ask(2, "Task B", "Q2", "2026-12-20T10:01:00Z", true),
    ]);
    host.send_snapshot_frame(
        1,
        Some("agent-1"),
        json!({
            "inboxVersion": 1,
            "sessionWork": work,
        }),
    );
    host.clear_rpcs();
    assert_eq!(host.ping_count(), 2);
    assert_eq!(host.board_needs_count(), 2);

    // Answer Task A, then immediately answer Task B before A settles.
    host.action(json!({
        "type": "coordinatorBoardAnswer",
        "key": "work-ask:W1:Q1",
        "item": "W1",
        "ask": "Q1",
        "label": "Yes",
        "text": "W1 Q1: Yes",
    }));
    assert_eq!(host.ping_count(), 1);
    assert_eq!(host.board_needs_count(), 1);

    host.action(json!({
        "type": "coordinatorBoardAnswer",
        "key": "work-ask:W2:Q2",
        "item": "W2",
        "ask": "Q2",
        "label": "No",
        "text": "W2 Q2: No",
    }));
    assert_eq!(host.ping_count(), 0);
    assert_eq!(host.board_needs_count(), 0);
    assert_eq!(host.pending_rpcs.len(), 2);

    let req_a = host.pending_rpcs[0].0;
    let req_b = host.pending_rpcs[1].0;

    // Stale frame arrives with both still open -> both remain hidden.
    host.send_state_frame(json!({
        "inboxVersion": 2,
        "sessionWork": work,
    }));
    assert_eq!(host.ping_count(), 0);

    // A succeeds, B fails with error.
    host.settle_rpc_ok(req_a, json!({ "ok": true }));
    host.settle_rpc_err(req_b, Some("error"), "Could not save B");

    assert!(!host.dock_row_keys().contains(&"work-ask:W1:Q1".to_string()));
    assert!(host.dock_row_keys().contains(&"work-ask:W2:Q2".to_string()));
    assert_eq!(host.ping_count(), 1);
    assert_eq!(host.board_needs_count(), 1);
}

/// 6. A new version of the same item (`askedAt` / `sentAt`) shows at once, while a Done item whose
/// mutable `item["at"]` timestamp ticks stays hidden.
#[test]
fn new_version_of_same_item_shows_immediately_while_done_item_stays_stable() {
    let mut host = TestHost::new("local");

    host.send_snapshot_frame(
        1,
        Some("agent-1"),
        json!({
            "inboxVersion": 1,
            "sessionWork": work_payload(vec![
                work_item_with_ask(1, "Deploy", "Q1", "2026-12-20T10:00:00Z", true),
                json!({
                    "key": "work:3",
                    "ref": "W3",
                    "kind": "item",
                    "title": "Run manual check",
                    "status": "needs",
                    "at": "2026-12-20T10:00:00Z",
                    "now": "Check logs",
                    "today": true,
                    "asks": [],
                    "threads": [],
                    "waits": [],
                    "steps": [],
                    "owner": { "kind": "coordinator", "label": "Coordinator" },
                    "history": [],
                }),
            ]),
            "needsYou": {
                "items": [{
                    "tag": "T1",
                    "title": "Approve icon",
                    "open": true,
                    "askedAt": "2026-12-20T10:00:00Z",
                    "options": [{ "label": "Looks good", "recommended": true }],
                }],
                "statuses": [{
                    "id": "S1",
                    "title": "Build green",
                    "kind": "status",
                    "sentAt": "2026-12-20T10:00:00Z",
                }],
            },
        }),
    );
    assert!(host.dock_row_keys().contains(&"work-ask:W1:Q1".to_string()));
    assert!(host.dock_row_keys().contains(&"work-done:W3".to_string()));
    assert!(host.dock_row_keys().contains(&"needs-you:T1".to_string()));
    assert!(host
        .status_row_keys()
        .contains(&"status-note:S1".to_string()));

    // Settle all four optimistically.
    host.action(json!({
        "type": "coordinatorBoardAnswer",
        "key": "work-ask:W1:Q1",
        "item": "W1",
        "ask": "Q1",
        "label": "Yes",
        "text": "W1 Q1: Yes",
    }));
    host.action(json!({
        "type": "coordinatorBoardAnswer",
        "key": "work-done:W3",
        "item": "W3",
        "label": "Done",
        "text": "W3: Done",
    }));
    host.action(json!({
        "type": "coordinatorBoardAnswer",
        "key": "needs-you:T1",
        "item": "T1",
        "label": "Looks good",
        "text": "T1: Looks good",
    }));
    host.action(json!({
        "type": "markAllInboxRead",
        "pageIds": [],
        "todoTags": [],
        "statusIds": ["S1"],
    }));
    assert!(!host.dock_row_keys().contains(&"work-ask:W1:Q1".to_string()));
    assert!(!host.dock_row_keys().contains(&"work-done:W3".to_string()));
    assert!(!host.dock_row_keys().contains(&"needs-you:T1".to_string()));
    assert!(!host
        .status_row_keys()
        .contains(&"status-note:S1".to_string()));

    // Agent asks NEW versions of W1:Q1, T1, and S1 (newer askedAt/sentAt), while W3's `at` ticks.
    host.send_state_frame(json!({
        "inboxVersion": 2,
        "sessionWork": work_payload(vec![
            work_item_with_ask(1, "Deploy", "Q1", "2026-12-20T10:05:00Z", true),
            json!({
                "key": "work:3",
                "ref": "W3",
                "kind": "item",
                "title": "Run manual check",
                "status": "needs",
                "at": "2026-12-20T10:05:00Z",
                "now": "Check logs",
                "today": true,
                "asks": [],
                "threads": [],
                "waits": [],
                "steps": [],
                "owner": { "kind": "coordinator", "label": "Coordinator" },
                "history": [],
            }),
        ]),
        "needsYou": {
            "items": [{
                "tag": "T1",
                "title": "Approve icon v2",
                "open": true,
                "askedAt": "2026-12-20T10:05:00Z",
                "options": [{ "label": "Looks good", "recommended": true }],
            }],
            "statuses": [{
                "id": "S1",
                "title": "Build green again",
                "kind": "status",
                "sentAt": "2026-12-20T10:05:00Z",
            }],
        },
    }));

    // Every genuinely new version appears AT ONCE; W3 (same Done item with ticked `at`) stays hidden!
    assert!(host.dock_row_keys().contains(&"work-ask:W1:Q1".to_string()));
    assert!(host.dock_row_keys().contains(&"needs-you:T1".to_string()));
    assert!(host
        .status_row_keys()
        .contains(&"status-note:S1".to_string()));
    assert!(!host.dock_row_keys().contains(&"work-done:W3".to_string()));
}

/// 7. Snooze and Unsnooze act in the same frame, use NO N-second timer (survive >5 min of stale
/// server frames), and roll back cleanly on failure.
#[test]
fn snooze_and_unsnooze_have_no_timer_and_roll_back_on_error() {
    let mut host = TestHost::new("local");

    let work = work_payload(vec![work_item_with_ask(
        1,
        "Review notes",
        "Q1",
        "2026-12-20T10:00:00Z",
        true,
    )]);
    host.send_snapshot_frame(
        1,
        Some("agent-1"),
        json!({
            "inboxVersion": 1,
            "sessionWork": work,
        }),
    );
    host.clear_rpcs();
    assert_eq!(host.ping_count(), 1);
    assert_eq!(host.board_needs_count(), 1);

    // Snooze for 1 hour -> moves to Snoozed in same frame in BOTH Inbox and Work panel.
    host.action(json!({
        "type": "snoozeWorkAsk",
        "key": "work-ask:W1:Q1",
        "item": "W1",
        "ask": "Q1",
        "hours": 1,
    }));
    assert!(!host.dock_row_keys().contains(&"work-ask:W1:Q1".to_string()));
    assert!(host
        .snoozed_row_keys()
        .contains(&"work-ask:W1:Q1".to_string()));
    assert_eq!(host.ping_count(), 0);
    assert_eq!(host.board_needs_count(), 0);

    // Snooze fails -> rolls back to Pings with error toast!
    let snooze_req = host.pending_rpcs[0].0;
    host.settle_rpc_err(snooze_req, Some("error"), "Disk full");
    assert!(host.dock_row_keys().contains(&"work-ask:W1:Q1".to_string()));
    assert!(host.snoozed_row_keys().is_empty());
    assert_eq!(host.ping_count(), 1);
    assert!(host.toasts.iter().any(|(lvl, _)| lvl == "error"));

    // Now server reports it snoozed; user clicks Unsnooze.
    let mut snoozed_item =
        work_item_with_ask(1, "Review notes", "Q1", "2026-12-20T10:00:00Z", true);
    snoozed_item["asks"][0]["snoozedUntil"] = json!("2026-12-20T12:00:00Z");
    let snoozed_work = work_payload(vec![snoozed_item]);
    host.send_state_frame(json!({
        "inboxVersion": 2,
        "sessionWork": snoozed_work,
    }));
    assert!(host
        .snoozed_row_keys()
        .contains(&"work-ask:W1:Q1".to_string()));

    host.action(json!({
        "type": "unsnoozeWorkAsk",
        "key": "work-ask:W1:Q1",
        "item": "W1",
        "ask": "Q1",
    }));
    assert!(host.dock_row_keys().contains(&"work-ask:W1:Q1".to_string()));
    assert!(host.snoozed_row_keys().is_empty());

    // Advance clock by 5 FULL MINUTES (far past the deleted 60s UNSNOOZED_HELD_MS timer!) and
    // replay stale server frame still carrying `snoozedUntil` -> must STILL stay unsnoozed!
    host.now_ms += 300_000.0;
    host.send_state_frame(json!({
        "inboxVersion": 3,
        "sessionWork": snoozed_work,
    }));
    assert!(
        host.dock_row_keys().contains(&"work-ask:W1:Q1".to_string()),
        "unsnooze must hold without any N-second timer until server confirms"
    );
    assert!(host.snoozed_row_keys().is_empty());
}

/// 8. Suggestion reply, Status Mark as unread, and `questionsReply` preserve typed text and roll
/// back cleanly on failure.
#[test]
fn suggestion_reply_status_unread_and_questions_reply_rollback() {
    let mut host = TestHost::new("local");

    let needs_you = json!({
        "items": [],
        "statuses": [
            {
                "id": "S-sug",
                "title": "Clean up stale flags",
                "kind": "suggestion",
                "answerable": true,
                "replyable": true,
                "sentAt": "2026-12-20T10:00:00Z",
            },
            {
                "id": "S-seen",
                "title": "Nightly passed",
                "kind": "status",
                "sentAt": "2026-12-20T09:00:00Z",
                "seenAt": "2026-12-20T09:05:00Z",
            }
        ],
    });
    host.send_snapshot_frame(
        1,
        Some("agent-1"),
        json!({
            "inboxVersion": 1,
            "resourceIndex": [page_resource("page-q", "Architecture choices", "waiting", false)],
            "needsYou": needs_you,
        }),
    );
    host.clear_rpcs();
    assert!(host
        .status_row_keys()
        .contains(&"status-note:S-sug".to_string()));
    assert!(!host
        .status_row_keys()
        .contains(&"status-note:S-seen".to_string()));

    // Suggestion Reply -> leaves Statuses in same frame; double-click dedupes; failure restores row & text!
    let sug_reply = json!({
        "type": "inboxStatuses",
        "op": "answer",
        "id": "S-sug",
        "answer": "reply",
        "text": "Do phase 1 first",
    });
    host.action(sug_reply.clone());
    assert!(!host
        .status_row_keys()
        .contains(&"status-note:S-sug".to_string()));
    let rpcs_before_dup = host.all_rpcs.len();
    host.action(sug_reply);
    assert_eq!(host.all_rpcs.len(), rpcs_before_dup);

    let sug_req = host.pending_rpcs[0].0;
    host.settle_rpc_err(sug_req, Some("error"), "Server refused");
    assert!(host
        .status_row_keys()
        .contains(&"status-note:S-sug".to_string()));
    assert!(host.host_actions.iter().any(|(a, p)| {
        a == "workReplyFailed" && p["key"] == "status-note:S-sug" && p["text"] == "Do phase 1 first"
    }));

    // Mark as unread on a seen status note -> returns to Statuses in same frame; survives stale frame; rolls back on error.
    host.action(json!({
        "type": "markInboxUnread",
        "statusId": "S-seen",
    }));
    assert!(host
        .status_row_keys()
        .contains(&"status-note:S-seen".to_string()));
    host.send_state_frame(json!({
        "inboxVersion": 2,
        "needsYou": needs_you,
    }));
    assert!(host
        .status_row_keys()
        .contains(&"status-note:S-seen".to_string()));
    let unseen_req = host.pending_rpcs[0].0;
    host.settle_rpc_err(unseen_req, Some("error"), "Offline");
    assert!(!host
        .status_row_keys()
        .contains(&"status-note:S-seen".to_string()));

    // questionsReply -> double-click dedupes; failure restores exact raw typed text via workReplyFailed.
    let q_reply = json!({
        "type": "questionsReply",
        "id": "page-q",
        "text": "Architecture choices (Q1): Use option B",
        "reply": "Use option B",
    });
    host.action(q_reply.clone());
    let after_q = host.all_rpcs.len();
    host.action(q_reply);
    assert_eq!(host.all_rpcs.len(), after_q);
    let q_req = host.pending_rpcs[0].0;
    host.settle_rpc_err(q_req, Some("error"), "Send failed");
    assert!(host.host_actions.iter().any(|(a, p)| {
        a == "workReplyFailed" && p["key"] == "dock-questions:page-q" && p["text"] == "Use option B"
    }));
}

/// 9. Relayed approvals, secret request cards, and Inbox pings Mark-read all apply optimistically
/// in the same frame, survive stale frames, and roll back cleanly on genuine errors.
#[test]
fn relayed_approval_secret_card_and_ping_mark_read_optimistic_and_rollback() {
    let mut host = TestHost::new("local");

    let initial = json!({
        "inboxVersion": 1,
        "coordinatorThreads": {
            "isCoordinator": true,
            "threads": [],
            "work": {
                "items": [work_item_with_ask(
                    1,
                    "Check ping",
                    "Q1",
                    "2026-12-20T10:00:00Z",
                    true,
                )],
                "threads": [],
                "title": "Work",
                "topicEditable": false,
            },
            "approvals": [{
                "key": "appr-1",
                "kind": "permission",
                "status": "open",
                "projectId": "proj-1",
                "sessionId": "worker-1",
                "notice": {
                    "kind": "permissionPrompt",
                    "title": "Claude Code is asking for permission",
                    "detectedAt": "2026-12-20T10:00:00.000Z",
                    "choices": [
                        { "index": 0, "label": "Yes" },
                        { "index": 1, "label": "No" }
                    ],
                }
            }],
        },
        "secretRequests": [{
            "id": "sec-1",
            "label": "API_TOKEN",
            "reason": "Deploy preview",
            "status": "pending",
        }],
    });
    host.send_snapshot_frame(1, Some("agent-1"), initial.clone());
    host.clear_rpcs();
    assert_eq!(host.relayed_approvals().as_array().map(Vec::len), Some(1));
    assert_eq!(host.secret_requests().as_array().map(Vec::len), Some(1));
    // The question, the secret request and the thread's permission card, which has no work item.
    assert_eq!(host.ping_count(), 3);

    // Relayed approval choice -> settled optimistically, survives stale frame, rolls back on error.
    host.action(json!({ "type": "answerRelayedApproval", "key": "appr-1", "choice": 0 }));
    let mut stale = initial.clone();
    stale["inboxVersion"] = json!(2);
    host.send_state_frame(stale.clone());
    let approvals = host.relayed_approvals();
    assert_eq!(approvals[0]["status"], "answeredHere");
    assert_eq!(approvals[0]["open"], false);
    let appr_req = host.pending_rpcs.remove(0).0;
    host.settle_rpc_err(appr_req, Some("error"), "Worker unavailable");
    assert_eq!(host.relayed_approvals()[0]["status"], "open");
    assert!(host.relayed_approvals()[0]["error"].is_string());

    // Secret request decline -> immediately flips to declined (open: false), survives stale frame, rolls back on error.
    host.action(json!({ "type": "answerSecretRequest", "requestId": "sec-1", "decline": true }));
    assert_eq!(host.secret_requests()[0]["status"], "declined");
    assert_eq!(host.secret_requests()[0]["open"], false);
    assert_eq!(host.ping_count(), 2);
    stale["inboxVersion"] = json!(3);
    host.send_state_frame(stale.clone());
    assert_eq!(host.secret_requests()[0]["status"], "declined");
    assert_eq!(host.ping_count(), 2);
    let sec_req = host.pending_rpcs.remove(0).0;
    host.settle_rpc_err(sec_req, Some("error"), "Secret store locked");
    assert_eq!(host.secret_requests()[0]["status"], "pending");
    assert_eq!(host.secret_requests()[0]["open"], true);
    assert_eq!(host.ping_count(), 3);

    // Pings Mark all as read -> pingCount drops by 1 in same frame, survives stale frame, rolls back on error.
    let before_mark = host.ping_count();
    host.action(json!({
        "type": "inboxPings",
        "op": "read",
        "keys": ["work-ask:W1:Q1"],
    }));
    assert_eq!(host.ping_count(), before_mark - 1);
    stale["inboxVersion"] = json!(4);
    host.send_state_frame(stale);
    assert_eq!(host.ping_count(), before_mark - 1);
    let ping_req = host.pending_rpcs.remove(0).0;
    host.settle_rpc_err(ping_req, Some("error"), "Network down");
    assert_eq!(host.ping_count(), before_mark);
}

/// 10. Remote computer with slow link: intermediate stale frames, disconnect + reconnect, and
/// out-of-order settlements never flicker any hidden item back.
#[test]
fn remote_computer_slow_link_stale_frames_and_reconnect_zero_flicker() {
    let mut host = TestHost::new("remote-mac-studio");

    let initial = json!({
        "inboxVersion": 4,
        "resourceIndex": [page_resource("page-remote", "Remote release gate", "waiting", false)],
        "sessionWork": work_payload(vec![work_item_with_ask(
            9,
            "Remote deploy",
            "Q9",
            "2026-12-20T10:00:00Z",
            true,
        )]),
        "needsYou": {
            "items": [],
            "statuses": [{
                "id": "S-remote",
                "title": "Remote smoke done",
                "kind": "status",
                "sentAt": "2026-12-20T10:00:00Z",
            }],
        },
    });
    host.send_snapshot_frame(1, Some("remote-agent-1"), initial.clone());
    host.clear_rpcs();
    assert_eq!(host.ping_count(), 2);
    assert_eq!(host.status_row_keys().len(), 1);

    // User acts on all three quickly over a 3-second slow remote link.
    host.action(json!({
        "type": "pageSubmitPending",
        "pageId": "page-remote",
        "seenOnly": false,
        "atMs": T0,
    }));
    host.action(json!({
        "type": "coordinatorBoardAnswer",
        "key": "work-ask:W9:Q9",
        "item": "W9",
        "ask": "Q9",
        "label": "Yes",
        "text": "W9 Q9: Yes",
    }));
    host.action(json!({
        "type": "markAllInboxRead",
        "pageIds": [],
        "todoTags": [],
        "statusIds": ["S-remote"],
    }));
    assert_eq!(host.ping_count(), 0);
    assert_eq!(host.board_needs_count(), 0);
    assert!(host.status_row_keys().is_empty());

    // 1s later: stale frame arrives from remote computer before RPCs reach it.
    host.now_ms += 1_000.0;
    let mut stale5 = initial.clone();
    stale5["inboxVersion"] = json!(5);
    host.send_state_frame(stale5.clone());
    assert_eq!(host.ping_count(), 0);
    assert_eq!(host.board_needs_count(), 0);
    assert!(host.status_row_keys().is_empty());

    // 2s later: remote SSH tunnel blips (Lost -> Resubscribed) and replays stale snapshot.
    host.now_ms += 1_000.0;
    host.drive(Event::Connection(ConnectionUpdate::Lost));
    host.drive(Event::Connection(ConnectionUpdate::Resubscribed));
    let mut stale6 = initial.clone();
    stale6["inboxVersion"] = json!(6);
    host.send_snapshot_frame(1, Some("remote-agent-1"), stale6);
    assert_eq!(host.ping_count(), 0);
    assert_eq!(host.board_needs_count(), 0);
    assert!(host.status_row_keys().is_empty());

    // Out-of-order older version 5 arrives after version 6 -> ignored.
    host.send_state_frame(stale5);
    assert_eq!(host.ping_count(), 0);
    assert!(host.status_row_keys().is_empty());

    // 3s later: remote RPCs settle in reverse order, then final server snapshot (version 8) confirms all three.
    host.now_ms += 1_000.0;
    let rpcs: Vec<u64> = host.pending_rpcs.iter().map(|(id, _, _)| *id).collect();
    for id in rpcs.into_iter().rev() {
        host.settle_rpc_ok(id, json!({ "ok": true }));
    }
    host.action(json!({
        "type": "pageSubmitSettled",
        "pageId": "page-remote",
        "seenOnly": false,
    }));
    assert_eq!(host.ping_count(), 0);
    assert_eq!(host.board_needs_count(), 0);
    assert!(host.status_row_keys().is_empty());

    host.send_state_frame(json!({
        "inboxVersion": 8,
        "resourceIndex": [page_resource("page-remote", "Remote release gate", "answered", false)],
        "sessionWork": work_payload(vec![work_item_with_ask(
            9,
            "Remote deploy",
            "Q9",
            "2026-12-20T10:00:00Z",
            false,
        )]),
        "needsYou": {
            "items": [],
            "statuses": [{
                "id": "S-remote",
                "title": "Remote smoke done",
                "kind": "status",
                "sentAt": "2026-12-20T10:00:00Z",
                "seenAt": "2026-12-20T10:00:03Z",
            }],
        },
    }));
    assert_eq!(host.ping_count(), 0);
    assert_eq!(host.board_needs_count(), 0);
    assert!(host.status_row_keys().is_empty());
}

/// 11. Regression tests for out-of-order edge cases:
/// - `needsYou.items` without an explicit `open` field never bounce back before confirming frame
/// - Reopened `work-done:` item sends a fresh `sendRequestId` on its second completion
/// - Overlapping Snooze/Unsnooze and old D1 deadline never corrupt or prematurely drop D2
/// - Superseded ping `pingsRead` failure never wipes out a newer `pingsRead` mark
/// - Threadless `needs` item finishes cleanly in `work_panel` without stale `"1 for you"` chip,
///   and optimistically unsnoozed `ask_row` leaves `"later"` cleanly.
#[test]
fn review_regressions_needs_you_done_id_snooze_ping_and_work_panel() {
    let mut host = TestHost::new("local");

    // 1) `needsYou.items` omits `open` on the wire (membership == open).
    let needs_you_wire = json!({
        "items": [{
            "tag": "NY1",
            "title": "Confirm DNS",
            "askedAt": "2026-12-20T10:00:00Z",
            "options": [{ "label": "Done", "recommended": true }],
        }],
        "statuses": [],
    });
    let threadless_work = work_payload(vec![
        work_item_with_ask(11, "Threadless ask", "Q11", "2026-12-20T10:00:00Z", true),
        json!({
            "key": "work:12",
            "ref": "W12",
            "kind": "item",
            "title": "Reopenable done task",
            "status": "needs",
            "at": "2026-12-20T10:00:00Z",
            "now": "Check it",
            "today": true,
            "asks": [],
            "threads": [],
            "waits": [],
            "steps": [],
            "owner": { "kind": "coordinator", "label": "Coordinator" },
            "history": [],
        }),
    ]);
    host.send_snapshot_frame(
        1,
        Some("agent-1"),
        json!({
            "inboxVersion": 1,
            "needsYou": needs_you_wire,
            "sessionWork": threadless_work,
        }),
    );
    host.clear_rpcs();
    assert!(host.dock_row_keys().contains(&"needs-you:NY1".to_string()));

    // Answer NY1, settle RPC Ok before confirming frame arrives -> stale frame still carrying NY1
    // must NOT make NY1 reappear!
    host.action(json!({
        "type": "coordinatorBoardAnswer",
        "key": "needs-you:NY1",
        "item": "NY1",
        "label": "Done",
        "text": "NY1: Done",
    }));
    let ny_rec = host.pending_rpcs.remove(0).0;
    host.settle_rpc_ok(ny_rec, json!({ "ok": true }));
    let ny_msg = host.pending_rpcs.remove(0).0;
    host.settle_rpc_ok(ny_msg, json!({ "ok": true }));
    host.send_state_frame(json!({
        "inboxVersion": 2,
        "needsYou": needs_you_wire,
        "sessionWork": threadless_work,
    }));
    assert!(
        !host.dock_row_keys().contains(&"needs-you:NY1".to_string()),
        "needs-you item without `open` field must stay hidden until server drops it"
    );

    // 2) Threadless `needs` item W11: answering Q11 moves it to `done` (not `moving`) and clears
    // its "1 for you" chip immediately.
    host.action(json!({
        "type": "coordinatorBoardAnswer",
        "key": "work-ask:W11:Q11",
        "item": "W11",
        "ask": "Q11",
        "label": "Yes",
        "text": "W11 Q11: Yes",
    }));
    host.action(json!({
        "type": "toggleCoordinatorBoardGroup",
        "group": "done",
    }));
    let board_val = host.board();
    let groups = board_val["groups"].as_array().unwrap();
    let moving_rows = groups
        .iter()
        .find(|g| g["id"] == "moving")
        .and_then(|g| g["rows"].as_array());
    let done_rows = groups.iter().find(|g| g["id"] == "done").unwrap()["rows"]
        .as_array()
        .unwrap();
    assert!(
        moving_rows.is_none_or(|rows| !rows.iter().any(|r| r["key"] == "work:11")),
        "threadless needs item should finish, not move to In progress"
    );
    let w11_done = done_rows
        .iter()
        .find(|r| r["key"] == "work:11")
        .expect("W11 should appear under done");
    assert!(
        !w11_done["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|c| c["kind"] == "question"),
        "answered item must not keep stale '1 for you' chip"
    );
    host.clear_rpcs();

    // 3) Reopened `work-done:W12` receives a distinct `sendRequestId` on its second completion.
    host.action(json!({
        "type": "coordinatorBoardAnswer",
        "key": "work-done:W12",
        "item": "W12",
        "label": "Done",
        "text": "W12: Done",
    }));
    let rec1 = host.pending_rpcs.remove(0).0;
    host.settle_rpc_ok(rec1, json!({ "ok": true }));
    let (msg1_id, _, msg1_params) = host.pending_rpcs.remove(0);
    let send_id_1 = msg1_params["sendRequestId"].as_str().unwrap().to_string();
    host.settle_rpc_ok(msg1_id, json!({ "ok": true }));
    // Server confirms finished, then reopens W12 at a later timestamp.
    host.send_state_frame(json!({
        "inboxVersion": 3,
        "sessionWork": work_payload(vec![json!({
            "key": "work:12",
            "ref": "W12",
            "kind": "item",
            "title": "Reopenable done task",
            "status": "finished",
            "at": "2026-12-20T10:01:00Z",
            "today": true,
            "asks": [],
            "threads": [],
            "waits": [],
            "steps": [],
            "owner": { "kind": "coordinator", "label": "Coordinator" },
            "history": [],
        })]),
    }));
    host.send_state_frame(json!({
        "inboxVersion": 4,
        "sessionWork": work_payload(vec![json!({
            "key": "work:12",
            "ref": "W12",
            "kind": "item",
            "title": "Reopenable done task",
            "status": "needs",
            "at": "2026-12-20T10:02:00Z",
            "now": "Check again",
            "today": true,
            "asks": [],
            "threads": [],
            "waits": [],
            "steps": [],
            "owner": { "kind": "coordinator", "label": "Coordinator" },
            "history": [],
        })]),
    }));
    host.action(json!({
        "type": "coordinatorBoardAnswer",
        "key": "work-done:W12",
        "item": "W12",
        "label": "Done",
        "text": "W12: Done",
    }));
    let rec2 = host.pending_rpcs.remove(0).0;
    host.settle_rpc_ok(rec2, json!({ "ok": true }));
    let (_, _, msg2_params) = host.pending_rpcs.remove(0);
    let send_id_2 = msg2_params["sendRequestId"].as_str().unwrap().to_string();
    assert_ne!(
        send_id_1, send_id_2,
        "second Done after reopen must use a distinct sendRequestId"
    );

    // 4) Wire has snooze D1 -> optimistic Unsnooze moves ask_row to `needs` with no Snoozed text
    // -> Snooze D2 before Unsnooze frame arrives -> stale D1 + intervening Unsnooze frame must
    // NOT expose the row!
    let snoozed_d1_work = work_payload(vec![json!({
        "key": "work:13",
        "ref": "W13",
        "kind": "item",
        "title": "Snooze race",
        "status": "needs",
        "at": "2026-12-20T10:00:00Z",
        "today": true,
        "asks": [{
            "tag": "Q13",
            "text": "Pick branch",
            "open": true,
            "askedAt": "2026-12-20T10:00:00Z",
            "snoozedUntil": "2026-12-20T12:00:00Z",
            "snoozedUntilLabel": "12:00",
            "answers": [{ "label": "Main", "recommended": true }],
        }],
        "threads": [],
        "waits": [],
        "steps": [],
        "owner": { "kind": "coordinator", "label": "Coordinator" },
        "history": [],
    })]);
    host.send_state_frame(json!({
        "inboxVersion": 5,
        "sessionWork": snoozed_d1_work,
    }));
    host.clear_rpcs();
    assert!(!host
        .dock_row_keys()
        .contains(&"work-ask:W13:Q13".to_string()));

    host.action(json!({
        "type": "unsnoozeWorkAsk",
        "key": "work-ask:W13:Q13",
        "item": "W13",
        "ask": "Q13",
    }));
    let unsnooze_req = host.pending_rpcs.remove(0).0;
    // Check ask_row group and openLine while Unsnooze is optimistic.
    let needs_rows = host.board()["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["id"] == "needs")
        .unwrap()["rows"]
        .as_array()
        .unwrap()
        .clone();
    let ask_row = needs_rows
        .iter()
        .find(|r| r["key"] == "work-ask:W13:Q13")
        .expect("unsnoozed ask must be in needs group");
    assert_eq!(ask_row["openLine"].as_str().unwrap_or_default(), "");
    assert!(
        !ask_row["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("Snoozed"),
        "unsnoozed ask must not retain stale Snoozed text, got {:?}",
        ask_row["detail"]
    );
    host.settle_rpc_ok(unsnooze_req, json!({ "ok": true }));

    // Re-snooze (D2) before Unsnooze's server frame lands, and let D2's RPC settle Ok.
    host.action(json!({
        "type": "snoozeWorkAsk",
        "key": "work-ask:W13:Q13",
        "item": "W13",
        "ask": "Q13",
        "hours": 6,
    }));
    let snooze2_req = host.pending_rpcs.remove(0).0;
    host.settle_rpc_ok(snooze2_req, json!({ "ok": true }));

    // Server sends stale D1 frame, then intervening unsnoozed frame -> row MUST stay snoozed!
    host.send_state_frame(json!({
        "inboxVersion": 6,
        "sessionWork": snoozed_d1_work,
    }));
    assert!(!host
        .dock_row_keys()
        .contains(&"work-ask:W13:Q13".to_string()));
    host.send_state_frame(json!({
        "inboxVersion": 7,
        "sessionWork": work_payload(vec![work_item_with_ask(
            13,
            "Snooze race",
            "Q13",
            "2026-12-20T10:00:00Z",
            true,
        )]),
    }));
    assert!(
        !host
            .dock_row_keys()
            .contains(&"work-ask:W13:Q13".to_string()),
        "intervening Unsnooze frame must not expose row after newer Snooze D2"
    );

    // 5) Superseded ping Read (A) -> Undo (B) -> Read (C): A failing later must NOT unmark C.
    host.send_state_frame(json!({
        "inboxVersion": 8,
        "sessionWork": work_payload(vec![work_item_with_ask(
            14,
            "Ping owner race",
            "Q14",
            "2026-12-20T10:00:00Z",
            true,
        )]),
    }));
    host.clear_rpcs();
    assert_eq!(host.ping_count(), 1);
    host.action(json!({
        "type": "markAllInboxRead",
        "undo": true,
        "pageIds": [],
        "todoTags": [],
        "statusIds": [],
        "pingKeys": ["work-ask:W14:Q14"],
    }));
    let read_a = host.pending_rpcs.remove(0).0;
    assert_eq!(host.ping_count(), 0);
    host.action(json!({ "type": "undoMarkAllInboxRead" }));
    let undo_b = host.pending_rpcs.remove(0).0;
    assert_eq!(host.ping_count(), 1);
    host.action(json!({
        "type": "inboxPings",
        "op": "read",
        "keys": ["work-ask:W14:Q14"],
    }));
    let read_c = host.pending_rpcs.remove(0).0;
    assert_eq!(host.ping_count(), 0);
    // B and C succeed while A fails late -> key stays read (ping_count stays 0)!
    host.settle_rpc_ok(undo_b, json!({ "ok": true }));
    host.settle_rpc_ok(read_c, json!({ "ok": true }));
    host.settle_rpc_err(read_a, Some("error"), "Late timeout on A");
    assert_eq!(
        host.ping_count(),
        0,
        "superseded earlier pingsRead failure must not roll back newer pingsRead mark"
    );
}

/// Snooze with no end or a custom end: the row says so, waits as long as it was told (never on a
/// timer for Indefinite), an end that has passed is refused, and an item snoozed with an older
/// length keeps its end.
#[test]
fn snooze_lengths_indefinite_custom_and_old_ones() {
    const DAY: i64 = 86_400_000;
    let key = "work-ask:W1:Q1".to_string();
    let ask = || work_item_with_ask(1, "Review notes", "Q1", "2026-11-10T10:00:00Z", true);
    let fresh = || {
        let mut host = TestHost::new("local");
        host.send_snapshot_frame(
            1,
            Some("agent-1"),
            json!({ "inboxVersion": 1, "sessionWork": work_payload(vec![ask()]) }),
        );
        host.clear_rpcs();
        host
    };
    let command = |length: Value| {
        let mut command =
            json!({ "type": "snoozeWorkAsk", "key": "work-ask:W1:Q1", "item": "W1", "ask": "Q1" });
        for (name, value) in length.as_object().unwrap() {
            command[name] = value.clone();
        }
        command
    };

    // The lengths the row offers, in order.
    let host = fresh();
    let row = &host.work_dock()["rows"][0];
    let labels: Vec<_> = row["snooze"]
        .as_array()
        .expect("snooze lengths")
        .iter()
        .map(|choice| choice["label"].as_str().unwrap_or("-").to_string())
        .collect();
    assert_eq!(labels, ["1 hour", "1 day", "Indefinite", "-", "Custom…"]);

    // Indefinite: told to gxserver as such, and still there two years on.
    let mut host = fresh();
    host.action(command(json!({ "snoozeIndefinite": true })));
    assert_eq!(host.all_rpcs[0].2["snoozeIndefinite"], json!(true));
    assert_eq!(
        host.all_rpcs[0].2["hours"],
        json!(336),
        "for an older gxserver"
    );
    assert_eq!(host.snoozed_row_keys(), vec![key.clone()]);
    assert_eq!(
        host.work_dock()["snoozed"][0]["age"],
        json!("Indefinitely"),
        "{}",
        host.work_dock()["snoozed"][0]
    );
    let mut stored = ask();
    stored["asks"][0]["snoozedUntil"] = json!("2200-01-01T00:00:00.000Z");
    let request = host.pending_rpcs[0].0;
    host.settle_rpc_ok(request, json!({}));
    host.send_state_frame(json!({ "inboxVersion": 2, "sessionWork": work_payload(vec![stored]) }));
    host.now_ms += (730 * DAY) as f64;
    host.drive(Event::Tick);
    assert_eq!(host.snoozed_row_keys(), vec![key.clone()]);
    assert_eq!(host.ping_count(), 0);
    // And brought back by hand.
    host.action(json!({ "type": "unsnoozeWorkAsk", "key": key, "item": "W1", "ask": "Q1" }));
    assert_eq!(host.dock_row_keys(), vec![key.clone()]);

    // A custom end goes out as picked; one in the past sends nothing and says why.
    let mut host = fresh();
    host.action(command(json!({ "snoozeUntil": T0 + 3 * DAY })));
    assert_eq!(host.all_rpcs[0].2["snoozeUntil"], json!(T0 + 3 * DAY));
    assert_eq!(host.snoozed_row_keys(), vec![key.clone()]);
    let mut host = fresh();
    host.action(command(json!({ "snoozeUntil": T0 - 60_000 })));
    assert!(host.all_rpcs.is_empty());
    assert_eq!(host.dock_row_keys(), vec![key.clone()]);
    assert!(host.toasts.iter().any(|(level, _)| level == "error"));

    // Snoozed for a week before the update: still out until its own end, then back.
    let mut host = fresh();
    let mut week = ask();
    week["asks"][0]["snoozedUntil"] = json!("2026-11-18T00:00:00Z");
    let week = work_payload(vec![week]);
    host.send_state_frame(json!({ "inboxVersion": 2, "sessionWork": week }));
    host.now_ms += (6 * DAY) as f64;
    host.drive(Event::Tick);
    assert_eq!(host.snoozed_row_keys(), vec![key.clone()]);
    host.now_ms += (2 * DAY) as f64;
    host.drive(Event::Tick);
    assert_eq!(host.dock_row_keys(), vec![key]);
}

/// A page whose questions carry no Q tags, as gxserver lists it (`untaggedQuestions`).
fn untagged_question_page(id: &str, status: &str) -> Value {
    let mut page = page_resource(id, "Ghostex 14.1.0 warnings", status, false);
    page["tags"] = json!([]);
    page["untaggedQuestions"] = json!(true);
    page
}

/// A page that asks stays in Pings when it is opened, when picks are saved but not sent and when
/// its work item is finished, also when its questions have no Q tags; only sending it takes it
/// out. An opened mark from when it was filed as a page that asks nothing does not hold it back.
#[test]
fn an_opened_page_with_unsent_answers_stays_in_pings() {
    for (page, tagged) in [
        (untagged_question_page("page-warnings", "waiting"), false),
        (
            page_resource("page-warnings", "Ghostex 14.1.0 warnings", "waiting", false),
            true,
        ),
    ] {
        let key = "dock-questions:page-warnings".to_string();
        let mut host = TestHost::new("local");
        host.send_snapshot_frame(
            1,
            Some("agent-sess-1"),
            json!({ "inboxVersion": 1, "resourceIndex": [page.clone()] }),
        );
        assert_eq!(host.dock_row_keys(), vec![key.clone()], "tagged: {tagged}");
        assert_eq!(host.ping_count(), 1);
        assert!(host.status_row_keys().is_empty());

        // Opened from its row, its card or a link.
        host.clear_rpcs();
        host.action(json!({
            "type": "pageOpened",
            "pageId": "http://127.0.0.1:58931/visual/page-warnings",
        }));
        assert!(
            host.all_rpcs
                .iter()
                .all(|rpc| rpc.2["kind"] != "pageOpened"),
            "opening a page that asks is not reading a status"
        );
        // A client from before kept it as opened; the work item it came with is finished.
        host.send_state_frame(json!({
            "inboxVersion": 2,
            "resourceIndex": [page.clone()],
            "openedPageIds": ["page-warnings"],
            "sessionWork": work_payload(vec![]),
        }));
        assert_eq!(host.dock_row_keys(), vec![key.clone()], "tagged: {tagged}");
        assert_eq!(host.ping_count(), 1);
        assert!(host.work_dock()["recent"]
            .to_string()
            .find("page-warnings")
            .is_none());
        assert_eq!(host.work_dock()["catchUpButton"]["count"].as_u64(), Some(1));

        // Sent: it leaves.
        let mut sent = page.clone();
        sent["status"] = json!("answered");
        host.send_state_frame(json!({ "inboxVersion": 3, "resourceIndex": [sent] }));
        assert!(host.dock_row_keys().is_empty());
        assert_eq!(host.ping_count(), 0);
    }
}

/// A page that asks nothing is still a status, with or without its mark.
#[test]
fn a_page_that_asks_nothing_stays_out_of_pings() {
    let mut unmarked = page_resource("page-report", "Report", "waiting", true);
    unmarked["awaitsSeen"] = json!(false);
    for page in [
        page_resource("page-report", "Report", "waiting", true),
        unmarked,
    ] {
        let mut host = TestHost::new("local");
        host.send_snapshot_frame(
            1,
            Some("agent-sess-1"),
            json!({ "inboxVersion": 1, "resourceIndex": [page] }),
        );
        assert!(host.dock_row_keys().is_empty());
        assert_eq!(host.ping_count(), 0);
        assert_eq!(host.status_row_keys().len(), 1);
    }
}

/// Who asked is settled at the press, and saying the same on a page twice is one message.
#[test]
fn card_answers_stay_one_message_in_the_chat_they_belong_to() {
    let mut asked = work_payload(vec![
        work_item_with_ask(1, "Task A", "Q1", "2026-12-20T10:00:00Z", true),
        work_item_with_ask(2, "Task B", "Q2", "2026-12-20T10:01:00Z", true),
    ]);
    asked["work"]["items"][0]["asks"][0]["fromThread"] =
        json!({ "projectId": "proj-2", "sessionId": "thread-1" });
    let frame = |work: &Value| {
        json!({
            "inboxVersion": 1,
            "sessionWork": work,
            "resourceIndex": [page_resource("page-q", "Colours", "waiting", false)],
        })
    };
    let answer = |item: &str, tag: &str| {
        json!({
            "type": "coordinatorBoardAnswer", "op": "reply", "key": format!("work-ask:{item}:{tag}"),
            "item": item, "ask": tag, "label": "Yes", "text": format!("{item} {tag}: Yes"),
        })
    };
    let mut host = TestHost::new("local");
    host.send_snapshot_frame(1, Some("agent-1"), frame(&asked));
    host.clear_rpcs();
    host.action(answer("W1", "Q1"));
    // The other chat's card closes before gxserver has answered, then a card of this chat is
    // answered.
    let mut closed = asked.clone();
    closed["work"]["items"].as_array_mut().unwrap().remove(0);
    host.send_snapshot_frame(1, Some("agent-1"), frame(&closed));
    host.action(answer("W2", "Q2"));
    assert_eq!(host.user_messages(), vec!["W2 Q2: Yes"]);

    let mut host = TestHost::new("local");
    host.send_snapshot_frame(1, Some("agent-1"), frame(&asked));
    host.clear_rpcs();
    let page = json!({
        "type": "questionsReply", "id": "page-q", "text": "Colours (Q1): Use blue", "reply": "Use blue",
    });
    host.action(page.clone());
    let sent = host.pending_rpcs[0].0;
    host.settle_rpc_ok(sent, json!({}));
    host.action(page);
    assert_eq!(host.user_messages(), vec!["Colours (Q1): Use blue"]);
}

/// A coordinator's Inbox with one thread waiting for an approval of `command`.
fn waiting_thread(key: &str, asked_at: &str, command: &str) -> Value {
    json!({
        "inboxVersion": 1,
        "coordinatorThreads": {
            "isCoordinator": true,
            "threads": [],
            "work": { "items": [], "threads": [], "title": "Work", "topicEditable": false },
            "approvals": [{
                "key": key,
                "kind": "permission",
                "status": "open",
                "askedAt": asked_at,
                "projectId": "proj-1",
                "sessionId": "worker-1",
                "prompt": { "kind": "approval", "tool": "Bash", "summary": command, "toolUseId": key },
            }],
        },
    })
}

/// Autopilot answered first: the late press takes the card away and says so, and a frame made
/// before gxserver noticed does not bring it back.
#[test]
fn a_press_on_an_approval_that_is_over_takes_the_card_away_and_says_how_it_ended() {
    let mut host = TestHost::new("local");
    let listed = waiting_thread("appr-1", "2026-12-24T13:23:55.000Z", "git push");
    host.send_snapshot_frame(1, Some("agent-1"), listed.clone());
    host.clear_rpcs();
    host.action(json!({ "type": "answerRelayedApproval", "key": "appr-1", "choice": 0 }));
    let request = host.pending_rpcs.remove(0).0;
    host.settle_rpc_err(
        request,
        Some("invalidState"),
        "Already allowed by Autopilot.",
    );
    assert_eq!(
        host.toasts,
        vec![(
            "info".to_string(),
            "Already allowed by Autopilot.".to_string()
        )]
    );
    assert_eq!(host.relayed_approvals().as_array().map(Vec::len), Some(0));
    host.send_state_frame(listed);
    assert_eq!(host.relayed_approvals().as_array().map(Vec::len), Some(0));

    // The same command asked again later is a new question.
    host.send_state_frame(waiting_thread(
        "appr-1",
        "2026-12-24T13:40:00.000Z",
        "git push",
    ));
    assert_eq!(host.relayed_approvals()[0]["status"], "open");
}

/// A newer approval took its place: the press says so instead of doing nothing, and what is left
/// to answer is the new command.
#[test]
fn a_press_on_a_replaced_approval_says_so_and_shows_the_new_one() {
    let mut host = TestHost::new("local");
    host.send_snapshot_frame(
        1,
        Some("agent-1"),
        waiting_thread("appr-1", "2026-12-24T13:22:55.000Z", "git push"),
    );
    host.clear_rpcs();
    host.action(json!({ "type": "answerRelayedApproval", "key": "appr-1", "choice": 0 }));
    host.send_state_frame(waiting_thread(
        "appr-2",
        "2026-12-24T13:23:55.000Z",
        "rm -rf build",
    ));
    let request = host.pending_rpcs.remove(0).0;
    let words = "The prompt changed before your answer arrived. Answer the one showing now.";
    host.settle_rpc_err(request, Some("invalidState"), words);
    assert_eq!(host.toasts, vec![("error".to_string(), words.to_string())]);
    let cards = host.relayed_approvals();
    assert_eq!(cards.as_array().map(Vec::len), Some(1));
    assert_eq!(cards[0]["code"], "rm -rf build");
    assert_eq!(cards[0]["status"], "open");
}

/// The short Inbox row says that Autopilot is on it while it decides, and nothing once it left
/// the approval for the user.
#[test]
fn a_waiting_approval_says_when_autopilot_is_deciding() {
    let mut host = TestHost::new("local");
    let mut frame = waiting_thread("appr-1", "2026-12-24T13:22:55.000Z", "git push");
    host.send_snapshot_frame(1, Some("agent-1"), frame.clone());
    assert!(host.relayed_approvals()[0]["autopilot"].is_null());
    for (state, deciding) in [("looking", true), ("supervisor", true), ("wontRun", false)] {
        frame["coordinatorThreads"]["approvals"][0]["autopilot"] =
            json!({ "state": state, "leave": true });
        host.send_state_frame(frame.clone());
        let line = host.relayed_approvals()[0]["autopilot"].clone();
        assert_eq!(line["deciding"], deciding, "{state}: {line}");
    }
}

fn suggestion(id: &str, title: &str) -> Value {
    json!({
        "id": id, "title": title, "kind": "suggestion", "suggestionType": "bug",
        "answerable": true, "replyable": true, "sentAt": "2026-12-28T10:00:00Z",
    })
}

fn queued_row(id: &str, suggestion: &str, title: &str) -> Value {
    json!({
        "id": id, "text": format!("The user queued a suggestion for you to do.\n\n\"{title}\" (Bug, {suggestion})"),
        "state": "queued", "paused": false, "createdAt": "2026-12-28T20:09:13Z",
        "updatedAt": "2026-12-28T20:09:13Z",
        "suggestions": [{ "id": suggestion, "title": title, "suggestionType": "bug", "comment": "" }],
    })
}

/// A coordinator's chat with two suggestions, whose frames never bring news again.
fn host_with_suggestions() -> TestHost {
    let mut host = TestHost::new("far");
    let transport = &mut host.core.state_mut().composer.transport;
    transport.remove_queued_prompt = true;
    transport.update_queued_prompt = true;
    transport.send_queued_prompt = true;
    transport.reorder_queue = true;
    host.send_snapshot_frame(
        1,
        Some("agent-1"),
        json!({
            "inboxVersion": 1, "queue": [], "queueVersion": 1,
            "needsYou": {
                "items": [], "queuesSuggestions": true,
                "statuses": [suggestion("S1", "One"), suggestion("S2", "Two")],
            },
        }),
    );
    host.clear_rpcs();
    host
}

fn queue_rows(host: &TestHost) -> Vec<(String, String)> {
    let queue = queue_prompts(host);
    (queue.iter())
        .map(|row| {
            (
                row["id"].as_str().unwrap().into(),
                row["preview"].as_str().unwrap().into(),
            )
        })
        .collect()
}

fn queue_prompts(host: &TestHost) -> Vec<Value> {
    let document = serde_json::to_value(host.core.document()).unwrap();
    document["queue"]["prompts"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// Every button of a queued suggestion works before gxserver has said a word, and each suggestion is
/// a row of its own (the user, 2026-12-29).
#[test]
fn a_queued_suggestion_has_working_buttons_before_gxserver_answers() {
    let mut host = host_with_suggestions();
    host.action(json!({ "type": "inboxStatuses", "op": "queueAll", "statusIds": ["S1", "S2"] }));
    let shown = [
        ("queueing:s1", "Suggestion: One"),
        ("queueing:s2", "Suggestion: Two"),
    ]
    .map(|(id, preview)| (id.to_string(), preview.to_string()));
    assert_eq!(queue_rows(&host), shown);
    for row in queue_prompts(&host) {
        assert_eq!(row["busy"], false);
        assert_eq!(row["canPause"], true);
    }
    // One after the other, so they stand in the queue as they stood in the list.
    assert_eq!(host.pending_rpcs.len(), 1);
    assert_eq!(host.pending_rpcs[0].2["item"], "S1");
    assert!(host.pending_rpcs[0].2["undoMs"].as_i64().unwrap() > 0);

    // Send now waits for the row, Take back does not.
    host.action(json!({ "type": "sendQueue", "promptId": "queueing:s1" }));
    host.action(json!({ "type": "removeQueue", "promptId": "queueing:s2" }));
    assert_eq!(queue_rows(&host).len(), 1);

    let first = host.pending_rpcs[0].0;
    host.settle_rpc_ok(
        first,
        json!({ "item": "S1", "seen": true, "queueVersion": 2, "queue": [queued_row("Q1", "S1", "One")] }),
    );
    let sent: Vec<_> = (host.all_rpcs.iter())
        .map(|(_, method, params)| (method.clone(), params.clone()))
        .collect();
    assert!(sent.iter().any(|(method, params)| {
        *method == ChatRpcMethod::SendSessionChatQueuedPrompt && params["promptId"] == "Q1"
    }));
    let second = sent
        .iter()
        .position(|(_, params)| params["item"] == "S2" && params["op"] == "do");
    assert!(second.is_some());
    // Its Take back goes once gxserver has it, and only then.
    assert!(!sent.iter().any(|(_, params)| params["op"] == "restore"));
    let second = host
        .pending_rpcs
        .iter()
        .find(|(_, _, params)| params["item"] == "S2")
        .unwrap()
        .0;
    host.settle_rpc_ok(second, json!({ "item": "S2", "seen": true }));
    assert_eq!(host.all_rpcs.last().unwrap().2["op"], "restore");
}

/// Its row is known from the answer alone, and stays away once it left the queue.
#[test]
fn a_queued_suggestion_needs_no_frame() {
    let mut host = host_with_suggestions();
    host.action(json!({ "type": "inboxStatuses", "op": "answer", "id": "S1", "answer": "do" }));
    host.action(json!({ "type": "removeQueue", "promptId": "queueing:s1", "edit": true }));
    assert_eq!(queue_rows(&host).len(), 1);
    let request = host.pending_rpcs[0].0;
    host.settle_rpc_ok(
        request,
        json!({ "item": "S1", "seen": true, "queueVersion": 2, "queue": [queued_row("Q1", "S1", "One")] }),
    );
    let (request, method, params) = host.all_rpcs.last().unwrap().clone();
    assert_eq!(method, ChatRpcMethod::RemoveSessionChatQueuedPrompt);
    assert_eq!(
        (&params["promptId"], &params["edit"]),
        (&json!("Q1"), &json!(true))
    );
    host.settle_rpc_ok(
        request,
        json!({ "queueVersion": 3, "queue": [], "prompt": queued_row("Q1", "S1", "One") }),
    );
    assert!(queue_rows(&host).is_empty());
}

/// A refused Queue it takes its row and the presses on it away again.
#[test]
fn a_refused_queue_it_leaves_no_row() {
    let mut host = host_with_suggestions();
    host.action(json!({ "type": "inboxStatuses", "op": "answer", "id": "S1", "answer": "do" }));
    host.action(json!({ "type": "sendQueue", "promptId": "queueing:s1" }));
    let request = host.pending_rpcs[0].0;
    host.settle_rpc_err(request, Some("error"), "Refused");
    assert!(queue_rows(&host).is_empty());
    assert!(host
        .status_row_keys()
        .contains(&"status-note:S1".to_string()));
    let sent = |(_, method, _): &(u64, ChatRpcMethod, Value)| {
        *method == ChatRpcMethod::SendSessionChatQueuedPrompt
    };
    assert!(!host.all_rpcs.iter().any(sent));
}
