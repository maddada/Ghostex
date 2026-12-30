//! The wire fold: what a frame or a read does to the retained snapshot.
//!
//! Ported from `apps/desktop/sidebar/session-chat-runtime/fold.ts`. The rules that must survive
//! the port, one per key:
//!
//! - Cleared when a frame that can carry them omits them: `prompt`, `terminalNotice`,
//!   `terminalActivity`, `agentFleet`, `agentTasks`.
//! - Unchanged when omitted: `working`, `agent`, `appCommands`, `returnedPrompt`, `queue`,
//!   `draft`, `retiredAsyncQuestionIds`, and `screenProbed`, which is sticky and resets only on an
//!   agent change.
//! - `selectedOptions` merges by evidence priority and then by `detectedAt`.
//! - `accountSwitch`, `pendingModelSelection`, `firstMessage` and `asyncQuestionsSince` are three-state: absent,
//!   `null` and a value all mean different things.

use ghostex_gx_protocol::shared::Shared;
use ghostex_gx_protocol::{
    ChatAppendedFrame, ChatSnapshotFrame, ChatStateFrame, ChatStatus, ReadSessionChatResult, Tri,
};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::jsnum::{js_number_of, js_number_value};

use crate::session::merge::merge_messages;
use crate::session::view_state::transcript_status_after_state;

/// The retained snapshot: the folded read result plus the keys a frame spreads in beside it.
///
/// The TypeScript folds frames and read results into one object, so a fold whose last input was a
/// frame keeps that frame's routing keys (`type`, `projectId`, `sessionId`, `serverId`,
/// `protocolVersion`). They are carried here for the same reason: the stored record must still
/// deserialize as what the TypeScript wrote.
///
/// `extra` never holds a key `result` owns, because both are written flat into one object: the
/// frame keys are the only ones the fold adds, and the read below leaves the result's own keys
/// out of it.
///
/// The transcript rides in `rows`, shared with the authoritative list ([`crate::state::ChatRow`]);
/// `result.messages` stays empty, and the record writes `rows` in its place
/// (`session::fold_serialize`).
#[derive(Clone, Debug, PartialEq)]
pub struct FoldedSnapshot {
    pub result: ReadSessionChatResult,
    pub rows: Vec<crate::state::ChatRow>,
    pub extra: Map<String, Value>,
}

/// CDXC:SessionChat 2026-10-23 WHY: Read by hand rather than derived. With two flattened fields,
/// serde hands the second (`extra`) every key of the object, including all the ones `result` reads
/// (`result` flattens the side state itself, so it does not consume its keys). Every record a
/// hydrated chat wrote back therefore held each result key twice, the transcript included; the
/// next read refused it with "duplicate field", so the chat reopened empty until its live snapshot
/// arrived, and the record was twice its size. A record written that way is still read: its first
/// copy of a key is the result as it was folded and the second is the stale one from the earlier
/// read, so the first one wins.
impl<'de> Deserialize<'de> for FoldedSnapshot {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let mut entries = deserializer.deserialize_map(FirstEntryWins)?;
        // The transcript is the bulk of a record and always the result's, so it is read on its
        // own instead of being copied into the probe that finds the result's keys.
        let messages = entries.shift_remove("messages");
        let result: ReadSessionChatResult =
            serde_json::from_value(Value::Object(entries.clone())).map_err(D::Error::custom)?;
        let owned = match serde_json::to_value(&result) {
            Ok(Value::Object(owned)) => owned,
            _ => Map::new(),
        };
        let rows: Vec<ghostex_gx_protocol::ChatMessage> = match messages {
            None | Some(Value::Null) => Vec::new(),
            Some(rows) => serde_json::from_value(rows).map_err(D::Error::custom)?,
        };
        entries.retain(|key, _| !owned.contains_key(key));
        Ok(Self {
            result,
            rows: rows.into_iter().map(std::sync::Arc::new).collect(),
            extra: entries,
        })
    }
}

/// An object's entries, keeping the first value of a key that appears more than once.
struct FirstEntryWins;

impl<'de> serde::de::Visitor<'de> for FirstEntryWins {
    type Value = Map<String, Value>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a retained chat snapshot object")
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(
        self,
        mut access: A,
    ) -> Result<Self::Value, A::Error> {
        let mut entries = Map::new();
        while let Some((key, value)) = access.next_entry::<String, Value>()? {
            entries.entry(key).or_insert(value);
        }
        Ok(entries)
    }
}

impl FoldedSnapshot {
    /// The fold as the read result it stands for, rows included: for applying a retained fold the
    /// way a read is applied, which copies the rows once.
    pub fn read_result(&self) -> ReadSessionChatResult {
        let mut result = self.result.clone();
        result.messages = self.rows.iter().map(|row| (**row).clone()).collect();
        result
    }

