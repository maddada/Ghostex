//! Screen reader announcements for chat status changes.
//!
//! CDXC:SessionChat 2026-11-29 DECISION:
//! Screen readers announce high-signal chat status changes for the open, focused chat only: a
//! finished reply ("Claude replied"), a waiting approval ("Needs your approval"), a question
//! ("Claude has a question"), working start/stop ("Claude started working", "Claude stopped
//! working"), and a send failure ("Message not sent"). Streaming tokens never announce, rapid
//! state transitions debounce and coalesce by priority, and a busy chat is rate-limited so it
//! never floods the screen reader. Plain words only, no internal terms, no em dashes.
//!
//! Every host (desktop GPUI via AccessKit live regions, browser build via mirrored status + DOM
//! aria-live region, phone via React Native `AccessibilityInfo.announceForAccessibility`) reads
//! `document.announcement` and speaks each new `seq` once.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::composer::delivery_card::send_failure_prompt_id;
use crate::document::Document;
use crate::extras::welcome::welcome_agent_name;
use crate::questions::gates::{notice_visible, prompt_key, question_card_visible};
use crate::questions::model::{InteractivePrompt, TerminalNotice};
use crate::questions::notice_state::notice_dismiss_key;
use crate::state::{ChatContext, ChatState};

/// The debounce timer's key in the core's timer table.
pub const ANNOUNCEMENT_TIMER: &str = "announcements.debounce";

/// Settle delay for status changes (reply finished, question, started/stopped working) so brief
/// working flickers between tool calls never fire spurious announcements.
pub const DEBOUNCE_MS: f64 = 600.0;

/// Shorter settle delay for urgent changes (send failure, approval prompt).
pub const URGENT_DEBOUNCE_MS: f64 = 250.0;

/// Minimum gap between consecutive polite announcements so a busy chat never floods the reader.
pub const MIN_GAP_MS: f64 = 1_500.0;

/// Shorter minimum gap for urgent announcements (send failure, approval prompt).
pub const URGENT_MIN_GAP_MS: f64 = 500.0;

/// How urgently the screen reader should speak an announcement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnnouncementPoliteness {
    Polite,
    Assertive,
}

/// The latest screen reader announcement produced by the chat core.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Announcement {
    /// Monotonically increasing sequence number (1, 2, ...). Hosts speak each new `seq` once.
    pub seq: u64,
    /// Short plain-language text for screen readers.
    pub text: String,
    /// `polite` for normal status changes, `assertive` for urgent prompts and failures.
    pub politeness: AnnouncementPoliteness,
}

/// What kind of status change is waiting to settle before being announced.
#[derive(Clone, Debug, PartialEq, Eq)]
enum CandidateKind {
    SendFailed(String),
    NeedsApproval(String),
    HasQuestion(String),
    Replied(String),
    WorkingStarted,
    WorkingStopped,
}

impl CandidateKind {
    /// Higher numbers win when multiple status changes happen in one debounce window.
    fn priority(&self) -> u8 {
        match self {
            Self::SendFailed(_) => 5,
            Self::NeedsApproval(_) => 4,
            Self::HasQuestion(_) => 3,
            Self::Replied(_) => 2,
            Self::WorkingStarted | Self::WorkingStopped => 1,
        }
    }

    fn politeness(&self) -> AnnouncementPoliteness {
        match self {
            Self::SendFailed(_) | Self::NeedsApproval(_) => AnnouncementPoliteness::Assertive,
            Self::HasQuestion(_)
            | Self::Replied(_)
            | Self::WorkingStarted
            | Self::WorkingStopped => AnnouncementPoliteness::Polite,
        }
    }

    fn settle_ms(&self) -> f64 {
        match self {
            Self::SendFailed(_) | Self::NeedsApproval(_) => URGENT_DEBOUNCE_MS,
            Self::HasQuestion(_)
            | Self::Replied(_)
            | Self::WorkingStarted
            | Self::WorkingStopped => DEBOUNCE_MS,
        }
    }

    fn min_gap_ms(&self) -> f64 {
        match self {
            Self::SendFailed(_) | Self::NeedsApproval(_) => URGENT_MIN_GAP_MS,
            Self::HasQuestion(_)
            | Self::Replied(_)
            | Self::WorkingStarted
            | Self::WorkingStopped => MIN_GAP_MS,
        }
    }

