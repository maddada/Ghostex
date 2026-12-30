//! Applying an authoritative read or frame to the state.
//!
//! Ported from `applyAuthoritative`, `applyAgentIdentity`, `applyQueueCarriage` and
//! `applyDraftAgentCarriage` in `packages/shared/session-chat-controller/controller.ts`.

use ghostex_gx_protocol::{ChatStatus, ReadSessionChatResult, Tri};
use serde_json::Value;

use crate::session::fold::{merge_draft_state, merge_options_detail};
use crate::session::pagination::{page_has_more, PageBoundary};
use crate::session::text::normalize_pending_text;
use crate::state::ChatState;
use crate::transcript::deferred_work::keep_held_work;

/// The identity fields a read or a frame can carry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentIdentity {
    pub agent: Option<String>,
    pub agent_session_id: Option<String>,
    /// Three-state, unlike the two above: a read spells the draft's own agent as
    /// `result.sessionAgentId ?? null`, so an omission on a read is the promotion signal and CLEARS
    /// it, while a frame carries no field at all and must leave it alone.
    pub session_agent_id: Tri<String>,
}

/// The `sessionChatState` arm of the controller's `onEvent` (`controller.ts:1010`), field by field.
///
/// A state frame carries no transcript, and the controller never runs it through
/// `applyAuthoritative`: it sets the status, the working flags, the lifecycle, the prompt, the
/// identity and the carriage keys the frame names, and touches nothing else. The core used to fold
/// the frame onto the retained snapshot and apply THAT as if a read had landed, which replaced the
/// list with the fold's window, re-derived `hasMore` and the cursor from it, and reset the history
/// prefix on every frame (a page read per frame on a real chat, none of which the TypeScript
/// brain made), and read `working` from the fold's previous value where the controller reads the
/// frame alone.
pub fn apply_state_frame(
    state: &mut ChatState,
    frame: &ghostex_gx_protocol::ChatStateFrame,
    context: &crate::state::ChatContext,
) {
    state.session.server_status = crate::session::view_state::transcript_status_after_state(
        state.session.server_status.clone(),
        frame.status.clone(),
    );
    state.session.server_working =
        frame.working == Some(true) || matches!(frame.status, ChatStatus::Working);
    if let Some(working) = frame.working {
        state.session.session_activity_working = working;
    }
    if let Some(lifecycle) = frame.lifecycle.clone() {
        state.session.lifecycle = Some(lifecycle);
    }
    state.session.prompt = frame.state.prompt.clone();
    apply_agent_identity(
        state,
        &AgentIdentity {
            agent: None,
            agent_session_id: frame.state.agent_session_id.clone(),
            session_agent_id: Tri::Absent,
        },
    );
    if let Tri::Value(since) = frame.state.async_questions_since {
        state.session.async_questions_since = Some(since);
    } else if matches!(frame.state.async_questions_since, Tri::Null) {
        state.session.async_questions_since = None;
    }
    if let Tri::Value(at) = frame.state.forked_at {
        state.session.forked_at = Some(at);
    } else if matches!(frame.state.forked_at, Tri::Null) {
        state.session.forked_at = None;
    }
    if let Some(ids) = frame.state.retired_async_question_ids.clone() {
        state.session.retired_async_question_ids = ids;
    }
    let stale_inbox = crate::session::fold::inbox_version_is_stale(
        state.session.server_inbox_epoch,
        state.session.server_inbox_version,
        frame.base.epoch,
        frame.state.inbox_version,
    );
    if !stale_inbox {
        if let Some(version) = frame.state.inbox_version {
            if state.session.server_inbox_epoch > 0
                && frame.base.epoch > state.session.server_inbox_epoch
            {
                state.session.server_inbox_epoch = frame.base.epoch;
                state.session.server_inbox_version = Some(version);
            } else {
                if frame.base.epoch > state.session.server_inbox_epoch {
                    state.session.server_inbox_epoch = frame.base.epoch;
                }
                state.session.server_inbox_version = Some(version);
            }
        }
    }
    if !stale_inbox {
        if let Some(ids) = frame.state.later_question_ids.clone() {
            *state.session.later_question_ids = ids;
        }
    }
    if let Some(times) = frame.state.agent_restarted_at.clone() {
        state.session.agent_restarted_at = times;
    }
    if let Some(lines) = frame.state.secret_lines.clone() {
        state.session.secret_lines = Some(lines);
    }
    take_inbox_deliveries(state, frame.state.inbox_deliveries.as_ref());
    if let Some(modes) = frame.state.unavailable_modes.clone() {
        state.session.unavailable_modes = modes;
    }
    if let Some(switch) = frame.state.claude_chrome.clone() {
        state.session.claude_chrome = switch;
    }
    if let Some(reload) = frame.state.connectors_reload.clone() {
        state.session.connectors_reload = reload;
    }
    if let Some(non_cli) = frame.state.non_cli_mode {
        state.session.non_cli_mode = Some(non_cli);
    }
    if let Some(pills) = frame.state.quote_pills {
        state.session.quote_pills = pills;
    }
    if let Some(paused) = frame.state.queue_paused {
        state.session.queue_paused = paused;
    }
    if let Some(queued) = frame.state.switch_to_native_queued {
        state.session.switch_to_native_queued = queued;
        state.session.switch_to_native_wait = frame.state.switch_to_native_wait.clone();
    }
    if !stale_inbox {
        if let Some(ids) = frame.state.removed_question_ids.clone() {
            *state.session.removed_question_ids = ids;
        }
        if let Some(ids) = frame.state.retired_page_ids.clone() {
            state.session.retired_page_ids = ids;
        }
        if let Some(ids) = frame.state.starred_page_ids.clone() {
            state.session.starred_page_ids = ids;
        }
        if let Some(ids) = frame.state.opened_page_ids.clone() {
            state.session.opened_page_ids = ids;
        }
        if let Some(keys) = frame.state.read_ping_keys.clone() {
            state.session.read_ping_keys = keys;
        }
        if let Some(ids) = frame.state.reminded_question_ids.clone() {
            state.session.reminded_question_ids = ids;
        }
        if let Some(until) = frame.state.later_question_until.clone() {
            state.session.later_question_until = until;
        }
        // An index equal to the one held keeps its lookups (`ResourceIndex`). The fold already took
        // the frame's index, or kept its own equal one (`fold::carried`), so the session takes that
        // same allocation and compares by address.
        if let Some(index) = frame
            .state
            .resource_index
            .as_ref()
            .map(|index| folded_side(state, |side| side.resource_index.as_ref()).unwrap_or(index))
            .cloned()
        {
            if !state
                .session
                .resource_index
                .share_with(|held| held.share_if_equal(index.clone()))
            {
                take_resource_index(state, index.into());
            }
        }
    }
    apply_selected_options(state, frame.state.selected_options.as_ref());
    state.session.terminal_notice = frame.state.terminal_notice.clone();
    state.session.agent_gone = frame.state.agent_gone == Some(true);
    crate::session::terminal::apply_terminal_activity(
        state,
        frame.state.terminal_activity.as_ref(),
        context,
    );
    state.session.agent_fleet = frame.state.agent_fleet.clone();
    state.session.agent_tasks = frame.state.agent_tasks.clone();
    state.session.workflows = frame.state.workflows.clone();
    if let Some(commands) = frame.state.app_commands.clone() {
        // `if (event.appCommands) setAppCommands(event.appCommands)`: a fresh array each time.
        state.session.app_commands = commands;
        state.messages.new_composition_identity();
    }
    if let Some(prompt) = frame.state.returned_prompt.clone() {
        apply_returned_prompt(state, &prompt);
    }
    if let Some(chat) = frame.state.opened_chat.clone() {
        state.session.opened_chat = Some(chat);
    }
    if !stale_inbox {
        if let Some(threads) = frame.state.coordinator_threads.as_ref() {
            let threads = folded_side(state, |side| side.coordinator_threads.as_ref())
                .unwrap_or(threads)
                .clone();
            state
                .session
                .coordinator_threads
                .set_if_changed(Some(threads));
            crate::extras::relayed_approvals::receive(state);
        }
    }
    if let Some(side_chats) = frame.state.side_chats.clone() {
        state.session.side_chats = Some(side_chats);
    }
    if let Some(parent) = frame.state.side_chat_of.clone() {
        state.session.side_chat_of = Some(parent);
    }
    if let Some(can) = frame.state.can_attach_secret {
        state.session.can_attach_secret = can && !state.core.private_attachments_blocked;
    }
    if !stale_inbox {
        if let Some(requests) = frame.state.secret_requests.clone() {
            crate::extras::secret_requests::receive(state, requests);
        }
        if let Some(waits) = frame.state.snoozed_waits.clone() {
            state.session.snoozed_waits = Some(waits);
        }
        if let Some(asks) = frame.state.owner_asks.clone() {
            crate::extras::owner_asks::receive(state, asks);
        }
        if let Some(needs_you) = frame.state.needs_you.clone() {
            state.session.needs_you = Some(needs_you);
        }
    }
    if let Some(branch_change) = frame.state.branch_change.clone() {
        state.session.branch_change = Some(branch_change);
    }
    if !stale_inbox {
        if let Some(work) = frame.state.session_work.clone() {
            state.session.session_work.set_if_changed(Some(work));
        }
    }
    if let Some(answers) = frame.state.relayed_answers.clone() {
        state.session.relayed_answers = Some(answers);
    }
    if let Some(autopilot) = frame.state.autopilot.clone() {
        state.session.autopilot = Some(autopilot);
    }
    if let Some(collab) = frame.state.collab.clone() {
        *state.session.collab = Some(collab);
        crate::extras::collab::settle_held_answers(state);
    }
    if let Some(deliveries) = frame.state.agent_message_deliveries.clone() {
        state.session.agent_message_deliveries = Some(deliveries);
    }
    if frame.state.screen_probed == Some(true) {
        state.session.screen_probed = true;
    }
    apply_queue_carriage_versioned(
        state,
        &frame.state.account_switch,
        &frame.state.api_retry,
        &frame.state.pending_model_selection,
        frame.state.queue.as_ref(),
        frame.state.queue_version,
        frame.state.draft.as_deref(),
    );
    crate::menus::busy_switch::apply(state, &frame.state.account_switch_queued);
    crate::composer::first_message::apply(state, &frame.state.first_message);
}

