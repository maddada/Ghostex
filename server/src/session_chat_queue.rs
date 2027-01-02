/*
CDXC:SessionChat 2026-08-21:
gxserver owns a per-session queue of prompts the user wrote but does not want
delivered yet, plus the unsent composer draft synced between devices. The wire
contract is `packages/shared/session-chat-queue.ts` and this file is its Rust mirror:
field names, omission semantics, and reorder rules must match it verbatim.

Ownership split:
  - THIS file owns storage, the seven endpoints, and the frame/read carriage.
  - `session_chat_queue_runtime/scheduler.rs` owns the scheduler that releases one row per
    idle window. It reuses `deliver_session_chat_queued_prompt` here so both the
    user's "Send now" and the scheduler travel the same claim → send → settle
    path and cannot double-claim a row.
  - `server.rs` stays dispatch only: it supplies a `SessionChatQueueSender`
    (the internal /api/sendSessionChatMessage path, so the per-session send
    mutex is inherited) and a publisher that broadcasts the state frame.

NAMING COLLISION, READ THIS TWICE: `SessionChatMessage.queued` is a DIFFERENT
thing — it means the agent CLI's OWN internal queue (Claude Code's
`queue-operation` rows) is holding a prompt the user already sent with Enter.
Nothing here ever touches that flag.
*/

use std::{future::Future, pin::Pin, sync::Arc};

use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::{
    domain::{
        repository::kept_session::{
            before_read_transaction, flag_setting, json_setting, read_frame_session,
        },
        DomainRepository, DomainStateError,
    },
    paths::GxserverPaths,
    session_chat_queue_suggestions::{is_held, Entry, QueuedSuggestion},
    storage::open_gxserver_database,
};

/// A queue this long is a runaway client, not a user. Bounded so one session
/// can never grow the state database without limit.
pub const SESSION_CHAT_QUEUE_MAX_PROMPTS: usize = 200;

/// `queuedReason` of a message that goes in right behind its sender's earlier ones.
pub const BEHIND_EARLIER: &str = "behindEarlier";

pub const SESSION_CHAT_QUEUE_STATE_QUEUED: &str = "queued";
pub const SESSION_CHAT_QUEUE_STATE_SENDING: &str = "sending";
pub const SESSION_CHAT_QUEUE_STATE_FAILED: &str = "failed";

/// What a paused row's status chip says, and its tooltip. Worded here so every client, an older
/// phone that has no Pause control included, shows the same chip.
pub(crate) use ghostex_gx_chat_core::composer::queue_press::{
    PAUSED_WAIT_LABEL, PAUSED_WAIT_REASON,
};

/// What a message held back by one that was not sent shows (`held_behind_failed`).
pub(crate) const BEHIND_FAILED_WAIT_REASON: &str =
    "An earlier message wasn’t sent. Retry or remove it to send this one.";
pub(crate) const BEHIND_FAILED_WAIT_LABEL: &str = "Held back";

/// Kept on a `queued` row that was mid-delivery when gxserver went down (`recover_session_chat_queue_after_restart`): the agent may already have it, so its delivery reads the transcript first. Never on the wire.
pub const SESSION_CHAT_QUEUE_RESTART_REASON: &str =
    "gxserver restarted while this prompt was being delivered.";

/// Mirrors `SessionChatQueuedPrompt` in `packages/shared/session-chat-queue.ts`.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionChatQueuedPrompt {
    pub id: String,
    pub text: String,
    pub startup_send: bool,
    /// The queue's own copies of the pictures the message carries (session_chat_queue_attachments.rs).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub image_paths: Vec<String>,
    /// `queued` | `sending` | `failed`.
    pub state: String,
    /// Set only when `state == "failed"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    /// Why a waiting row has not gone out yet: a failed model change, or the scheduler's
    /// reason for a head row that has waited about a minute.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait_reason: Option<String>,
    /// The few words of `wait_reason` the row's status chip shows; the chip's tooltip holds the
    /// sentence (CDXC:SessionChat 2026-11-25 in session_chat_queue_runtime/wait_reason.rs).
    /// Optional on the wire: a client from before it shows the sentence alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait_label: Option<String>,
    /// The message waits for an account and can go in anyway (accounts/limit_hold.rs): its card in
    /// the chat offers Send now. Written only then; a client from before it shows no button.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub send_now: bool,
    /// The message waits for an agent that is slow to start: that agent's name, for the card with
    /// Retry (session_chat_slow_start.rs). A client from before it shows `waitReason`, once there
    /// is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slow_start: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<u64>,
    /// The user paused it (`set_prompt_paused`). Always written, so its presence tells a client
    /// this gxserver can pause rows; a client from before it ignores the field.
    pub paused: bool,
    /// What the user was writing when a tapped answer took its place in the chat box: paused, and
    /// back in the chat box once the answers are sent (gx-chat-core `questions/box_answers.rs`).
    /// Additive; a client from before it shows a paused message.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub comes_back: bool,
    /// The `sendRequestId` it was queued under, on a row queued lately: the chat that drew it before
    /// it was stored knows it by that (session_chat_queue_early.rs).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub send_request_id: Option<String>,
    /// A gxserver restart cut this row's delivery off (`recover_session_chat_queue_after_restart`).
    #[serde(skip)]
    pub after_restart: bool,
    /// Why Ghostex queued this `/compact` (chat_compactions.rs), which the chat then does not show
    /// as a message of the user's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compact_reason: Option<String>,
    /// What an entry of queued suggestions holds (session_chat_queue_suggestions.rs); absent from
    /// a message. A client from before it shows the entry as a message with the same words.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub suggestions: Vec<QueuedSuggestion>,
    /// `text` is the user's own version of the suggestion's message. Additive.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub suggestion_edited: bool,
    /// Until when the Undo of Queue all is offered, on a suggestion only.
    #[serde(skip)]
    pub hold_until: String,
}

impl SessionChatQueuedPrompt {
    /// A suggestion whose Undo is still offered: passed over until then. Worked out when asked,
    /// since the row is kept in memory (session_chat_queue_stored.rs) and that time ends without a
    /// write.
    fn is_held(&self) -> bool {
        is_held(&self.hold_until)
    }

    /// This row with what its `suggestions` column says.
    pub(crate) fn with_entry(mut self, column: Option<String>) -> Self {
        if let Some(entry) = Entry::decode(column) {
            self.suggestions = entry.items;
            self.suggestion_edited = entry.edited;
            self.hold_until = entry.hold_until;
        }
        self
    }
}

/// What a waiting row shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct QueueWait {
    /// The full sentence and the status chip's short label.
    pub words: Option<(String, String)>,
    pub send_now: bool,
    pub slow_start: Option<String>,
}

/// The waiting reasons the scheduler shows, by prompt id. In memory only: a reason is a reading
/// of the live session, and the scheduler states it again within a minute of a restart.
static QUEUE_WAIT_REASONS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, QueueWait>>,
> = std::sync::LazyLock::new(Default::default);

/// Sets or clears the waiting reason shown on `prompt_id`; answers whether it changed, so the
/// caller republishes the queue only then.
pub(crate) fn set_queue_wait_reason(prompt_id: &str, reason: Option<QueueWait>) -> bool {
    let Ok(mut reasons) = QUEUE_WAIT_REASONS.lock() else {
        return false;
    };
    match reason {
        Some(reason) if reasons.get(prompt_id) != Some(&reason) => {
            reasons.insert(prompt_id.to_string(), reason);
            true
        }
        None => reasons.remove(prompt_id).is_some(),
        _ => false,
    }
}

/// Forgets the reasons of rows that are no longer waiting.
pub(crate) fn retain_queue_wait_reasons(keep: impl Fn(&str) -> bool) {
    if let Ok(mut reasons) = QUEUE_WAIT_REASONS.lock() {
        reasons.retain(|prompt_id, _| keep(prompt_id));
    }
}

fn queue_wait_reason(prompt_id: &str) -> Option<QueueWait> {
    QUEUE_WAIT_REASONS
        .lock()
        .ok()
        .and_then(|reasons| reasons.get(prompt_id).cloned())
}

/// Mirrors `SessionChatDraft` in `packages/shared/session-chat-queue.ts`.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionChatDraft {
    pub parked: bool,
    pub content: String,
    pub updated_at: String,
    pub origin_client_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<crate::session_chat_draft_versions::DraftVersion>,
    pub consumed_drafts: Vec<crate::session_chat_draft_versions::DraftVersion>,
    pub delivered_drafts: Vec<crate::session_chat_delivered_drafts::DeliveredDraft>,
}

/*
CDXC:SessionChat 2026-08-21:
`queue` and `draft` ride readSessionChat results and the snapshot / replaced /
state frames, never `appended`. Their omission semantics differ:

  queue — PRESENT (even empty) is the daemon capability probe, so this daemon
    always emits it. A client that never sees it hides every queue control.
  draft — OMITTED means "unchanged / none on the server", NOT cleared. A draft
    is cleared by writing an explicit empty `content`, which stores a row with
    an empty string and is therefore still emitted.
*/
#[derive(Clone, Debug, Default)]
pub struct SessionChatQueueSnapshot {
    pub queue: Vec<SessionChatQueuedPrompt>,
    pub queue_version: Option<u64>,
    /// Monotonic per-session Inbox mutation version captured before reading snapshot DB state.
    pub inbox_version: Option<u64>,
    pub draft: Option<SessionChatDraft>,
    pub account_switch: Option<Value>,
    /// A switch to another account waiting for the agent's task to finish, or one that could not
    /// happen (accounts/queued_switch.rs).
    pub account_switch_queued: Option<Value>,
    /// The retry after a connection or server error (accounts/api_errors.rs `chat_state`).
    pub api_retry: Option<Value>,
    pub async_questions_since: Option<i64>,
    /// When the session was forked from another (`session_chat_open_questions::forked_at`).
    pub forked_at: Option<i64>,
    /// When gxserver restarted this session's agent after its Native host died mid-turn, oldest
    /// first (`session_chat_agent_restarts::read_agent_restarted_at`).
    pub agent_restarted_at: Vec<i64>,
    /// How this chat's secret requests ended, oldest first (secret_requests/lines.rs).
    pub secret_lines: Vec<ghostex_gx_protocol::SecretLine>,
    /// What the chat's threads sent to its Inbox, oldest first (inbox_deliveries.rs).
    pub inbox_deliveries: std::sync::Arc<Vec<ghostex_gx_protocol::InboxDelivery>>,
    pub inbox_deliveries_digest: u64,
    pub retired_async_question_ids: Vec<String>,
    /// The question forms and pages put off "For later" (`session_chat_open_questions::read_later_ids`).
    pub later_question_ids: Vec<String>,
    /// When each snoozed one of them comes back (`session_chat_open_questions::read_later_until`).
    pub later_question_until: Value,
    /// The modes this session's agent cannot use (session_chat_mode_availability.rs).
    pub unavailable_modes: Vec<ghostex_gx_protocol::UnavailableMode>,
    /// The retired Mode menu "Claude in Chrome" switch, always "not offered" so a chat that saved
    /// it shown hides it, and older phones never draw it (acp/claude_chrome.rs: Settings decides).
    pub claude_chrome: ghostex_gx_protocol::ClaudeChromeSwitch,
    /// A connectors reload waiting for the reply to end (connectors/reload/).
    pub connectors_reload: ghostex_gx_protocol::ConnectorsReload,
    /// True while this session runs in Non-CLI (ACP) mode.
    pub non_cli_mode: bool,
    /// True while a Terminal -> Native switch is queued until the active reply ends (`Q4771`).
    pub switch_to_native_queued: bool,
    /// What that queued switch waits on (`"reply"`, `"background"` or `"answer"`,
    /// acp/channel.rs `SwitchWait`); `None` while none is queued.
    pub switch_to_native_wait: Option<&'static str>,
    /// The question forms and pages the user removed without answering (`session_chat_open_questions::read_removed_ids`).
    pub removed_question_ids: Vec<String>,
    /// The pages their agent retired (`visual_pages::retired_page_ids`).
    pub retired_page_ids: Vec<String>,
    /// The pages starred in this chat (`session_chat_open_questions::read_starred_page_ids`).
    pub starred_page_ids: Vec<String>,
    /// The forms and pages back from a snooze, drawn as reminders
    /// (`session_chat_open_questions::read_reminded_ids`).
    pub reminded_question_ids: Vec<String>,
    /// The pages opened that wait only to be seen (`session_chat_open_questions::read_opened_page_ids`).
    pub opened_page_ids: Vec<String>,
    /// The Inbox's pings marked read (`session_chat_open_questions::read_read_ping_keys`).
    pub read_ping_keys: Vec<String>,
    /// The session's resource index (`session_chat_resources::frame_index`), set only where a
    /// frame or read result is built (`with_resource_index`): the list is large and the snapshot
    /// is read in many places that never send it.
    pub resource_index: std::sync::Arc<Vec<Value>>,
    /// A digest of `resource_index` (set with it), so the long poll's fingerprint moves when this
    /// session's index changes, and not when another session's does.
    pub resource_digest: u64,
    pub pending_model_selection: Option<crate::session_chat_model_selection::PendingModelSelection>,
    /// A new coordinator's first message, waiting for Start (session_chat_first_message.rs).
    pub first_message: Option<crate::session_chat_first_message::FirstMessage>,
}

impl SessionChatQueueSnapshot {
    /// Writes `queue` (always) and `draft` (only when stored) onto a frame or
    /// read result.
    pub fn insert_into(&self, target: &mut Map<String, Value>) {
        // CDXC:SessionChat 2026-09-17 SEE-ALSO:
        // session_chat_async_questions.rs owns question expiry; carry its resume boundary on every snapshot and state frame, including a first subscription without a read request.
        target.insert(
            "retiredAsyncQuestionIds".to_string(),
            json!(self.retired_async_question_ids),
        );
        target.insert(
            "asyncQuestionsSince".to_string(),
            json!(self.async_questions_since),
        );
        target.insert("forkedAt".to_string(), json!(self.forked_at));
        target.insert(
            "agentRestartedAt".to_string(),
            json!(self.agent_restarted_at),
        );
        target.insert("secretLines".to_string(), json!(self.secret_lines));
        target.insert("inboxDeliveries".to_string(), json!(*self.inbox_deliveries));
        target.insert(
            "laterQuestionIds".to_string(),
            json!(self.later_question_ids),
        );
        target.insert(
            "laterQuestionUntil".to_string(),
            self.later_question_until.clone(),
        );
        target.insert(
            "unavailableModes".to_string(),
            json!(self.unavailable_modes),
        );
        target.insert("claudeChrome".to_string(), json!(self.claude_chrome));
        target.insert(
            "connectorsReload".to_string(),
            json!(self.connectors_reload),
        );
        target.insert("nonCliMode".to_string(), json!(self.non_cli_mode));
        // This gxserver turns quote pills into plain quotes before the agent gets them
        // (`quote_pills::expand_quote_pills` in session_chat_queue_runtime/send.rs and
        // accounts/api_errors.rs), so the chat may put pills in the chat box. An older gxserver
        // never writes it, and its chats keep plain quotes (CDXC:SessionChat 2026-11-28 WHY on
        // gx-chat-core `quote_draft_text`).
        target.insert("quotePills".to_string(), json!(true));
        // This gxserver honours `paused: true` on `queueSessionChatPrompt` (Stash, Q3826) and
        // preserves queued `imagePaths` when removed with `edit: true`. Older gxservers omit it.
        target.insert("queuePaused".to_string(), json!(true));
        target.insert(
            "switchToNativeQueued".to_string(),
            json!(self.switch_to_native_queued),
        );
        target.insert(
            "switchToNativeWait".to_string(),
            json!(self.switch_to_native_wait),
        );
        target.insert(
            "removedQuestionIds".to_string(),
            json!(self.removed_question_ids),
        );
        target.insert("retiredPageIds".to_string(), json!(self.retired_page_ids));
        target.insert("starredPageIds".to_string(), json!(self.starred_page_ids));
        target.insert(
            "remindedQuestionIds".to_string(),
            json!(self.reminded_question_ids),
        );
        target.insert("openedPageIds".to_string(), json!(self.opened_page_ids));
        target.insert("readPingKeys".to_string(), json!(self.read_ping_keys));
        if !self.resource_index.is_empty() {
            target.insert("resourceIndex".to_string(), json!(*self.resource_index));
        }
        target.insert(
            "accountSwitch".to_string(),
            self.account_switch.clone().unwrap_or(Value::Null),
        );
        // New and optional: chat cores before 2026-12-12 (phones on 11.2.1 and later included)
        // ignore it, and an older gxserver never writes it.
        target.insert(
            "accountSwitchQueued".to_string(),
            self.account_switch_queued.clone().unwrap_or(Value::Null),
        );
        target.insert(
            "apiRetry".to_string(),
            self.api_retry.clone().unwrap_or(Value::Null),
        );
        target.insert(
            "pendingModelSelection".to_string(),
            serde_json::to_value(&self.pending_model_selection).unwrap_or(Value::Null),
        );
        target.insert(
            "firstMessage".to_string(),
            serde_json::to_value(&self.first_message).unwrap_or(Value::Null),
        );
        // CDXC:ChatImport 2026-12-05: a continued imported chat's first message is queued with
        // the handover's lead-in before the user's words (chat_import/continued.rs); its bubble
        // shows only their words, as the transcript row does, so the two match once delivered.
        let queue: Vec<SessionChatQueuedPrompt> = self
            .queue
            .iter()
            .filter_map(|prompt| {
                let mut prompt = prompt.clone();
                if let Some(words) = crate::chat_import::continued::without_lead_in(&prompt.text) {
                    prompt.text = words;
                }
                // Only the chat copy changes. The queue delivers the original bytes.
                if let Some(words) =
                    ghostex_gx_chat_core::session::appended_notes::without_system_blocks(
                        &prompt.text,
                    )
                {
                    if words.is_empty() && prompt.image_paths.is_empty() {
                        return None;
                    }
                    prompt.text = words;
                }
                Some(prompt)
            })
            .collect();
        target.insert(
            "queue".to_string(),
            serde_json::to_value(&queue).unwrap_or_else(|_| Value::Array(Vec::new())),
        );
        if let Some(queue_version) = self.queue_version {
            target.insert("queueVersion".to_string(), json!(queue_version));
        }
        if let Some(inbox_version) = self.inbox_version {
            target.insert("inboxVersion".to_string(), json!(inbox_version));
        }
        if let Some(draft) = self.draft.as_ref() {
            if let Ok(value) = serde_json::to_value(draft) {
                target.insert("draft".to_string(), value);
            }
        }
    }