    /// A folded snapshot with no frame keys, its rows moved out of `result`.
    pub fn new(mut result: ReadSessionChatResult) -> Self {
        let rows = std::mem::take(&mut result.messages)
            .into_iter()
            .map(std::sync::Arc::new)
            .collect();
        Self {
            result,
            rows,
            extra: Map::new(),
        }
    }
}

/// Anything that can carry state into the fold.
pub enum StateCarrier<'a> {
    /// A `sessionChatSnapshot` or `sessionChatReplaced` frame.
    Snapshot(&'a ChatSnapshotFrame),
    /// A `sessionChatState` frame: state only, no transcript.
    State(&'a ChatStateFrame),
    /// A `readSessionChat` result.
    Read(&'a ReadSessionChatResult),
}

/// `foldSessionChatState`.
pub fn fold_state(previous: Option<&FoldedSnapshot>, incoming: StateCarrier<'_>) -> FoldedSnapshot {
    let state_only = matches!(incoming, StateCarrier::State(_));
    // `base` is what the object spread starts from: the frame for a snapshot or a read, and the
    // previous fold for a state frame, which carries no transcript of its own.
    let mut folded = match (&incoming, previous) {
        (StateCarrier::State(_), Some(previous)) => previous.clone(),
        (StateCarrier::State(_), None) => FoldedSnapshot::new(empty_result()),
        (StateCarrier::Snapshot(frame), _) => snapshot_as_result(frame, previous),
        (StateCarrier::Read(result), _) => read_as_result(result, previous),
    };
    let side = match &incoming {
        StateCarrier::Snapshot(frame) => &frame.state,
        StateCarrier::State(frame) => &frame.state,
        StateCarrier::Read(result) => &result.state,
    };
    let previous_result = previous.map(|snapshot| &snapshot.result);
    let previous_side = previous_result.map(|result| &result.state);

    let agent_changed = match (
        previous_result.and_then(|result| result.session_agent_id.as_ref()),
        incoming_session_agent_id(&incoming),
    ) {
        (Some(before), Some(after)) => !before.is_empty() && !after.is_empty() && before != after,
        _ => false,
    };

    let (epoch, seq) = position(&incoming);
    folded.result.epoch = epoch;
    folded.result.seq = seq;

    if !state_only {
        // A window is rebuilt through the merger so two rows sharing an API response id both
        // survive and the index never points at the wrong row.
        folded.rows = merge_messages(&[], &folded.rows);
    }

    folded.result.status = if state_only {
        transcript_status_after_state(
            previous_result
                .map(|result| result.status.clone())
                .unwrap_or(ChatStatus::Loading),
            incoming_status(&incoming),
        )
    } else {
        incoming_status(&incoming)
    };

    folded.result.lifecycle = incoming_lifecycle(&incoming).cloned().or(if state_only {
        previous_result.and_then(|result| result.lifecycle.clone())
    } else {
        None
    });

    folded.result.working =
        incoming_working(&incoming).or(previous_result.and_then(|result| result.working));

    // Prompt semantics: a carrier that can hold it and does not has CLEARED it.
    folded.result.state.prompt = side.prompt.clone();
    folded.result.state.terminal_notice = side.terminal_notice.clone();
    folded.result.state.agent_gone = side.agent_gone;
    folded.result.state.terminal_activity = side.terminal_activity.clone();
    folded.result.state.agent_fleet = side.agent_fleet.clone();
    folded.result.state.agent_tasks = side.agent_tasks.clone();
    folded.result.state.workflows = side.workflows.clone();

    let prev_epoch = previous_result.map(|result| result.epoch).unwrap_or(0);
    let inc_epoch = folded.result.epoch;
    let stale_inbox_version = inbox_version_is_stale(
        prev_epoch,
        previous_side.and_then(|state| state.inbox_version),
        inc_epoch,
        side.inbox_version,
    );
    if stale_inbox_version {
        folded.result.state.inbox_version = previous_side.and_then(|state| state.inbox_version);
        folded.result.state.later_question_ids =
            previous_side.and_then(|state| state.later_question_ids.clone());
        folded.result.state.removed_question_ids =
            previous_side.and_then(|state| state.removed_question_ids.clone());
        folded.result.state.retired_page_ids =
            previous_side.and_then(|state| state.retired_page_ids.clone());
        folded.result.state.starred_page_ids =
            previous_side.and_then(|state| state.starred_page_ids.clone());
        folded.result.state.opened_page_ids =
            previous_side.and_then(|state| state.opened_page_ids.clone());
        folded.result.state.read_ping_keys =
            previous_side.and_then(|state| state.read_ping_keys.clone());
        folded.result.state.reminded_question_ids =
            previous_side.and_then(|state| state.reminded_question_ids.clone());
        folded.result.state.later_question_until =
            previous_side.and_then(|state| state.later_question_until.clone());
    } else {
        folded.result.state.inbox_version = side
            .inbox_version
            .or_else(|| previous_side.and_then(|state| state.inbox_version));
        folded.result.state.later_question_ids = side
            .later_question_ids
            .clone()
            .or_else(|| previous_side.and_then(|state| state.later_question_ids.clone()));
        folded.result.state.removed_question_ids = side
            .removed_question_ids
            .clone()
            .or_else(|| previous_side.and_then(|state| state.removed_question_ids.clone()));
        folded.result.state.retired_page_ids = side
            .retired_page_ids
            .clone()
            .or_else(|| previous_side.and_then(|state| state.retired_page_ids.clone()));
        folded.result.state.starred_page_ids = side
            .starred_page_ids
            .clone()
            .or_else(|| previous_side.and_then(|state| state.starred_page_ids.clone()));
        folded.result.state.opened_page_ids = side
            .opened_page_ids
            .clone()
            .or_else(|| previous_side.and_then(|state| state.opened_page_ids.clone()));
        folded.result.state.read_ping_keys = side
            .read_ping_keys
            .clone()
            .or_else(|| previous_side.and_then(|state| state.read_ping_keys.clone()));
        folded.result.state.reminded_question_ids = side
            .reminded_question_ids
            .clone()
            .or_else(|| previous_side.and_then(|state| state.reminded_question_ids.clone()));
        folded.result.state.later_question_until = side
            .later_question_until
            .clone()
            .or_else(|| previous_side.and_then(|state| state.later_question_until.clone()));
    }
    folded.result.state.retired_async_question_ids = side
        .retired_async_question_ids
        .clone()
        .or_else(|| previous_side.and_then(|state| state.retired_async_question_ids.clone()));
    folded.result.state.agent_restarted_at = side
        .agent_restarted_at
        .clone()
        .or_else(|| previous_side.and_then(|state| state.agent_restarted_at.clone()));
    folded.result.state.secret_lines = side
        .secret_lines
        .clone()
        .or_else(|| previous_side.and_then(|state| state.secret_lines.clone()));
    folded.result.state.inbox_deliveries = side
        .inbox_deliveries
        .clone()
        .or_else(|| previous_side.and_then(|state| state.inbox_deliveries.clone()));

    folded.result.state.unavailable_modes = side
        .unavailable_modes
        .clone()
        .or_else(|| previous_side.and_then(|state| state.unavailable_modes.clone()));
    folded.result.state.claude_chrome = side
        .claude_chrome
        .clone()
        .or_else(|| previous_side.and_then(|state| state.claude_chrome.clone()));
    folded.result.state.connectors_reload = side
        .connectors_reload
        .clone()
        .or_else(|| previous_side.and_then(|state| state.connectors_reload.clone()));
    folded.result.state.non_cli_mode = side
        .non_cli_mode
        .or_else(|| previous_side.and_then(|state| state.non_cli_mode));
    folded.result.state.quote_pills = side
        .quote_pills
        .or_else(|| previous_side.and_then(|state| state.quote_pills));
    folded.result.state.queue_paused = side
        .queue_paused
        .or_else(|| previous_side.and_then(|state| state.queue_paused));
    folded.result.state.switch_to_native_queued = side
        .switch_to_native_queued
        .or_else(|| previous_side.and_then(|state| state.switch_to_native_queued));
    folded.result.state.switch_to_native_wait = side
        .switch_to_native_wait
        .clone()
        .or_else(|| previous_side.and_then(|state| state.switch_to_native_wait.clone()));

    folded.result.state.resource_index = if stale_inbox_version {
        previous_side.and_then(|state| state.resource_index.clone())
    } else {
        carried(
            side.resource_index.as_ref(),
            previous_side.and_then(|state| state.resource_index.as_ref()),
        )
    };

    folded.result.state.async_questions_since = match &side.async_questions_since {
        Tri::Absent => previous_side
            .map(|state| state.async_questions_since.clone())
            .unwrap_or(Tri::Absent),
        present => present.clone(),
    };
    folded.result.state.forked_at = match &side.forked_at {
        Tri::Absent => previous_side
            .map(|state| state.forked_at.clone())
            .unwrap_or(Tri::Absent),
        present => present.clone(),
    };

    folded.result.agent = incoming_agent(&incoming)
        .cloned()
        .or_else(|| previous_result.and_then(|result| result.agent.clone()));

    folded.result.state.agent_session_id = side.agent_session_id.clone().or(if state_only {
        previous_side.and_then(|state| state.agent_session_id.clone())
    } else {
        None
    });

    folded.result.state.selected_options = merge_options(
        if agent_changed {
            None
        } else {
            previous_side.and_then(|state| state.selected_options.as_ref())
        },
        side.selected_options.as_ref(),
    );

    folded.result.state.screen_probed = if agent_changed {
        side.screen_probed
    } else {
        match (
            side.screen_probed,
            previous_side.and_then(|state| state.screen_probed),
        ) {
            (Some(true), _) => Some(true),
            (_, Some(true)) => Some(true),
            (Some(false), previous) => previous.or(Some(false)),
            (None, previous) => previous,
        }
    };

    folded.result.state.app_commands = side
        .app_commands
        .clone()
        .or_else(|| previous_side.and_then(|state| state.app_commands.clone()));

    folded.result.state.returned_prompt = side
        .returned_prompt
        .clone()
        .or_else(|| previous_side.and_then(|state| state.returned_prompt.clone()));

    folded.result.state.opened_chat = side
        .opened_chat
        .clone()
        .or_else(|| previous_side.and_then(|state| state.opened_chat.clone()));

    folded.result.state.coordinator_threads = if stale_inbox_version {
        previous_side.and_then(|state| state.coordinator_threads.clone())
    } else {
        carried(
            side.coordinator_threads.as_ref(),
            previous_side.and_then(|state| state.coordinator_threads.as_ref()),
        )
    };

    folded.result.state.side_chats = side
        .side_chats
        .clone()
        .or_else(|| previous_side.and_then(|state| state.side_chats.clone()));

    folded.result.state.can_attach_secret = if state_only {
        side.can_attach_secret
            .or_else(|| previous_side.and_then(|s| s.can_attach_secret))
    } else {
        side.can_attach_secret
    };
    folded.result.state.secret_requests = if stale_inbox_version {
        previous_side.and_then(|state| state.secret_requests.clone())
    } else {
        side.secret_requests
            .clone()
            .or_else(|| previous_side.and_then(|state| state.secret_requests.clone()))
    };
    folded.result.state.snoozed_waits = if stale_inbox_version {
        previous_side.and_then(|state| state.snoozed_waits.clone())
    } else {
        side.snoozed_waits
            .clone()
            .or_else(|| previous_side.and_then(|state| state.snoozed_waits.clone()))
    };
    folded.result.state.owner_asks = if stale_inbox_version {
        previous_side.and_then(|state| state.owner_asks.clone())
    } else {
        side.owner_asks
            .clone()
            .or_else(|| previous_side.and_then(|state| state.owner_asks.clone()))
    };

    folded.result.state.needs_you = if stale_inbox_version {
        previous_side.and_then(|state| state.needs_you.clone())
    } else {
        side.needs_you
            .clone()
            .or_else(|| previous_side.and_then(|state| state.needs_you.clone()))
    };

    folded.result.state.branch_change = side
        .branch_change
        .clone()
        .or_else(|| previous_side.and_then(|state| state.branch_change.clone()));

    folded.result.state.session_work = if stale_inbox_version {
        previous_side.and_then(|state| state.session_work.clone())
    } else {
        side.session_work
            .clone()
            .or_else(|| previous_side.and_then(|state| state.session_work.clone()))
    };

    folded.result.state.side_chat_of = side
        .side_chat_of
        .clone()
        .or_else(|| previous_side.and_then(|state| state.side_chat_of.clone()));

    folded.result.state.agent_message_deliveries = side
        .agent_message_deliveries
        .clone()
        .or_else(|| previous_side.and_then(|state| state.agent_message_deliveries.clone()));

    folded.result.state.account_switch = match &side.account_switch {
        Tri::Absent => previous_side
            .map(|state| state.account_switch.clone())
            .unwrap_or(Tri::Absent),
        present => present.clone(),
    };
    folded.result.state.api_retry = match &side.api_retry {
        Tri::Absent => previous_side
            .map(|state| state.api_retry.clone())
            .unwrap_or(Tri::Absent),
        present => present.clone(),
    };
    folded.result.state.account_switch_queued = match &side.account_switch_queued {
        Tri::Absent => previous_side
            .map(|state| state.account_switch_queued.clone())
            .unwrap_or(Tri::Absent),
        present => present.clone(),
    };
    folded.result.state.pending_model_selection = match &side.pending_model_selection {
        Tri::Absent => previous_side
            .map(|state| state.pending_model_selection.clone())
            .unwrap_or(Tri::Absent),
        present => present.clone(),
    };
    folded.result.state.first_message = match &side.first_message {
        Tri::Absent => previous_side
            .map(|state| state.first_message.clone())
            .unwrap_or(Tri::Absent),
        present => present.clone(),
    };

    let stale_queue_version = match (
        previous_side.and_then(|state| state.queue_version),
        side.queue_version,
    ) {
        (Some(prev), Some(inc)) => inc < prev,
        _ => false,
    };
    if stale_queue_version {
        folded.result.state.queue = previous_side.and_then(|state| state.queue.clone());
        folded.result.state.queue_version = previous_side.and_then(|state| state.queue_version);
    } else {
        folded.result.state.queue = side
            .queue
            .clone()
            .or_else(|| previous_side.and_then(|state| state.queue.clone()));
        folded.result.state.queue_version = side
            .queue_version
            .or_else(|| previous_side.and_then(|state| state.queue_version));
    }

    let previous_draft = previous_side.and_then(|state| state.draft.as_ref());
    folded.result.state.draft = match &side.draft {
        // An equal merge keeps the draft already held (`Shared`), so the session's copy and this
        // one stay the same allocation.
        Some(draft) => {
            let merged = merge_draft_state(previous_draft.map(|draft| &**draft), draft);
            Some(match previous_draft {
                Some(previous) if **previous == merged => previous.clone(),
                _ => merged.into(),
            })
        }
        None => previous_draft.cloned(),
    };

    folded
}

/// True when an incoming frame/read carries a strictly older Inbox version than already applied
/// (same epoch with smaller `inbox_version`, or strictly older non-zero epoch when both carry an
/// `inbox_version`). A strictly newer `epoch` (for example after a gxserver restart) starts fresh.
pub(crate) fn inbox_version_is_stale(
    prev_epoch: i64,
    prev_version: Option<u64>,
    inc_epoch: i64,
    inc_version: Option<u64>,
) -> bool {
    let (Some(prev), Some(inc)) = (prev_version, inc_version) else {
        return false;
    };
    if prev_epoch > 0 && inc_epoch > 0 && inc_epoch != prev_epoch {
        return inc_epoch < prev_epoch;
    }
    if prev >= COUNTED_FROM_START_TIME && inc < COUNTED_FROM_START_TIME {
        return false;
    }
    inc < prev
}

/// A gxserver since 2026-12-24 counts its Inbox versions from its start time in milliseconds, an
/// older one from 1: a small version after a large one is a computer that went back to the version
/// it had before an update, not an old answer.
const COUNTED_FROM_START_TIME: u64 = 1_000_000_000_000;

/// A side value the frame carries, else the one the fold held: `incoming ?? previous`, keeping
/// the previous allocation when the frame repeats an equal value, so the fold, the session state
/// and the document go on sharing one copy (`ghostex_gx_protocol::shared::Shared`).
pub(crate) fn carried<T: PartialEq>(
    incoming: Option<&Shared<T>>,
    previous: Option<&Shared<T>>,
) -> Option<Shared<T>> {
    match (incoming, previous) {
        (Some(incoming), Some(previous)) if previous == incoming => Some(previous.clone()),
        (Some(incoming), _) => Some(incoming.clone()),
        (None, previous) => previous.cloned(),
    }
}

/// `foldSessionChatAppend`: new rows, and nothing else that is not on the frame.
pub fn fold_append(previous: &FoldedSnapshot, event: &ChatAppendedFrame) -> FoldedSnapshot {
    let mut folded = previous.clone();
    let rows = crate::session::merge::rows_of(&event.messages);
    fold_append_into(&mut folded, event, &rows);
    folded
}

/// [`fold_append`] into the retained fold itself, which every appended frame would otherwise copy
/// whole, twice. `rows` are the frame's rows as the list takes them too, so both hold one copy.
pub fn fold_append_into(
    folded: &mut FoldedSnapshot,
    event: &ChatAppendedFrame,
    rows: &[crate::state::ChatRow],
) {
    folded.result.epoch = event.base.epoch;
    folded.result.seq = event.base.seq;
    if !event.superseded_message_ids.is_empty() {
        folded.rows.retain(|message| {
            !event
                .superseded_message_ids
                .iter()
                .any(|id| id == &message.id)
        });
    }
    crate::session::merge::merge_messages_into(&mut folded.rows, rows);
    if let Some(lifecycle) = event.lifecycle.clone() {
        folded.result.lifecycle = Some(lifecycle);
    }
    if !event.messages.is_empty() {
        folded.result.status = ChatStatus::Ready;
    }
}

/// `mergeOptions`: the stronger evidence wins, then the later capture, and the three status
/// payloads fill in whatever the winner left out.
///
/// Terminal option captures, Claude statusline payloads and Codex transcript stats arrive
/// independently, so an options-only reply must not clear reported usage.
pub fn merge_options(current: Option<&Value>, incoming: Option<&Value>) -> Option<Value> {
    merge_options_detail(current, incoming).0
}

/// [`merge_options`], plus whether `setSelectedOptions` would have been handed a NEW object.
///
/// React bails out of a state update when `Object.is(next, current)`, so the identity of
/// `applySelectedOptions`'s result decided whether the controller re-rendered and therefore
/// whether `native-options.ts`'s `useLayoutEffect(applyDetected, [.., chat.selectedOptions])` fired
/// again. The TypeScript returned `current` itself only when the older capture won AND none of the
/// three status payloads had to be folded in; every other path builds a fresh object, equal value
/// or not. Callers that need that distinction (family e1's detection dep, and through it the
/// `optionWrite` round trip) take the flag; the rest use [`merge_options`].
pub fn merge_options_detail(
    current: Option<&Value>,
    incoming: Option<&Value>,
) -> (Option<Value>, bool) {
    let Some(incoming) = incoming else {
        return (current.cloned(), false);
    };
    let stronger = ["model", "effort", "mode", "permissions"]
        .iter()
        .any(|field| {
            evidence_priority(choice_source(incoming, field))
                > evidence_priority(current.and_then(|current| choice_source(current, field)))
        });
    let mut kept_current = false;
    let chosen = match current {
        Some(current)
            if !stronger
                && parse_date(detected_at(current)) > parse_date(detected_at(incoming)) =>
        {
            kept_current = true;
            current
        }
        _ => incoming,
    };
    let mut merged = chosen.clone();
    let mut spread = false;
    for key in [
        "codexStatus",
        "claudeStatus",
        "cursorStatus",
        "hermesStatus",
        "piStatus",
        "contextUsage",
    ] {
        let value = present(chosen.get(key))
            .or_else(|| present(incoming.get(key)))
            .or_else(|| current.and_then(|current| present(current.get(key))));
        if let (Some(value), Some(object)) = (value, merged.as_object_mut()) {
            object.insert(key.to_string(), value.clone());
            spread = true;
        }
    }
    (Some(merged), !kept_current || spread)
}

fn present(value: Option<&Value>) -> Option<&Value> {
    value.filter(|value| !value.is_null())
}

fn choice_source<'a>(options: &'a Value, field: &str) -> Option<&'a str> {
    options.get(field)?.get("source")?.as_str()
}