/// CDXC:AgentProviders 2026-09-14 WHY:
/// Invalidate retained usage before folding a replacement agent's options, so an options-only
/// reply cannot inherit the previous provider's usage.
/// Learning an identity for the first time does not invalidate evidence already received from that
/// same conversation.
pub fn apply_agent_identity(state: &mut ChatState, patch: &AgentIdentity) {
    let session = &mut state.session;
    let account_changed = differs(&session.agent, &patch.agent)
        || differs(
            &session.session_agent_id,
            &patch.session_agent_id.value().cloned(),
        );
    let changed = account_changed || differs(&session.agent_session_id, &patch.agent_session_id);
    // `accountChanged ? {accounts: undefined} : {}` on the presentation write below: the cached
    // account belongs to the account that is going away.
    session.presentation.account_changed |= account_changed;
    if changed {
        // `setSelectedOptions(null)` bails out when it was already null, so only a real clear is
        // a new identity for family e1's detection dep.
        if session.selected_options.is_some() {
            session.selected_options_generation =
                session.selected_options_generation.wrapping_add(1);
        }
        session.selected_options = None;
        session.screen_probed = false;
        session.async_questions_since = None;
        session.forked_at = None;
        session.retired_async_question_ids = Vec::new();
        session.agent_restarted_at = Vec::new();
        session.secret_lines = None;
        session.unavailable_modes = Vec::new();
        session.claude_chrome = Default::default();
        session.connectors_reload = Default::default();
        // Ghostex-owned session Inbox state (later/removed/opened/read_pings/resource_index)
        // belongs to the Ghostex session row in SQLite, not to a single underlying agent
        // transcript UUID: wiping it on a reconnect/compaction `agent_session_id` change when a
        // deduped state frame omits `resourceIndex` unmasked removed/snoozed items and flickered
        // them back into the Inbox. Only clear on an explicit agent/account replacement.
        if account_changed {
            // CDXC:SessionChat 2026-12-24 WHY: Native or Terminal-based belongs to the Ghostex
            // session, so a new `agent_session_id` alone (a compaction, a fresh start) keeps it.
            // Clearing it to "Terminal-based" there offered Switch to Native on a Native chat
            // until the next frame. Another agent leaves it unknown until gxserver says.
            session.non_cli_mode = None;
            session.quote_pills = false;
            session.queue_paused = false;
            session.switch_to_native_queued = false;
            session.switch_to_native_wait = None;
            *session.later_question_ids = Vec::new();
            *session.removed_question_ids = Vec::new();
            session.retired_page_ids = Vec::new();
            session.starred_page_ids = Vec::new();
            session.opened_page_ids = Vec::new();
            session.read_ping_keys = Vec::new();
            session.reminded_question_ids = Vec::new();
            session.later_question_until = Default::default();
            *session.resource_index = Default::default();
        }
    }
    if patch.agent.is_some() {
        session.agent = patch.agent.clone();
    }
    if patch.agent_session_id.is_some() {
        session.agent_session_id = patch.agent_session_id.clone();
    }
    if !patch.session_agent_id.is_absent() {
        session.session_agent_id = patch.session_agent_id.value().cloned();
    }
}