    /*
    The long-poll fingerprint contribution. Ghostex mobile has no /api/events
    socket: it synthesizes frames from long-polled readSessionChat results, so
    a queue or draft change that does not move the fingerprint is a change the
    phone NEVER sees. Fold every field a client renders — id, order, state,
    text and error all reach the row strip.
    */
    pub fn revision(&self) -> String {
        let mut revision = serde_json::to_string(&self.pending_model_selection).unwrap_or_default();
        revision.push_str(&serde_json::to_string(&self.first_message).unwrap_or_default());
        revision.push_str(&serde_json::to_string(&self.account_switch).unwrap_or_default());
        revision.push_str(&serde_json::to_string(&self.account_switch_queued).unwrap_or_default());
        revision.push_str(&serde_json::to_string(&self.api_retry).unwrap_or_default());
        revision.push_str(&serde_json::to_string(&self.async_questions_since).unwrap_or_default());
        revision.push_str(&serde_json::to_string(&self.forked_at).unwrap_or_default());
        revision.push_str(&serde_json::to_string(&self.agent_restarted_at).unwrap_or_default());
        revision.push_str(&serde_json::to_string(&self.secret_lines).unwrap_or_default());
        revision.push_str(&format!("d{}", self.inbox_deliveries_digest));
        revision
            .push_str(&serde_json::to_string(&self.retired_async_question_ids).unwrap_or_default());
        revision.push_str(&serde_json::to_string(&self.later_question_ids).unwrap_or_default());
        revision.push_str(&serde_json::to_string(&self.later_question_until).unwrap_or_default());
        revision.push_str(&serde_json::to_string(&self.unavailable_modes).unwrap_or_default());
        revision.push_str(&serde_json::to_string(&self.claude_chrome).unwrap_or_default());
        revision.push_str(if self.connectors_reload.pending {
            "|connectorsReload:1"
        } else {
            "|connectorsReload:0"
        });
        revision.push_str(if self.non_cli_mode {
            "|nonCli:1"
        } else {
            "|nonCli:0"
        });
        revision.push_str(if self.switch_to_native_queued {
            "|swNative:1"
        } else {
            "|swNative:0"
        });
        revision.push_str(self.switch_to_native_wait.unwrap_or_default());
        revision.push_str(&serde_json::to_string(&self.removed_question_ids).unwrap_or_default());
        revision.push_str(&serde_json::to_string(&self.retired_page_ids).unwrap_or_default());
        revision.push_str(&serde_json::to_string(&self.starred_page_ids).unwrap_or_default());
        revision.push_str(&serde_json::to_string(&self.reminded_question_ids).unwrap_or_default());
        revision.push_str(&serde_json::to_string(&self.opened_page_ids).unwrap_or_default());
        revision.push_str(&serde_json::to_string(&self.read_ping_keys).unwrap_or_default());
        revision.push_str(&self.resource_digest.to_string());
        if let Some(queue_version) = self.queue_version {
            revision.push(':');
            revision.push_str(&queue_version.to_string());
        }
        for prompt in &self.queue {
            revision.push_str(&prompt.id);
            revision.push(':');
            revision.push_str(&prompt.state);
            revision.push_str(if prompt.startup_send {
                ":startup"
            } else {
                ":queue"
            });
            revision.push(':');
            revision.push_str(&prompt.updated_at);
            revision.push(':');
            revision.push_str(prompt.error_message.as_deref().unwrap_or(""));
            revision.push(':');
            revision.push_str(prompt.wait_reason.as_deref().unwrap_or(""));
            revision.push_str(if prompt.slow_start.is_some() {
                ":slow"
            } else {
                ""
            });
            revision.push_str(if prompt.paused { ":paused" } else { "" });
            revision.push('|');
        }
        revision.push('#');
        if let Some(draft) = self.draft.as_ref() {
            revision.push_str(&draft.updated_at);
            revision.push(':');
            revision.push_str(&draft.origin_client_id);
            revision.push_str(&serde_json::to_string(&draft.version).unwrap_or_default());
            revision.push_str(&serde_json::to_string(&draft.consumed_drafts).unwrap_or_default());
            revision.push_str(&serde_json::to_string(&draft.delivered_drafts).unwrap_or_default());
        }
        revision
    }

    /*
    CDXC:SessionChat 2026-08-21-b:
    The badge count is EVERY row, `failed` included. Excluding failed rows made
    the one state that needs the user act invisible everywhere outside the chat
    view: a queue stalled behind a failed head published no count at all, so a
    dead queue looked exactly like no queue. `failed_count` rides alongside so a
    client can colour the same badge red without a second field per row, and so
    anything that means "work is still coming" (Auto Sleep) can subtract it
    instead of guessing.
    */
    pub fn queued_count(&self) -> usize {
        self.queue.len()
    }

    pub fn failed_count(&self) -> usize {
        self.queue
            .iter()
            .filter(|prompt| prompt.state == SESSION_CHAT_QUEUE_STATE_FAILED)
            .count()
    }

    /// The row the scheduler would deliver next, or `None` when the queue is
    /// empty, a row is `sending`, or every waiting row is held back.
    ///
    /// CDXC:SessionChat 2026-12-24 WHY: a row marked Not sent is passed over instead of blocking the rows behind it. A startup send (a message the chat already shows as sent) always was (2026-10-12); a row queued for the next stop blocked everything after it, and on 2026-12-24 one cut off by a gxserver restart held seven for ten hours, five of them the user's Inbox answers, which the Inbox showed as answered. Only what the user queued themselves for the next stop still waits, behind another message of theirs that failed: "now commit it" must not go in without the work before it, and the row says so (`held_behind_failed`). Retry puts the failed row back in its old place, ahead of the rest.
    ///
    /// CDXC:SessionChat 2026-12-12 DECISION: User: "let me please pause sending a queued item so it stays bottom of queue". A paused row is passed over: it never sends on its own, only through its own Send now, and it sits below every row that is not paused (`settle_paused_order`).
    pub fn deliverable_head(&self) -> Option<&SessionChatQueuedPrompt> {
        self.queue
            .iter()
            .enumerate()
            .find(|(at, prompt)| {
                !prompt.paused
                    && !prompt.is_held()
                    && prompt.state != SESSION_CHAT_QUEUE_STATE_FAILED
                    && !held_behind_failed(&self.queue, *at)
            })
            .map(|(_, prompt)| prompt)
            .filter(|prompt| prompt.state == SESSION_CHAT_QUEUE_STATE_QUEUED)
    }

    /// The first message that may go into a running turn, for when the row in front waits for that
    /// turn's end: it was not deferred on purpose, so it does not wait behind one that was.
    pub(crate) fn mid_turn_head(&self) -> Option<&SessionChatQueuedPrompt> {
        if self
            .queue
            .iter()
            .any(|row| row.state == SESSION_CHAT_QUEUE_STATE_SENDING)
        {
            return None;
        }
        self.queue
            .iter()
            .find(|prompt| {
                prompt.startup_send
                    && !prompt.paused
                    && !prompt.is_held()
                    && prompt.state != SESSION_CHAT_QUEUE_STATE_FAILED
            })
            .filter(|prompt| prompt.state == SESSION_CHAT_QUEUE_STATE_QUEUED)
    }
}

/// Whether the waiting row at `at` is held back because an earlier message of the same kind, one the user queued for the next stop, was not sent (CDXC:SessionChat 2026-12-24 on `deliverable_head`).
fn held_behind_failed(queue: &[SessionChatQueuedPrompt], at: usize) -> bool {
    let row = &queue[at];
    row.state == SESSION_CHAT_QUEUE_STATE_QUEUED
        && !row.paused
        && queue[..at].iter().any(|earlier| {
            earlier.state == SESSION_CHAT_QUEUE_STATE_FAILED && !stands_alone(earlier)
        })
        && !stands_alone(row)
}

/// Whether `text` answers a question by its tag, or a form or page.
fn is_answer(text: &str) -> bool {
    crate::coordinators::answers_question(text)
        || !ghostex_gx_chat_core::transcript::page_answers::answers_page_ids(text).is_empty()
}

/// Whether a row means the same whatever came before it: a message sent rather than queued for the next stop, an answer to a question (from the Inbox, a work item, a form or a page), a message from another agent, the suggestions the user queued, or a note of Ghostex's own.
fn stands_alone(row: &SessionChatQueuedPrompt) -> bool {
    use ghostex_gx_chat_core::transcript::internal_wake;
    row.startup_send
        || !row.suggestions.is_empty()
        || is_answer(&row.text)
        || crate::session_chat_queue_undelivered::agent_message_reply_to(&row.text).is_some()
        || internal_wake::is_internal_coordinator_wake_text(&row.text)
        || row.text.trim_start().starts_with("<ghostex-")
}

/*
Delivery injection. server.rs owns the only implementation: it routes into the
same internals `/api/sendSessionChatMessage` uses, so a queued prompt inherits
the per-session send mutex and cannot interleave with a Delayed Send or a
message the user typed. The queue module (and the scheduler) therefore never
learns about AppState, zmx names, or the send watchdog.
*/
/// Takes the row's text and its pictures.
pub type SessionChatQueueSender = Arc<
    dyn Fn(
            String,
            Vec<String>,
        ) -> Pin<Box<dyn Future<Output = Result<(), DomainStateError>> + Send>>
        + Send
        + Sync,
>;

/// Builds a sender for one `(projectId, sessionId)`. The scheduler holds the
/// factory because it delivers for whichever session becomes ready.
pub type SessionChatQueueSenderFactory =
    Arc<dyn Fn(&str, &str) -> SessionChatQueueSender + Send + Sync>;

/// Broadcasts a `sessionChatState` frame carrying the session's current queue
/// and draft. server.rs owns the only implementation.
pub type SessionChatQueuePublisher = Arc<dyn Fn() + Send + Sync>;

pub type SessionChatQueuePublisherFactory =
    Arc<dyn Fn(&str, &str) -> SessionChatQueuePublisher + Send + Sync>;

/// What one endpoint call produced. `broadcast` is false only for pure reads,
/// so every mutation reaches the session's other clients.
pub struct SessionChatQueueEndpointResult {
    pub value: Value,
    pub project_id: String,
    pub session_id: String,
    pub broadcast: bool,
}

/// Outcome of one delivery attempt, shared by "Send now" and the scheduler.
pub struct SessionChatQueueDelivery {
    /// True ⇒ the prompt reached the agent and its row is gone. False ⇒ the
    /// send failed and the row is now `failed` with `error_message`, unless
    /// `held` put it back to `queued`.
    pub sent: bool,
    /// The input box was missing and the caller allowed a hold: the row is
    /// `queued` again, untouched, for the scheduler's next attempt.
    pub held: bool,
    /// The hold was the send's guard refusing to type into a prompt that appeared under it
    /// (session_chat_send/guarded_write.rs): the row waits for the user's answer, which is no
    /// missing input box and spends none of the scheduler's two-minute budget.
    pub held_for_prompt: bool,
    /// The hold was a running Native agent that must finish its current reply first: waits
    /// without spending the missing-input-box budget.
    pub held_for_busy: bool,
    /// A report can go as soon as the user finishes editing in the terminal.
    pub held_for_draft: bool,
    /// The hold was the send's guard finding only a shell in the agent's terminal: the row says
    /// the agent isn't running instead of that its input box is hidden.
    pub held_agent_not_running: bool,
    pub error_message: Option<String>,
    pub snapshot: SessionChatQueueSnapshot,
}

pub fn is_session_chat_queue_endpoint(endpoint_path: &str) -> bool {
    matches!(
        endpoint_path,
        "/api/readSessionChatQueue"
            | "/api/queueSessionChatPrompt"
            | "/api/updateSessionChatQueuedPrompt"
            | "/api/removeSessionChatQueuedPrompt"
            | "/api/reorderSessionChatQueue"
            | "/api/setSessionChatDraft"
            | "/api/acknowledgeSessionChatDraftHandoff"
    )
}