fn detected_at(options: &Value) -> Option<&str> {
    options.get("detectedAt")?.as_str()
}

/// `sessionChatOptionEvidencePriority`.
fn evidence_priority(source: Option<&str>) -> u8 {
    match source {
        Some("terminal") => 3,
        Some("statusline") => 2,
        Some("transcript") => 1,
        _ => 0,
    }
}

/// `Date.parse` of an ISO 8601 stamp, reduced to what the comparison needs: a lexicographic
/// compare of the normalized text.
///
/// Every `detectedAt` gxserver writes is `toISOString()`, which is fixed-width UTC, so ordering
/// the strings orders the instants. A value that is not such a stamp compares as absent, which is
/// what `Date.parse` returning `NaN` does in the TypeScript (every comparison against it is
/// false).
fn parse_date(value: Option<&str>) -> Option<&str> {
    value.filter(|value| value.len() >= 20 && value.ends_with('Z') && value.as_bytes()[4] == b'-')
}

/// `mergeSessionChatDraftState`, which the fold needs and family d shares.
///
/// The highest revision of a draft id wins, a consumed draft's body is emptied rather than
/// dropped, and the delivery receipts are kept newest first and bounded.
pub fn merge_draft_state(current: Option<&Value>, incoming: &Value) -> Value {
    let mut consumed: Vec<(String, f64)> = Vec::new();
    for receipt in receipts(current, "consumedDrafts")
        .into_iter()
        .chain(receipts(Some(incoming), "consumedDrafts"))
    {
        let Some(draft_id) = receipt.get("draftId").and_then(Value::as_str) else {
            continue;
        };
        // `Math.max(consumed.get(id) ?? 0, receipt.revision)` over a JSON number, which has no
        // integer form: `Value::as_i64` refused a `5.0` token and wrote 0 back into the
        // document, so every later `revision >= version.revision` saw a retired draft as live.
        let revision = js_number_of(receipt.get("revision")).unwrap_or(0.0);
        match consumed.iter_mut().find(|(id, _)| id == draft_id) {
            Some(entry) => entry.1 = entry.1.max(revision),
            None => consumed.push((draft_id.to_string(), revision)),
        }
    }

    let body = match current {
        Some(current)
            if version_field(current, "draftId") == version_field(incoming, "draftId")
                && version_field(current, "draftId").is_some()
                && version_revision(current) > version_revision(incoming) =>
        {
            current
        }
        _ => incoming,
    };
    let retired = version_field(body, "draftId").is_some_and(|draft_id| {
        consumed
            .iter()
            .find(|(id, _)| id == draft_id)
            .map(|(_, revision)| *revision)
            .unwrap_or(0.0)
            >= version_revision(body)
    });

    let mut delivered: Vec<Value> = Vec::new();
    for receipt in receipts(current, "deliveredDrafts")
        .into_iter()
        .chain(receipts(Some(incoming), "deliveredDrafts"))
    {
        let id = receipt.get("id").cloned().unwrap_or(Value::Null);
        match delivered
            .iter_mut()
            .find(|existing| existing.get("id") == Some(&id))
        {
            Some(existing) => *existing = receipt,
            None => delivered.push(receipt),
        }
    }
    delivered.sort_by(|left, right| {
        let key = |value: &Value| {
            (
                value
                    .get("deliveredAt")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                value
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            )
        };
        key(right).cmp(&key(left))
    });
    delivered.truncate(50);

    let mut merged = body.clone();
    if let Some(object) = merged.as_object_mut() {
        if retired {
            object.insert("content".to_string(), Value::String(String::new()));
        }
        object.insert(
            "consumedDrafts".to_string(),
            Value::Array(
                consumed
                    .into_iter()
                    .map(|(draft_id, revision)| {
                        let mut entry = Map::new();
                        entry.insert("draftId".to_string(), Value::String(draft_id));
                        // `JSON.stringify(5)` is `5`, not `5.0`: the receipt goes back on the
                        // wire, where an integer stays an integer.
                        entry.insert("revision".to_string(), js_number_value(revision));
                        Value::Object(entry)
                    })
                    .collect(),
            ),
        );
        object.insert("deliveredDrafts".to_string(), Value::Array(delivered));
    }
    merged
}