/// Both sides known and different. A field learned for the first time never counts as a change.
fn differs(current: &Option<String>, next: &Option<String>) -> bool {
    matches!((current, next), (Some(current), Some(next)) if current != next)
}

/// The chat's new index. A page whose answers the user took back since the last one no longer
/// counts as answered here, whatever this chat saw arrive before.
fn take_resource_index(
    state: &mut ChatState,
    index: crate::questions::resource_index::ResourceIndex,
) {
    let before = std::mem::replace(&mut *state.session.resource_index, index);
    let reopened: Vec<String> = (state.session.resource_index.view())
        .newly_taken_back(before.view())
        .cloned()
        .collect();
    for id in reopened {
        state.extras.panels.answered_page_ids.remove(&id);
        state.extras.panels.pending_page_submits.remove(&id);
        state.extras.panels.page_question_counts.remove(&id);
        crate::extras::inbox_catch_up::reopened(&mut state.extras.panels.inbox_catch_up, &id);
    }
}

/// CDXC:AgentScreenDetection 2026-09-08 WHY:
/// Option captures have their own timestamps; a transcript snapshot winning the seed-read race
/// must not discard terminal evidence.
/// The option store orders each field by source, then capture time; an older reply carrying
/// stronger evidence must reach that store too.
pub fn apply_selected_options(state: &mut ChatState, detected: Option<&Value>) {
    if detected.is_none() {
        return;
    }
    let (merged, fresh_identity) =
        merge_options_detail(state.session.selected_options.as_ref(), detected);
    state.session.selected_options = merged;
    // `setSelectedOptions(next)` re-renders only on a new object, and that render is what re-fires
    // family e1's detection effect. The counter is that identity, carried where a Rust `Option`
    // cannot.
    if fresh_identity {
        state.session.selected_options_generation =
            state.session.selected_options_generation.wrapping_add(1);
    }
}

/// CDXC:SessionChat 2026-09-04 DECISION:
/// User: the optimistic echo of a prompt the agent handed back must leave the transcript with it.
/// The echo never had a transcript twin to prune it (the message was never recorded), and an
/// Escape typed in the terminal never reached this client's own interrupt, so the returned prompt
/// is what retires it.
pub fn apply_returned_prompt(state: &mut ChatState, prompt: &Value) {
    state.session.returned_prompt = Some(prompt.clone());
    let returned = normalize_pending_text(prompt.get("text").and_then(Value::as_str).unwrap_or(""));
    state
        .pending
        .sends
        .retain(|entry| normalize_pending_text(&entry.text) != returned);
}