/// Every queue endpoint except `/api/sendSessionChatQueuedPrompt`, which is
/// async because it delivers (see `deliver_session_chat_queued_prompt`).
pub fn handle_session_chat_queue_endpoint(
    paths: &GxserverPaths,
    server_id: &str,
    endpoint_path: &str,
    params: &Map<String, Value>,
) -> Result<SessionChatQueueEndpointResult, DomainStateError> {
    let db = open_gxserver_database(paths).map_err(internal_error)?;
    let (project_id, session_id) = require_target(&db, server_id, params)?;
    let (value, broadcast) = match endpoint_path {
        "/api/acknowledgeSessionChatDraftHandoff" => {
            let id = required_text(params, "handoffId")?;
            crate::session_chat_draft_recovery::acknowledge(&db, &project_id, &session_id, &id)?;
            (json!({ "acknowledged": true }), false)
        }
        "/api/readSessionChatQueue" => {
            let snapshot = read_snapshot(&db, &project_id, &session_id)?;
            (snapshot_value(&snapshot), false)
        }
        "/api/queueSessionChatPrompt" => {
            // Never queued for a coordinator's thread whose worktree was cleaned up: it can't run
            // (`cleaned_thread_wake_refusal` in work_mode/cleanup.rs).
            if let Some(refusal) = DomainRepository::new(&db, server_id)
                .get_session(&project_id, &session_id)?
                .as_ref()
                .and_then(crate::work_mode::cleaned_thread_wake_refusal)
            {
                return Err(DomainStateError::bad_request(refusal));
            }
            // A suggestion's message the user edited in the chat box is that suggestion still.
            let suggestions = params
                .get("text")
                .and_then(Value::as_str)
                .filter(|text| crate::session_needs_you::names_queued_suggestion(text))
                .map(|_| crate::session_needs_you::write_lock());
            let transaction =
                rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
                    .map_err(sql_error)?;
            let images = crate::session_chat_queue_attachments::requested(params);
            // A message of pictures alone has no text.
            let text = if images.is_empty() {
                required_text(params, "text")?
            } else {
                optional_text(params, "text").unwrap_or_default()
            };
            validate_text(&text)?;
            let version = crate::session_chat_draft_versions::parse(params)?;
            if let Some(version) = version.as_ref() {
                crate::session_chat_draft_versions::require_saved(
                    &transaction,
                    &project_id,
                    &session_id,
                    &text,
                    version,
                )?;
            }
            // A panel can queue its own review while the coordinator wakes. Even identical
            // text in an older client's unversioned draft belongs to the user.
            let draft_before_queue =
                if params.get("preserveDraft").and_then(Value::as_bool) == Some(true) {
                    None
                } else {
                    read_snapshot(&transaction, &project_id, &session_id)?.draft
                };
            let startup_send = params.get("startupSend").and_then(Value::as_bool) == Some(true);
            // The prompt a box session's launch already handed to its agent is answered, not typed again.
            if startup_send
                && crate::agentbox::claim_launch_prompt_echo(
                    &DomainRepository::new(&transaction, server_id),
                    &project_id,
                    &session_id,
                    &text,
                )?
            {
                let prompt = SessionChatQueuedPrompt {
                    id: create_prompt_id(),
                    text: text.clone(),
                    startup_send: true,
                    image_paths: Vec::new(),
                    state: SESSION_CHAT_QUEUE_STATE_QUEUED.to_string(),
                    error_message: None,
                    wait_reason: None,
                    wait_label: None,
                    send_now: false,
                    slow_start: None,
                    created_at: now_iso(),
                    updated_at: now_iso(),
                    version: None,
                    paused: false,
                    comes_back: false,
                    send_request_id: None,
                    compact_reason: None,
                    after_restart: false,
                    suggestions: Vec::new(),
                    suggestion_edited: false,
                    hold_until: String::new(),
                };
                let snapshot = read_snapshot(&transaction, &project_id, &session_id)?;
                let mut value = snapshot_value(&snapshot);
                insert_prompt(&mut value, &prompt);
                transaction.commit().map_err(sql_error)?;
                return Ok(SessionChatQueueEndpointResult {
                    value,
                    broadcast: false,
                    project_id,
                    session_id,
                });
            }
            let prompt = append_prompt(
                Some(paths),
                &transaction,
                &project_id,
                &session_id,
                &text,
                startup_send,
                &images,
                crate::chat_compactions::cause_param(params),
                None,
            )?;
            // CDXC:SessionChat 2026-12-29 WHY: what the user was writing when a tapped answer took
            // its place goes in already paused, in this one transaction. Queued first and paused
            // after, an idle agent could be handed the half-written message in between.
            let kept_for_later = params.get("comesBack").and_then(Value::as_bool) == Some(true);
            let stored = crate::session_chat_queue_early::stored(
                &project_id,
                &session_id,
                params,
                &prompt.id,
            )?;
            if kept_for_later || stored.paused {
                set_prompt_paused(&transaction, &project_id, &session_id, &prompt.id, true)?;
            }
            if kept_for_later {
                set_prompt_comes_back(&transaction, &prompt.id)?;
            }
            let edited_suggestion = suggestions.is_some()
                && !startup_send
                && crate::session_needs_you::queue_edited_suggestion(
                    &transaction,
                    (&project_id, &session_id),
                    &prompt.id,
                    &text,
                )?;
            if let Some(version) = version.as_ref() {
                crate::session_chat_draft_versions::consume_in(
                    &transaction,
                    &project_id,
                    &session_id,
                    version,
                )?;
            } else {
                clear_session_chat_draft_after_send(
                    &transaction,
                    &project_id,
                    &session_id,
                    &text,
                    draft_before_queue.as_ref(),
                )?;
            }
            // The words have left the chat box, so the draft's row takes its name from here.
            if !kept_for_later {
                crate::agents::note_first_message_words(
                    &DomainRepository::new(&transaction, server_id),
                    &project_id,
                    &session_id,
                    &text,
                )?;
            }
            let snapshot = read_snapshot(&transaction, &project_id, &session_id)?;
            let mut value = snapshot_value(&snapshot);
            let enriched = snapshot
                .queue
                .iter()
                .find(|row| row.id == prompt.id)
                .unwrap_or(&prompt);
            insert_prompt(&mut value, enriched);
            transaction.commit().map_err(sql_error)?;
            stored.kept();
            drop(suggestions);
            if edited_suggestion {
                crate::session_needs_you::queued_entry_left(
                    &db,
                    server_id,
                    (&project_id, &session_id),
                );
            }
            if !kept_for_later {
                crate::coordinators::task_wait::cancel(&project_id, &session_id);
            }
            (value, true)
        }
        "/api/updateSessionChatQueuedPrompt"
            if params.get("promptId").is_none() && params.contains_key("sendRequestId") =>
        {
            let paused = (params.get("paused").and_then(Value::as_bool)).ok_or_else(|| {
                DomainStateError::bad_request(
                    "updateSessionChatQueuedPrompt takes only paused with sendRequestId.",
                )
            })?;
            let transaction =
                rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
                    .map_err(sql_error)?;
            let row = crate::session_chat_queue_early::row_for_pause(
                &transaction,
                &project_id,
                &session_id,
                params,
                paused,
            )?;
            // One the agent has, or is getting now, is no error: the queue as it stands says so.
            let mut waits = false;
            if let Some(prompt_id) = row.as_deref() {
                waits = still_waits(&transaction, prompt_id)?;
                if waits {
                    set_prompt_paused(&transaction, &project_id, &session_id, prompt_id, paused)?;
                }
            }
            let snapshot = read_snapshot(&transaction, &project_id, &session_id)?;
            transaction.commit().map_err(sql_error)?;
            (snapshot_value(&snapshot), waits)
        }
        "/api/updateSessionChatQueuedPrompt" => {
            let prompt_id = required_text(params, "promptId")?;
            let text = optional_text(params, "text");
            let expected_text = params
                .get("expectedText")
                .and_then(Value::as_str)
                .map(str::to_string);
            let retry = params.get("retry").and_then(Value::as_bool) == Some(true);
            let transaction =
                rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
                    .map_err(sql_error)?;
            // Pause or Resume alone: the row moves, its text and state stay.
            if let Some(paused) = params.get("paused").and_then(Value::as_bool) {
                set_prompt_paused(&transaction, &project_id, &session_id, &prompt_id, paused)?;
                if text.is_none() && !retry {
                    let snapshot = read_snapshot(&transaction, &project_id, &session_id)?;
                    transaction.commit().map_err(sql_error)?;
                    return Ok(SessionChatQueueEndpointResult {
                        value: snapshot_value(&snapshot),
                        project_id,
                        session_id,
                        broadcast: true,
                    });
                }
            }
            update_prompt(
                &transaction,
                &project_id,
                &session_id,
                &prompt_id,
                text,
                expected_text.as_deref(),
                retry,
            )?;
            let snapshot = read_snapshot(&transaction, &project_id, &session_id)?;
            transaction.commit().map_err(sql_error)?;
            (snapshot_value(&snapshot), true)
        }
        "/api/removeSessionChatQueuedPrompt" => {
            let prompt_id = required_text(params, "promptId")?;
            let entry = if crate::session_chat_queue_suggestions::is_entry(&db, &prompt_id) {
                let how = crate::session_needs_you::EntryLeaves::of(params);
                Some(crate::session_needs_you::remove_queued_entry(
                    &db,
                    server_id,
                    (&project_id, &session_id),
                    &prompt_id,
                    how,
                )?)
            } else {
                None
            };
            let is_edit = params.get("edit").and_then(Value::as_bool) == Some(true);
            let transaction =
                rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
                    .map_err(sql_error)?;
            let mut prompt = match entry {
                Some(entry) => entry,
                None => remove_prompt(&transaction, &project_id, &session_id, &prompt_id)?,
            };
            if is_edit && !prompt.image_paths.is_empty() {
                prompt.image_paths = crate::session_chat_queue_attachments::keep_for_edit(
                    paths,
                    &prompt_id,
                    &prompt.image_paths,
                )?;
            }
            let snapshot = read_snapshot(&transaction, &project_id, &session_id)?;
            transaction.commit().map_err(sql_error)?;
            crate::session_chat_queue_attachments::remove(paths, &prompt_id);
            crate::visual_pages::note_card_request_removed(paths, &prompt.text);
            let mut value = snapshot_value(&snapshot);
            insert_prompt(&mut value, &prompt);
            (value, true)
        }
        "/api/reorderSessionChatQueue" => {
            let prompt_ids = params
                .get("promptIds")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    DomainStateError::bad_request(
                        "reorderSessionChatQueue requires promptIds as an array of row ids.",
                    )
                })?
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>();
            let transaction =
                rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
                    .map_err(sql_error)?;
            reorder_queue(&transaction, &project_id, &session_id, &prompt_ids)?;
            let snapshot = read_snapshot(&transaction, &project_id, &session_id)?;
            transaction.commit().map_err(sql_error)?;
            (snapshot_value(&snapshot), true)
        }
        "/api/setSessionChatDraft" => {
            // An empty `content` is how a draft is CLEARED, so it is valid
            // input and must not be rejected as a missing parameter.
            let content = params
                .get("content")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    DomainStateError::bad_request("setSessionChatDraft requires content.")
                })?
                .to_string();
            let client_id = required_text(params, "clientId")?;
            let logger = crate::logging::GxserverLogger::new(paths.clone());
            let before = read_snapshot(&db, &project_id, &session_id)
                .ok()
                .and_then(|snapshot| snapshot.draft);
            let describe = |draft: &SessionChatDraft| {
                json!({
                    "value": crate::session_chat_draft_diagnostics::fingerprint(&draft.content),
                    "updatedAt": draft.updated_at, "originClientId": draft.origin_client_id,
                })
            };
            crate::session_chat_draft_diagnostics::log(
                &logger,
                "serverSaveBegin",
                &project_id,
                &session_id,
                json!({
                    "clientId": client_id, "incoming": crate::session_chat_draft_diagnostics::fingerprint(&content),
                    "previous": before.as_ref().map(&describe),
                }),
            );
            let version = crate::session_chat_draft_versions::parse(params)?;
            let result = match version.as_ref() {
                Some(version) => crate::session_chat_draft_versions::save(
                    &db,
                    &project_id,
                    &session_id,
                    &client_id,
                    &content,
                    version,
                ),
                None => set_draft(&db, &project_id, &session_id, &content, &client_id),
            };
            crate::session_chat_draft_diagnostics::log(
                &logger,
                "serverSaveSettled",
                &project_id,
                &session_id,
                json!({
                    "clientId": client_id, "accepted": result.is_ok(), "saved": result.as_ref().ok().map(describe),
                }),
            );
            let draft = result?;
            if draft.content == content
                && before
                    .as_ref()
                    .map(|draft| draft.content.as_str())
                    .unwrap_or_default()
                    != content
            {
                crate::session_draft_start::text_changed(
                    &project_id,
                    &session_id,
                    &content,
                    &client_id,
                );
            }
            (
                json!({
                    "draft": serde_json::to_value(&draft).unwrap_or(Value::Null),
                }),
                true,
            )
        }
        _ => {
            return Err(DomainStateError::not_found(format!(
                "{endpoint_path} is not a gxserver session-chat queue endpoint."
            )));
        }
    };
    Ok(SessionChatQueueEndpointResult {
        value,
        project_id,
        session_id,
        broadcast,
    })
}

/// Controls how `deliver_session_chat_queued_prompt` handles missing input boxes and paused rows.
#[derive(Clone, Copy, Debug)]
pub struct SessionChatQueueDeliveryOptions {
    pub hold_when_composer_missing: bool,
    /// True only for manual "Send now" (`/api/sendSessionChatQueuedPrompt`); automatic callers
    /// (the scheduler and account recovery) must never deliver a paused row.
    pub allow_paused: bool,
}

#[derive(Clone, Debug)]
struct ActiveQueuedDelivery {
    project_id: String,
    session_id: String,
    prompt_id: String,
    allow_paused: bool,
    rewind_failure_gen: u64,
}

tokio::task_local! {
    static ACTIVE_QUEUED_DELIVERY: ActiveQueuedDelivery;
}

fn delivery_still_wanted(paths: &GxserverPaths, active: &ActiveQueuedDelivery) -> bool {
    if active.allow_paused {
        return true;
    }
    if crate::session_chat_queue_early::is_taken_back(&active.prompt_id) {
        return false;
    }
    if crate::session_chat_rewind::rewind_in_flight(&active.project_id, &active.session_id) {
        return false;
    }
    if crate::session_chat_rewind::native::late_failure_generation(
        &active.project_id,
        &active.session_id,
    ) != active.rewind_failure_gen
    {
        return false;
    }
    open_gxserver_database(paths)
        .ok()
        .and_then(|db| {
            read_prompt(
                &db,
                &active.project_id,
                &active.session_id,
                &active.prompt_id,
            )
            .ok()
        })
        .is_some_and(|prompt| !prompt.paused)
}

/// Checks right before hand-over whether the currently delivering automatic queued prompt is
/// still unpaused and not invalidated by an active or newly failed rewind. Returns `true` for
/// direct sends and manual "Send now".
pub(crate) fn current_delivery_still_wanted(paths: &GxserverPaths) -> bool {
    ACTIVE_QUEUED_DELIVERY
        .try_with(|active| delivery_still_wanted(paths, active))
        .unwrap_or(true)
}

/// Blocking `StillWanted` callback for the currently delivering automatic queued prompt, checked
/// inside `pi_chat_channel::request_while` under the `CHANNELS` lock right before the command
/// enters the host's queue. Returns `None` for direct sends and manual "Send now".
pub(crate) fn current_delivery_wanted_check(
    paths: &GxserverPaths,
) -> Option<crate::pi_chat_channel::StillWanted> {
    let active = ACTIVE_QUEUED_DELIVERY
        .try_with(Clone::clone)
        .ok()
        .filter(|active| !active.allow_paused)?;
    let paths = paths.clone();
    Some(std::sync::Arc::new(move || {
        delivery_still_wanted(&paths, &active)
    }))
}

/*
The one delivery path. Both `/api/sendSessionChatQueuedPrompt` ("Send now",
which delivers regardless of agent state exactly like pressing Enter) and the
scheduler call this, so a row can only ever be claimed once: the claim is a
guarded UPDATE from `queued`/`failed` to `sending`, and a row already `sending`
is refused rather than sent twice.

CDXC:SessionChat 2026-12-30 WHY:
`claim_prompt` used to ignore `paused = 1`, so an automatic delivery task spawned right before a
user clicked Pause or right before a late rewind failure paused the row still claimed and sent it
once `RewindInFlightGuard` dropped. Automatic callers (`allow_paused: false`) now check both
`paused = 0` and `!rewind_in_flight` atomically inside `claim_prompt` and re-check at hand-over
via `ACTIVE_QUEUED_DELIVERY`, while `pause_queued_prompts_for_session` never marks a `sending` row
paused so a message already being handed over is never shown as paused and still goes out.
*/
#[crate::one_copy]
pub async fn deliver_session_chat_queued_prompt(
    paths: &GxserverPaths,
    server_id: &str,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
    send: &SessionChatQueueSender,
    options: SessionChatQueueDeliveryOptions,
) -> Result<SessionChatQueueDelivery, DomainStateError> {
    let hold_when_composer_missing = options.hold_when_composer_missing;
    let allow_paused = options.allow_paused;
    let claimed_prompt = {
        let db = open_gxserver_database(paths).map_err(internal_error)?;
        let _entry = lock_for_entry(&db, prompt_id);
        let session = DomainRepository::new(&db, server_id)
            .get_session(project_id, session_id)?
            .ok_or_else(|| DomainStateError::not_found("The session no longer exists."))?;
        // A GBot chat's message into a freshly started agent Ghostex can't watch waits for the
        // user's Start instead (CDXC:GBots 2026-11-30 in gbots/user_start.rs).
        if hold_when_composer_missing
            && with_write_tx(&db, |db| {
                let handed = crate::gbots::hand_startup_send_to_user(
                    db, &session, project_id, session_id, prompt_id,
                )?;
                if handed {
                    bump_queue_version(db, project_id, session_id)?;
                }
                Ok(handed)
            })?
        {
            return Ok(SessionChatQueueDelivery {
                sent: false,
                held: true,
                held_for_prompt: false,
                held_for_busy: false,
                held_for_draft: false,
                held_agent_not_running: false,
                error_message: None,
                snapshot: read_snapshot(&db, project_id, session_id)?,
            });
        }
        let Some(claimed_prompt) =
            claim_prompt(&db, project_id, session_id, prompt_id, allow_paused)?
        else {
            return Ok(SessionChatQueueDelivery {
                sent: false,
                held: true,
                held_for_prompt: false,
                held_for_busy: true,
                held_for_draft: false,
                held_agent_not_running: false,
                error_message: None,
                snapshot: read_snapshot(&db, project_id, session_id)?,
            });
        };
        claimed_prompt
    };
    let claimed = ClaimedDelivery {
        paths: paths.clone(),
        server_id: server_id.to_string(),
        project_id: project_id.to_string(),
        session_id: session_id.to_string(),
        prompt_id: prompt_id.to_string(),
        allow_paused,
        rewind_failure_gen: claimed_prompt.rewind_failure_gen,
    };
    let task = {
        let claimed = claimed.clone();
        let send = send.clone();
        tokio::spawn(async move {
            let delivered = claimed
                .deliver(
                    claimed_prompt.text,
                    claimed_prompt.images,
                    claimed_prompt.after_restart,
                    &send,
                    hold_when_composer_missing,
                )
                .await;
            if delivered.is_err() {
                claimed.release_if_still_sending();
            }
            delivered
        })
    };
    match task.await {
        Ok(delivered) => delivered,
        Err(error) => {
            claimed.release_if_still_sending();
            Err(internal_error(anyhow::anyhow!(
                "The queued message's delivery stopped: {error}"
            )))
        }
    }
}