fn receipts(value: Option<&Value>, key: &str) -> Vec<Value> {
    value
        .and_then(|value| value.get(key))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn version_field<'a>(draft: &'a Value, key: &str) -> Option<&'a str> {
    draft.get("version")?.get(key)?.as_str()
}

/// `draft.version.revision` as JavaScript reads it: one double, whatever token carried it.
fn version_revision(draft: &Value) -> f64 {
    js_number_of(
        draft
            .get("version")
            .and_then(|version| version.get("revision")),
    )
    .unwrap_or(0.0)
}

fn empty_result() -> ReadSessionChatResult {
    ReadSessionChatResult {
        messages: Vec::new(),
        has_more: false,
        has_more_exact: None,
        before_offset: 0,
        epoch: 0,
        seq: 0,
        status: ChatStatus::Loading,
        working: None,
        fingerprint: None,
        agent: None,
        session_agent_id: None,
        available_agents: None,
        switchable_agents: None,
        chat_agents: None,
        chat_stays: None,
        uses_own_login: None,
        catch_up: None,
        session_details: None,
        send_on_pick: None,
        branch_changed_card: None,
        answers_wait_for_idle: None,
        varied_working_words: None,
        inbox_reply_in_chat: None,
        answer_tap_in_chat: None,
        model_picks_session_only: None,
        enabled_agent_icons: None,
        marked_heading_strength: None,
        chat_text_strength: None,
        chat_look: None,
        chat_view: None,
        quiet_view: None,
        status_line_pins: None,
        offer_compact_before_sending: None,
        compact_before_sending_above: None,
        compact_before_sending_choice: None,
        automatic_compactions: None,
        native_mode_switch_capable: None,
        deletes_checked: None,
        native_default_for_agent: None,
        native_switch_dismissed: None,
        preferred_chat_first: None,
        is_coordinator_thread: None,
        fork_info: None,
        subagent: None,
        error: None,
        lifecycle: None,
        state: Default::default(),
    }
}