/// Records the authoritative server queue (`server_queue_prompts`), updates `queue_prompts`, and
/// re-applies any active optimistic inline-answer overlays on top.
/// Applies a server queue snapshot guarded by the server's monotonic `queueVersion`: an older
/// snapshot or delayed RPC result never overwrites a newer server queue or resurrects removed
/// prompts.
pub(crate) fn apply_server_queue_versioned(
    state: &mut ChatState,
    queue: &[Value],
    queue_version: Option<u64>,
    force: bool,
) -> bool {
    if let (Some(current), Some(incoming)) = (state.session.server_queue_version, queue_version) {
        if incoming < current {
            return false;
        }
    }
    let version_advanced = match (state.session.server_queue_version, queue_version) {
        (None, Some(_)) => true,
        (Some(current), Some(incoming)) => incoming > current,
        _ => false,
    };
    let server_changed = state
        .session
        .server_queue_prompts
        .as_deref()
        .is_some_and(|known| known != queue)
        || (state.session.server_queue_prompts.is_none()
            && state.session.queue_prompts.as_deref() != Some(queue));
    let optimistically_diverged = state.composer.queue_mutations.is_empty()
        && !crate::questions::inline_answers::has_pending_queue_updates(state)
        && state.session.queue_prompts.as_deref() != Some(queue);
    if !force
        && !version_advanced
        && !server_changed
        && !optimistically_diverged
        && !crate::questions::inline_answers::has_pending_queue_updates(state)
    {
        return false;
    }
    if let Some(incoming) = queue_version {
        state.session.server_queue_version = Some(
            state
                .session
                .server_queue_version
                .map_or(incoming, |current| current.max(incoming)),
        );
    }
    if server_changed || version_advanced || state.session.server_queue_prompts.is_none() {
        state.session.server_queue_prompts = Some(queue.to_vec());
        state.session.queue_revision = state.session.queue_revision.saturating_add(1);
    } else if !force && !optimistically_diverged && state.session.server_queue_prompts.is_some() {
        // Server's queue is unchanged: avoid clobbering optimistic inline overlays on repeated
        // heartbeats while ensuring in-flight updates still project any missing edits.
        return false;
    }
    let shown = crate::composer::queue_press::project(state, queue);
    if state.session.queue_prompts.as_deref() != Some(shown.as_slice()) {
        *state.session.queue_prompts = Some(shown);
        state.messages.new_composition_identity();
    }
    crate::questions::inline_answers::on_server_queue_prompts(state);
    true
}

/// Folds the two queue-carriage fields with their DIFFERENT omission rules: an absent `queue`
/// leaves the capability, and the list, exactly as it was; an absent `draft` means unchanged.
/// Neither ever clears anything, because clearing a draft is an explicit empty `content` from the
/// server.
pub fn apply_queue_carriage(
    state: &mut ChatState,
    account_switch: &Tri<Value>,
    api_retry: &Tri<Value>,
    pending_model_selection: &Tri<Value>,
    queue: Option<&Vec<Value>>,
    draft: Option<&Value>,
) {
    apply_queue_carriage_versioned(
        state,
        account_switch,
        api_retry,
        pending_model_selection,
        queue,
        None,
        draft,
    );
}

pub fn apply_queue_carriage_versioned(
    state: &mut ChatState,
    account_switch: &Tri<Value>,
    api_retry: &Tri<Value>,
    pending_model_selection: &Tri<Value>,
    queue: Option<&Vec<Value>>,
    queue_version: Option<u64>,
    draft: Option<&Value>,
) {
    if !matches!(account_switch, Tri::Absent) {
        state.session.account_switch = account_switch.clone();
    }
    if !matches!(api_retry, Tri::Absent) {
        state.session.api_retry = api_retry.clone();
    }
    if !matches!(pending_model_selection, Tri::Absent) {
        state.session.pending_model_selection = pending_model_selection.clone();
    }
    if let Some(queue) = queue {
        // Every state frame repeats the (usually empty) queue; only a real change replaces it, so
        // a new identity for the same rows cannot dirty every consumer down to the projection.
        apply_server_queue_versioned(state, queue, queue_version, false);
    }
    if let Some(draft) = draft {
        // Every state frame of an older gxserver repeats the draft: an equal merge keeps the value
        // the document already shares (`document::SharedValue`), and a merge equal to the fold's
        // takes the fold's, so the two hold one copy.
        let merged = merge_draft_state(state.session.synced_draft.as_deref(), draft);
        if state.session.synced_draft.as_deref() != Some(&merged) {
            let folded = folded_side(state, |side| side.draft.as_ref())
                .filter(|folded| ***folded == merged)
                .cloned();
            state.session.synced_draft = Some(folded.unwrap_or_else(|| merged.into()));
        }
        state.session.synced_draft_revision += 1;
    }
}

