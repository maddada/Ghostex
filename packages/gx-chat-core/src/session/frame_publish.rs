//! Whether a chat frame moves a value the TypeScript brain's lifecycle republished on.
//!
//! The TypeScript's lifecycle (`session-chat-controller/lifecycle.ts`) published whenever a
//! `useState` setter was handed a value that was not `Object.is` the current one, whether or not
//! the document it then built changed. `onEvent` in `controller.ts` handed most of a frame's side
//! state straight to its setters as the objects the frame parsed into, so a frame that CARRIES a
//! lifecycle, a prompt, a notice, the fleet, the task list, the app commands, the retired question
//! ids, the account switch, the pending model selection or a draft is a publish, even when every
//! value equals the last one. The core publishes when the document changed, so it missed those:
//! about seven hundred documents on the real recordings, each the frame's turn.
//!
//! [`FrameIdentity`] is the part of the state the core can compare before and after a frame (the
//! primitive setters and the two identity counters it already keeps); [`side_state_moves`] is the
//! part only the frame can answer, because a fresh object is a change by definition.

use ghostex_gx_protocol::{ChatSideState, Tri, TurnLifecycle};
use serde_json::Value;

use crate::state::ChatState;

/// The setters whose values the core holds as primitives or counters, read before and after.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameIdentity {
    status: String,
    server_working: bool,
    session_activity_working: bool,
    screen_probed: bool,
    async_questions_since: Option<i64>,
    forked_at: Option<i64>,
    agent_session_id: Option<String>,
    error: Option<String>,
    has_more: bool,
    /// `setSelectedOptions(next)` with a freshly built object.
    selected_options_generation: u64,
    /// `setSyncedDraft(merge(...))`, which always answers a new object.
    synced_draft_revision: u64,
}

impl FrameIdentity {
    pub fn capture(state: &ChatState) -> Self {
        Self {
            status: format!("{:?}", state.session.server_status),
            server_working: state.session.server_working,
            session_activity_working: state.session.session_activity_working,
            screen_probed: state.session.screen_probed,
            async_questions_since: state.session.async_questions_since,
            forked_at: state.session.forked_at,
            agent_session_id: state.session.agent_session_id.clone(),
            error: state.session.error.clone(),
            has_more: state.messages.has_more,
            selected_options_generation: state.session.selected_options_generation,
            synced_draft_revision: state.session.synced_draft_revision,
        }
    }
}

/// Whether the frame's side state is handed to a setter as a new object, measured BEFORE it is
/// applied (an omitted object field clears to `null`, which is a change only when one was set).
///
/// `lifecycle_clears` is the snapshot's `setLifecycle(result.lifecycle ?? null)`; a state or
/// appended frame only sets a lifecycle it carries.
pub fn side_state_moves(
    state: &ChatState,
    lifecycle: Option<&TurnLifecycle>,
    lifecycle_clears: bool,
    side: &ChatSideState,
) -> bool {
    side_state_moves_with_folded(state, lifecycle, lifecycle_clears, side, None)
}