/// A snapshot or replaced frame, spread over whatever the previous fold held.
///
/// The frame owns the transcript window, the status, the working flag, the agent and the
/// lifecycle; everything a frame has no field for (the draft metadata, the fork info, the
/// fingerprint) survives from the previous fold, which is exactly what `{...previous, ...base}`
/// does there.
/// The snapshot frame as the read result the VIEW applies: the frame's own fields and nothing
/// carried from the previous fold.
///
/// `onEvent` in `controller.ts` hands `applyAuthoritative` the EVENT; the store's fold, which
/// carries `selectedOptions`, `appCommands`, the queue and the draft forward when a frame omits
/// them, is only what is retained. Applying the fold instead re-applied the carried options as a
/// fresh detection on every replaced frame (an `optionWrite` the TypeScript brain never made, which
/// then took the acknowledgement a draft write was waiting for), and re-set the carried
/// `appCommands` as a new array.
pub fn snapshot_frame_result(frame: &ChatSnapshotFrame) -> ReadSessionChatResult {
    let mut result = snapshot_as_result(frame, None).result;
    result.messages = frame.messages.clone();
    result.epoch = frame.base.epoch;
    result.seq = frame.base.seq;
    result
}

/// Whether a snapshot owns the three read-only draft-agent fields: any of them present, `null`
/// included (`'sessionAgentId' in event`). Every gxserver socket frame omits all three; a host
/// that synthesizes snapshots from reads sends all three, `null` for the ones a promoted session's
/// read no longer carries.
pub fn snapshot_owns_draft_agents(frame: &ChatSnapshotFrame) -> bool {
    !frame.session_agent_id.is_absent()
        || !frame.available_agents.is_absent()
        || !frame.switchable_agents.is_absent()
}