/// Makes the session state's coordinator threads, resource index and synced draft the fold's own
/// allocations where their values are equal (`ghostex_gx_protocol::shared::Shared`): a seed read,
/// a snapshot frame and the fold each parse their own copy, equal or not, and a coordinator chat's
/// copies are megabytes each.
pub fn share_side_with_fold(state: &mut ChatState) {
    let Some(side) = state
        .messages
        .snapshot
        .as_ref()
        .map(|folded| &folded.result.state)
    else {
        return;
    };
    let threads = side.coordinator_threads.clone();
    let index = side.resource_index.clone();
    let draft = side.draft.clone();
    if let Some(threads) = threads {
        if !state
            .session
            .coordinator_threads
            .as_ref()
            .is_some_and(|held| held.same(&threads))
        {
            state.session.coordinator_threads.share_equal(Some(threads));
        }
    }
    if let Some(index) = index {
        if !state.session.resource_index.shares(&index) {
            state.session.resource_index.share_with(|held| {
                held.share_if_equal(index);
            });
        }
    }
    if let Some(draft) = draft {
        if state
            .session
            .synced_draft
            .as_ref()
            .is_some_and(|held| !held.same(&draft) && *held == draft)
        {
            state.session.synced_draft = Some(draft);
        }
    }
}

/// A side value of the retained fold, which a state frame folds before it is applied here.
fn folded_side<'a, T>(
    state: &'a ChatState,
    field: impl Fn(&'a ghostex_gx_protocol::ChatSideState) -> Option<&'a T>,
) -> Option<&'a T> {
    state
        .messages
        .snapshot
        .as_ref()
        .and_then(|folded| field(&folded.result.state))
}

/// CDXC:Drafts 2026-08-28:
/// Folded from READ RESULTS ONLY. Snapshot, replaced and state frames have no field for either
/// value, so folding them in the authoritative path (which frames also go through) would clear the
/// switcher on the next frame. An omission on a read is the promotion signal and clears both.
pub fn apply_draft_agent_carriage(state: &mut ChatState, result: &ReadSessionChatResult) {
    crate::transcript::view_sync::read_carried(state, result.chat_view.as_ref());
    apply_agent_identity(
        state,
        &AgentIdentity {
            agent: result.agent.clone(),
            agent_session_id: result.state.agent_session_id.clone(),
            session_agent_id: match result.session_agent_id.clone() {
                Some(id) => Tri::Value(id),
                None => Tri::Null,
            },
        },
    );
    state.session.available_agents = result.available_agents.clone();
    state.session.chat_agents = result.chat_agents.clone();
    // A snapshot synthesized from a read names the agents alone.
    match result.chat_stays {
        Some(stays) => state.session.chat_stays = stays,
        None if result.chat_agents.is_none() => state.session.chat_stays = false,
        None => {}
    }
    state.session.agent_fields_known = true;
    state.session.switchable_agents = result
        .switchable_agents
        .clone()
        .filter(|value| value.as_array().is_none_or(|rows| !rows.is_empty()));
    // Snapshots synthesized from a read, and older daemons, leave it out: only a read that says
    // so changes it, so a frame never brings the account panel back.
    if let Some(uses_own_login) = result.uses_own_login {
        state.session.uses_own_login = uses_own_login;
    }
    if let Some(catch_up) = result.catch_up {
        state.core.catch_up_enabled = catch_up;
    }
    if let Some(session_details) = result.session_details {
        state.core.session_details_enabled = session_details;
    }
    if let Some(send_on_pick) = result.send_on_pick {
        state.core.send_on_pick_enabled = send_on_pick;
    }
    if let Some(enabled) = result.branch_changed_card {
        state.core.branch_changed_card_enabled = enabled;
    }
    if let Some(wait) = result.answers_wait_for_idle {
        state.core.answers_wait_for_idle = wait;
    }
    if let Some(varied) = result.varied_working_words {
        state.core.varied_working_words = varied;
    }
    if let Some(in_chat) = result.inbox_reply_in_chat {
        state.core.inbox_reply_in_chat = in_chat;
    }
    if let Some(in_chat) = result.answer_tap_in_chat {
        state.core.answer_tap_supported = true;
        state.core.answer_tap_in_chat = in_chat;
    }
    if let Some(session_only) = result.model_picks_session_only {
        state.core.model_picks_session_only = session_only;
    }
    if let Some(icons) = &result.enabled_agent_icons {
        state.session.enabled_agent_icons = Some(icons.clone());
    }
    if let Some(strength) = result.marked_heading_strength {
        state.core.marked_heading_strength =
            crate::transcript::marked_sections::heading_strength(strength);
    }
    if let Some(strength) = result.chat_text_strength {
        state.core.chat_text_strength = crate::transcript::text_strength::text_strength(strength);
    }
    if let Some(look) = &result.chat_look {
        crate::transcript::chat_look::apply_from_read(&mut state.transcript_view, look);
    }
    if let Some(quiet) = &result.quiet_view {
        crate::transcript::quiet_view::apply_from_read(state, quiet);
    }
    if let Some(pins) = &result.status_line_pins {
        state.pickers.context.computer.records = Some(pins.clone());
    }
    if let Some(on) = &result.automatic_compactions {
        crate::transcript::compaction::apply_read(state, on);
    }
    if !state.core.offer_compact_before_sending_from_host {
        if let Some(offer) = result.offer_compact_before_sending {
            state.core.offer_compact_before_sending = Some(offer);
        }
    }
    if !state.core.compact_before_sending_above_from_host {
        if let Some(above) = &result.compact_before_sending_above {
            state.core.compact_before_sending_above = Some(above.clone());
        }
    }
    if !state.core.compact_before_sending_choice_from_host {
        if let Some(choice) = &result.compact_before_sending_choice {
            state.core.compact_before_sending_choice = Some(choice.clone());
        }
    }
    if let Some(checked) = result.deletes_checked {
        state.session.deletes_checked = Some(checked);
    }
    if let Some(capable) = result.native_mode_switch_capable {
        state.session.native_mode_switch_capable = capable;
    }
    if let Some(default_native) = result.native_default_for_agent {
        state.session.native_default_for_agent = Some(default_native);
    }
    if let Some(dismissed) = result.native_switch_dismissed {
        state.session.native_switch_dismissed = Some(dismissed);
    }
    if let Some(chat_first) = result.preferred_chat_first {
        state.session.preferred_chat_first = Some(chat_first);
    }
    if let Some(is_thread) = result.is_coordinator_thread {
        state.session.is_coordinator_thread = Some(is_thread);
    }
}

