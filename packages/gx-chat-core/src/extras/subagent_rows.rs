//! `NativeSubagentViewer.project()`: the child transcript the viewer paints, and the details of the
//! rows it draws open.
//!
//! Ported from `packages/shared/session-chat-controller/native-subagent.ts:165`. The viewer builds a
//! second `NativeChatPresentation` and runs the SAME projection over the page it read, always in
//! normal mode, with verbose and summarized off and no deferred-work rows of its own. Only two
//! things differ from the session's own pass: the messages, and the `agentPath` a nested Task row is
//! resolved against.
//!
//! Its cache lives on [`crate::state::SubagentState::view`] and is thrown away by every
//! `restart()`, which is what the TypeScript's `this.presentation = this.projector()` does.

use crate::state::ChatRow;
use ghostex_gx_protocol::ChatMessage;
use serde_json::Value;

use crate::document::TranscriptItem;
use crate::extras::subagent::{agent_path, messages};
use crate::state::{ChatContext, ChatState, ProjectionInputs, TranscriptViewState};
use crate::transcript::line_breaks::AgentLineBreaks;
use crate::transcript::presentation::{build_scope, row_detail_scope, ProjectionScope};

/// The page's messages, as the rows the projection reads.
///
/// A message the wire shape cannot describe is dropped rather than failing the whole page: the
/// TypeScript hands `page.messages` straight to `update()` and a row it cannot read simply draws
/// nothing.
fn page_messages(page: &Value) -> Vec<ChatRow> {
    messages(page)
        .into_iter()
        .filter_map(|message| serde_json::from_value::<ChatMessage>(message).ok())
        .map(std::sync::Arc::new)
        .collect()
}

/// The scope one projection pass runs under.
///
/// `workingDirectory` is MODULE level in `native-presentation.ts` (`setWorkingDirectory` writes a
/// file-scoped `let`), so both instances shorten their file-change paths against the same
/// directory; the session's copy is the one with a writer.
fn scope<'a>(
    view: &'a TranscriptViewState,
    messages: &'a [ChatRow],
    working: bool,
    working_directory: Option<&'a str>,
    line_breaks: AgentLineBreaks,
    screen_mask: Option<u64>,
) -> ProjectionScope<'a> {
    ProjectionScope {
        messages,
        inside_turn: false,
        expanded_quotes: &view.expanded_quotes,
        working,
        agent_name: "The agent".to_string(),
        deferred: &view.deferred,
        agent_path: &view.agent_path,
        working_directory,
        line_breaks,
        live_side_question: None,
        approval_wait: None,
        agent_fleet: None,
        session_directory: &view.session_directory,
        session_directory_revision: view.session_directory_revision,
        // A subagent's transcript draws no forms, so its words link to nothing.
        askers: Vec::new(),
        question_tags: Vec::new(),
        agent_message_deliveries: None,
        sent_texts: None,
        sent_texts_revision: 0,
        backfilled: &view.backfilled,
        question_forms: std::cell::OnceCell::new(),
        tool_cards: view.effective_tool_cards(),
        grouped_work: view.grouped_work(),
        hidden_work: view.hidden_work(),
        // The viewer is opened to read what the subagent does.
        hides_running: false,
        hides_live_calls: false,
        quiet_finished_before: None,
        picture_digests: &view.picture_digests,
        seen_pictures: std::cell::OnceCell::new(),
        page_answers: std::cell::OnceCell::new(),
        timeline_index: std::cell::OnceCell::new(),
        timeline_lookups: std::cell::Cell::new(0),
        running_turn: std::cell::OnceCell::new(),
        server_answered_pages: None,
        screen_mask,
        resource_index: None,
        page_forms: None,
    }
}