/// The suggestions' own lock, when `prompt_id` is an entry of them: it stands before the
/// transaction that settles the entry (session_needs_you/suggestion_queue.rs `settle_entry`).
fn lock_for_entry(db: &Connection, prompt_id: &str) -> Option<std::sync::MutexGuard<'static, ()>> {
    crate::session_chat_queue_suggestions::is_entry(db, prompt_id)
        .then(crate::session_needs_you::write_lock)
}

/// The row one delivery claimed (`sending`), owned so the delivery can run in its own task.
/// CDXC:SessionChat 2026-11-16 WHY:
/// GitHub #643: a row stayed `sending` for hours with no delivery behind it, so Send now and
/// Remove answered "This message is going to the agent now" and every message queued behind it
/// waited. Send now ran its delivery inside its HTTP request, and a client that stopped waiting
/// (a paste that the heal retried and restarted for runs over a minute) dropped the delivery
/// between its claim and its settle. The delivery now runs in its own task, as the other send
/// requests do (session_chat_send_requests.rs `send_once`), and a delivery that panics or cannot
/// settle puts its row back as `failed` with Retry. A gxserver that stops mid-delivery
/// checks the row at its next start (`recover_session_chat_queue_after_restart`).
#[derive(Clone)]
struct ClaimedDelivery {
    paths: GxserverPaths,
    server_id: String,
    project_id: String,
    session_id: String,
    prompt_id: String,
    allow_paused: bool,
    rewind_failure_gen: u64,
}

/// Why a row whose delivery stopped before it settled is `failed`. The delivery may have typed it,
/// so it is never sent again on its own; Retry reads the transcript first (`retire_instead_of_retry`).
const SESSION_CHAT_QUEUE_DELIVERY_LOST_REASON: &str =
    "Ghostex stopped delivering this message before it could tell whether it went through.";

impl ClaimedDelivery {
    /// Fails the row when it is still `sending`: its delivery stopped before it settled.
    fn release_if_still_sending(&self) {
        let Ok(db) = open_gxserver_database(&self.paths) else {
            return;
        };
        let released = with_write_tx(&db, |db| {
            let sending: bool = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM session_chat_queued_prompts WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3 AND state = 'sending')",
                    params![self.prompt_id, self.project_id, self.session_id],
                    |row| row.get(0),
                )
                .map_err(sql_error)?;
            if sending {
                fail_prompt(
                    db,
                    &self.project_id,
                    &self.session_id,
                    &self.prompt_id,
                    SESSION_CHAT_QUEUE_DELIVERY_LOST_REASON,
                )?;
            }
            Ok(sending)
        });
        if released.unwrap_or(false) {
            crate::session_chat_send_failure::report_failed_row(
                &self.project_id,
                &self.session_id,
                &self.prompt_id,
                SESSION_CHAT_QUEUE_DELIVERY_LOST_REASON,
            );
        }
    }

    async fn deliver(
        &self,
        text: String,
        images: Vec<String>,
        after_restart: bool,
        send: &SessionChatQueueSender,
        hold_when_composer_missing: bool,
    ) -> Result<SessionChatQueueDelivery, DomainStateError> {
        let (paths, server_id) = (&self.paths, self.server_id.as_str());
        let (project_id, session_id, prompt_id) = (
            self.project_id.as_str(),
            self.session_id.as_str(),
            self.prompt_id.as_str(),
        );
        let normalized_text = crate::coordinators::normalize_delivery_text(&text);
        /// The user's Pause on this delivery ends with it, once the row says what came of it.
        struct Over<'a>(&'a str);
        impl Drop for Over<'_> {
            fn drop(&mut self) {
                crate::session_chat_queue_early::delivery_over(self.0);
            }
        }
        let _over = Over(prompt_id);
        let outcome = self.deliver_once(text, images, after_restart, send).await;
        let db = open_gxserver_database(paths).map_err(internal_error)?;
        let held_for_draft = outcome.as_ref().err().is_some_and(|error| {
            error.code == crate::session_chat_send_wake::SESSION_CHAT_TERMINAL_DRAFT
        });
        let entry = lock_for_entry(&db, prompt_id);
        let entry_sent = entry.is_some() && outcome.is_ok();
        let (held, held_for_prompt, held_for_busy, paused_for_late_rewind, error_message, snapshot) =
            with_write_tx(&db, |db| {
                let mut held = false;
                let mut paused_for_late_rewind = false;
                // CDXC:SessionChat 2026-11-12 WHY: GitHub #555 review: "Send now" and automatic account
                // recovery deliver without the scheduler's hold, so a row the guard refused (a prompt appeared
                // as it went out) ended Not sent while its words said it would go out once the prompt is
                // answered. Whoever delivers it, such a row goes back to the queue and the scheduler sends it
                // once the prompt is answered.
                let held_for_prompt = outcome
                    .as_ref()
                    .err()
                    .is_some_and(crate::session_chat_send::refused_for_prompt);
                let submitted_nothing = outcome.as_ref().err().is_some_and(|error| {
                    crate::session_chat_send_requests::submitted_nothing(error.code)
                });
                let late_rewind = crate::session_chat_rewind::native::late_failure_generation(
                    project_id, session_id,
                ) != self.rewind_failure_gen;
                let pause_on_refusal = submitted_nothing
                    && !self.allow_paused
                    && (late_rewind || crate::session_chat_queue_early::is_taken_back(prompt_id));
                let held_for_busy = outcome.as_ref().err().is_some_and(|error| {
                    error.code == crate::session_chat_send_wake::SESSION_CHAT_AGENT_BUSY
                        || error.code == crate::accounts::continuation::NOT_READY
                }) || pause_on_refusal;
                let error_message = match &outcome {
                    // A delivery that restarted the agent made this row a startup send; it waits for the new
                    // input box whichever caller delivered it.
                    Err(error)
                        if (hold_when_composer_missing && error.code == "composerNotReady")
                            || held_for_prompt
                            || held_for_busy
                            || held_for_draft
                            // Refused before anything was typed: a recovery that was stopped, or is
                            // not ready yet, never costs the message it was about to carry.
                            || error.code == crate::accounts::continuation::NOT_READY
                            || error.code
                                == crate::session_chat_send_wake::SESSION_CHAT_SESSION_STARTING =>
                    {
                        let next_version = bump_queue_version(db, project_id, session_id)? as i64;
                        let updated = db
                            .execute(
                                r#"
                    UPDATE session_chat_queued_prompts
                    SET state = 'queued',
                        paused = CASE WHEN ?5 THEN 1 ELSE paused END,
                        startupSend = CASE WHEN ?5 THEN 0 ELSE startupSend END,
                        errorMessage = NULL,
                        version = ?4
                    WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3 AND state = 'sending'
                    "#,
                                params![
                                    prompt_id,
                                    project_id,
                                    session_id,
                                    next_version,
                                    pause_on_refusal
                                ],
                            )
                            .map_err(sql_error)?;
                        if pause_on_refusal && updated > 0 {
                            settle_paused_order(
                                db,
                                project_id,
                                session_id,
                                Some((prompt_id, true)),
                            )?;
                            paused_for_late_rewind = late_rewind;
                        }
                        held = true;
                        None
                    }
                    Ok(()) => {
                        if entry_sent {
                            crate::session_needs_you::settle_queued_entry(
                                db,
                                (project_id, session_id),
                                prompt_id,
                                crate::session_needs_you::EntryLeaves::Sent,
                            )?;
                        }
                        bump_queue_version(db, project_id, session_id)?;
                        db.execute(
                            r#"
                    DELETE FROM session_chat_queued_prompts
                    WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3
                    "#,
                            params![prompt_id, project_id, session_id],
                        )
                        .map_err(sql_error)?;
                        crate::agent_message_deliveries::note_released_queued_prompt(
                            db,
                            project_id,
                            session_id,
                            &normalized_text,
                        );
                        None
                    }
                    Err(error) => {
                        let message = bounded_reason(&error.message);
                        fail_prompt(db, project_id, session_id, prompt_id, &message)?;
                        Some(message)
                    }
                };
                let snapshot = read_snapshot(db, project_id, session_id)?;
                Ok((
                    held,
                    held_for_prompt,
                    held_for_busy,
                    paused_for_late_rewind,
                    error_message,
                    snapshot,
                ))
            })?;
        drop(entry);
        if paused_for_late_rewind {
            crate::session_chat_rewind::native::note_late_failure_paused(project_id, session_id);
        }
        if entry_sent {
            crate::session_needs_you::queued_entry_left(&db, server_id, (project_id, session_id));
        }
        if outcome.is_ok() {
            crate::gbots::forget_user_started(project_id, session_id);
            crate::session_chat_queue_attachments::mark_delivered(paths, prompt_id);
            crate::session_chat_queue_attachments::sweep(paths, &db);
        }
        if let Some(reason) = error_message.as_deref() {
            crate::session_chat_send_failure::report_failed_row(
                project_id, session_id, prompt_id, reason,
            );
        }
        let not_in_front = outcome
            .as_ref()
            .err()
            .filter(|_| held)
            .and_then(crate::session_chat_send::refused_not_in_front);
        let held_agent_not_running = not_in_front.is_some();
        // In a GBot chat Ghostex can't watch, a message that found its agent not running, or
        // another program in front of it, waits for the user's Start, so restarting the agent
        // never sends it on its own (gbots/user_start.rs).
        let mut snapshot = snapshot;
        if let (Some(front), true) = (not_in_front, hold_when_composer_missing) {
            let session = DomainRepository::new(&db, server_id).get_session(project_id, session_id);
            if let Ok(Some(session)) = session {
                let _entry = lock_for_entry(&db, prompt_id);
                let handed = with_write_tx(&db, |db| {
                    let handed = crate::gbots::hand_waiting_row_to_user(
                        db, &session, project_id, session_id, prompt_id, front,
                    )?;
                    if handed {
                        bump_queue_version(db, project_id, session_id)?;
                    }
                    Ok(handed)
                });
                if handed.unwrap_or(false) {
                    snapshot = read_snapshot(&db, project_id, session_id)?;
                }
            }
        }
        Ok(SessionChatQueueDelivery {
            sent: error_message.is_none() && !held,
            held,
            held_for_prompt,
            held_for_busy,
            held_for_draft,
            held_agent_not_running,
            error_message,
            snapshot,
        })
    }

    /// CDXC:SessionChat 2026-10-05 WHY:
    /// A row whose delivery was cut off used to be typed again on a retry even when the agent already had it. Each row's delivery is a send in the send ledger (session_chat_send_requests.rs) under `queuedPrompt:<promptId>`: a retry of an interrupted delivery first reads the agent's transcript and, when the prompt is there, settles the row as sent without typing. A prompt the transcript does not show is typed again.
    ///
    /// CDXC:SessionChat 2026-12-24 WHY:
    /// A row a gxserver restart cut off (`after_restart`) goes again by itself, once the agent stopped, where the transcript was read and does not have it. Where that cannot be told (no transcript to read, a message of only pictures, a command, which transcripts do not record as typed) nobody asked for a second copy, so it fails with its card and Retry types it.
    async fn deliver_once(
        &self,
        text: String,
        images: Vec<String>,
        after_restart: bool,
        send: &SessionChatQueueSender,
    ) -> Result<(), DomainStateError> {
        use crate::session_chat_send_requests::{
            begin_wait, interrupted_send_recorded, mark_sent, Begin, SendRequestKey,
            SEND_OUTCOME_UNKNOWN,
        };
        let (paths, server_id) = (&self.paths, self.server_id.as_str());
        let (project_id, session_id, prompt_id) = (
            self.project_id.as_str(),
            self.session_id.as_str(),
            self.prompt_id.as_str(),
        );
        const ENDPOINT: &str = "queuedPromptDelivery";
        let key = SendRequestKey::new(
            project_id,
            session_id,
            &crate::session_chat_queue_suggestions::delivery_request_id(prompt_id),
        );
        let needles = crate::coordinators::delivery_needles(&text);
        let mut begun = begin_wait(paths, &key, ENDPOINT, &needles, None).await?;
        if let Begin::Interrupted { since_ms, needles } = &begun {
            let recorded =
                interrupted_send_recorded(paths, server_id, &key, *since_ms, needles).await;
            if recorded == Some(true) {
                mark_sent(paths, &key, &json!({ "recoveredAfterRestart": true }));
                return Ok(());
            }
            let cannot_tell = recorded.is_none() || text.trim_start().starts_with(['/', '!']);
            begun = begin_wait(paths, &key, ENDPOINT, needles, Some(*since_ms)).await?;
            if after_restart && cannot_tell {
                if let Begin::Send(attempt) = begun {
                    attempt
                        .settle_wait(crate::session_chat_send_requests::Outcome::Refused)
                        .await;
                }
                return Err(DomainStateError {
                    code: SEND_OUTCOME_UNKNOWN,
                    message: "Ghostex restarted while this message was being sent. Check the chat, then send it again if it isn't there.".to_string(),
                });
            }
        }
        match begun {
            Begin::Send(attempt) => {
                let active = ActiveQueuedDelivery {
                    project_id: self.project_id.clone(),
                    session_id: self.session_id.clone(),
                    prompt_id: self.prompt_id.clone(),
                    allow_paused: self.allow_paused,
                    rewind_failure_gen: self.rewind_failure_gen,
                };
                if !delivery_still_wanted(paths, &active) {
                    attempt
                        .settle_wait(crate::session_chat_send_requests::Outcome::Refused)
                        .await;
                    return Err(DomainStateError {
                        code: crate::session_chat_send_wake::SESSION_CHAT_AGENT_BUSY,
                        message: "This message was paused or held before it was sent.".to_string(),
                    });
                }
                let cause = crate::chat_compactions::queued_cause(paths, prompt_id);
                let outcome = ACTIVE_QUEUED_DELIVERY
                    .scope(
                        active,
                        crate::chat_compactions::with_cause(cause.as_deref(), send(text, images)),
                    )
                    .await;
                attempt
                    .settle_wait(match &outcome {
                        Ok(()) => crate::session_chat_send_requests::Outcome::Sent(json!({})),
                        Err(error)
                            if crate::session_chat_send_requests::submitted_nothing(error.code) =>
                        {
                            crate::session_chat_send_requests::Outcome::Refused
                        }
                        Err(_) => crate::session_chat_send_requests::Outcome::Uncertain,
                    })
                    .await;
                outcome
            }
            Begin::Sent(_) => Ok(()),
            Begin::TakenBack => Err(crate::session_chat_send_requests::taken_back()),
            Begin::InFlight(_) | Begin::Interrupted { .. } => Err(DomainStateError::bad_request(
                "This message is going to the agent now, so it can't be changed.",
            )),
        }
    }
}

/// Marks the head row `failed` without attempting a send: used when the
/// session is in a blocking terminal state (login expired, trust prompt, agent
/// exited), where delivering would silently lose the text.
pub fn fail_session_chat_queued_prompt(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
    reason: &str,
) -> Result<SessionChatQueueSnapshot, DomainStateError> {
    fail_session_chat_queued_prompt_inner(paths, project_id, session_id, prompt_id, reason, true)
}

