//! The transcript pipeline: normalize, fold, and project into render items.
//!
//! Ported from `packages/shared/session-chat-presentation/transcript.ts`.

use crate::state::ChatRow;
use ghostex_gx_protocol::ChatMessage;

use crate::transcript::foreign::{merge_messages_with, order_messages};
use crate::transcript::image_markers::normalize_image_transcript_messages;
use crate::transcript::late_results::{join_late_results, late_results, without_loaded_tools};
use crate::transcript::local_command::{fold_shell_commands, normalize_local_command_messages};
use crate::transcript::noise::{
    classify_suppressed_turn, drop_hidden_messages, fold_compaction_pairs, fold_model_effort_pairs,
    is_command_turn, is_turn_seam, SuppressedTurn,
};
use crate::transcript::side_question::fold_side_questions;
use crate::transcript::tool_fold::fold_tool_messages;
use crate::transcript::turns::{
    completed_work_render_items, final_assistant_message_ids, prompt_turns, wakes_settled_agent,
    CompletedWorkTurn, PromptTurn, RenderItem,
};

pub fn normalize_chat_transcript(messages: &[ChatRow]) -> Vec<ChatRow> {
    // A failed command inside a Codex script marks the script's result before its hidden exit row
    // goes with the other harness rows (`command_exits.rs`).
    let ordered = crate::transcript::command_exits::link_command_exits(order_messages(messages));
    let with_commands = fold_side_questions(&fold_shell_commands(
        &normalize_local_command_messages(&ordered),
    ));
    let with_images = normalize_image_transcript_messages(&with_commands);
    let folded = crate::transcript::compaction::hide_automatic_commands(fold_compaction_pairs(
        &fold_model_effort_pairs(&drop_hidden_messages(&with_images)),
    ));
    crate::transcript::sounds::lift_sounds(folded)
}

/// A row that woke the agent after its reply opens a new turn, so it is not transparent: the tool
/// calls the agent then makes belong to that turn, not to the reply before it.
pub fn fold_chat_transcript(messages: &[ChatRow]) -> Vec<ChatRow> {
    fold_messages(messages, &|_| false)
}

/// [`fold_chat_transcript`], which passes over the rows `leaves` names as well.
fn fold_messages(messages: &[ChatRow], leaves: &dyn Fn(&ChatMessage) -> bool) -> Vec<ChatRow> {
    let wakes: Vec<&str> = (0..messages.len())
        .filter(|at| wakes_settled_agent(messages, *at))
        .map(|at| messages[at].id.as_str())
        .collect();
    fold_tool_messages(messages, &|message| {
        leaves(message) || passes_over_tool_burst(message, wakes.contains(&message.id.as_str()))
    })
}

/// Whether the chat's tool fold ([`fold_chat_transcript`]) passes over `message`, which `wakes`
/// says opened a turn: a harness marker or status that did not wake the agent. A row the chat
/// never shows is dropped before the fold (`normalize_chat_transcript`), so it is passed over as
/// well; gxserver, which reads rows as they were written, needs that. Never true for a row whose
/// role `may_suppress_turn` (`noise.rs`) rules out.
pub fn passes_over_tool_burst(message: &ChatMessage, wakes: bool) -> bool {
    match classify_suppressed_turn(message) {
        Some(SuppressedTurn::Hidden) => true,
        Some(SuppressedTurn::Collapsed { .. } | SuppressedTurn::Status { .. }) => !wakes,
        None => false,
    }
}