fn snapshot_as_result(
    frame: &ChatSnapshotFrame,
    previous: Option<&FoldedSnapshot>,
) -> FoldedSnapshot {
    let mut folded = previous
        .cloned()
        .unwrap_or_else(|| FoldedSnapshot::new(empty_result()));
    folded.rows = crate::session::merge::rows_of(&frame.messages);
    folded.result.has_more = frame.has_more;
    folded.result.has_more_exact = frame.has_more_exact;
    folded.result.before_offset = frame.before_offset;
    folded.result.status = frame.status.clone();
    folded.result.working = frame.working;
    folded.result.agent = frame.agent.clone();
    // `{...previous, ...base}`: a frame that owns the three read-only draft-agent fields sets
    // them (an owned `null` clears one), and one that does not leaves what the previous fold held.
    if snapshot_owns_draft_agents(frame) {
        folded.result.session_agent_id = frame.session_agent_id.value().cloned();
        folded.result.available_agents = frame.available_agents.value().cloned();
        folded.result.switchable_agents = frame.switchable_agents.value().cloned();
    }
    if !frame.chat_agents.is_absent() {
        folded.result.chat_agents = frame.chat_agents.value().cloned();
    }
    folded.result.lifecycle = frame.lifecycle.clone();
    folded.result.state = frame.state.clone();
    // Only a frame synthesized from a read speaks for the view pick; a socket frame leaves the
    // previous fold's.
    if frame.chat_view.is_some() {
        folded.result.chat_view = frame.chat_view.clone();
    }
    folded.extra.insert(
        "projectId".to_string(),
        Value::String(frame.base.project_id.clone()),
    );
    folded.extra.insert(
        "sessionId".to_string(),
        Value::String(frame.base.session_id.clone()),
    );
    folded.extra.insert(
        "serverId".to_string(),
        Value::String(frame.base.server_id.clone()),
    );
    folded.extra.insert(
        "protocolVersion".to_string(),
        Value::from(frame.base.protocol_version),
    );
    folded
}