/// Dates a row by when its message was first sent, so a check of the transcript for it
/// (`retire_instead_of_retry`) starts from there.
pub(crate) fn date_session_chat_queued_prompt(
    paths: &GxserverPaths,
    prompt_id: &str,
    sent_at_ms: i64,
) -> Result<(), DomainStateError> {
    let Some(sent_at) = chrono::DateTime::from_timestamp_millis(sent_at_ms) else {
        return Ok(());
    };
    let db = open_gxserver_database(paths).map_err(internal_error)?;
    db.execute(
        "UPDATE session_chat_queued_prompts SET createdAt = ?1 WHERE promptId = ?2",
        params![
            sent_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            prompt_id
        ],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// Marks a row `failed` without raising a send-failure card, red sidebar dot, or
/// Notifications bell entry: used when retiring held rows because the session
/// itself was deliberately closed.
pub fn fail_session_chat_queued_prompt_quiet(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
    reason: &str,
) -> Result<SessionChatQueueSnapshot, DomainStateError> {
    fail_session_chat_queued_prompt_inner(paths, project_id, session_id, prompt_id, reason, false)
}

fn fail_session_chat_queued_prompt_inner(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
    reason: &str,
    report_failure: bool,
) -> Result<SessionChatQueueSnapshot, DomainStateError> {
    let db = open_gxserver_database(paths).map_err(internal_error)?;
    let bounded = bounded_reason(reason);
    fail_prompt(&db, project_id, session_id, prompt_id, &bounded)?;
    if report_failure {
        crate::session_chat_send_failure::report_failed_row(
            project_id, session_id, prompt_id, &bounded,
        );
    }
    read_snapshot(&db, project_id, session_id)
}

/// Read helper for the frame/read carriage and the scheduler. A daemon that
/// cannot read its own state database still reports a present (empty) queue:
/// `queue` present is the capability probe, and this daemon has the capability.
pub fn read_session_chat_queue_snapshot(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
) -> SessionChatQueueSnapshot {
    let Ok(db) = open_gxserver_database(paths) else {
        return SessionChatQueueSnapshot::default();
    };
    read_snapshot(&db, project_id, session_id).unwrap_or_default()
}

impl SessionChatQueueSnapshot {
    /// This snapshot with the session's resource index, for the frames and read results that
    /// carry it to a chat.
    pub fn with_resource_index(
        mut self,
        db: &Connection,
        project_id: &str,
        session_id: &str,
    ) -> Self {
        (self.resource_index, self.resource_digest) =
            crate::session_chat_resources::frame_index_with_digest(db, project_id, session_id);
        self
    }
}

/// The snapshot a frame builder sends: [`read_session_chat_queue_snapshot`] plus the index.
pub fn read_session_chat_frame_snapshot(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
) -> SessionChatQueueSnapshot {
    let Ok(db) = open_gxserver_database(paths) else {
        return SessionChatQueueSnapshot::default();
    };
    read_snapshot(&db, project_id, session_id)
        .unwrap_or_default()
        .with_resource_index(&db, project_id, session_id)
}

/// Same read against a connection the caller already holds (the long-poll
/// fingerprint runs every 500ms per poller and must not open a second one).
pub fn read_session_chat_queue_snapshot_with(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> SessionChatQueueSnapshot {
    read_snapshot(db, project_id, session_id).unwrap_or_default()
}

/// Every session that currently holds at least one non-failed row, so the
/// scheduler never walks transcripts for sessions with an empty queue and the
/// Auto Sleep decline is one query.
pub fn list_sessions_with_pending_queue(
    paths: &GxserverPaths,
) -> Result<Vec<(String, String)>, DomainStateError> {
    let db = open_gxserver_database(paths).map_err(internal_error)?;
    let mut statement = db
        .prepare(
            r#"
            SELECT DISTINCT projectId, sessionId
            FROM session_chat_queued_prompts
            WHERE state <> 'failed' AND paused = 0
            UNION SELECT projectId, sessionId FROM session_chat_model_selections
            WHERE state <> 'failed'
            ORDER BY projectId, sessionId
            "#,
        )
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    Ok(rows)
}

/// True when the session holds a row that has not failed. The Auto Sleep
/// decline reads this: an automatic sleep must not retire a session whose
/// queue still has work, while an explicit user Sleep is untouched.
pub fn session_has_pending_session_chat_queue(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> bool {
    if crate::session_chat_model_selection::read_pending(db, project_id, session_id)
        .is_some_and(|selection| selection.state != "failed")
    {
        return true;
    }
    db.query_row(
        r#"
        SELECT COUNT(*) FROM session_chat_queued_prompts
        WHERE projectId = ?1 AND sessionId = ?2 AND state <> 'failed' AND paused = 0
        "#,
        params![project_id, session_id],
        |row| row.get::<_, i64>(0),
    )
    .unwrap_or(0)
        > 0
}

/*
Restart recovery. A row left in `sending` is ambiguous — the bytes may have
reached the agent — so it goes back in its place with the restart as its mark,
and its next delivery, at the agent's next stop, first reads the transcript:
there, it is settled; not there, it is sent; no telling, it fails with its card
(`deliver_once`). It used to turn `failed` here, silently and for good.
*/
pub fn recover_session_chat_queue_after_restart(
    paths: &GxserverPaths,
) -> Result<(), DomainStateError> {
    let db = open_gxserver_database(paths).map_err(internal_error)?;
    with_write_tx(&db, |db| {
        let mut statement = db
            .prepare("SELECT DISTINCT projectId, sessionId FROM session_chat_queued_prompts WHERE state = 'sending'")
            .map_err(sql_error)?;
        let affected = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(sql_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql_error)?;
        drop(statement);
        let now = now_iso();
        for (project_id, session_id) in affected {
            let next_version = bump_queue_version(db, &project_id, &session_id)? as i64;
            db.execute(
                r#"
                UPDATE session_chat_queued_prompts
                SET state = 'queued', errorMessage = ?1, updatedAt = ?2, version = ?5
                WHERE projectId = ?3 AND sessionId = ?4 AND state = 'sending'
                "#,
                params![
                    SESSION_CHAT_QUEUE_RESTART_REASON,
                    now,
                    project_id,
                    session_id,
                    next_version,
                ],
            )
            .map_err(sql_error)?;
        }
        // Model selection restart & upgrade recovery (GitHub #2774):
        // - In-flight `applying` rows return to `queued` with `failingSince` intact.
        // - Rows already past the 30-second failure limit across a restart, or stuck from an older
        //   release (already carrying a `sessionChatModelSelectionFailure` marker or a permanent
        //   error message in `queued` state), transition directly to `failed` so waiting messages
        //   go out on the running model and the "Model change failed" row appears.
        let now_ms = chrono::Utc::now().timestamp_millis();
        let marker_path = format!(
            "$.{}",
            crate::session_chat_model_selection_alert::MODEL_SELECTION_FAILURE_KEY
        );
        let mut selection_sessions = db
            .prepare(
                r#"
                SELECT s.projectId, s.sessionId, s.selectionId, s.model, s.effort, s.state,
                       s.errorMessage, s.failingSince,
                       json_extract(sess.runtimeSettingsJson, ?1)
                FROM session_chat_model_selections s
                LEFT JOIN sessions sess
                  ON sess.projectId = s.projectId AND sess.sessionId = s.sessionId
                WHERE s.state IN ('queued', 'applying')
                "#,
            )
            .map_err(sql_error)?;
        let pending_selections = selection_sessions
            .query_map(params![marker_path], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, i64>(7)?,
                    row.get::<_, Option<String>>(8)?,
                ))
            })
            .map_err(sql_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql_error)?;
        drop(selection_sessions);
        let mut sessions_updated = false;
        for (
            project_id,
            session_id,
            selection_id,
            model,
            effort,
            state,
            error_message,
            failing_since,
            existing_alert,
        ) in pending_selections
        {
            let trimmed_error = error_message
                .as_deref()
                .map(str::trim)
                .filter(|msg| !msg.is_empty());
            let already_alerted = existing_alert
                .as_deref()
                .map(str::trim)
                .is_some_and(|msg| !msg.is_empty());
            let permanent_error = trimmed_error.is_some_and(
                crate::session_chat_model_selection_errors::is_permanent_error_message,
            );
            let expired = crate::session_chat_model_selection::failure_deadline_reached(
                failing_since,
                now_ms,
            );
            if already_alerted || permanent_error || expired {
                if model.is_empty() && effort.is_empty() {
                    db.execute(
                        "DELETE FROM session_chat_model_selections WHERE projectId = ?1 AND sessionId = ?2 AND selectionId = ?3",
                        params![project_id, session_id, selection_id],
                    )
                    .map_err(sql_error)?;
                } else {
                    let clean_error = trimmed_error
                        .map(crate::session_chat_model_selection_errors::plain_reason)
                        .unwrap_or_else(|| "The model change did not finish in time.".to_string());
                    let stored_since = if failing_since > 0 {
                        failing_since
                    } else {
                        now_ms
                    };
                    db.execute(
                        "UPDATE session_chat_model_selections SET state = 'failed', errorMessage = ?4, retryAt = 0, failingSince = ?5 WHERE projectId = ?1 AND sessionId = ?2 AND selectionId = ?3",
                        params![
                            project_id,
                            session_id,
                            selection_id,
                            clean_error,
                            stored_since
                        ],
                    )
                    .map_err(sql_error)?;
                    if !already_alerted {
                        let reason = ghostex_gx_chat_core::menus::picker::hold_card::model_selection_failure_reason(
                            &model,
                            &effort,
                            &clean_error,
                        );
                        let changed = db
                            .execute(
                                r#"
                                UPDATE sessions
                                SET runtimeSettingsJson = json_set(runtimeSettingsJson, ?3, ?4),
                                    updatedAt = ?5
                                WHERE projectId = ?1 AND sessionId = ?2
                                  AND json_type(runtimeSettingsJson, ?3) IS NULL
                                "#,
                                params![project_id, session_id, marker_path, reason, now],
                            )
                            .map_err(sql_error)?;
                        if changed > 0 {
                            sessions_updated = true;
                        }
                    }
                }
                bump_queue_version(db, &project_id, &session_id)?;
            } else if state == "applying" || (trimmed_error.is_some() && failing_since == 0) {
                let next_since = if failing_since > 0 {
                    failing_since
                } else if trimmed_error.is_some() {
                    now_ms
                } else {
                    0
                };
                db.execute(
                    "UPDATE session_chat_model_selections SET state = 'queued', retryAt = 0, failingSince = ?4 WHERE projectId = ?1 AND sessionId = ?2 AND selectionId = ?3",
                    params![project_id, session_id, selection_id, next_since],
                )
                .map_err(sql_error)?;
                bump_queue_version(db, &project_id, &session_id)?;
            }
        }
        if sessions_updated {
            crate::domain::note_sessions_written();
        }
        Ok(())
    })?;
    crate::session_chat_queue_attachments::sweep(paths, &db);
    Ok(())
}

// ---------------------------------------------------------------------------
// Storage
// ---------------------------------------------------------------------------

pub(crate) fn with_write_tx<T>(
    db: &Connection,
    f: impl FnOnce(&Connection) -> Result<T, DomainStateError>,
) -> Result<T, DomainStateError> {
    if !db.is_autocommit() {
        return f(db);
    }
    // Release any fair-busy turn even when `BEGIN IMMEDIATE` commits or rolls back with 0 modified
    // rows (SQLite skips commit/rollback hooks on empty transactions, which would otherwise stall
    // queued writers for 500 ms `HOLDER_GONE`). Declared before `transaction` so the transaction
    // commits/rolls back before the turn is released.
    struct ReleaseFairBusyOnDrop;
    impl Drop for ReleaseFairBusyOnDrop {
        fn drop(&mut self) {
            crate::storage::release_fair_busy_turn();
        }
    }
    let _release_fair_busy = ReleaseFairBusyOnDrop;
    let transaction =
        rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
            .map_err(sql_error)?;
    let result = f(&transaction)?;
    transaction.commit().map_err(sql_error)?;
    Ok(result)
}

fn with_read_tx<T>(
    db: &Connection,
    f: impl FnOnce(&Connection) -> Result<T, DomainStateError>,
) -> Result<T, DomainStateError> {
    if !db.is_autocommit() {
        return f(db);
    }
    let transaction =
        rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Deferred)
            .map_err(sql_error)?;
    f(&transaction)
}

pub(crate) fn bump_queue_version(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<u64, DomainStateError> {
    let version: i64 = db
        .query_row(
            r#"
            INSERT INTO session_chat_queue_versions (projectId, sessionId, version)
            VALUES (
                ?1,
                ?2,
                COALESCE(
                    (SELECT MAX(version) FROM session_chat_queued_prompts WHERE projectId = ?1 AND sessionId = ?2),
                    0
                ) + 1
            )
            ON CONFLICT(projectId, sessionId) DO UPDATE SET
              version = MAX(
                session_chat_queue_versions.version,
                COALESCE(
                  (SELECT MAX(version) FROM session_chat_queued_prompts WHERE projectId = ?1 AND sessionId = ?2),
                  0
                )
              ) + 1
            RETURNING version
            "#,
            params![project_id, session_id],
            |row| row.get(0),
        )
        .map_err(sql_error)?;
    Ok(u64::try_from(version).unwrap_or(0))
}

fn inbox_versions() -> &'static std::sync::Mutex<std::collections::HashMap<(String, String), u64>> {
    static VERSIONS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<(String, String), u64>>,
    > = std::sync::OnceLock::new();
    VERSIONS.get_or_init(Default::default)
}

/// The version every session's Inbox has when this gxserver starts: its start time in milliseconds.
///
/// CDXC:SessionChat 2026-12-24 WHY:
/// It started at 1 each time. A chat that is asleep is read without a stream epoch, so a client that kept the chat from the run before (the phone's saved copy) compared the bare versions, took the new run's smaller one for an old answer, and kept its old Inbox: pages without an address after an update that gave them one. Counting on from the start time, a later run is always ahead, for the clients already installed too.
fn first_inbox_version() -> u64 {
    static FIRST: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *FIRST.get_or_init(|| {
        u64::try_from(chrono::Utc::now().timestamp_millis())
            .unwrap_or(1)
            .max(1)
    })
}

/// Current monotonic Inbox mutation version for `(project_id, session_id)`, ahead of every one an
/// earlier gxserver process gave.
pub(crate) fn current_inbox_version(project_id: &str, session_id: &str) -> u64 {
    inbox_versions()
        .lock()
        .ok()
        .and_then(|map| {
            map.get(&(project_id.to_string(), session_id.to_string()))
                .copied()
        })
        .unwrap_or_else(first_inbox_version)
}

/// Bumps the monotonic Inbox mutation version for `(project_id, session_id)`.
/// Called after committing any Inbox/open-questions/work/needs-you/resource/secret/approval
/// change, before broadcasting, while `read_snapshot` captures `current_inbox_version` BEFORE
/// reading DB rows so no pre-mutation snapshot can ever carry a version >= a post-mutation one.
pub(crate) fn bump_inbox_version(project_id: &str, session_id: &str) -> u64 {
    if project_id.is_empty() || session_id.is_empty() {
        return first_inbox_version();
    }
    let Ok(mut map) = inbox_versions().lock() else {
        return first_inbox_version();
    };
    let entry = map
        .entry((project_id.to_string(), session_id.to_string()))
        .or_insert_with(first_inbox_version);
    *entry = entry.saturating_add(1);
    *entry
}