/// Rebuilds the viewer's item list when one of its inputs moved.
///
/// Called once per event from family f's settle. The TypeScript called `project()` from exactly
/// two places (a restart and a finished read), and both are a change to the page, the agent path
/// or the working flag, so an inputs guard is the same decision without the call sites.
pub fn refresh(state: &mut ChatState, context: &ChatContext) {
    let Some(page) = state.extras.subagent.page.clone() else {
        // `if (!page) { this.items = []; return; }`: the caches are NOT cleared here, only by a
        // restart, which is what makes reopening the same target cheap.
        state.extras.subagent.view.items = Default::default();
        state.extras.subagent.view.projection_inputs = None;
        return;
    };
    let rows = page_messages(&page);
    let next_path = agent_path(&state.extras.subagent);
    // `setAgentPath` throws every cached projection away when the conversation changes, because a
    // row pointing back at the transcript being shown is not a link.
    if state.extras.subagent.view.agent_path != next_path {
        state.extras.subagent.view.agent_path = next_path;
        state.extras.subagent.view.fold_settled_at = None;
        state.extras.subagent.view.invalidate();
    }
    // The viewer reads in the main chat's look (`transcript/chat_look.rs`): the renderers draw its
    // rows with the main document's `chatLook`, so a look of its own would mix Default cards with
    // Reduced or Quiet lines.
    let look = state.transcript_view.effective_chat_look();
    if state.extras.subagent.view.chat_look != look {
        state.extras.subagent.view.chat_look = look;
        state.extras.subagent.view.invalidate();
    }
    let directory = state.transcript_view.working_directory.clone();
    if state.extras.subagent.view.working_directory != directory {
        state.extras.subagent.view.working_directory = directory;
        state.extras.subagent.view.invalidate();
    }
    // The viewer's own `NativeChatPresentation.update` applies the sticky fold with its own memory.
    let working = crate::transcript::turns::sticky_transcript_working(
        &rows,
        state.extras.subagent.working,
        &mut state.extras.subagent.view.fold_settled_at,
    );
    let inputs = ProjectionInputs {
        composed: rows.clone(),
        composition_identity: 0,
        inside_turn: false,
        working,
        hides_running: false,
        quiet_finished_before: None,
        detail_revision: 0,
        backfill_revision: state.extras.subagent.view.backfill_revision,
        queue: None,
        line_breaks: crate::transcript::presentation::line_breaks(state),
        live_side_question: None,
        approval_wait: None,
        session_directory_revision: 0,
        agent_message_deliveries: None,
        sent_texts_revision: 0,
        // A subagent's transcript links no Q-tags.
        answers_on_the_way: Vec::new(),
        resource_index_digest: 0,
        answered_page_ids: Default::default(),
        page_forms_revision: 0,
        // A subagent's viewer has no bar of its own to share a turn's time with.
        screen_mask: crate::transcript::screen_mask::mask_key(state),
        clock_format: context.clock_format,
    };
    if state.extras.subagent.view.projection_inputs.as_ref() == Some(&inputs) {
        return;
    }
    // The kept rows were written in the other time format.
    if state
        .extras
        .subagent
        .view
        .projection_inputs
        .as_ref()
        .is_some_and(|previous| previous.clock_format != inputs.clock_format)
    {
        state.extras.subagent.view.invalidate();
    }
    let line_breaks = crate::transcript::presentation::line_breaks(state);
    let mut cache = std::mem::take(&mut state.extras.subagent.view.projected);
    let projection = {
        let view = &state.extras.subagent.view;
        build_scope(
            &scope(
                view,
                &rows,
                working,
                view.working_directory.as_deref(),
                line_breaks,
                crate::transcript::screen_mask::mask_key(state),
            ),
            context,
            &mut cache,
        )
    };
    // Under Agent work Quiet no child reply carries the work button: the renderers draw a reply's
    // hover row only for the main transcript's final replies (`finalIds`), so the button stands
    // on its own row on the desktop and the phone alike.
    let mut items = projection.items;
    for item in &mut items {
        if let TranscriptItem::GroupedWork { work_carrier, .. } = item {
            *work_carrier = None;
        }
    }
    let view = &mut state.extras.subagent.view;
    view.projected = cache;
    view.items = std::sync::Arc::new(crate::transcript::items::TranscriptItems::from_items(items));
    view.final_ids = projection.final_ids;
    view.answered_pages = projection.answered_pages;
    *view.question_forms = projection.question_forms;
    *view.page_answers = projection.page_answers;
    view.backfill = projection.backfill;
    if view.backfill.is_empty() {
        view.backfilled.clear();
    }
    view.projection_inputs = Some(inputs);
    let details = row_details(state, context);
    state.extras.subagent.view.row_details = details;
}

/// `transcriptItems()`: the list, on its own channel beside the main transcript.
///
/// Pure, the way `crate::document::frame_parts` needs it to be: [`refresh`] does the work once per
/// event and this hands back what it stored.
pub fn rows(state: &ChatState, _context: &ChatContext) -> Vec<TranscriptItem> {
    state.extras.subagent.view.items.to_vec()
}

/// `rowDetail(kind, messageId, index)` against the child transcript.
///
/// `None` when the id belongs to the session's own transcript, which is what makes
/// `presentation.rowDetail(...) ?? subagentViewer.rowDetail(...)` pick the right one.
pub fn row_detail(state: &ChatState, kind: &str, message_id: &str, index: usize) -> Option<Value> {
    state.extras.subagent.page.as_ref()?;
    row_detail_scope(
        &state.extras.subagent.view.projected,
        kind,
        message_id,
        index,
        state.transcript_view.working_directory.as_deref(),
    )
}

/// The details of the open rows that belong to the child transcript.
fn row_details(state: &ChatState, _context: &ChatContext) -> crate::document::RowDetails {
    let mut details = crate::document::RowDetails::new();
    for open in &state.transcript_view.open_rows {
        if let Some(mut detail) = row_detail(state, &open.kind, &open.message_id, open.index) {
            if crate::transcript::screen_mask::mask_key(state).is_some() {
                crate::transcript::screen_mask::mask_model(&mut detail);
            }
            details.insert(open.key.clone(), detail);
        }
    }
    details
}

/// Promotes the newest batch of the viewer's placeholders, the way its own `onBackfill` does.
///
/// Returns whether anything moved, which is what asks for the publish the TypeScript's `changed()`
/// makes.
pub fn advance(state: &mut ChatState, context: &ChatContext) -> bool {
    if state.extras.subagent.view.backfill.is_empty() {
        return false;
    }
    let Some(page) = state.extras.subagent.page.clone() else {
        return false;
    };
    let rows = page_messages(&page);
    let view = &mut state.extras.subagent.view;
    let batch_start = view
        .backfill
        .len()
        .saturating_sub(crate::state::BACKFILL_BATCH);
    let batch: Vec<ChatRow> = view.backfill.split_off(batch_start);
    view.backfilled
        .extend(batch.iter().map(|message| message.id.clone()));
    let mut cache = std::mem::take(&mut view.projected);
    {
        let view = &state.extras.subagent.view;
        let scope = scope(
            view,
            &rows,
            state.extras.subagent.working,
            view.working_directory.as_deref(),
            crate::transcript::presentation::line_breaks(state),
            crate::transcript::screen_mask::mask_key(state),
        );
        for message in &batch {
            crate::transcript::presentation::project_cached(&mut cache, &scope, context, message);
        }
    }
    let view = &mut state.extras.subagent.view;
    view.projected = cache;
    view.backfill_revision += 1;
    refresh(state, context);
    true
}