/// A read result, spread the same way.
fn read_as_result(
    result: &ReadSessionChatResult,
    previous: Option<&FoldedSnapshot>,
) -> FoldedSnapshot {
    let mut folded = previous
        .cloned()
        .unwrap_or_else(|| FoldedSnapshot::new(empty_result()));
    let FoldedSnapshot { result, rows, .. } = FoldedSnapshot::new(result.clone());
    folded.result = result;
    folded.rows = rows;
    folded
}

fn position(incoming: &StateCarrier<'_>) -> (i64, i64) {
    match incoming {
        StateCarrier::Snapshot(frame) => (frame.base.epoch, frame.base.seq),
        StateCarrier::State(frame) => (frame.base.epoch, frame.base.seq),
        StateCarrier::Read(result) => (result.epoch, result.seq),
    }
}

fn incoming_status(incoming: &StateCarrier<'_>) -> ChatStatus {
    match incoming {
        StateCarrier::Snapshot(frame) => frame.status.clone(),
        StateCarrier::State(frame) => frame.status.clone(),
        StateCarrier::Read(result) => result.status.clone(),
    }
}

fn incoming_working(incoming: &StateCarrier<'_>) -> Option<bool> {
    match incoming {
        StateCarrier::Snapshot(frame) => frame.working,
        StateCarrier::State(frame) => frame.working,
        StateCarrier::Read(result) => result.working,
    }
}