pub(crate) fn read_snapshot(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<SessionChatQueueSnapshot, DomainStateError> {
    // Capture BEFORE reading DB rows (linearizable version barrier against concurrent mutations).
    let inbox_version = current_inbox_version(project_id, session_id);
    let begun = before_read_transaction(db);
    let queue_begun = crate::session_chat_queue_stored::before_read_transaction(db);
    with_read_tx(db, |db| {
        let (stored, session) = crate::session_chat_queue_stored::read_with(
            db,
            project_id,
            session_id,
            queue_begun,
            || read_frame_session(db, project_id, session_id, begun),
        )?;
        let mut queue = stored.prompts.clone();
        for prompt in &mut queue {
            // A message actively being handed over (`sending`) must never be shown as paused while
            // it still goes out (even when manual "Send now" claims a paused row).
            if prompt.state == SESSION_CHAT_QUEUE_STATE_SENDING {
                prompt.paused = false;
            }
            // A new chat's message that waits for its worktree is held too, but goes on by itself.
            let paused_by_user = prompt.paused && !prompt.startup_send;
            let wait = if paused_by_user && prompt.state == SESSION_CHAT_QUEUE_STATE_QUEUED {
                Some(QueueWait {
                    words: Some((
                        PAUSED_WAIT_REASON.to_string(),
                        PAUSED_WAIT_LABEL.to_string(),
                    )),
                    send_now: true,
                    ..QueueWait::default()
                })
            } else {
                queue_wait_reason(&prompt.id)
            };
            prompt.send_request_id = crate::session_chat_queue_early::name_of(&prompt.id);
            let wait = wait.unwrap_or_default();
            prompt.send_now = wait.send_now;
            prompt.slow_start = wait.slow_start;
            (prompt.wait_reason, prompt.wait_label) = wait.words.unzip();
        }
        for at in 0..queue.len() {
            if held_behind_failed(&queue, at) {
                queue[at].wait_reason = Some(BEHIND_FAILED_WAIT_REASON.to_string());
                queue[at].wait_label = Some(BEHIND_FAILED_WAIT_LABEL.to_string());
            }
        }
        let runtime = session
            .as_deref()
            .map_or(&Value::Null, |session| &session["runtimeSettings"]);
        let lists = crate::session_chat_open_questions::frame_lists(runtime);
        Ok(SessionChatQueueSnapshot {
            retired_async_question_ids: session
                .as_deref()
                .map(crate::session_chat_async_questions::retired_question_ids)
                .unwrap_or_default(),
            async_questions_since: session
                .as_deref()
                .and_then(crate::session_chat_async_questions::async_questions_since),
            forked_at: session
                .as_deref()
                .and_then(crate::session_chat_open_questions::forked_at),
            agent_restarted_at: stored.agent_restarted_at.clone(),
            secret_lines: stored.secret_lines.clone(),
            inbox_deliveries: stored.inbox_deliveries.clone(),
            inbox_deliveries_digest: stored.inbox_deliveries_digest,
            later_question_ids: lists.later,
            later_question_until: lists.until,
            unavailable_modes: session
                .as_deref()
                .map(crate::session_chat_mode_availability::unavailable_modes)
                .unwrap_or_default(),
            claude_chrome: Default::default(),
            connectors_reload: session
                .as_deref()
                .map(crate::connectors::connectors_reload_state)
                .unwrap_or_default(),
            non_cli_mode: non_cli_mode(runtime),
            switch_to_native_queued: crate::acp::pending_switch::is_pending(project_id, session_id),
            switch_to_native_wait: crate::acp::pending_switch::wait(project_id, session_id)
                .map(crate::acp::channel::SwitchWait::as_str),
            removed_question_ids: lists.removed,
            retired_page_ids: crate::visual_pages::retired_page_ids(runtime),
            starred_page_ids: lists.starred,
            reminded_question_ids: lists.reminded,
            opened_page_ids: lists.opened,
            read_ping_keys: lists.pings,
            resource_index: Default::default(),
            resource_digest: 0,
            account_switch: crate::accounts::switch_progress::read(runtime),
            account_switch_queued: crate::accounts::queued_switch::read(runtime),
            api_retry: api_retry(runtime),
            queue,
            queue_version: u64::try_from(stored.version).ok(),
            inbox_version: Some(inbox_version),
            draft: stored.draft.clone(),
            pending_model_selection: stored.model_selection.clone(),
            first_message: stored.first_message.clone().map(|message| {
                crate::session_chat_first_message::with_card_words(message, project_id, session_id)
            }),
        })
    })
}

fn non_cli_mode(runtime: &Value) -> bool {
    flag_setting(runtime, "nonCliMode")
        .or_else(|| flag_setting(runtime, "acpMode"))
        .is_some_and(|value| value != 0)
}

fn api_retry(runtime: &Value) -> Option<Value> {
    crate::accounts::api_errors::chat_state(&json!({
        "accountRecovery": json_setting(runtime, "accountRecovery"),
        "accountRecoverySuppressed": flag_setting(runtime, "accountRecoverySuppressed") == Some(1),
    }))
}

thread_local! {
    static PAUSE_INSERT_IF_LATE_REWIND_AFTER: std::cell::Cell<Option<u64>> =
        const { std::cell::Cell::new(None) };
}

/// Runs `f` so any prompt inserted by `append_prompt` on this thread checks
/// `late_failure_generation != expected_gen` inside its SQLite `BEGIN IMMEDIATE` write
/// transaction and inserts the row already `paused = 1` if a late rewind failed meanwhile.
pub(crate) fn with_pause_if_late_rewind_after<T>(
    expected_gen: Option<u64>,
    f: impl FnOnce() -> T,
) -> T {
    struct Reset(Option<u64>);
    impl Drop for Reset {
        fn drop(&mut self) {
            PAUSE_INSERT_IF_LATE_REWIND_AFTER.with(|cell| cell.set(self.0));
        }
    }
    let previous = PAUSE_INSERT_IF_LATE_REWIND_AFTER.with(|cell| cell.replace(expected_gen));
    let _reset = Reset(previous);
    f()
}

pub(crate) fn append_prompt(
    paths: Option<&GxserverPaths>,
    db: &Connection,
    project_id: &str,
    session_id: &str,
    text: &str,
    startup_send: bool,
    images: &[String],
    compact_reason: Option<&str>,
    suggestions: Option<&str>,
) -> Result<SessionChatQueuedPrompt, DomainStateError> {
    with_write_tx(db, |db| {
        let count: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM session_chat_queued_prompts WHERE projectId = ?1 AND sessionId = ?2",
                params![project_id, session_id],
                |row| row.get(0),
            )
            .map_err(sql_error)?;
        if count as usize >= SESSION_CHAT_QUEUE_MAX_PROMPTS {
            return Err(DomainStateError::bad_request(format!(
                "{SESSION_CHAT_QUEUE_MAX_PROMPTS} messages are already waiting. Wait for some to go out, or remove one."
            )));
        }
        let next_position: i64 = db
            .query_row(
                r#"
                SELECT COALESCE(MAX(position), -1) + 1
                FROM session_chat_queued_prompts
                WHERE projectId = ?1 AND sessionId = ?2
                "#,
                params![project_id, session_id],
                |row| row.get(0),
            )
            .map_err(sql_error)?;
        let id = create_prompt_id();
        let image_paths = match paths {
            Some(paths) => crate::session_chat_queue_attachments::store(paths, &id, images)?,
            None => Vec::new(),
        };
        let insert_paused = PAUSE_INSERT_IF_LATE_REWIND_AFTER
            .with(|cell| cell.get())
            .is_some_and(|expected_gen| {
                crate::session_chat_rewind::native::late_failure_generation(project_id, session_id)
                    != expected_gen
            });
        // A row born paused is an ordinary paused queue row (with Resume and Send now), never a
        // startup send that would hide behind a local echo spinner or look like a worktree move.
        let startup_send = startup_send && !insert_paused;
        if startup_send {
            crate::session_chat_queue_agents::release_earlier_from_sender(
                db, project_id, session_id, text,
            )?;
        }
        let next_version = bump_queue_version(db, project_id, session_id)?;
        let prompt = SessionChatQueuedPrompt {
            id,
            text: text.to_string(),
            startup_send,
            image_paths,
            state: SESSION_CHAT_QUEUE_STATE_QUEUED.to_string(),
            error_message: None,
            wait_reason: None,
            wait_label: None,
            send_now: false,
            slow_start: None,
            created_at: now_iso(),
            updated_at: now_iso(),
            version: Some(next_version),
            paused: insert_paused,
            comes_back: false,
            send_request_id: None,
            compact_reason: compact_reason.map(str::to_string),
            after_restart: false,
            suggestions: Vec::new(),
            suggestion_edited: false,
            hold_until: String::new(),
        };
        db.execute(
            r#"
            INSERT INTO session_chat_queued_prompts (
              promptId, projectId, sessionId, position, text,
              state, errorMessage, createdAt, updatedAt, startupSend, imagePaths, version,
              compactReason, suggestions, paused
            )
            VALUES (?1, ?2, ?3, ?4, ?5, 'queued', NULL, ?6, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            "#,
            params![
                prompt.id,
                project_id,
                session_id,
                next_position,
                prompt.text,
                prompt.created_at,
                prompt.startup_send,
                crate::session_chat_queue_attachments::encode(&prompt.image_paths),
                next_version as i64,
                prompt.compact_reason,
                suggestions,
                insert_paused,
            ],
        )
        .map_err(|error| {
            if let Some(paths) = paths {
                crate::session_chat_queue_attachments::remove(paths, &prompt.id);
            }
            sql_error(error)
        })?;
        // A new row goes in ahead of the paused ones, which stay at the bottom.
        settle_paused_order(db, project_id, session_id, None)?;
        // The user's answer on a form or page that could not go straight in. An agent's message
        // waits its turn, whatever it says.
        if startup_send
            && is_answer(text)
            && crate::session_chat_send::sender_mark::is_user_send_in(
                db, project_id, session_id, text,
            )
        {
            put_answer_ahead(db, project_id, session_id, &prompt.id)?;
        }
        if insert_paused {
            crate::session_chat_rewind::native::note_late_failure_paused(project_id, session_id);
        }
        Ok(prompt)
    })
}

/// Appends a queued prompt outside the endpoint, for gxserver's own notes: a plain row, or with
/// `startup_send` a held message that goes out as soon as the agent's input box is up.
pub(crate) fn enqueue_session_chat_prompt(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    text: &str,
    startup_send: bool,
) -> Result<SessionChatQueuedPrompt, DomainStateError> {
    append_prompt(
        None,
        db,
        project_id,
        session_id,
        text,
        startup_send,
        &[],
        None,
        None,
    )
}

/// Puts what the user answered in the Inbox in line for the agent that asked: a startup send, so it
/// goes out as soon as the agent's input box is up, in the middle of a turn too.
///
/// CDXC:SessionChat 2026-12-31 WHY: GitHub #3611: an answer to a working agent was queued like a message for the next stop, so it waited for the whole turn, up to 2 hours and 24 minutes, and behind everything else queued for that stop. As a startup send it follows the 2026-11-13 DECISION in scheduler.rs: a question or an approval still holds it.
pub(crate) fn enqueue_answer(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    text: &str,
) -> Result<SessionChatQueuedPrompt, DomainStateError> {
    with_write_tx(db, |db| {
        let row = enqueue_session_chat_prompt(db, project_id, session_id, text, true)?;
        put_answer_ahead(db, project_id, session_id, &row.id)?;
        Ok(row)
    })
}

/// Moves the answer just put last ahead of what waits for the end of the turn, which would hold it
/// that long. Every answer goes there, so they keep the order they were given in. `append_prompt`
/// numbered the rows without gaps, so making room is one shift.
fn put_answer_ahead(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
) -> Result<(), DomainStateError> {
    let position = |sql: &str| -> Result<Option<i64>, DomainStateError> {
        db.query_row(sql, params![project_id, session_id, prompt_id], |row| {
            row.get(0)
        })
        .map_err(sql_error)
    };
    let first = position(
        "SELECT MIN(position) FROM session_chat_queued_prompts WHERE projectId = ?1 AND sessionId = ?2 AND promptId != ?3 AND state = 'queued' AND startupSend = 0",
    )?;
    let own = position(
        "SELECT MIN(position) FROM session_chat_queued_prompts WHERE projectId = ?1 AND sessionId = ?2 AND promptId = ?3",
    )?;
    let (Some(first), Some(own)) = (first, own) else {
        return Ok(());
    };
    if first < own {
        db.execute(
            "UPDATE session_chat_queued_prompts SET position = CASE WHEN promptId = ?3 THEN ?4 ELSE position + 1 END WHERE projectId = ?1 AND sessionId = ?2 AND position BETWEEN ?4 AND ?5",
            params![project_id, session_id, prompt_id, first, own],
        )
        .map_err(sql_error)?;
    }
    Ok(())
}

/// Replaces the text of a queued (not yet sending or failed) prompt in place, returning true if the
/// row was still queued and updated. Used to coalesce multiple delivery-failure notices for the
/// same target into one row.
pub(crate) fn replace_queued_prompt_text(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
    text: &str,
) -> Result<bool, DomainStateError> {
    validate_text(text)?;
    with_write_tx(db, |db| {
        let next_version = bump_queue_version(db, project_id, session_id)? as i64;
        let changed = db
            .execute(
                r#"
                UPDATE session_chat_queued_prompts
                SET text = ?4,
                    updatedAt = ?5,
                    version = ?6
                WHERE promptId = ?1
                  AND projectId = ?2
                  AND sessionId = ?3
                  AND state = 'queued'
                "#,
                params![
                    prompt_id,
                    project_id,
                    session_id,
                    text,
                    now_iso(),
                    next_version,
                ],
            )
            .map_err(sql_error)?;
        Ok(changed > 0)
    })
}

fn update_prompt(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
    text: Option<String>,
    expected_text: Option<&str>,
    retry: bool,
) -> Result<(), DomainStateError> {
    with_write_tx(db, |db| {
        let state = read_prompt_state(db, project_id, session_id, prompt_id)?;
        if state == SESSION_CHAT_QUEUE_STATE_SENDING {
            return Err(DomainStateError::bad_request(
                "This message is going to the agent now, so it can't be changed.",
            ));
        }
        if text.is_none() && !retry {
            return Err(DomainStateError::bad_request(
                "updateSessionChatQueuedPrompt requires text or retry.",
            ));
        }
        if expected_text.is_some() && text.is_none() {
            return Err(DomainStateError::bad_request(
                "expectedText requires text on updateSessionChatQueuedPrompt.",
            ));
        }
        if let Some(text) = text.as_deref() {
            validate_text(text)?;
        }
        if text.is_some() {
            crate::session_chat_queue_suggestions::mark_edited(db, prompt_id)?;
        }
        // `retry` is ignored for rows that are not failed, per the wire contract.
        let clear_failure = retry && state == SESSION_CHAT_QUEUE_STATE_FAILED;
        let next_version = bump_queue_version(db, project_id, session_id)? as i64;
        let changed = db
            .execute(
                r#"
                UPDATE session_chat_queued_prompts
                SET text = COALESCE(?4, text),
                    state = CASE WHEN ?5 THEN 'queued' ELSE state END,
                    errorMessage = CASE WHEN ?5 THEN NULL ELSE errorMessage END,
                    updatedAt = ?6,
                    version = ?8
                WHERE promptId = ?1
                  AND projectId = ?2
                  AND sessionId = ?3
                  AND state != 'sending'
                  AND (?7 IS NULL OR text = ?7)
                "#,
                params![
                    prompt_id,
                    project_id,
                    session_id,
                    text,
                    clear_failure,
                    now_iso(),
                    expected_text,
                    next_version,
                ],
            )
            .map_err(sql_error)?;
        if changed == 0 {
            let latest = read_prompt(db, project_id, session_id, prompt_id)?;
            if latest.state == SESSION_CHAT_QUEUE_STATE_SENDING {
                return Err(DomainStateError::bad_request(
                    "This message is going to the agent now, so it can't be changed.",
                ));
            }
            return Err(DomainStateError {
                code: "conflict",
                message: "This queued message changed before your update arrived.".to_string(),
            });
        }
        Ok(())
    })
}

/// Deletes the queued prompts of a session deleted for good, or of every session of a removed
/// project (`session_id` is `None`), and returns how many went.
///
/// CDXC:SessionChat 2026-10-25 WHY:
/// The queue has no foreign key onto `sessions` on purpose (migration 0021): its text must outlive a session row that is pruned or re-created. A session deleted for good (`/api/removeSession`, `/api/removeProject`, deleting a worktree) is neither, yet its rows stayed behind where no client or CLI verb could reach them, and a held one could still be tried and reported to its sender for a session that no longer existed (2026-10-25: an agent's message to a test Cursor session it then deleted). Only those deliberate deletes drop the rows; closing a session keeps them, since it can be brought back, and still marks held messages Not sent (`session_chat_send_wake.rs`).
pub(crate) fn forget_session_chat_queue(
    db: &Connection,
    project_id: &str,
    session_id: Option<&str>,
) -> Result<usize, DomainStateError> {
    with_write_tx(db, |db| {
        let sessions: Vec<String> = match session_id {
            Some(session_id) => vec![session_id.to_string()],
            None => {
                let mut statement = db
                    .prepare("SELECT DISTINCT sessionId FROM session_chat_queued_prompts WHERE projectId = ?1")
                    .map_err(sql_error)?;
                let ids = statement
                    .query_map(params![project_id], |row| row.get::<_, String>(0))
                    .map_err(sql_error)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(sql_error)?;
                ids
            }
        };
        for sid in &sessions {
            bump_queue_version(db, project_id, sid)?;
        }
        let deleted = match session_id {
            Some(session_id) => db.execute(
                "DELETE FROM session_chat_queued_prompts WHERE projectId = ?1 AND sessionId = ?2",
                params![project_id, session_id],
            ),
            None => db.execute(
                "DELETE FROM session_chat_queued_prompts WHERE projectId = ?1",
                params![project_id],
            ),
        }
        .map_err(sql_error)?;
        Ok(deleted)
    })
}

fn remove_prompt(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
) -> Result<SessionChatQueuedPrompt, DomainStateError> {
    with_write_tx(db, |db| {
        let prompt = read_prompt(db, project_id, session_id, prompt_id)?;
        if prompt.state == SESSION_CHAT_QUEUE_STATE_SENDING {
            return Err(DomainStateError::bad_request(
                "This message is going to the agent now, so it can't be changed.",
            ));
        }
        bump_queue_version(db, project_id, session_id)?;
        db.execute(
            r#"
            DELETE FROM session_chat_queued_prompts
            WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3
            "#,
            params![prompt_id, project_id, session_id],
        )
        .map_err(sql_error)?;
        Ok(prompt)
    })
}

/// Pauses or resumes one row. Pausing moves it to the very bottom; resuming puts it back in line
/// at the bottom of the rows that are not paused, ahead of any still paused. A row going to the
/// agent right now can't be paused. A row the user pauses or resumes is a message of the queue from
/// then on: it no longer goes back to the chat box by itself (`comes_back`).
pub(crate) fn set_prompt_paused(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
    paused: bool,
) -> Result<(), DomainStateError> {
    with_write_tx(db, |db| {
        let prompt = read_prompt(db, project_id, session_id, prompt_id)?;
        if prompt.state == SESSION_CHAT_QUEUE_STATE_SENDING {
            return Err(DomainStateError::bad_request(
                "This message is going to the agent now, so it can't be changed.",
            ));
        }
        if prompt.paused == paused {
            return Ok(());
        }
        let next_version = bump_queue_version(db, project_id, session_id)? as i64;
        db.execute(
            r#"
            UPDATE session_chat_queued_prompts
            SET paused = ?4, comesBack = 0, updatedAt = ?5, version = ?6
            WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3
            "#,
            params![
                prompt_id,
                project_id,
                session_id,
                paused,
                now_iso(),
                next_version
            ],
        )
        .map_err(sql_error)?;
        settle_paused_order(db, project_id, session_id, Some((prompt_id, paused)))?;
        if !paused {
            crate::session_chat_rewind::native::clear_late_failure(project_id, session_id);
        }
        Ok(())
    })
}

/// Marks a paused row as words kept aside while tapping answers, so it returns to the chat box
/// once the answers are sent. Call after `set_prompt_paused(..., true)` in the same transaction.
pub(crate) fn set_prompt_comes_back(
    db: &Connection,
    prompt_id: &str,
) -> Result<(), DomainStateError> {
    db.execute(
        "UPDATE session_chat_queued_prompts SET comesBack = 1 WHERE promptId = ?1",
        params![prompt_id],
    )
    .map(|_| ())
    .map_err(sql_error)
}

/// Pauses every unpaused `queued` prompt for `(project_id, session_id)` (used when a detached
/// rewind fails after returning in-progress). Deliberately leaves `sending` rows untouched so a
/// message already being handed over is never shown as paused while still going out; any `sending`
/// row that has not been handed over yet aborts on `late_failure_generation` / `rewind_in_flight`
/// / `withdraw_unwanted` and flips atomically from `sending` to `queued` + `paused = 1`.
/// Returns how many rows were paused.
pub(crate) fn pause_queued_prompts_for_session(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<usize, DomainStateError> {
    with_write_tx(db, |db| {
        let count: i64 = db
            .query_row(
                r#"
                SELECT COUNT(*)
                FROM session_chat_queued_prompts
                WHERE projectId = ?1
                  AND sessionId = ?2
                  AND state = ?3
                  AND paused = 0
                "#,
                params![project_id, session_id, SESSION_CHAT_QUEUE_STATE_QUEUED],
                |row| row.get(0),
            )
            .map_err(sql_error)?;
        if count <= 0 {
            return Ok(0);
        }
        let next_version = bump_queue_version(db, project_id, session_id)? as i64;
        db.execute(
            r#"
            UPDATE session_chat_queued_prompts
            SET paused = 1, startupSend = 0, updatedAt = ?4, version = ?5
            WHERE projectId = ?1
              AND sessionId = ?2
              AND state = ?3
              AND paused = 0
            "#,
            params![
                project_id,
                session_id,
                SESSION_CHAT_QUEUE_STATE_QUEUED,
                now_iso(),
                next_version
            ],
        )
        .map_err(sql_error)?;
        settle_paused_order(db, project_id, session_id, None)?;
        Ok(count as usize)
    })
}

/// Whether row `prompt_id` is on its way to the agent right now.
pub(crate) fn is_being_sent(db: &Connection, prompt_id: &str) -> bool {
    db.query_row(
        "SELECT state = 'sending' FROM session_chat_queued_prompts WHERE promptId = ?1",
        params![prompt_id],
        |row| row.get(0),
    )
    .unwrap_or(false)
}

/// Whether the row is still in the queue and not on its way to the agent.
fn still_waits(db: &Connection, prompt_id: &str) -> Result<bool, DomainStateError> {
    db.query_row(
        "SELECT state != 'sending' FROM session_chat_queued_prompts WHERE promptId = ?1",
        params![prompt_id],
        |row| row.get(0),
    )
    .optional()
    .map(|waits| waits.unwrap_or(false))
    .map_err(sql_error)
}

/// Whether `(project_id, session_id)` currently has any prompt row in `sending` state.
pub(crate) fn has_sending_prompts_for_session(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<bool, DomainStateError> {
    let exists: i64 = db
        .query_row(
            r#"
            SELECT EXISTS(
                SELECT 1
                FROM session_chat_queued_prompts
                WHERE projectId = ?1
                  AND sessionId = ?2
                  AND state = ?3
            )
            "#,
            params![project_id, session_id, SESSION_CHAT_QUEUE_STATE_SENDING],
            |row| row.get(0),
        )
        .map_err(sql_error)?;
    Ok(exists != 0)
}

/// Rewrites the session's positions so every paused row sits below every row that is not,
/// keeping each group's own order. `moved` is a row just paused (it goes last of all) or resumed
/// (it goes last of the rows that are not paused).
fn settle_paused_order(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    moved: Option<(&str, bool)>,
) -> Result<(), DomainStateError> {
    let rows: Vec<(String, bool, i64)> = {
        let mut statement = db
            .prepare(
                r#"
                SELECT promptId, paused, position FROM session_chat_queued_prompts
                WHERE projectId = ?1 AND sessionId = ?2
                ORDER BY position, createdAt, promptId
                "#,
            )
            .map_err(sql_error)?;
        let rows = statement
            .query_map(params![project_id, session_id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .map_err(sql_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql_error)?;
        rows
    };
    let moved_id = moved.map(|(id, _)| id);
    let (mut ordered, mut paused): (Vec<&(String, bool, i64)>, Vec<_>) = rows
        .iter()
        .filter(|row| Some(row.0.as_str()) != moved_id)
        .partition(|row| !row.1);
    if let Some(row) = moved_id.and_then(|id| rows.iter().find(|row| row.0 == id)) {
        if row.1 {
            paused.push(row);
        } else {
            ordered.push(row);
        }
    }
    ordered.extend(paused);
    for (position, (prompt_id, _, old_position)) in ordered.into_iter().enumerate() {
        if *old_position == position as i64 {
            continue;
        }
        db.execute(
            r#"
            UPDATE session_chat_queued_prompts SET position = ?4
            WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3
            "#,
            params![prompt_id, project_id, session_id, position as i64],
        )
        .map_err(sql_error)?;
    }
    Ok(())
}

/*
Reorder contract: ids the server does not know are IGNORED, and rows the caller
omitted keep their relative order AFTER the listed ones. That is what stops a
stale client from dropping a row queued from another device mid-drag — the
missing row is appended rather than deleted.
*/
pub(crate) fn reorder_queue(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    prompt_ids: &[String],
) -> Result<(), DomainStateError> {
    with_write_tx(db, |db| {
        let existing = read_snapshot(db, project_id, session_id)?.queue;
        let mut ordered: Vec<String> = Vec::with_capacity(existing.len());
        for prompt_id in prompt_ids {
            if ordered.iter().any(|id| id == prompt_id) {
                continue;
            }
            if existing.iter().any(|prompt| &prompt.id == prompt_id) {
                ordered.push(prompt_id.clone());
            }
        }
        for prompt in &existing {
            if !ordered.iter().any(|id| id == &prompt.id) {
                ordered.push(prompt.id.clone());
            }
        }
        // A drag never lifts a paused row above one that is not paused.
        let is_paused = |id: &String| {
            existing
                .iter()
                .any(|prompt| &prompt.id == id && prompt.paused)
        };
        let (mut ordered, paused): (Vec<String>, Vec<String>) =
            ordered.into_iter().partition(|id| !is_paused(id));
        ordered.extend(paused);
        let next_version = bump_queue_version(db, project_id, session_id)? as i64;
        let timestamp = now_iso();
        for (position, prompt_id) in ordered.iter().enumerate() {
            db.execute(
                r#"
                UPDATE session_chat_queued_prompts
                SET position = ?4, updatedAt = ?5, version = ?6
                WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3
                "#,
                params![
                    prompt_id,
                    project_id,
                    session_id,
                    position as i64,
                    timestamp,
                    next_version,
                ],
            )
            .map_err(sql_error)?;
        }
        Ok(())
    })
}

/// Puts the unsent text of a chat that came from another computer into its box, in the caller's
/// transaction.
pub(crate) fn put_moved_draft(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    content: &str,
) -> Result<(), DomainStateError> {
    let client_id = crate::session_chat_draft_versions::MOVED_DRAFT_CLIENT_ID;
    set_draft(db, project_id, session_id, content, client_id).map(|_| ())
}

fn set_draft(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    content: &str,
    client_id: &str,
) -> Result<SessionChatDraft, DomainStateError> {
    if content.len() > crate::zmx::GXSERVER_ZMX_SEND_TEXT_LIMIT_BYTES {
        // In the user's words, as the send says it (send_http.rs).
        return Err(DomainStateError::bad_request(
            "This message is too long to send at once. Split it into smaller parts, or attach it as a file.",
        ));
    }
    let mut draft = SessionChatDraft {
        parked: false,
        content: content.to_string(),
        origin_client_id: client_id.to_string(),
        updated_at: now_iso(),
        version: None,
        consumed_drafts: Vec::new(),
        delivered_drafts: crate::session_chat_delivered_drafts::read(
            db,
            Some((project_id, session_id)),
        )?,
    };
    // A new write must have a distinct version even in the same millisecond:
    // a send acknowledgement may be comparing against the previous stamp.
    draft.updated_at = db
        .query_row(
            r#"
        INSERT INTO session_chat_drafts (projectId, sessionId, content, originClientId, updatedAt)
        VALUES (?1, ?2, ?3, ?4, ?5)
        ON CONFLICT(projectId, sessionId) DO UPDATE SET
          content = excluded.content,
          originClientId = excluded.originClientId,
          draftId = NULL,
          revision = NULL,
          updatedAt = CASE
            WHEN excluded.updatedAt > session_chat_drafts.updatedAt THEN excluded.updatedAt
            ELSE strftime('%Y-%m-%dT%H:%M:%fZ', session_chat_drafts.updatedAt, '+0.001 seconds')
          END
        RETURNING updatedAt
        "#,
            params![
                project_id,
                session_id,
                draft.content,
                draft.origin_client_id,
                draft.updated_at,
            ],
            |row| row.get(0),
        )
        .map_err(sql_error)?;
    Ok(draft)
}

/*
CDXC:Drafts 2026-08-28:
The synced composer draft on its own, without the queue rows `read_snapshot`
carries. Draft sessions read it for the sidebar display title, published on
every presentation delta, which must never pay for the queue. A blank draft
answers `Ok(None)`, exactly like a missing row — a draft cleared to empty text
and a draft that never existed are the same state everywhere in the feature.

A FAILED read is deliberately NOT folded into `None`: "nobody typed anything"
is a claim about the user's unsent text, and a transient SQLite error is not
evidence for it. Callers that are only decorating a projection may discard the
error.
*/
/// CDXC:Drafts 2026-09-11 WHY:
/// Parked drafts retain recovery text after a terminal handoff, but the chat composer is empty; including them in either presentation read leaves a false sidebar draft dot.
pub fn read_session_chat_draft_content(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<Option<String>, DomainStateError> {
    let content = db
        .query_row(
            "SELECT content FROM session_chat_drafts WHERE projectId = ?1 AND sessionId = ?2 AND parked = 0",
            params![project_id, session_id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(sql_error)?;
    Ok(content.filter(|content| !content.trim().is_empty()))
}

/// Every non-blank, unparked synced draft, keyed by `(projectId, sessionId)`. One grouped
/// read of a table that holds at most one row per session with unsent text —
/// never one query per session, because presentation snapshots publish many
/// times a second on a busy sidebar.
pub fn read_non_blank_session_chat_draft_contents(
    db: &Connection,
) -> std::collections::HashMap<(String, String), String> {
    let Ok(mut statement) = db.prepare(
        "SELECT projectId, sessionId, content FROM session_chat_drafts WHERE parked = 0 AND TRIM(content) <> ''",
    ) else {
        return std::collections::HashMap::new();
    };
    let Ok(rows) = statement.query_map([], |row| {
        Ok((
            (row.get::<_, String>(0)?, row.get::<_, String>(1)?),
            row.get::<_, String>(2)?,
        ))
    }) else {
        return std::collections::HashMap::new();
    };
    rows.filter_map(Result::ok)
        .filter(|(_, content)| !content.trim().is_empty())
        .collect()
}

/// Every session's unsent draft (at most one row per session with unsent text) and the recovery
/// checkpoints, for the history `/api/readAppUserData` returns.
pub fn list_session_chat_drafts_value(db: &Connection) -> Result<Value, DomainStateError> {
    let mut drafts = Vec::new();
    for (project, session, draft) in crate::session_chat_draft_versions::read_all(db)? {
        let mut value = serde_json::to_value(draft)
            .map_err(|error| DomainStateError::bad_request(error.to_string()))?;
        value["projectId"] = json!(project);
        value["sessionId"] = json!(session);
        drafts.push(value);
    }
    Ok(json!({ "drafts": drafts, "recoveryDrafts": crate::session_chat_draft_recovery::read(db)? }))
}

/// Text an armed Delayed Send must deliver instead of a bare Enter: the
/// session's synced chat composer draft, when one is non-empty. Chat clients
/// hand the terminal composer's text off into this draft, so an Enter fired
/// into the pty would land on an empty input line and silently drop the
/// message the user staged.
///
/// CDXC:DelayedSend 2026-09-09 DECISION:
/// User: spaces and newlines count as empty. Whitespace-only chat drafts must not take priority over terminal input.
pub fn armed_delayed_send_draft(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<Option<SessionChatDraft>, DomainStateError> {
    Ok(read_snapshot(db, project_id, session_id)?
        .draft
        .filter(|draft| !draft.parked && !draft.content.trim().is_empty()))
}

/// Clears the synced composer draft after a Delayed Send delivered it. The
/// server origin id makes every client apply the empty draft instead of
/// treating the frame as an echo of its own edit.
pub fn clear_session_chat_draft_after_delivery(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    submitted: &SessionChatDraft,
) -> Result<(), DomainStateError> {
    let transaction =
        rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
            .map_err(sql_error)?;
    if let Some(version) = submitted.version.as_ref() {
        crate::session_chat_draft_versions::consume_in(
            &transaction,
            project_id,
            session_id,
            version,
        )?;
    } else {
        clear_session_chat_draft_after_send(
            &transaction,
            project_id,
            session_id,
            &submitted.content,
            Some(submitted),
        )?;
    }
    crate::session_chat_delivered_drafts::record(
        &transaction,
        project_id,
        session_id,
        &submitted.content,
    )?;
    transaction.commit().map_err(sql_error)
}

/// CDXC:Drafts 2026-09-05 WHY:
/// Legacy clients lack draft identities. Only clear the unchanged exact snapshot;
/// versioned clients retire their identity through session_chat_draft_versions.
pub fn clear_session_chat_draft_after_send(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    sent_text: &str,
    draft_before_send: Option<&SessionChatDraft>,
) -> Result<bool, DomainStateError> {
    let Some(draft) = draft_before_send else {
        return Ok(false);
    };
    if draft.version.is_some()
        || draft.content.trim().is_empty()
        || sent_text.trim() != draft.content.trim()
    {
        return Ok(false);
    }
    let changed = db.execute(
        "UPDATE session_chat_drafts SET content = '', originClientId = 'gxserver-chat-send',
           updatedAt = CASE WHEN ?6 > updatedAt THEN ?6
             ELSE strftime('%Y-%m-%dT%H:%M:%fZ', updatedAt, '+0.001 seconds') END
         WHERE projectId = ?1 AND sessionId = ?2 AND content = ?3 AND updatedAt = ?4 AND originClientId = ?5",
        params![project_id, session_id, draft.content, draft.updated_at, draft.origin_client_id, now_iso()],
    ).map_err(sql_error)?;
    Ok(changed > 0)
}

struct ClaimedPrompt {
    text: String,
    images: Vec<String>,
    after_restart: bool,
    rewind_failure_gen: u64,
}

/// Guarded claim: only a `queued` or `failed` row can move to `sending`, so two
/// scheduler ticks (or a tick racing a "Send now") cannot both deliver it. Automatic callers
/// (`allow_paused == false`) also refuse paused rows and rows whose session has a rewind in flight.
fn claim_prompt(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
    allow_paused: bool,
) -> Result<Option<ClaimedPrompt>, DomainStateError> {
    with_write_tx(db, |db| {
        let prompt = read_prompt(db, project_id, session_id, prompt_id)?;
        if !allow_paused && prompt.paused {
            return Ok(None);
        }
        if !allow_paused && crate::session_chat_rewind::rewind_in_flight(project_id, session_id) {
            return Ok(None);
        }
        if prompt.state == SESSION_CHAT_QUEUE_STATE_SENDING {
            return Err(DomainStateError::bad_request(
                "This message is going to the agent now, so it can't be changed.",
            ));
        }
        let rewind_failure_gen =
            crate::session_chat_rewind::native::late_failure_generation(project_id, session_id);
        let next_version = bump_queue_version(db, project_id, session_id)? as i64;
        let claimed = db
            .execute(
                r#"
                UPDATE session_chat_queued_prompts
                SET state = 'sending', errorMessage = NULL, updatedAt = ?4, version = ?5
                WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3
                  AND state IN ('queued', 'failed')
                  AND (?6 != 0 OR paused = 0)
                "#,
                params![
                    prompt_id,
                    project_id,
                    session_id,
                    now_iso(),
                    next_version,
                    allow_paused
                ],
            )
            .map_err(sql_error)?
            > 0;
        if !claimed {
            return Err(DomainStateError::bad_request(
                "This message is going to the agent now, so it can't be changed.",
            ));
        }
        Ok(Some(ClaimedPrompt {
            text: prompt.text,
            images: prompt.image_paths,
            after_restart: prompt.after_restart,
            rewind_failure_gen,
        }))
    })
}

/// Turns the row this session is delivering into a startup send, so it waits for the input box of
/// the agent the failed delivery just restarted (session_chat_queue_runtime/send_heal.rs) instead
/// of failing. False when no row is being delivered.
pub(crate) fn hold_sending_prompt_for_restart(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
) -> bool {
    open_gxserver_database(paths).is_ok_and(|db| {
        with_write_tx(&db, |db| {
            let has_sending: bool = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM session_chat_queued_prompts WHERE projectId = ?1 AND sessionId = ?2 AND state = 'sending')",
                    params![project_id, session_id],
                    |row| row.get(0),
                )
                .map_err(sql_error)?;
            if !has_sending {
                return Ok(false);
            }
            let next_version = bump_queue_version(db, project_id, session_id)? as i64;
            let changed = db
                .execute(
                    r#"
                    UPDATE session_chat_queued_prompts
                    SET startupSend = 1, version = ?3
                    WHERE projectId = ?1 AND sessionId = ?2 AND state = 'sending'
                    "#,
                    params![project_id, session_id, next_version],
                )
                .map_err(sql_error)?;
            Ok(changed > 0)
        })
        .unwrap_or(false)
    })
}

/// Turns the queued row `prompt_id` into a startup send, so it wakes its sleeping session and
/// waits for the woken agent's input box (CDXC:SessionChat 2026-10-29 in session_chat_send_wake.rs).
/// False when the row is not waiting (gone, being delivered, or already Not sent).
/// Deletes a queued row the scheduler found no longer worth sending (a thread report that went
/// stale while it waited, coordinators/stale_report.rs). False when the row is gone or going out.
pub(crate) fn drop_queued_prompt(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
) -> bool {
    drop_prompt_in(paths, project_id, session_id, prompt_id, "queued")
}

/// Deletes a row the chat did not take ("Not sent"), because what it said is sent anew.
pub(crate) fn drop_failed_prompt(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
) -> bool {
    drop_prompt_in(paths, project_id, session_id, prompt_id, "failed")
}

fn drop_prompt_in(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
    state: &str,
) -> bool {
    let dropped = open_gxserver_database(paths).is_ok_and(|db| {
        with_write_tx(&db, |db| {
            let ok = read_prompt(db, project_id, session_id, prompt_id)
                .is_ok_and(|prompt| prompt.state == state)
                && remove_prompt(db, project_id, session_id, prompt_id).is_ok();
            Ok(ok)
        })
        .unwrap_or(false)
    });
    if dropped {
        crate::session_chat_queue_attachments::remove(paths, prompt_id);
    }
    dropped
}

/// Removes stale `failed` ("Not delivered") rows for `(project_id, session_id)` inside the
/// caller's connection/transaction when a resolved thread is reopened: rows retired on session
/// close (`closed_reason`) or created at/before `before_iso` (the thread's resolve timestamp).
/// Never touches `queued` or `sending` rows, and never touches rows created after `before_iso`.
pub(crate) fn purge_stale_failed_prompts_in(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    before_iso: Option<&str>,
    closed_reason: &str,
) -> Result<Vec<String>, DomainStateError> {
    let mut stmt = db
        .prepare(
            r#"
            SELECT promptId
            FROM session_chat_queued_prompts
            WHERE projectId = ?1
              AND sessionId = ?2
              AND state = 'failed'
              AND suggestions IS NULL
              AND (errorMessage = ?3 OR (?4 IS NOT NULL AND createdAt <= ?4))
            "#,
        )
        .map_err(sql_error)?;
    let ids: Vec<String> = stmt
        .query_map(
            params![project_id, session_id, closed_reason, before_iso],
            |row| row.get::<_, String>(0),
        )
        .map_err(sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    drop(stmt);
    if ids.is_empty() {
        return Ok(ids);
    }
    for id in &ids {
        db.execute(
            "DELETE FROM session_chat_queued_prompts WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3",
            params![id, project_id, session_id],
        )
        .map_err(sql_error)?;
    }
    bump_queue_version(db, project_id, session_id)?;
    Ok(ids)
}

/// Removes the given retired `prompt_ids` plus any pre-existing `failed` rows when a resolved
/// coordinator thread is closed, so dead rows from a finished task never linger in the queue.
pub(crate) fn drop_resolved_thread_queue_rows(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
    prompt_ids: &[String],
) -> Vec<String> {
    let removed = open_gxserver_database(paths)
        .ok()
        .and_then(|db| {
            with_write_tx(&db, |db| {
                let mut ids: Vec<String> = Vec::new();
                let mut stmt = db
                    .prepare(
                        "SELECT promptId FROM session_chat_queued_prompts WHERE projectId = ?1 AND sessionId = ?2 AND state = 'failed' AND suggestions IS NULL",
                    )
                    .map_err(sql_error)?;
                for id in stmt
                    .query_map(params![project_id, session_id], |row| row.get::<_, String>(0))
                    .map_err(sql_error)?
                    .flatten()
                {
                    ids.push(id);
                }
                drop(stmt);
                for id in prompt_ids {
                    if !ids.iter().any(|existing| existing == id) {
                        ids.push(id.clone());
                    }
                }
                if ids.is_empty() {
                    return Ok(ids);
                }
                let mut deleted = Vec::new();
                for id in &ids {
                    let count = db
                        .execute(
                            "DELETE FROM session_chat_queued_prompts WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3 AND suggestions IS NULL",
                            params![id, project_id, session_id],
                        )
                        .map_err(sql_error)?;
                    if count > 0 {
                        deleted.push(id.clone());
                    }
                }
                if !deleted.is_empty() {
                    bump_queue_version(db, project_id, session_id)?;
                }
                Ok(deleted)
            })
            .ok()
        })
        .unwrap_or_default();
    for id in &removed {
        crate::session_chat_queue_attachments::remove(paths, id);
    }
    removed
}

pub(crate) fn hold_queued_prompt_for_wake(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
) -> bool {
    open_gxserver_database(paths).is_ok_and(|db| {
        with_write_tx(&db, |db| {
            let is_queued: bool = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM session_chat_queued_prompts WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3 AND state = 'queued')",
                    params![prompt_id, project_id, session_id],
                    |row| row.get(0),
                )
                .map_err(sql_error)?;
            if !is_queued {
                return Ok(false);
            }
            let next_version = bump_queue_version(db, project_id, session_id)? as i64;
            let changed = db
                .execute(
                    r#"
                    UPDATE session_chat_queued_prompts
                    SET startupSend = 1, version = ?4
                    WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3 AND state = 'queued'
                    "#,
                    params![prompt_id, project_id, session_id, next_version],
                )
                .map_err(sql_error)?;
            Ok(changed > 0)
        })
        .unwrap_or(false)
    })
}

/// Fast check for whether a session currently has any `failed` row in its prompt queue.
pub(crate) fn has_failed_prompts_in(db: &Connection, project_id: &str, session_id: &str) -> bool {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM session_chat_queued_prompts WHERE projectId = ?1 AND sessionId = ?2 AND state = 'failed')",
        params![project_id, session_id],
        |row| row.get::<_, bool>(0),
    )
    .unwrap_or(false)
}

/// Moves a `failed` prompt back to `queued` with `errorMessage = NULL` (used when a session wakes
/// or recovers after a wake failure). Returns `true` only if the row was still `failed`.
pub(crate) fn requeue_failed_prompt_in(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
) -> Result<bool, DomainStateError> {
    with_write_tx(db, |db| {
        let is_failed: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM session_chat_queued_prompts WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3 AND state = 'failed')",
                params![prompt_id, project_id, session_id],
                |row| row.get(0),
            )
            .map_err(sql_error)?;
        if !is_failed {
            return Ok(false);
        }
        let next_version = bump_queue_version(db, project_id, session_id)? as i64;
        let changed = db
            .execute(
                r#"
                UPDATE session_chat_queued_prompts
                SET state = 'queued',
                    errorMessage = NULL,
                    updatedAt = ?4,
                    version = ?5
                WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3 AND state = 'failed'
                "#,
                params![prompt_id, project_id, session_id, now_iso(), next_version],
            )
            .map_err(sql_error)?;
        Ok(changed > 0)
    })
}

/// Deletes a `failed` prompt (used when a session recovers and drops a stale automatic report or
/// obsolete delivery notice). Returns `true` only if the row was still `failed`.
pub(crate) fn delete_failed_prompt_in(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
) -> Result<bool, DomainStateError> {
    with_write_tx(db, |db| {
        let is_failed: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM session_chat_queued_prompts WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3 AND state = 'failed')",
                params![prompt_id, project_id, session_id],
                |row| row.get(0),
            )
            .map_err(sql_error)?;
        if !is_failed {
            return Ok(false);
        }
        bump_queue_version(db, project_id, session_id)?;
        let changed = db
            .execute(
                "DELETE FROM session_chat_queued_prompts WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3 AND state = 'failed'",
                params![prompt_id, project_id, session_id],
            )
            .map_err(sql_error)?;
        Ok(changed > 0)
    })
}