/// Takes whether the chat is Native, and its queued switch, from a read whose transcript is not
/// applied (a light seed, or a seed a snapshot outran). `newest` is false once a frame has landed:
/// the frame's word stands then, and the read only fills in what is still unknown.
///
/// CDXC:SessionChat 2026-12-24 WHY:
/// These reads bring `nativeModeSwitchCapable`, so taking that without the mode the same read
/// carries showed Switch to Native on every loading Native chat until its first snapshot.
pub fn apply_read_mode(state: &mut ChatState, result: &ReadSessionChatResult, newest: bool) {
    if !newest && state.session.non_cli_mode.is_some() {
        return;
    }
    let before = (
        state.session.non_cli_mode,
        state.session.switch_to_native_queued,
    );
    if let Some(non_cli) = result.state.non_cli_mode {
        state.session.non_cli_mode = Some(non_cli);
    }
    if let Some(queued) = result.state.switch_to_native_queued {
        state.session.switch_to_native_queued = queued;
        state.session.switch_to_native_wait = result.state.switch_to_native_wait.clone();
    }
    if before
        != (
            state.session.non_cli_mode,
            state.session.switch_to_native_queued,
        )
    {
        state.core.request_publish();
    }
}

/// Applies a saved copy with `apply`, keeping what only a live read may say about the Switch to
/// Native offer, and the mode when something newer than the copy already named it.
pub fn apply_saved_copy(state: &mut ChatState, apply: impl FnOnce(&mut ChatState)) {
    let session = &state.session;
    let mode = session.non_cli_mode;
    let capable = session.native_mode_switch_capable;
    let default_native = session.native_default_for_agent;
    let dismissed = session.native_switch_dismissed;
    let chat_first = session.preferred_chat_first;
    let is_thread = session.is_coordinator_thread;
    apply(state);
    let session = &mut state.session;
    session.non_cli_mode = mode.or(session.non_cli_mode);
    session.native_mode_switch_capable = capable;
    session.native_default_for_agent = default_native;
    session.native_switch_dismissed = dismissed;
    session.preferred_chat_first = chat_first;
    session.is_coordinator_thread = is_thread;
}