fn incoming_agent<'a>(incoming: &'a StateCarrier<'a>) -> Option<&'a String> {
    match incoming {
        StateCarrier::Snapshot(frame) => frame.agent.as_ref(),
        StateCarrier::State(_) => None,
        StateCarrier::Read(result) => result.agent.as_ref(),
    }
}

fn incoming_lifecycle<'a>(
    incoming: &'a StateCarrier<'a>,
) -> Option<&'a ghostex_gx_protocol::TurnLifecycle> {
    match incoming {
        StateCarrier::Snapshot(frame) => frame.lifecycle.as_ref(),
        StateCarrier::State(frame) => frame.lifecycle.as_ref(),
        StateCarrier::Read(result) => result.lifecycle.as_ref(),
    }
}

/// `sessionAgentId`, which is what makes an agent change detectable.
///
/// A read always carries it; an ordinary daemon frame does not, but a snapshot synthesized from a
/// read (the retained store's `snapshotEvent`, the mobile SSH host) owns it deliberately.
fn incoming_session_agent_id<'a>(incoming: &'a StateCarrier<'a>) -> Option<&'a String> {
    match incoming {
        StateCarrier::Read(result) => result.session_agent_id.as_ref(),
        StateCarrier::Snapshot(frame) => frame.session_agent_id.value(),
        _ => None,
    }
}

#[cfg(test)]
mod inbox_version_tests {
    use super::inbox_version_is_stale;

    #[test]
    fn a_computer_that_went_back_to_an_older_version_is_not_stale() {
        let now = 1_790_000_000_000;
        assert!(inbox_version_is_stale(0, Some(now + 5), 0, Some(now)));
        assert!(!inbox_version_is_stale(0, Some(5), 0, Some(now)));
        assert!(!inbox_version_is_stale(0, Some(now), 0, Some(2)));
        assert!(inbox_version_is_stale(0, Some(5), 0, Some(2)));
    }
}