pub(crate) fn fail_prompt(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
    reason: &str,
) -> Result<(), DomainStateError> {
    with_write_tx(db, |db| {
        let next_version = bump_queue_version(db, project_id, session_id)? as i64;
        db.execute(
            r#"
            UPDATE session_chat_queued_prompts
            SET state = 'failed', errorMessage = ?4, updatedAt = ?5, version = ?6
            WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3
            "#,
            params![
                prompt_id,
                project_id,
                session_id,
                reason,
                now_iso(),
                next_version,
            ],
        )
        .map_err(sql_error)?;
        Ok(())
    })?;
    Ok(())
}

/// A row's `errorMessage` as clients see it, and whether it is the restart's mark on a waiting row instead.
pub(crate) fn split_restart_mark(
    state: &str,
    error_message: Option<String>,
) -> (Option<String>, bool) {
    if state != SESSION_CHAT_QUEUE_STATE_FAILED
        && error_message.as_deref() == Some(SESSION_CHAT_QUEUE_RESTART_REASON)
    {
        return (None, true);
    }
    (error_message, false)
}

pub(crate) fn read_prompt(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
) -> Result<SessionChatQueuedPrompt, DomainStateError> {
    db.query_row(
        r#"
        SELECT promptId, text, state, errorMessage, createdAt, updatedAt, startupSend, imagePaths,
          version, paused, compactReason, suggestions, comesBack
        FROM session_chat_queued_prompts
        WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3
        "#,
        params![prompt_id, project_id, session_id],
        |row| {
            let id: String = row.get(0)?;
            let version: i64 = row.get(8)?;
            let wait = queue_wait_reason(&id).unwrap_or_default();
            let (wait_reason, wait_label) = wait.words.unzip();
            let state: String = row.get(2)?;
            let (error_message, after_restart) = split_restart_mark(&state, row.get(3)?);
            Ok(SessionChatQueuedPrompt {
                send_now: wait.send_now,
                slow_start: wait.slow_start,
                wait_reason,
                wait_label,
                id,
                text: row.get(1)?,
                state,
                error_message,
                after_restart,
                created_at: row.get(4)?,
                updated_at: row.get(5)?,
                startup_send: row.get(6)?,
                image_paths: crate::session_chat_queue_attachments::decode(row.get(7)?),
                version: u64::try_from(version).ok(),
                paused: row.get(9)?,
                comes_back: row.get(12)?,
                send_request_id: None,
                compact_reason: row.get(10)?,
                suggestions: Vec::new(),
                suggestion_edited: false,
                hold_until: String::new(),
            }
            .with_entry(row.get(11)?))
        },
    )
    .optional()
    .map_err(sql_error)?
    .ok_or_else(|| DomainStateError::not_found("That queued prompt no longer exists."))
}