    fn format_text(&self, agent: &str) -> String {
        match self {
            Self::SendFailed(_) => "Message not sent".to_string(),
            Self::NeedsApproval(_) => "Needs your approval".to_string(),
            Self::HasQuestion(_) => format!("{agent} has a question"),
            Self::Replied(_) => format!("{agent} replied"),
            Self::WorkingStarted => format!("{agent} started working"),
            Self::WorkingStopped => format!("{agent} stopped working"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct PendingAnnouncement {
    kind: CandidateKind,
    due_at_ms: f64,
}

/// Per-chat announcement tracker, owned by [`crate::state::ChatState`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnnouncementsState {
    /// Whether this chat is currently listening (open and focused).
    armed: bool,
    /// Whether the initial failure baseline has been captured since arming.
    armed_baseline: bool,
    /// Whether the live snapshot baseline has been captured since arming.
    primed: bool,
    /// Final reply ids already seen so history / reconnect never announces old replies.
    seen_final_ids: BTreeSet<String>,
    /// The blocking approval or question key currently seen.
    seen_attention_key: Option<String>,
    /// Open async question form ids already seen.
    seen_open_form_ids: BTreeSet<String>,
    /// Failed send keys currently seen (delivery prompt ids and deliveryFailed notices).
    seen_failed_keys: BTreeSet<String>,
    /// The `operation_error` text currently seen.
    seen_operation_error: Option<String>,
    /// The last working state baselined or announced, so short flickers do not re-announce start.
    announced_working: bool,
    /// A debounced candidate waiting for its settle/rate-limit deadline.
    pending: Option<PendingAnnouncement>,
    /// Clock when the last announcement was emitted, for rate limiting.
    last_emitted_at_ms: Option<f64>,
    /// Monotonic counter for emitted announcements.
    seq: u64,
    /// The latest emitted announcement, copied onto `Document::announcement`.
    pub current: Option<Announcement>,
}

/// Current waiting approval or interactive question, keyed so each prompt announces once.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Attention {
    Approval(String),
    Question(String),
}

impl Attention {
    fn key(&self) -> &str {
        match self {
            Self::Approval(key) | Self::Question(key) => key.as_str(),
        }
    }
}

/// Whether this chat is both visible and focused, and may emit screen reader announcements.
pub fn is_focused(state: &ChatState) -> bool {
    !state.core.hidden && state.core.focused.unwrap_or(true)
}

/// Writes the latest announcement into the assembled document.
pub fn document(state: &ChatState, into: &mut Document) {
    into.announcement = state.announcements.current.clone();
}

/// Observes chat state after transcript refresh, queues debounced candidates, and promotes any
/// settled announcement whose deadline has arrived.
pub fn observe(state: &mut ChatState, context: &ChatContext) {
    if !is_focused(state) {
        if state.announcements.armed || state.announcements.pending.is_some() {
            disarm(state);
        }
        return;
    }

    if !state.announcements.armed {
        state.announcements.armed = true;
        state.announcements.armed_baseline = false;
        state.announcements.primed = false;
    }

    let working = crate::session::working::is_working(state);
    let final_ids = state.transcript_view.final_ids.clone();
    let attention = current_attention(state);
    let open_form_ids = open_question_form_ids(state);
    let failed_keys = current_failed_send_keys(state);
    let operation_error = state.core.operation_error.clone();
    let live = state.messages.position.frame_arrived
        || state.messages.last_frame_at_ms > 0.0
        || state.messages.position.epoch.is_some();

    if !state.announcements.armed_baseline {
        state.announcements.armed_baseline = true;
        state.announcements.seen_failed_keys = failed_keys.clone();
        state.announcements.seen_operation_error = operation_error.clone();
    }

    if !state.announcements.primed {
        state.announcements.seen_final_ids = final_ids.iter().cloned().collect();
        state.announcements.seen_attention_key = attention.as_ref().map(|a| a.key().to_string());
        state.announcements.seen_open_form_ids = open_form_ids.clone();
        state.announcements.announced_working = working;
        if live {
            state.announcements.primed = true;
            return;
        }
        // Before the first live frame arrives (e.g. offline/unreachable send), still detect new
        // send failures so a failed send is announced.
        if let Some(fail_key) =
            detect_new_send_failure(&mut state.announcements, &failed_keys, &operation_error)
        {
            queue_candidate(
                &mut state.announcements,
                CandidateKind::SendFailed(fail_key),
                context.now_ms,
            );
        }
        drive_pending(
            state,
            context,
            working,
            &final_ids,
            attention.as_ref(),
            &open_form_ids,
            &failed_keys,
            &operation_error,
        );
        return;
    }

    // 1. Send failures (highest priority).
    if let Some(fail_key) =
        detect_new_send_failure(&mut state.announcements, &failed_keys, &operation_error)
    {
        queue_candidate(
            &mut state.announcements,
            CandidateKind::SendFailed(fail_key),
            context.now_ms,
        );
    }

    // 2. Blocking approvals and interactive questions.
    match attention.as_ref() {
        Some(att) => {
            if state.announcements.seen_attention_key.as_deref() != Some(att.key()) {
                state.announcements.seen_attention_key = Some(att.key().to_string());
                let kind = match att {
                    Attention::Approval(key) => CandidateKind::NeedsApproval(key.clone()),
                    Attention::Question(key) => CandidateKind::HasQuestion(key.clone()),
                };
                queue_candidate(&mut state.announcements, kind, context.now_ms);
            }
        }
        None => {
            state.announcements.seen_attention_key = None;
        }
    }

    // 3. Newly arrived unanswered question forms.
    let new_form = open_form_ids
        .iter()
        .find(|id| !state.announcements.seen_open_form_ids.contains(*id))
        .cloned();
    state.announcements.seen_open_form_ids = open_form_ids.clone();
    if let Some(form_id) = new_form {
        queue_candidate(
            &mut state.announcements,
            CandidateKind::HasQuestion(format!("form:{form_id}")),
            context.now_ms,
        );
    }

    // 4. Finished agent replies (never for every streamed token: only settled final replies).
    if final_ids.is_empty() {
        state.announcements.seen_final_ids.clear();
    } else if !state.announcements.seen_final_ids.is_empty()
        && !final_ids
            .iter()
            .any(|id| state.announcements.seen_final_ids.contains(id))
    {
        // Transcript replaced wholesale under this view: re-baseline without announcing old rows.
        state.announcements.seen_final_ids = final_ids.iter().cloned().collect();
    } else {
        let newest_seen = final_ids
            .iter()
            .rposition(|id| state.announcements.seen_final_ids.contains(id));
        let fresh = final_ids
            .iter()
            .enumerate()
            .rev()
            .find(|(at, id)| {
                !state.announcements.seen_final_ids.contains(*id)
                    && newest_seen.is_none_or(|n| *at > n)
            })
            .map(|(_, id)| id.clone());
        if let Some(reply_id) = fresh {
            let already_pending = matches!(
                state.announcements.pending.as_ref().map(|p| &p.kind),
                Some(CandidateKind::Replied(id)) if id == &reply_id
            );
            if !already_pending {
                queue_candidate(
                    &mut state.announcements,
                    CandidateKind::Replied(reply_id),
                    context.now_ms,
                );
            }
        }
    }

    // 5. Working started / stopped transitions (cancelled automatically on brief flickers).
    if working && !state.announcements.announced_working {
        if matches!(
            state.announcements.pending.as_ref().map(|p| &p.kind),
            Some(CandidateKind::WorkingStopped)
        ) {
            state.announcements.pending = None;
        } else if !matches!(
            state.announcements.pending.as_ref().map(|p| &p.kind),
            Some(CandidateKind::WorkingStarted)
        ) {
            queue_candidate(
                &mut state.announcements,
                CandidateKind::WorkingStarted,
                context.now_ms,
            );
        }
    } else if !working && state.announcements.announced_working {
        if matches!(
            state.announcements.pending.as_ref().map(|p| &p.kind),
            Some(CandidateKind::WorkingStarted)
        ) {
            state.announcements.pending = None;
        } else if !matches!(
            state.announcements.pending.as_ref().map(|p| &p.kind),
            Some(CandidateKind::WorkingStopped)
        ) {
            queue_candidate(
                &mut state.announcements,
                CandidateKind::WorkingStopped,
                context.now_ms,
            );
        }
    } else if working && state.announcements.announced_working {
        // Working resumed mid-turn before a pending stop or tentative reply settled: cancel it.
        if let Some(pending) = state.announcements.pending.as_ref() {
            let cancel = match &pending.kind {
                CandidateKind::WorkingStopped => true,
                CandidateKind::Replied(id) => !final_ids.contains(id),
                _ => false,
            };
            if cancel {
                state.announcements.pending = None;
            }
        }
    } else if !working && !state.announcements.announced_working {
        // Returned to idle before a pending WorkingStarted settled: cancel the flicker.
        if matches!(
            state.announcements.pending.as_ref().map(|p| &p.kind),
            Some(CandidateKind::WorkingStarted)
        ) {
            state.announcements.pending = None;
        }
    }

    drive_pending(
        state,
        context,
        working,
        &final_ids,
        attention.as_ref(),
        &open_form_ids,
        &failed_keys,
        &operation_error,
    );
}

#[allow(clippy::too_many_arguments)]
fn drive_pending(
    state: &mut ChatState,
    context: &ChatContext,
    working: bool,
    final_ids: &[String],
    attention: Option<&Attention>,
    open_form_ids: &BTreeSet<String>,
    failed_keys: &BTreeSet<String>,
    operation_error: &Option<String>,
) {
    let Some(pending) = state.announcements.pending.as_ref() else {
        state.core.timers.cancel(ANNOUNCEMENT_TIMER);
        return;
    };

    if context.now_ms < pending.due_at_ms {
        let delay = (pending.due_at_ms - context.now_ms).max(1.0);
        state
            .core
            .timers
            .arm(ANNOUNCEMENT_TIMER, context.now_ms, delay);
        return;
    }

    state.core.timers.cancel(ANNOUNCEMENT_TIMER);
    let pending = state.announcements.pending.take().unwrap();
    let still_valid = match &pending.kind {
        CandidateKind::SendFailed(key) => {
            if let Some(err) = key.strip_prefix("op-error:") {
                operation_error.as_deref() == Some(err)
            } else {
                failed_keys.contains(key)
            }
        }
        CandidateKind::NeedsApproval(key) => {
            matches!(attention, Some(Attention::Approval(current)) if current == key)
        }
        CandidateKind::HasQuestion(key) => {
            if let Some(form_id) = key.strip_prefix("form:") {
                open_form_ids.contains(form_id)
            } else {
                matches!(attention, Some(Attention::Question(current)) if current == key)
            }
        }
        CandidateKind::Replied(id) => final_ids.contains(id),
        CandidateKind::WorkingStarted => working && !state.announcements.announced_working,
        CandidateKind::WorkingStopped => !working && state.announcements.announced_working,
    };

    if !still_valid {
        return;
    }

    let agent = agent_display_name(state);
    let text = pending.kind.format_text(&agent);
    let politeness = pending.kind.politeness();
    let announcements = &mut state.announcements;
    announcements.seq += 1;
    announcements.current = Some(Announcement {
        seq: announcements.seq,
        text,
        politeness,
    });
    announcements.last_emitted_at_ms = Some(context.now_ms);
    match &pending.kind {
        CandidateKind::WorkingStarted => announcements.announced_working = true,
        CandidateKind::WorkingStopped | CandidateKind::Replied(_) => {
            announcements.announced_working = false;
        }
        CandidateKind::NeedsApproval(_)
        | CandidateKind::HasQuestion(_)
        | CandidateKind::SendFailed(_) => {
            announcements.announced_working = working;
        }
    }
    if matches!(pending.kind, CandidateKind::Replied(_)) {
        announcements
            .seen_final_ids
            .extend(final_ids.iter().cloned());
    }
}

fn queue_candidate(announcements: &mut AnnouncementsState, kind: CandidateKind, now_ms: f64) {
    let settle_at = now_ms + kind.settle_ms();
    let cooldown_at = announcements
        .last_emitted_at_ms
        .map_or(0.0, |last| last + kind.min_gap_ms());
    let due_at_ms = settle_at.max(cooldown_at);

    if let Some(existing) = announcements.pending.as_ref() {
        if kind.priority() < existing.kind.priority() {
            return;
        }
    }
    announcements.pending = Some(PendingAnnouncement { kind, due_at_ms });
}

fn detect_new_send_failure(
    announcements: &mut AnnouncementsState,
    failed_keys: &BTreeSet<String>,
    operation_error: &Option<String>,
) -> Option<String> {
    let new_delivery = failed_keys
        .iter()
        .find(|key| !announcements.seen_failed_keys.contains(*key))
        .cloned();
    announcements.seen_failed_keys = failed_keys.clone();

    let new_op_error = match operation_error {
        Some(err) if announcements.seen_operation_error.as_deref() != Some(err.as_str()) => {
            announcements.seen_operation_error = Some(err.clone());
            Some(format!("op-error:{err}"))
        }
        None => {
            announcements.seen_operation_error = None;
            None
        }
        _ => None,
    };

    new_delivery.or(new_op_error)
}

fn current_failed_send_keys(state: &ChatState) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for message in &state.messages.composed {
        if let Some(delivery) = message.startup_delivery.as_ref() {
            if delivery.state == "failed" {
                keys.insert(format!("delivery:{}", delivery.prompt_id));
            }
        }
    }
    if let Some(notice) = TerminalNotice::parse(state.session.terminal_notice.as_ref()) {
        if notice.kind == "deliveryFailed" && notice_visible(state) {
            let id = send_failure_prompt_id(&notice)
                .map(str::to_string)
                .unwrap_or_else(|| notice_dismiss_key(Some(&notice)).unwrap_or_default());
            keys.insert(format!("delivery:{id}"));
        }
    }
    keys
}

fn current_attention(state: &ChatState) -> Option<Attention> {
    let prompt = InteractivePrompt::parse(state.session.prompt.as_ref());
    let notice = TerminalNotice::parse(state.session.terminal_notice.as_ref());
    if let Some(prompt) = prompt.as_ref() {
        if question_card_visible(state, Some(prompt), notice.as_ref()) {
            let key = format!(
                "{}|{}",
                prompt_key(Some(prompt)).unwrap_or_default(),
                prompt.tool_use_id().unwrap_or_default()
            );
            return Some(if prompt.is_question() {
                Attention::Question(key)
            } else {
                Attention::Approval(key)
            });
        }
    }
    let notice = notice?;
    if notice_visible(state)
        && matches!(
            notice.kind.as_str(),
            "permissionPrompt" | "trustPrompt" | "permissionsWarning" | "switchConfirmPrompt"
        )
    {
        return Some(Attention::Approval(format!(
            "notice|{}",
            notice_dismiss_key(Some(&notice)).unwrap_or_default()
        )));
    }
    None
}

fn open_question_form_ids(state: &ChatState) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for form in state.transcript_view.question_forms.iter() {
        let answered = state
            .transcript_view
            .answered_pages
            .iter()
            .any(|id| id == &form.id)
            || state
                .session
                .retired_async_question_ids
                .iter()
                .any(|id| id == &form.id)
            || state
                .session
                .removed_question_ids
                .iter()
                .any(|id| id == &form.id);
        if !answered {
            ids.insert(form.id.clone());
        }
    }
    ids
}