/// Applies one authoritative result: a seed read, a resync read, a snapshot, or the cached
/// snapshot the host seeded the core with.
///
/// `restore_presentation` is false only when the identity the host had cached disagrees with the
/// one the snapshot carries, which is the case a stale presentation cache must not win.
///
/// CDXC:SessionChat 2026-11-05 WHY:
/// A retained transcript can still carry a question, an approval or the terminal card of a screen dialog that was answered elsewhere.
/// `restore_blocking` is false for retained folds: keep the current prompt and terminal notice until a live frame or tail read confirms what is still open, without rolling back a live prompt or notice that arrived first.
pub fn apply_authoritative(
    state: &mut ChatState,
    result: &ReadSessionChatResult,
    restore_presentation: bool,
    restore_blocking: bool,
    context: &crate::state::ChatContext,
) {
    // Only a live frame or read restores blocking state; the saved copies never do.
    if restore_blocking {
        crate::extras::saved_copy::confirmed(state);
    }
    // A detail-mode history prefix survives a re-read of the same epoch when the window still
    // overlaps it; otherwise the prefix is dropped and the cursor restarts.
    let overlap = result
        .messages
        .first()
        .and_then(|first| state.messages.index_by_id.get(&first.id).copied());
    let keep_history = state
        .messages
        .history_epoch
        .is_some_and(|epoch| epoch == result.epoch)
        && overlap.is_some();

    let next_messages = if let Some(overlap) = overlap.filter(|_| keep_history) {
        let mut rows = state.messages.list[..overlap].to_vec();
        rows.extend(result.messages.iter().map(|message| {
            let carried = state
                .messages
                .index_by_id
                .get(&message.id)
                .and_then(|at| state.messages.list.get(*at))
                .and_then(|old| old.deferred_work.clone());
            // Without the notes added for the agent, as every row from the wire
            // (`merge::shown_row`).
            let shown = crate::session::merge::shown_row(message);
            match carried {
                Some(deferred) => {
                    let mut next = (*shown).clone();
                    next.deferred_work = Some(deferred);
                    std::sync::Arc::new(next)
                }
                None => shown,
            }
        }));
        rows
    } else {
        crate::session::merge::rows_of(&result.messages)
    };
    // `setTranscript(mergerRef.current.list)` is always a new array, but the assembler memo
    // behind it hands back the same `messages` when the new list is a suffix extension of the
    // applied one BY IDENTITY, which a replaced list only is when both are empty.
    if !(state.messages.list.is_empty() && next_messages.is_empty()) {
        state.messages.new_composition_identity();
    }
    if !keep_history {
        // `invalidateDeferredSessionChatWork(transport.readHistory)`: a transcript that was
        // replaced rather than extended invalidates every walked work section, because the byte
        // offsets they were walked from belong to the conversation that is gone.
        state.transcript_view.deferred_cache.clear();
        state.messages.history_epoch = None;
        state.messages.history_prefix_count = 0;
        state.messages.boundary_attempt = None;
        state.messages.island_loaded = false;
    }
    // Every result row is a new object, and so is its `deferredWork` unless it was carried over.
    for message in &result.messages {
        let carried = keep_history
            && state
                .messages
                .index_by_id
                .get(&message.id)
                .and_then(|at| state.messages.list.get(*at))
                .is_some_and(|old| old.deferred_work.is_some());
        state.messages.note_arrival(message, carried);
    }
    let loaded = state.transcript_view.deferred.len();
    keep_held_work(
        &state.messages,
        &next_messages,
        &mut state.transcript_view.deferred,
    );
    if state.transcript_view.deferred.len() != loaded {
        state.transcript_view.detail_revision += 1;
    }
    state.messages.replace_list(&next_messages);
    state.session.lifecycle = result.lifecycle.clone();
    if !keep_history {
        state.messages.has_more = page_has_more(
            PageBoundary {
                message_count: result.messages.len(),
                has_more: result.has_more,
                has_more_exact: result.has_more_exact,
                before_offset: result.before_offset,
            },
            None,
        );
        state.messages.before_offset = result.before_offset;
    }
    state.session.server_status = result.status.clone();
    state.session.server_working =
        result.working == Some(true) || matches!(result.status, ChatStatus::Working);
    if let Some(working) = result.working {
        state.session.session_activity_working = working;
    }
    if restore_blocking {
        state.session.prompt = result.state.prompt.clone();
        state.session.terminal_notice = result.state.terminal_notice.clone();
        state.session.agent_gone = result.state.agent_gone == Some(true);
    }
    if restore_presentation {
        apply_agent_identity(
            state,
            &AgentIdentity {
                agent: result.agent.clone(),
                agent_session_id: result.state.agent_session_id.clone(),
                session_agent_id: Tri::Absent,
            },
        );
        apply_selected_options(state, result.state.selected_options.as_ref());
    }
    if let Tri::Value(since) = result.state.async_questions_since {
        state.session.async_questions_since = Some(since);
    } else if matches!(result.state.async_questions_since, Tri::Null) {
        state.session.async_questions_since = None;
    }
    if let Tri::Value(at) = result.state.forked_at {
        state.session.forked_at = Some(at);
    } else if matches!(result.state.forked_at, Tri::Null) {
        state.session.forked_at = None;
    }
    if let Some(ids) = result.state.retired_async_question_ids.clone() {
        state.session.retired_async_question_ids = ids;
    }
    let stale_inbox = crate::session::fold::inbox_version_is_stale(
        state.session.server_inbox_epoch,
        state.session.server_inbox_version,
        result.epoch,
        result.state.inbox_version,
    );
    if !stale_inbox {
        if let Some(version) = result.state.inbox_version {
            if state.session.server_inbox_epoch > 0
                && result.epoch > state.session.server_inbox_epoch
            {
                state.session.server_inbox_epoch = result.epoch;
                state.session.server_inbox_version = Some(version);
            } else {
                if result.epoch > state.session.server_inbox_epoch {
                    state.session.server_inbox_epoch = result.epoch;
                }
                state.session.server_inbox_version = Some(version);
            }
        }
        if let Some(ids) = result.state.later_question_ids.clone() {
            *state.session.later_question_ids = ids;
        }
    }
    if let Some(times) = result.state.agent_restarted_at.clone() {
        state.session.agent_restarted_at = times;
    }
    if let Some(lines) = result.state.secret_lines.clone() {
        state.session.secret_lines = Some(lines);
    }
    take_inbox_deliveries(state, result.state.inbox_deliveries.as_ref());
    if let Some(modes) = result.state.unavailable_modes.clone() {
        state.session.unavailable_modes = modes;
    }
    if let Some(switch) = result.state.claude_chrome.clone() {
        state.session.claude_chrome = switch;
    }
    if let Some(reload) = result.state.connectors_reload.clone() {
        state.session.connectors_reload = reload;
    }
    if let Some(non_cli) = result.state.non_cli_mode {
        state.session.non_cli_mode = Some(non_cli);
    }
    if let Some(pills) = result.state.quote_pills {
        state.session.quote_pills = pills;
    }
    if let Some(paused) = result.state.queue_paused {
        state.session.queue_paused = paused;
    }
    if let Some(queued) = result.state.switch_to_native_queued {
        state.session.switch_to_native_queued = queued;
        state.session.switch_to_native_wait = result.state.switch_to_native_wait.clone();
    }
    if !stale_inbox {
        if let Some(ids) = result.state.removed_question_ids.clone() {
            *state.session.removed_question_ids = ids;
        }
        if let Some(ids) = result.state.retired_page_ids.clone() {
            state.session.retired_page_ids = ids;
        }
        if let Some(ids) = result.state.starred_page_ids.clone() {
            state.session.starred_page_ids = ids;
        }
        if let Some(ids) = result.state.opened_page_ids.clone() {
            state.session.opened_page_ids = ids;
        }
        if let Some(keys) = result.state.read_ping_keys.clone() {
            state.session.read_ping_keys = keys;
        }
        if let Some(ids) = result.state.reminded_question_ids.clone() {
            state.session.reminded_question_ids = ids;
        }
        if let Some(until) = result.state.later_question_until.clone() {
            state.session.later_question_until = until;
        }
        if let Some(index) = result.state.resource_index.clone() {
            if !state
                .session
                .resource_index
                .share_with(|held| held.share_if_equal(index.clone()))
            {
                take_resource_index(state, index.into());
            }
        }
    }
    // The status machine decides whether this becomes the working strip's activity, a transient
    // status row, the streaming bubble or the pending tool row.
    crate::session::terminal::apply_terminal_activity(
        state,
        result.state.terminal_activity.as_ref(),
        context,
    );
    state.session.agent_fleet = result.state.agent_fleet.clone();
    state.session.agent_tasks = result.state.agent_tasks.clone();
    state.session.workflows = result.state.workflows.clone();
    if let Some(commands) = result.state.app_commands.clone() {
        // `setAppCommands(result.appCommands)`: a fresh array every time the field is present.
        state.session.app_commands = commands;
        state.messages.new_composition_identity();
    }
    if let Some(prompt) = result.state.returned_prompt.clone() {
        apply_returned_prompt(state, &prompt);
    }
    if let Some(chat) = result.state.opened_chat.clone() {
        state.session.opened_chat = Some(chat);
    }
    if !stale_inbox {
        if let Some(threads) = result.state.coordinator_threads.clone() {
            state
                .session
                .coordinator_threads
                .set_if_changed(Some(threads));
            crate::extras::relayed_approvals::receive(state);
        }
    }
    if let Some(side_chats) = result.state.side_chats.clone() {
        state.session.side_chats = Some(side_chats);
    }
    if let Some(parent) = result.state.side_chat_of.clone() {
        state.session.side_chat_of = Some(parent);
    }
    // A full read from an older server revokes a previously cached capability.
    state.session.can_attach_secret =
        result.state.can_attach_secret == Some(true) && !state.core.private_attachments_blocked;
    if !stale_inbox {
        if let Some(requests) = result.state.secret_requests.clone() {
            crate::extras::secret_requests::receive(state, requests);
        }
        if let Some(waits) = result.state.snoozed_waits.clone() {
            state.session.snoozed_waits = Some(waits);
        }
        if let Some(asks) = result.state.owner_asks.clone() {
            crate::extras::owner_asks::receive(state, asks);
        }
        if let Some(needs_you) = result.state.needs_you.clone() {
            state.session.needs_you = Some(needs_you);
        }
    }
    if let Some(branch_change) = result.state.branch_change.clone() {
        state.session.branch_change = Some(branch_change);
    }
    if !stale_inbox {
        if let Some(work) = result.state.session_work.clone() {
            state.session.session_work.set_if_changed(Some(work));
        }
    }
    if let Some(answers) = result.state.relayed_answers.clone() {
        state.session.relayed_answers = Some(answers);
    }
    if let Some(autopilot) = result.state.autopilot.clone() {
        state.session.autopilot = Some(autopilot);
    }
    if let Some(collab) = result.state.collab.clone() {
        *state.session.collab = Some(collab);
        crate::extras::collab::settle_held_answers(state);
    }
    if let Some(deliveries) = result.state.agent_message_deliveries.clone() {
        state.session.agent_message_deliveries = Some(deliveries);
    }
    if result.state.screen_probed == Some(true) {
        state.session.screen_probed = true;
    }
    apply_queue_carriage_versioned(
        state,
        &result.state.account_switch,
        &result.state.api_retry,
        &result.state.pending_model_selection,
        result.state.queue.as_ref(),
        result.state.queue_version,
        result.state.draft.as_deref(),
    );
    crate::menus::busy_switch::apply(state, &result.state.account_switch_queued);
    crate::composer::first_message::apply(state, &result.state.first_message);
    state.session.error = if matches!(result.status, ChatStatus::Error) {
        Some(
            result
                .error
                .clone()
                .unwrap_or_else(|| "Conversation could not be loaded.".to_string()),
        )
    } else {
        None
    };

    // CDXC:SessionChat 2026-09-15 WHY:
    // A seed read and its socket snapshot can overlap the request for a long turn's prompt.
    // Cancelling that request on every snapshot left the partial turn hidden behind "Load earlier
    // turns". Preserve requests for the same epoch and history boundary; request identity prevents
    // a cancelled response from completing a newer request in the same epoch.
    let cursor = state.messages.before_offset;
    if let Some(request) = state.messages.load_earlier_request.clone() {
        // A jump read asks for its own offset, so the cursor never matches it.
        if request.epoch != Some(result.epoch)
            || (!request.island && request.before_offset != cursor)
        {
            state.messages.load_earlier_request = None;
            state.messages.boundary_attempt = None;
            state.messages.loading_earlier = false;
        }
    }
}

/// The deliveries are shared with every composition, so an unchanged list keeps its pointer.
fn take_inbox_deliveries(
    state: &mut ChatState,
    deliveries: Option<&Vec<ghostex_gx_protocol::InboxDelivery>>,
) {
    if let Some(deliveries) = deliveries {
        if *state.session.inbox_deliveries != *deliveries {
            state.session.inbox_deliveries = std::sync::Arc::new(deliveries.clone());
        }
    }
}