fn read_prompt_state(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
) -> Result<String, DomainStateError> {
    Ok(read_prompt(db, project_id, session_id, prompt_id)?.state)
}

// ---------------------------------------------------------------------------
// Params + helpers
// ---------------------------------------------------------------------------

fn snapshot_value(snapshot: &SessionChatQueueSnapshot) -> Value {
    let mut value = Map::new();
    snapshot.insert_into(&mut value);
    Value::Object(value)
}

/// The chat's queue as every answer of the queue's own calls carries it: `{queue, queueVersion}`.
pub(crate) fn queue_answer(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<Map<String, Value>, DomainStateError> {
    let mut answer = snapshot_value(&read_snapshot(db, project_id, session_id)?);
    let mut only = Map::new();
    for key in ["queue", "queueVersion"] {
        if let Some(value) = answer.get_mut(key) {
            only.insert(key.to_string(), value.take());
        }
    }
    Ok(only)
}

fn insert_prompt(value: &mut Value, prompt: &SessionChatQueuedPrompt) {
    if let (Some(object), Ok(prompt)) = (value.as_object_mut(), serde_json::to_value(prompt)) {
        object.insert("prompt".to_string(), prompt);
    }
}

fn require_target(
    db: &Connection,
    server_id: &str,
    params: &Map<String, Value>,
) -> Result<(String, String), DomainStateError> {
    let project_id = required_text(params, "projectId")?;
    let session_id = required_text(params, "sessionId")?;
    require_session(db, server_id, &project_id, &session_id)?;
    Ok((project_id, session_id))
}

fn require_session(
    db: &Connection,
    server_id: &str,
    project_id: &str,
    session_id: &str,
) -> Result<(), DomainStateError> {
    let repository = DomainRepository::new(db, server_id);
    repository
        .get_session(project_id, session_id)?
        .ok_or_else(|| DomainStateError::not_found("The session no longer exists."))?;
    Ok(())
}

fn required_text(params: &Map<String, Value>, key: &str) -> Result<String, DomainStateError> {
    let value = params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| DomainStateError::bad_request(format!("{key} is required.")))?;
    if key == "text" {
        validate_text(&value)?;
    }
    Ok(value)
}

fn optional_text(params: &Map<String, Value>, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// A row that could never be delivered is worse than a rejected queue click:
/// hold queued text to the same limit the send path enforces.
fn validate_text(text: &str) -> Result<(), DomainStateError> {
    if text.len() > crate::zmx::GXSERVER_ZMX_SEND_TEXT_LIMIT_BYTES {
        return Err(DomainStateError::bad_request(
            "This message is too long to send at once. Split it into smaller parts, or attach it as a file.",
        ));
    }
    Ok(())
}

fn bounded_reason(reason: &str) -> String {
    let reason = reason.trim();
    if reason.is_empty() {
        return "The prompt could not be delivered.".to_string();
    }
    // A row's reason is shown to the user, so it never carries a credential or terminal codes.
    crate::session_chat_send_failure::displayable_reason(reason)
}

fn create_prompt_id() -> String {
    format!("Q{}", Uuid::new_v4().simple())
}

fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn internal_error(error: anyhow::Error) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: error.to_string(),
    }
}

pub(crate) fn sql_error(error: rusqlite::Error) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("SQLite session-chat queue state error: {error}"),
    }
}