/// A completed turn's work, with the rows a deferred read brought back merged in. `deferred` is the
/// whole section the turn's `section` names; the turn takes its own part of it.
pub fn completed_chat_work(turn: &CompletedWorkTurn, deferred: Option<&[ChatRow]>) -> Vec<ChatRow> {
    // A result may sit in the section after the wake-up that ends this turn's part of it, and the
    // rows kept in view already hold theirs, so the section's late results join before it is cut.
    let joined = deferred
        .filter(|section| !late_results(section).is_empty())
        .map(|section| join_late_results(normalize_chat_transcript(section)));
    let loaded = deferred;
    let section = joined.as_deref().or(loaded);
    let rows = match section.map(|section| section_part(turn, section)) {
        Some(deferred) => {
            let final_id = turn
                .final_message
                .as_ref()
                .map(|message| message.id.as_str());
            let final_at = deferred
                .iter()
                .position(|message| Some(message.id.as_str()) == final_id);
            /* CDXC:SessionChat 2026-10-07 WHY:
            gxserver folds a turn up to its last row, so a seam after the reply (a compaction, or a model or effort change made between turns) comes back with the turn's work although the turn already draws it after itself; kept, it showed twice. A slash command gxserver archived after the reply comes back the same way and opens its own turn (`completed_work_render_items`). */
            let filtered: Vec<ChatRow> = deferred
                .iter()
                .enumerate()
                .filter(|(at, message)| {
                    Some(message.id.as_str()) != final_id
                        && !(final_at.is_some_and(|final_at| *at > final_at)
                            && (is_turn_seam(message) || is_command_turn(message)))
                })
                .map(|(_, message)| message.clone())
                .collect();
            // `turn.work` already left the kept answer's words out; the loaded rows bring them back.
            let filtered = crate::transcript::kept_answer::fold_without_answer(
                filtered,
                turn.answer_id.as_deref(),
            );
            match (&joined, loaded) {
                (Some(joined), Some(loaded)) => merge_messages_with(
                    &filtered,
                    &without_loaded_tools(&turn.work, loaded, joined),
                ),
                _ => merge_messages_with(&filtered, &turn.work),
            }
        }
        None => turn.work.clone(),
    };
    // What a thread sent to the Inbox leaves the fold (`partition_completed_work`), so the calls around it
    // are one card there.
    fold_messages(
        &join_late_results(normalize_chat_transcript(&rows)),
        &crate::transcript::step_lines::is_placed_row,
    )
}

/// The rows of a loaded section that belong to `turn`: after its opener (the prompt that owns the
/// section is not in it) or the row of its work that holds it, up to the OMP wake-up that opens
/// the next turn.
///
/// CDXC:SessionChat 2026-10-30 WHY: gxserver folds a prompt and the OMP wake-ups the agent answered after it into one `deferredWork` stretch, the shape every chat core reads, so an older chat that does not open turns at OMP rows still reaches all of the work through the prompt. This core opens a turn at each such wake-up (`wakes_settled_agent`) and cuts the loaded stretch at them, so each fold holds its own work, whichever of their folds loaded it.
pub(crate) fn section_part<'a>(turn: &CompletedWorkTurn, section: &'a [ChatRow]) -> &'a [ChatRow] {
    // A section that starts at a row of the turn's own work (a background task's end,
    // `turns::turn_section`) is all this turn's.
    let own_row = turn
        .section
        .as_ref()
        .is_some_and(|section| turn.work.iter().any(|row| row.id == section.start_id));
    let start = if turn.user.deferred_work.is_some() || own_row {
        0
    } else {
        match section.iter().position(|row| row.id == turn.user.id) {
            Some(at) => at + 1,
            None => return &[],
        }
    };
    let end = turn
        .next_opener
        .as_deref()
        .and_then(|next| section[start..].iter().position(|row| row.id == next))
        .map_or(section.len(), |at| start + at);
    &section[start..end]
}

/// Everything the projection reads off one message list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TranscriptProjection {
    pub normalized: Vec<ChatRow>,
    pub rendered: Vec<ChatRow>,
    pub items: Vec<RenderItem>,
    pub final_ids: Vec<String>,
    pub prompt_turns: Vec<PromptTurn>,
    /// Rows that keep their place in the turns but draw nothing (`hide_redone_forms`).
    pub hidden_rows: Vec<String>,
    /// The ids of the rows of the response still running, from its start
    /// (`active_response_start_index`, the boundary `completed_work_render_items` keeps open);
    /// empty when the agent is not working. Agent work Quiet leaves them out
    /// (`grouped_work::hide_work`).
    pub live_ids: Vec<String>,
    /// The user rows that reached the agent mid-response (`turns::mid_response_rows`).
    pub mid_response: std::collections::HashSet<String>,
    /// The failed calls Ghostex tried again, each one line (`api_error_tries.rs`).
    pub tries: Vec<crate::transcript::api_error_tries::Tries>,
}

/// The one pass every renderer starts from.
///
/// `interacted_message_ids` is the inline-diff opt-out React passed; the native projection always
/// hands it an empty list, exactly as the TypeScript default did. `grouped` is Agent work Reduced
/// or Quiet (`completed_work_render_items`). The prompts Ghostex typed open no turn on the
/// minimap (`internal_wake.rs`).
pub fn project_chat_transcript(
    messages: &[ChatRow],
    working: bool,
    interacted_message_ids: &[String],
    live_side_question: Option<&str>,
    grouped: bool,
) -> TranscriptProjection {
    project_chat_transcript_from(
        messages,
        working,
        interacted_message_ids,
        live_side_question,
        grouped,
        false,
    )
}