fn agent_display_name(state: &ChatState) -> String {
    let raw = state
        .session
        .agent
        .as_deref()
        .or(state.session.session_agent_id.as_deref());
    welcome_agent_name(raw).unwrap_or_else(|| "The agent".to_string())
}

fn disarm(state: &mut ChatState) {
    state.core.timers.cancel(ANNOUNCEMENT_TIMER);
    let announcements = &mut state.announcements;
    announcements.armed = false;
    announcements.armed_baseline = false;
    announcements.primed = false;
    announcements.pending = None;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{ChatAppendedFrame, ChatFrame, ChatSnapshotFrame, ChatStateFrame};
    use crate::{ChatCore, ComposerBootRead, Event, StartConfig};
    use serde_json::{json, Value};

    fn ctx(now_ms: f64) -> ChatContext {
        ChatContext {
            now_ms,
            ..Default::default()
        }
    }

    fn text_msg(id: &str, role: &str, text: &str, ts: i64) -> Value {
        json!({
            "id": id,
            "role": role,
            "source": "transcript",
            "timestamp": ts,
            "blocks": [{ "type": "text", "text": text }],
        })
    }

    fn snapshot_frame(seq: i64, messages: Vec<Value>) -> ChatFrame {
        let frame: ChatSnapshotFrame = serde_json::from_value(json!({
            "protocolVersion": 1,
            "serverId": "S1",
            "projectId": "P1",
            "sessionId": "G1",
            "epoch": 1,
            "seq": seq,
            "status": "ready",
            "working": false,
            "messages": messages,
            "hasMore": false,
            "beforeOffset": 0,
            "agent": "claude",
        }))
        .unwrap();
        ChatFrame::Snapshot(Box::new(frame))
    }

    fn state_frame(seq: i64, body: Value) -> ChatFrame {
        let mut obj = json!({
            "protocolVersion": 1,
            "serverId": "S1",
            "projectId": "P1",
            "sessionId": "G1",
            "epoch": 1,
            "seq": seq,
            "status": "ready",
        });
        if let (Some(dst), Some(src)) = (obj.as_object_mut(), body.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        let frame: ChatStateFrame = serde_json::from_value(obj).unwrap();
        ChatFrame::State(Box::new(frame))
    }

    fn appended_frame(seq: i64, messages: Vec<Value>, body: Value) -> ChatFrame {
        let mut obj = json!({
            "protocolVersion": 1,
            "serverId": "S1",
            "projectId": "P1",
            "sessionId": "G1",
            "epoch": 1,
            "seq": seq,
            "messages": messages,
        });
        if let (Some(dst), Some(src)) = (obj.as_object_mut(), body.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        let frame: ChatAppendedFrame = serde_json::from_value(obj).unwrap();
        ChatFrame::Appended(Box::new(frame))
    }

    fn booted_core(now_ms: f64, messages: Vec<Value>) -> ChatCore {
        let mut core = ChatCore::new();
        core.handle(
            Event::Start(Box::new(StartConfig {
                client_id: "C1".into(),
                project_id: "P1".into(),
                session_id: "G1".into(),
                ..Default::default()
            })),
            ctx(now_ms),
        );
        core.handle(
            Event::ComposerBootRead(Box::new(ComposerBootRead {
                session_key: "P1:G1".into(),
                client_id: "C1".into(),
                ..Default::default()
            })),
            ctx(now_ms),
        );
        core.handle(
            Event::Frame(Box::new(snapshot_frame(1, messages))),
            ctx(now_ms),
        );
        core
    }

    #[test]
    fn initial_history_does_not_announce() {
        let core = booted_core(
            1_000.0,
            vec![
                text_msg("u1", "user", "hi", 100),
                text_msg("a1", "assistant", "hello", 200),
            ],
        );
        assert_eq!(core.document().announcement, None);
    }

    #[test]
    fn announces_working_then_finished_reply_without_streaming_flood() {
        let mut core = booted_core(1_000.0, vec![text_msg("u1", "user", "hi", 100)]);

        // Agent starts working.
        core.handle(
            Event::Frame(Box::new(state_frame(
                2,
                json!({
                    "status": "working",
                    "working": true,
                    "lifecycle": { "turnId": "t1", "state": "working", "timestamp": 1_100 }
                }),
            ))),
            ctx(1_100.0),
        );
        // Not announced before debounce elapses.
        assert_eq!(core.document().announcement, None);

        // Stream several tokens while working: none trigger individual announcements.
        for (i, token) in ["H", "He", "Hel", "Hell", "Hello"].iter().enumerate() {
            let t = 1_200.0 + (i as f64) * 50.0;
            core.handle(
                Event::Frame(Box::new(appended_frame(
                    3 + i as i64,
                    vec![text_msg("a1", "assistant", token, t as i64)],
                    json!({ "lifecycle": { "turnId": "t1", "state": "working", "timestamp": t as i64 } }),
                ))),
                ctx(t),
            );
        }
        assert_eq!(core.document().announcement, None);

        // After DEBOUNCE_MS, "Claude started working" fires once.
        core.handle(Event::Tick, ctx(1_750.0));
        assert_eq!(
            core.document().announcement,
            Some(Announcement {
                seq: 1,
                text: "Claude started working".into(),
                politeness: AnnouncementPoliteness::Polite,
            })
        );

        // More streaming tokens do not produce new announcements.
        core.handle(
            Event::Frame(Box::new(appended_frame(
                8,
                vec![text_msg("a1", "assistant", "Hello there!", 2_500)],
                json!({ "lifecycle": { "turnId": "t1", "state": "working", "timestamp": 2_500 } }),
            ))),
            ctx(2_500.0),
        );
        core.handle(Event::Tick, ctx(3_500.0));
        assert_eq!(core.document().announcement.as_ref().unwrap().seq, 1);

        // Turn completes with final reply.
        core.handle(
            Event::Frame(Box::new(state_frame(
                9,
                json!({
                    "status": "ready",
                    "working": false,
                    "lifecycle": { "turnId": "t1", "state": "completed", "timestamp": 4_000 }
                }),
            ))),
            ctx(4_000.0),
        );
        // Before settle delay: still seq 1.
        assert_eq!(core.document().announcement.as_ref().unwrap().seq, 1);

        // After settle delay: "Claude replied" (NOT "Claude stopped working").
        core.handle(Event::Tick, ctx(4_650.0));
        assert_eq!(
            core.document().announcement,
            Some(Announcement {
                seq: 2,
                text: "Claude replied".into(),
                politeness: AnnouncementPoliteness::Polite,
            })
        );
    }

    #[test]
    fn announces_stopped_working_when_interrupted_without_reply() {
        let mut core = booted_core(1_000.0, vec![text_msg("u1", "user", "hi", 100)]);

        core.handle(
            Event::Frame(Box::new(state_frame(
                2,
                json!({ "status": "working", "working": true }),
            ))),
            ctx(1_100.0),
        );
        core.handle(Event::Tick, ctx(1_750.0));
        assert_eq!(
            core.document().announcement.as_ref().unwrap().text,
            "Claude started working"
        );

        core.handle(
            Event::Frame(Box::new(state_frame(
                3,
                json!({
                    "status": "ready",
                    "working": false,
                    "lifecycle": { "turnId": "t1", "state": "interrupted", "timestamp": 3_500 }
                }),
            ))),
            ctx(3_500.0),
        );
        core.handle(Event::Tick, ctx(4_150.0));
        assert_eq!(
            core.document().announcement,
            Some(Announcement {
                seq: 2,
                text: "Claude stopped working".into(),
                politeness: AnnouncementPoliteness::Polite,
            })
        );
    }

    #[test]
    fn brief_working_flicker_does_not_announce() {
        let mut core = booted_core(1_000.0, vec![text_msg("u1", "user", "hi", 100)]);

        core.handle(
            Event::Frame(Box::new(state_frame(
                2,
                json!({ "status": "working", "working": true }),
            ))),
            ctx(1_100.0),
        );
        // Stops 200ms later before debounce fires.
        core.handle(
            Event::Frame(Box::new(state_frame(
                3,
                json!({ "status": "ready", "working": false }),
            ))),
            ctx(1_300.0),
        );
        core.handle(Event::Tick, ctx(2_500.0));
        assert_eq!(core.document().announcement, None);
    }

    #[test]
    fn announces_approval_and_question() {
        let mut core = booted_core(1_000.0, vec![text_msg("u1", "user", "hi", 100)]);

        // Approval prompt arrives.
        core.handle(
            Event::Frame(Box::new(state_frame(
                2,
                json!({
                    "status": "ready",
                    "working": false,
                    "prompt": {
                        "kind": "approval",
                        "toolUseId": "tu-1",
                        "toolName": "Bash",
                        "title": "Run command",
                        "choices": [{"id": "allow", "label": "Allow"}]
                    }
                }),
            ))),
            ctx(2_000.0),
        );
        core.handle(Event::Tick, ctx(2_300.0));
        assert_eq!(
            core.document().announcement,
            Some(Announcement {
                seq: 1,
                text: "Needs your approval".into(),
                politeness: AnnouncementPoliteness::Assertive,
            })
        );

        // Question prompt arrives later.
        core.handle(
            Event::Frame(Box::new(state_frame(
                3,
                json!({
                    "status": "ready",
                    "working": false,
                    "prompt": {
                        "kind": "question",
                        "toolUseId": "tu-2",
                        "questions": [{"question": "Which option?", "options": [{"label": "A"}]}]
                    }
                }),
            ))),
            ctx(4_000.0),
        );
        core.handle(Event::Tick, ctx(4_650.0));
        assert_eq!(
            core.document().announcement,
            Some(Announcement {
                seq: 2,
                text: "Claude has a question".into(),
                politeness: AnnouncementPoliteness::Polite,
            })
        );
    }

    #[test]
    fn announces_send_failure() {
        let mut core = booted_core(1_000.0, vec![]);
        let failed_msg = json!({
            "id": "u1",
            "role": "user",
            "source": "transcript",
            "timestamp": 2_000,
            "blocks": [{ "type": "text", "text": "hello" }],
            "startupDelivery": {
                "promptId": "p-1",
                "state": "failed",
                "reason": "Agent exited"
            }
        });
        core.handle(
            Event::Frame(Box::new(appended_frame(2, vec![failed_msg], json!({})))),
            ctx(2_000.0),
        );
        core.handle(Event::Tick, ctx(2_300.0));
        assert_eq!(
            core.document().announcement,
            Some(Announcement {
                seq: 1,
                text: "Message not sent".into(),
                politeness: AnnouncementPoliteness::Assertive,
            })
        );
    }

    #[test]
    fn unfocused_or_hidden_chat_does_not_announce_and_rebaselines_on_focus() {
        let mut core = booted_core(1_000.0, vec![text_msg("u1", "user", "hi", 100)]);

        // Lose focus.
        core.handle(Event::Focus { focused: false }, ctx(1_500.0));

        // Reply arrives while unfocused.
        core.handle(
            Event::Frame(Box::new(appended_frame(
                2,
                vec![text_msg("a1", "assistant", "done", 2_000)],
                json!({}),
            ))),
            ctx(2_000.0),
        );
        core.handle(Event::Tick, ctx(3_000.0));
        assert_eq!(core.document().announcement, None);

        // Regain focus: old reply must NOT be announced.
        core.handle(Event::Focus { focused: true }, ctx(3_500.0));
        core.handle(Event::Tick, ctx(5_000.0));
        assert_eq!(core.document().announcement, None);

        // Subsequent reply while focused DOES announce.
        core.handle(
            Event::Frame(Box::new(appended_frame(
                3,
                vec![
                    text_msg("u2", "user", "next", 5_100),
                    text_msg("a2", "assistant", "second reply", 5_200),
                ],
                json!({}),
            ))),
            ctx(5_200.0),
        );
        core.handle(Event::Tick, ctx(5_900.0));
        assert_eq!(
            core.document().announcement,
            Some(Announcement {
                seq: 1,
                text: "Claude replied".into(),
                politeness: AnnouncementPoliteness::Polite,
            })
        );
    }

    #[test]
    fn rate_limits_rapid_announcements() {
        let mut core = booted_core(1_000.0, vec![text_msg("u1", "user", "hi", 100)]);

        // Start working -> emits at 1_700.
        core.handle(
            Event::Frame(Box::new(state_frame(
                2,
                json!({ "status": "working", "working": true }),
            ))),
            ctx(1_100.0),
        );
        core.handle(Event::Tick, ctx(1_700.0));
        assert_eq!(core.document().announcement.as_ref().unwrap().seq, 1);

        // Reply finishes 200ms later (at 1_900): normal debounce would be 2_500, but MIN_GAP_MS
        // from 1_700 pushes it to 3_200 so the screen reader is not flooded.
        core.handle(
            Event::Frame(Box::new(appended_frame(
                3,
                vec![text_msg("a1", "assistant", "fast reply", 1_900)],
                json!({}),
            ))),
            ctx(1_900.0),
        );
        core.handle(
            Event::Frame(Box::new(state_frame(
                4,
                json!({
                    "status": "ready",
                    "working": false,
                    "lifecycle": { "turnId": "t1", "state": "completed", "timestamp": 1_900 }
                }),
            ))),
            ctx(1_900.0),
        );
        core.handle(Event::Tick, ctx(2_600.0));
        assert_eq!(core.document().announcement.as_ref().unwrap().seq, 1);

        core.handle(Event::Tick, ctx(3_250.0));
        assert_eq!(
            core.document().announcement,
            Some(Announcement {
                seq: 2,
                text: "Claude replied".into(),
                politeness: AnnouncementPoliteness::Polite,
            })
        );
    }
}