/// [`side_state_moves`] reusing the already-folded `resource_index` allocation (which `carried`
/// kept equal by pointer to the previous fold when unchanged), avoiding a duplicate full JSON
/// comparison of the whole resource index on every frame.
pub fn side_state_moves_with_folded(
    state: &ChatState,
    lifecycle: Option<&TurnLifecycle>,
    lifecycle_clears: bool,
    side: &ChatSideState,
    folded_resource_index: Option<&ghostex_gx_protocol::shared::Shared<Vec<Value>>>,
) -> bool {
    let session = &state.session;
    let cleared =
        |carried: &Option<Value>, current: &Option<Value>| carried.is_some() || current.is_some();
    let nullable = |carried: &Tri<Value>, current: &Tri<Value>| match carried {
        Tri::Absent => false,
        Tri::Value(Value::Null) | Tri::Null => {
            matches!(current, Tri::Value(value) if !value.is_null())
        }
        Tri::Value(_) => true,
    };
    lifecycle.is_some()
        || (lifecycle_clears && session.lifecycle.is_some())
        || cleared(&side.prompt, &session.prompt)
        || cleared(&side.terminal_notice, &session.terminal_notice)
        || side.agent_gone.is_some()
        || session.agent_gone
        || cleared(&side.terminal_activity, &session.terminal_activity)
        || cleared(&side.agent_fleet, &session.agent_fleet)
        || cleared(&side.agent_tasks, &session.agent_tasks)
        || cleared(&side.workflows, &session.workflows)
        || side.app_commands.is_some()
        || side
            .coordinator_threads
            .as_ref()
            .is_some_and(|threads| session.coordinator_threads.as_deref() != Some(threads))
        || side
            .side_chats
            .as_ref()
            .is_some_and(|rows| session.side_chats.as_ref() != Some(rows))
        || side
            .side_chat_of
            .as_ref()
            .is_some_and(|parent| session.side_chat_of.as_ref() != Some(parent))
        || side
            .can_attach_secret
            .is_some_and(|can| can != session.can_attach_secret)
        || side
            .secret_requests
            .as_ref()
            .is_some_and(|rows| session.secret_requests.as_ref() != Some(rows))
        || side
            .snoozed_waits
            .as_ref()
            .is_some_and(|waits| session.snoozed_waits.as_ref() != Some(waits))
        || side
            .owner_asks
            .as_ref()
            .is_some_and(|rows| session.owner_asks.as_ref() != Some(rows))
        || side
            .needs_you
            .as_ref()
            .is_some_and(|rows| session.needs_you.as_ref() != Some(rows))
        || side
            .branch_change
            .as_ref()
            .is_some_and(|change| session.branch_change.as_ref() != Some(change))
        || side
            .session_work
            .as_ref()
            .is_some_and(|work| session.session_work.as_ref() != Some(work))
        || side
            .collab
            .as_ref()
            .is_some_and(|collab| session.collab.as_ref() != Some(collab))
        || side
            .agent_message_deliveries
            .as_ref()
            .is_some_and(|deliveries| session.agent_message_deliveries.as_ref() != Some(deliveries))
        || side.retired_async_question_ids.is_some()
        || side.later_question_ids.is_some()
        || side
            .agent_restarted_at
            .as_ref()
            .is_some_and(|times| &session.agent_restarted_at != times)
        || side
            .secret_lines
            .as_ref()
            .is_some_and(|lines| session.secret_lines.as_ref() != Some(lines))
        || side
            .inbox_deliveries
            .as_ref()
            .is_some_and(|deliveries| *session.inbox_deliveries != *deliveries)
        || side
            .unavailable_modes
            .as_ref()
            .is_some_and(|modes| &session.unavailable_modes != modes)
        || side
            .claude_chrome
            .as_ref()
            .is_some_and(|switch| &session.claude_chrome != switch)
        || side
            .connectors_reload
            .as_ref()
            .is_some_and(|reload| &session.connectors_reload != reload)
        || side
            .non_cli_mode
            .is_some_and(|mode| session.non_cli_mode != Some(mode))
        || side
            .quote_pills
            .is_some_and(|pills| session.quote_pills != pills)
        || side
            .queue_paused
            .is_some_and(|paused| session.queue_paused != paused)
        || side
            .switch_to_native_queued
            .is_some_and(|queued| session.switch_to_native_queued != queued)
        || side
            .switch_to_native_wait
            .as_ref()
            .is_some_and(|wait| session.switch_to_native_wait.as_ref() != Some(wait))
        || side.removed_question_ids.is_some()
        || side.retired_page_ids.is_some()
        || side.starred_page_ids.is_some()
        || side.opened_page_ids.is_some()
        || side.read_ping_keys.is_some()
        || side.reminded_question_ids.is_some()
        || side.later_question_until.is_some()
        || side.resource_index.as_ref().is_some_and(|index| {
            let effective = folded_resource_index.unwrap_or(index);
            *session.resource_index != *effective
        })
        || nullable(&side.account_switch, &session.account_switch)
        || nullable(&side.api_retry, &session.api_retry)
        || nullable(&side.account_switch_queued, &session.account_switch_queued)
        || nullable(
            &side.pending_model_selection,
            &session.pending_model_selection,
        )
        || nullable(&side.first_message, &session.first_message)
}