/// [`project_chat_transcript`] of a list that may begin inside a turn (`turn_start.rs`).
pub(crate) fn project_chat_transcript_from(
    messages: &[ChatRow],
    working: bool,
    interacted_message_ids: &[String],
    live_side_question: Option<&str>,
    grouped: bool,
    inside_turn: bool,
) -> TranscriptProjection {
    let open = crate::transcript::api_errors::open_failure(messages).map(|row| row.id.as_str());
    let mut normalized = normalize_chat_transcript(messages);
    let hidden_rows = crate::transcript::question_forms::hide_redone_forms(&mut normalized);
    if let Some(question) = live_side_question {
        crate::transcript::side_question::hide_live_side_question(&mut normalized, question);
    }
    project_normalized(
        normalized,
        hidden_rows,
        working,
        interacted_message_ids,
        grouped,
        open,
        inside_turn,
    )
}

/// [`project_chat_transcript`] for one stretch of the list after a settled prefix
/// (`transcript/settled.rs`), which the prefix's redone forms are stripped from as well. Hands back
/// the forms this stretch itself redoes beside its projection: those strip the prefix too, so the
/// caller can only use the stretch alone when there are none. `open` is the whole list's failed call
/// the error card stands for (`api_errors::open_failure`).
pub(crate) fn project_chat_segment(
    messages: &[ChatRow],
    working: bool,
    prior_redone: &[(String, String)],
    grouped: bool,
    open: Option<&str>,
) -> (TranscriptProjection, Vec<(String, String)>) {
    let (projection, own, _) =
        project_chat_segment_with(messages, working, prior_redone, None, grouped, open);
    (projection, own)
}

/// [`project_chat_segment`] with the side-question card open above the composer: the newest row of
/// the stretch asking its question is left out, and the flag says whether there was one.
pub(crate) fn project_chat_segment_with(
    messages: &[ChatRow],
    working: bool,
    prior_redone: &[(String, String)],
    live_side_question: Option<&str>,
    grouped: bool,
    open: Option<&str>,
) -> (TranscriptProjection, Vec<(String, String)>, bool) {
    use crate::transcript::question_forms::{redone_forms, strip_redone_forms};
    let mut normalized = normalize_chat_transcript(messages);
    let own = redone_forms(&normalized);
    let mut redone = prior_redone.to_vec();
    redone.extend(own.iter().cloned());
    strip_redone_forms(&mut normalized, &redone);
    let hidden_rows = own.iter().map(|(_, resend)| resend.clone()).collect();
    let hid = live_side_question.is_some_and(|question| {
        crate::transcript::side_question::hide_newest_side_question(&mut normalized, question)
    });
    (
        project_normalized(normalized, hidden_rows, working, &[], grouped, open, false),
        own,
        hid,
    )
}

fn project_normalized(
    normalized: Vec<ChatRow>,
    hidden_rows: Vec<String>,
    working: bool,
    interacted_message_ids: &[String],
    grouped: bool,
    open: Option<&str>,
    inside_turn: bool,
) -> TranscriptProjection {
    let (mut normalized, tries) = crate::transcript::api_error_tries::fold_tries(normalized, open);
    if inside_turn {
        crate::transcript::turn_start::put(&mut normalized);
    }
    // Read before the late results move: a message that landed mid-response has the time of the
    // result right before it.
    let mid_response = crate::transcript::turns::mid_response_rows(&normalized);
    let normalized = join_late_results(normalized);
    let rendered = fold_chat_transcript(&normalized);
    let mut final_ids = final_assistant_message_ids(&rendered, working, &mid_response);
    let (items, demoted) = completed_work_render_items(
        &rendered,
        working,
        interacted_message_ids,
        &normalized,
        &mid_response,
        grouped,
    );
    final_ids.retain(|id| !demoted.contains(id));
    let live_ids = if working {
        rendered[crate::transcript::turns::active_response_start_index(&rendered, &mid_response)..]
            .iter()
            .map(|message| message.id.clone())
            .collect()
    } else {
        Vec::new()
    };
    let mut projection = TranscriptProjection {
        live_ids,
        items,
        prompt_turns: prompt_turns(&rendered, &final_ids, working),
        final_ids,
        normalized,
        rendered,
        hidden_rows,
        mid_response,
        tries,
    };
    if inside_turn {
        crate::transcript::turn_start::take_out(&mut projection);
    }
    projection
}
