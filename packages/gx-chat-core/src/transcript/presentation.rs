//! Projecting one message, and the item list the renderer walks.
//!
//! Ported from `packages/shared/session-chat-controller/native-presentation.ts`.

use crate::state::ChatRow;
use std::collections::BTreeMap;
use std::sync::Arc;

use ghostex_gx_protocol::{ChatBlock, ChatMessage, ChatRole};
use serde_json::{json, Map, Value};

use crate::document::{TranscriptItem, WorkTally};
use crate::state::{
    ChatContext, ChatState, ProjectedMessage, TranscriptViewState, EAGER_TAIL_ITEMS,
};
use crate::transcript::agent_message::{
    agent_display_name, parse_agent_message, parse_inter_agent_message,
};
use crate::transcript::background_rows::background_task_source;
use crate::transcript::file_changes::{split_file_changes, FileChange};
use crate::transcript::foreign::{
    is_pending_message_id, is_terminal_tool_message, is_working, terminal_tool_activity,
};
use crate::transcript::images::{image_source, ImageRef};
use crate::transcript::jsstr::js_trim;
use crate::transcript::line_breaks::{agent_line_breaks, user_line_breaks, AgentLineBreaks};
use crate::transcript::long_prompt::collapsed_prompt;
use crate::transcript::markdown_links::markdown_references;
use crate::transcript::marked_sections::mark_sections;
use crate::transcript::message_text::{
    message_action_content, normalize_user_message_markdown, split_reasoning_headline,
    user_turn_copy_markdown,
};
use crate::transcript::message_time::message_time;
use crate::transcript::native_markdown::{
    native_markdown, native_markdown_with_mentions, without_question_forms,
};
use crate::transcript::noise::suppressed_turn_presentation;
use crate::transcript::open_questions::{
    askers, link_question_tags, linkable_tags, linked_words, tag_words, Asker, QuestionTag,
};
use crate::transcript::page_answers::{
    page_answers_in, project_page_answers, split_all_page_answers, PageAnswers,
};
use crate::transcript::page_change::{
    combine_user_words as combine_page_change_words, project_page_change, split_all_page_changes,
};
use crate::transcript::prose::prose_markdown;
use crate::transcript::question_exchange::answered_question_exchange;
use crate::transcript::question_forms::{question_forms, QuestionForm};
use crate::transcript::sent_message::{project_sent_messages, resolve_recipients};
use crate::transcript::simple::{
    calls_label, calls_open_label, file_call_status_of, file_edit_label, file_edit_paths,
    FileCallStatus,
};
use crate::transcript::system_cards::classify_system_card;
use crate::transcript::tool_fold::{pair_tool_blocks, split_blocks, ToolPair};
use crate::transcript::tool_rows::{
    list_tools_in_work_fold, mark_work_fold, tool_run_shows_all_rows, unmark_work_fold,
};
use crate::transcript::transcript::{
    completed_chat_work, project_chat_transcript, TranscriptProjection,
};
use crate::transcript::transcript_rows::{file_rows, open_tool_detail, tool_fold, tool_rows};
use crate::transcript::turns::{
    is_omp_wake_kind, partition_completed_work, worked_duration_label, RenderItem,
};
use crate::transcript::work_summary::{
    counted_work_stats, has_identified_tool_call, tool_call_count, tool_times, TimelineIndex,
};

/// A message's file changes and tool calls, in the order their rows are numbered.
pub fn message_tool_rows(message: &ChatMessage) -> (Vec<FileChange<'_>>, Vec<ToolPair<'_>>) {
    let (_, tools) = split_blocks(&message.blocks);
    let (remaining, changes) = split_file_changes(tools);
    let pairs = pair_tool_blocks(remaining);
    (changes, pairs)
}

/// A message's pictures: its own, and the ones its tool results returned (gxserver puts those
/// right after their result), except a result's copy of the picture file its call read. The call
/// is looked for in the message, then in the chat's other rows (`messages`): a Codex output can be
/// a row of its own.
///
/// CDXC:SessionChat 2026-11-20 WHY:
/// gxserver now sends the pictures a tool returned (an MCP or browser screenshot, issue #680), and
/// a call that read a picture file (Codex's `view_image`, Claude's Read) returns that file too,
/// which its row already shows (`read_images.rs`): the copy would show the same picture twice.
fn image_blocks(
    blocks: &[ChatBlock],
    messages: &[ChatRow],
    scope: Option<&ProjectionScope<'_>>,
) -> Vec<ImageRef> {
    let reads_a_picture = |id: &str| {
        let local = blocks.iter().find_map(|block| match block {
            ChatBlock::ToolCall {
                name,
                input,
                call_id: Some(call),
            } if call == id => Some((name.as_str(), input)),
            _ => None,
        });
        let found = local.or_else(|| {
            if let Some(index) = scope.and_then(ProjectionScope::timeline_index_for_lookup) {
                index.first_tool_call(id)
            } else {
                messages
                    .iter()
                    .flat_map(|message| message.blocks.iter())
                    .find_map(|block| match block {
                        ChatBlock::ToolCall {
                            name,
                            input,
                            call_id: Some(call),
                        } if call == id => Some((name.as_str(), input)),
                        _ => None,
                    })
            }
        });
        found.is_some_and(|(name, input)| {
            !crate::transcript::read_images::image_paths_in_call(name, input, None).is_empty()
        })
    };
    let mut answering: Option<&str> = None;
    let mut images = Vec::new();
    for block in blocks {
        match block {
            ChatBlock::ToolResult { call_id, .. } => answering = call_id.as_deref(),
            ChatBlock::ImageRef { path, url, alt } => {
                if answering.is_some_and(reads_a_picture) {
                    continue;
                }
                images.push(ImageRef {
                    path: path.clone(),
                    url: url.clone(),
                    alt: alt.clone(),
                });
            }
            _ => answering = None,
        }
    }
    images
}

/// The first `byteOffset` of a joined chat's saved history: gxserver's cursor base and that history's
/// own hop (`encode_stitched_cursor(JOINED_HISTORY_HOP, 0)`, server/src/session_chat_fork_stitch.rs).
const JOINED_HISTORY_START: u64 = (1 << 50) + (100 << 42);

/// A message from before the chat's agent, project or computer last changed: it is read from the
/// saved history, and the agent that has the chat now cannot go back to it.
pub(crate) fn from_before_the_change(message: &ChatMessage) -> bool {
    message
        .byte_offset
        .is_some_and(|at| at >= JOINED_HISTORY_START)
}

/// CDXC:SessionChat 2026-09-02:
/// A rewind target is a prompt the agent has actually taken: the same "genuine user prompt" test the
/// transcript already uses for its turn boundaries (a suppressed harness turn is not one, a `queued`
/// row is still held by the agent's queue) plus the optimistic local echo, which has no transcript
/// row for the daemon to rewind to yet.
pub fn message_can_rewind(message: &ChatMessage, copy_text: &str, suppressed: &Value) -> bool {
    message.role == ChatRole::User
        && suppressed.is_null()
        && !copy_text.is_empty()
        && !message.queued
        && message.startup_delivery.is_none()
        && !is_pending_message_id(&message.id)
        && !from_before_the_change(message)
}

/// Agents whose own rewind flow Ghostex drives; anything else never offers the action.
///
/// CDXC:SessionChat 2026-11-24 WHY:
/// Claude Code and Codex rewind in a Terminal chat through the agent's own dialog and in a Native chat through gxserver's Native host (server/src/session_chat_rewind_native.rs: Claude Code restarts at the message before the prompt, Codex runs `thread/revert`), so both offer it in either mode. Antigravity, the third Native agent, has no way to go back, so it never offers it. OpenCode's rewind goes through its own server.
pub fn agent_supports_rewind(agent: Option<&str>) -> bool {
    matches!(agent, Some("claude" | "codex" | "opencode"))
}

/// Whether this specific chat session offers Rewind: Claude Code, Codex, and OpenCode in any mode,
/// plus Pi Agent in Native mode (which rewinds via Pi RPC `fork`; OMP shares the `"pi"` transcript
/// decoder and is excluded because `omp acp` has no rewind method).
pub fn session_supports_rewind(
    agent: Option<&str>,
    session_agent_id: Option<&str>,
    non_cli_mode: bool,
) -> bool {
    if agent_supports_rewind(agent) {
        return true;
    }
    if non_cli_mode && agent == Some("pi") {
        let is_omp = session_agent_id.is_some_and(|id| {
            let lower = id.trim().to_ascii_lowercase();
            lower == "omp" || lower == "oh-my-pi" || lower.contains("omp")
        });
        return !is_omp;
    }
    false
}

/// CDXC:SessionFork 2026-11-28 WHY:
/// Fork from here on a prompt or a reply (#362 / Q5402) now works for every agent: Claude Code
/// cuts its saved JSONL at that message (server/src/agents/fork_claude_at.rs), and every other
/// agent starts a fresh session of the same agent seeded with the handover export up to that
/// message (server/src/agents/fork_handover.rs).
pub fn agent_supports_fork_from_message(agent: Option<&str>) -> bool {
    agent.is_some_and(|agent| !agent.trim().is_empty())
}

/// The message's own wire keys, which the projection spreads before it adds its own.
fn message_keys(message: &ChatMessage) -> Map<String, Value> {
    match serde_json::to_value(message) {
        Ok(Value::Object(entries)) => entries,
        _ => Map::new(),
    }
}

/// One projected message: the message plus everything the renderer needs to draw it without
/// re-parsing markdown.
#[allow(clippy::too_many_arguments)]
pub fn project_message(
    message: &ChatMessage,
    forms: &std::cell::OnceCell<Vec<QuestionForm>>,
    messages: &[ChatRow],
    agent_path: &str,
    working_directory: Option<&str>,
    line_breaks: AgentLineBreaks,
    context: &ChatContext,
    spans: &std::collections::HashMap<String, (i64, i64)>,
    question_tags: &[QuestionTag],
    tool_cards: bool,
    working: bool,
    edits_run: bool,
) -> Value {
    project_message_quoting(
        message,
        forms,
        messages,
        agent_path,
        working_directory,
        line_breaks,
        context,
        spans,
        None,
        None,
        question_tags,
        tool_cards,
        working,
        edits_run,
        &[],
    )
}

/// [`project_message`], with the quotes whose sent pill Expand text turned back into plain words.
#[allow(clippy::too_many_arguments)]
fn project_message_quoting(
    message: &ChatMessage,
    forms: &std::cell::OnceCell<Vec<QuestionForm>>,
    messages: &[ChatRow],
    agent_path: &str,
    working_directory: Option<&str>,
    line_breaks: AgentLineBreaks,
    context: &ChatContext,
    spans: &std::collections::HashMap<String, (i64, i64)>,
    precomputed_starts: Option<&std::collections::HashMap<String, i64>>,
    scope: Option<&ProjectionScope<'_>>,
    question_tags: &[QuestionTag],
    tool_cards: bool,
    working: bool,
    edits_run: bool,
    expanded_quotes: &[String],
) -> Value {
    let durations: std::collections::HashMap<String, i64> = spans
        .iter()
        .filter(|(_, (start, end))| end > start)
        .map(|(id, (start, end))| (id.clone(), end - start))
        .collect();
    let durations = &durations;
    let (prose, tools) = split_blocks(&message.blocks);
    let images = image_blocks(&message.blocks, messages, scope);
    let body = js_trim(&prose_markdown(&message.blocks)).to_string();
    let is_user = message.role == ChatRole::User;
    // Answers a page or question form sent: the card stands for each envelope, and the bubble
    // below it shows only what the user wrote besides (`page_answers.rs`).
    let (page_answers, rest) = if is_user {
        split_all_page_answers(&body)
    } else {
        (Vec::new(), String::new())
    };
    let after_answers = if !page_answers.is_empty() && !rest.is_empty() {
        rest.as_str()
    } else {
        body.as_str()
    };
    // Change requests a reader sent from a Live page ("Ask for changes…"): the agent receives the
    // full `<ghostex-page-change>` tag, while every chat bubble shows only the user's own words
    // plus a quiet chip/line naming the page (`page_change.rs`).
    let (page_changes, change_rest) = if is_user {
        split_all_page_changes(after_answers)
    } else {
        (Vec::new(), String::new())
    };
    let page_change_words =
        (!page_changes.is_empty()).then(|| combine_page_change_words(&page_changes, &change_rest));
    let user_words = page_change_words.as_deref().unwrap_or(after_answers);
    // A side chat's first message: the bubble shows the question, not the note to its agent.
    let user_words = crate::composer::side_chat::without_side_chat_note(user_words);
    let user_markdown = is_user.then(|| normalize_user_message_markdown(user_words));
    // Review comment blocks show as the pills they were sent from (`review_comments.rs`); copying
    // the message still gives the full blocks.
    // A quote of an earlier message's words shows as the quote pill it was sent from
    // (`quote_pills.rs`), linked to that message.
    let (words, secrets) = crate::extras::secret_requests::split_attachments(
        user_markdown.as_deref().unwrap_or_default(),
    );
    let displayed_body = if is_user {
        let markdown = words.as_ref();
        let comments = crate::composer::review_comments::collapse_review_comments(markdown);
        crate::composer::quote_pills::collapse_quotes(
            &comments,
            &message.id,
            messages,
            expanded_quotes,
        )
        .markdown
    } else if message.role == ChatRole::Assistant {
        // Q-tags become links to the question that asked them (`open_questions.rs`).
        link_question_tags(&agent_line_breaks(&body, line_breaks), question_tags)
    } else if message.role == ChatRole::Reasoning {
        agent_line_breaks(&body, line_breaks)
    } else {
        body.clone()
    };
    let agent_message = parse_agent_message(&body);
    let inter_agent_message = is_user.then(|| parse_inter_agent_message(&body)).flatten();
    let (remaining, changes) = split_file_changes(tools);
    let tool_pairs = pair_tool_blocks(remaining);
    let copy_text = if is_user {
        let blocks: Vec<&ChatBlock> = prose
            .iter()
            .copied()
            .filter(|block| matches!(block, ChatBlock::ImageRef { .. }))
            .collect();
        user_turn_copy_markdown(user_markdown.as_deref().unwrap_or(&displayed_body), &blocks)
    } else {
        body.clone()
    };
    // Code-block headers, GitHub alerts, and typed file paths, marked for the native renderer.
    // A ```questions block somebody typed stays code: only the agent's own reply asks the reader.
    let mentions = message.mention_paths.as_deref().unwrap_or_default();
    let native_body = if is_user {
        without_question_forms(native_markdown_with_mentions(
            &user_line_breaks(&displayed_body),
            true,
            mentions,
        ))
    } else {
        native_markdown(&displayed_body, false)
    };
    // The reply's marked sections, tagged after its references are read so the marks carry none.
    let marked_body = if message.role == ChatRole::Assistant {
        mark_sections(native_body.clone())
    } else {
        native_body.clone()
    };
    // A long prompt's first lines, which its bubble shows until it is expanded.
    let collapsed_body = is_user
        .then(|| collapsed_prompt(&displayed_body))
        .flatten()
        .map(|preview| {
            without_question_forms(native_markdown_with_mentions(
                &user_line_breaks(&preview),
                true,
                mentions,
            ))
        });
    let suppressed = suppressed_turn_presentation(message);
    let rows = tool_rows(&tool_pairs, agent_path, working_directory, durations);
    let system_card = classify_system_card(message, &displayed_body);
    let reasoning = split_reasoning_headline(&body);
    let questions: Vec<Value> = {
        let (_, all_tools) = split_blocks(&message.blocks);
        pair_tool_blocks(all_tools)
            .iter()
            .filter_map(answered_question_exchange)
            .collect()
    };
    let (changed_paths, failed_paths, pending_paths, any_file_running) =
        file_edit_paths(changes.iter().map(|change| {
            let status = match (change.result.is_some(), change.result_is_error()) {
                (_, true) => FileCallStatus::Failed,
                (false, false) if edits_run => FileCallStatus::Running,
                (_, false) => FileCallStatus::Done,
            };
            (change.path.as_str(), status)
        }));

    let mut projected = message_keys(message);
    let has_secrets = !secrets.is_empty();
    if has_secrets {
        projected.insert("secretAttachments".into(), Value::Array(secrets));
    }
    projected.insert("text".to_string(), marked_body.into());
    projected.insert("copyText".to_string(), copy_text.clone().into());
    projected.insert(
        "canRewind".to_string(),
        (message_can_rewind(message, &copy_text, &suppressed)
            && !inter_agent_message
                .as_ref()
                .is_some_and(|inter| inter.cross_session))
        .into(),
    );
    projected.insert(
        "actionContent".to_string(),
        message_action_content(if !page_changes.is_empty() {
            user_words
        } else {
            &body
        }),
    );
    projected.insert("time".to_string(), message_time(message.timestamp, context));
    // A numbered message's two links (`message_numbers.rs`): Copy reference's, which keeps the
    // session in it, and Reference in chat's, both named by the message's words.
    if let (Some(number), Some(full)) = (message.message_number, message.message_ref.as_deref()) {
        let words = crate::transcript::message_numbers::shown_text(message);
        if let Some(link) = crate::transcript::message_numbers::copied_message_link(full, &words) {
            projected.insert("referenceLink".to_string(), link.into());
        }
        projected.insert(
            "referencePill".to_string(),
            crate::transcript::message_numbers::message_link_named(
                &crate::transcript::message_numbers::MessageRef {
                    session_id: None,
                    number,
                },
                &words,
            )
            .into(),
        );
    }
    let mut references = markdown_references(&native_body);
    // A message pill's hover names the message it points at (`message_numbers.rs`).
    crate::transcript::message_numbers::dress_message_references(&mut references, messages);
    projected.insert("markdownReferences".to_string(), Value::Array(references));
    projected.insert(
        "collapsedReferences".to_string(),
        Value::Array(
            collapsed_body
                .as_deref()
                .map(markdown_references)
                .unwrap_or_default(),
        ),
    );
    projected.insert(
        "collapsedText".to_string(),
        collapsed_body.map_or(Value::Null, Value::String),
    );
    projected.insert(
        "reasoning".to_string(),
        serde_json::json!({
            "headline": reasoning.headline,
            "body": agent_line_breaks(&reasoning.body, line_breaks),
        }),
    );
    if message.role == ChatRole::Reasoning {
        projected.insert(
            "thinkingRow".to_string(),
            crate::transcript::thinking_card::thinking_row(&body),
        );
    }
    projected.insert(
        "agentMessage".to_string(),
        match &agent_message {
            Some(agent_message) => serde_json::json!({
                "sender": agent_message.sender,
                "body": agent_message.body,
                "name": agent_display_name(&agent_message.sender),
            }),
            None => Value::Null,
        },
    );
    projected.insert(
        "interAgentMessage".to_string(),
        match &inter_agent_message {
            Some(inter) => serde_json::json!({
                "agentName": inter.agent_name,
                "sessionTitle": inter.session_title,
                "sessionId": inter.session_id,
                "agentId": inter.agent_id,
                "agentSessionId": inter.agent_session_id,
                "replyTo": inter.reply_to,
                "subagent": inter.subagent,
                "body": agent_line_breaks(&inter.body, line_breaks),
            }),
            None => Value::Null,
        },
    );
    projected.insert("heldNotes".to_string(), held_notes_line(message));
    let with_text = !rest.is_empty();
    let mut cards = page_answers.iter().map(|answers| {
        // An in-chat form's answers show its choices' labels (`project_page_answers`).
        let forms = forms.get_or_init(|| question_forms(messages));
        let form = forms.iter().find(|form| form.id == answers.page_id);
        // A Live page's own questions, once its gxserver said (`page_labels`).
        let page_form = form
            .is_none()
            .then(|| {
                scope.and_then(|scope| {
                    crate::transcript::page_labels::page_form(scope, &answers.page_id)
                })
            })
            .flatten();
        let mut card = project_page_answers(answers, form.or(page_form));
        card["withText"] = Value::Bool(with_text);
        // A page's card opens the page again (`answered_page_link`), else from the chat's
        // Resources index for a page a worker published straight to its coordinator.
        if form.is_none() {
            if let Some(link) = crate::transcript::page_answers::answered_page_link(
                crate::state::messages_of(messages),
                &answers.page_id,
            )
            .or_else(|| {
                scope.and_then(|scope| {
                    crate::transcript::page_labels::index_link(scope, &answers.page_id)
                })
            }) {
                card["page"] = link;
            }
            // With words of the user's own the message below shows its time.
            if !with_text {
                card["answeredTime"] = message_time(message.timestamp, context)["label"].clone();
            }
        }
        card
    });
    projected.insert(
        "pageAnswers".to_string(),
        cards.next().unwrap_or(Value::Null),
    );
    let extra_cards: Vec<Value> = cards.collect();
    if !extra_cards.is_empty() {
        projected.insert("extraPageAnswers".to_string(), Value::Array(extra_cards));
    }
    if let Some(first_change) = page_changes.first() {
        // A card's answer has a page only when the card was a Live page.
        let id = first_change.page_id.as_str();
        let link = (!id.is_empty())
            .then(|| {
                crate::transcript::page_answers::answered_page_link(
                    crate::state::messages_of(messages),
                    id,
                )
                .or_else(|| {
                    scope.and_then(|scope| crate::transcript::page_labels::index_link(scope, id))
                })
            })
            .flatten();
        projected.insert(
            "pageChange".to_string(),
            project_page_change(&page_changes, link),
        );
    }
    projected.insert("questions".to_string(), Value::Array(questions));
    // A "Message to" card shows when it went, like a "Message from" card: its send's own call
    // time, else the message's.
    //
    // CDXC:SessionChat 2026-11-15 DECISION: User, picking Q3298 A on the event cards page
    // (~/.local/share/agent-work/Ghostex/chat-event-cards/event-cards.html): every event card in the
    // chat wears the message card's look, the time on the right included, so "Message to" gets its
    // time too.
    let message_label = projected
        .get("time")
        .and_then(|time| time.get("label"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut sent_messages = project_sent_messages(message, &tool_pairs, line_breaks, spans);
    for sent in &mut sent_messages {
        let label = sent["recipients"][0]["calledAt"]
            .as_i64()
            .map(|at| crate::transcript::message_time::clock_label(at, context))
            .unwrap_or_else(|| message_label.clone());
        sent["time"] = label.clone().into();
        if sent["card"].is_object() {
            sent["card"]["time"] = label.into();
        }
    }
    projected.insert("sentMessages".to_string(), Value::Array(sent_messages));
    // The Workflow calls this message made, by call id: the document's `workflowCards` holds each
    // run's card, drawn after the message's tool rows (`workflow_card.rs`).
    projected.insert(
        "workflows".to_string(),
        Value::Array(
            tool_pairs
                .iter()
                .filter_map(crate::transcript::workflow_card::workflow_call_id)
                .map(Value::String)
                .collect(),
        ),
    );
    // The plans this message proposed (`plan_card.rs`), drawn as their cards after its tool rows;
    // only present when there are some.
    let plans: Vec<Value> = tool_pairs
        .iter()
        .enumerate()
        .filter_map(|(at, pair)| {
            crate::transcript::plan_card::plan_card(pair, &format!("plan:{}:{at}", message.id))
        })
        .collect();
    if !plans.is_empty() {
        projected.insert("plans".to_string(), Value::Array(plans));
    }
    // The "GBot added" cards this message's commands printed (`gbot_cards.rs`), drawn after its
    // tool rows; only present when there are some.
    let gbot_cards: Vec<Value> = tool_pairs
        .iter()
        .flat_map(crate::transcript::gbot_cards::gbot_cards)
        .collect();
    if !gbot_cards.is_empty() {
        projected.insert("gbotCards".to_string(), Value::Array(gbot_cards));
    }
    projected.insert(
        "images".to_string(),
        Value::Array(images.iter().map(image_source).collect()),
    );
    // A slash command is the user's bubble with its text in monospace (`is_slash_command_line`).
    projected.insert(
        "slashCommand".to_string(),
        (is_user
            && suppressed.is_null()
            && !has_secrets
            && crate::transcript::local_command::is_slash_command_line(&copy_text))
        .into(),
    );
    projected.insert("suppressed".to_string(), suppressed);
    projected.insert(
        "apiError".to_string(),
        crate::transcript::api_errors::api_error_presentation(message),
    );
    projected.insert(
        "sideQuestion".to_string(),
        crate::transcript::side_question::side_question_presentation(message),
    );
    /* The expanded subagent-message card renders its body as Markdown, so it needs the same marks
    and reference links the turn's own body gets; the collapsed clamp keeps the raw text React
    clamps. A card the classifier already built (an OMP agent's message) keeps its own sentence and
    logo and gets the row's time; an advisor card's notes get the same marks. */
    let time_label = Value::from(
        projected
            .get("time")
            .and_then(|time| time.get("label"))
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    projected.insert(
        "systemCard".to_string(),
        match system_card {
            Value::Object(mut card)
                if card.get("kind") == Some(&Value::String("agent-message".into())) =>
            {
                let body = card
                    .get("body")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                card.insert(
                    "markdown".to_string(),
                    native_markdown(&agent_line_breaks(&body, line_breaks), false).into(),
                );
                if let Some(shown) = card.get_mut("card").filter(|shown| shown.is_object()) {
                    shown["time"] = time_label;
                } else {
                    let name = card
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    card.insert(
                        "card".to_string(),
                        crate::transcript::agent_message_card::subagent_card(&name),
                    );
                }
                Value::Object(card)
            }
            // The run's time, "2:43 to 3:12 PM" for several, and each row's.
            Value::Object(mut card)
                if card.get("kind") == Some(&Value::String("autopilot-run".into())) =>
            {
                let label = |at: Option<i64>| {
                    crate::transcript::message_time::message_time(at, context)["label"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string()
                };
                let last = card.get("lastAtMs").and_then(Value::as_i64);
                let first = label(message.timestamp);
                let time = match last {
                    Some(last) if Some(last) != message.timestamp && label(Some(last)) != first => {
                        // "yesterday at 8:25 PM to 8:27 PM": the day once.
                        let last = label(Some(last));
                        let day = first.find(" at ").map_or("", |at| &first[..at + 4]);
                        format!("{first} to {}", last.strip_prefix(day).unwrap_or(&last))
                    }
                    _ => first,
                };
                card.insert("time".to_string(), time.into());
                if let Some(rows) = card.get_mut("rows").and_then(Value::as_array_mut) {
                    for row in rows {
                        row["time"] = label(row["atMs"].as_i64()).into();
                    }
                }
                Value::Object(card)
            }
            Value::Object(mut card)
                if card.get("kind") == Some(&Value::String("advisor".into())) =>
            {
                card.insert("time".to_string(), time_label);
                if let Some(notes) = card.get_mut("notes").and_then(Value::as_array_mut) {
                    for note in notes {
                        let marked =
                            native_markdown(note["text"].as_str().unwrap_or_default(), false);
                        note["references"] = Value::Array(markdown_references(&marked));
                        note["markdown"] = marked.into();
                    }
                }
                Value::Object(card)
            }
            other => other,
        },
    );
    let files = file_rows(&changes, &message.id, working_directory, edits_run);
    // Settings > Chat > Tool call cards: the message's calls and edits as one card
    // (`tool_card.rs`); off, the rows draw as before.
    if tool_cards {
        let (_, tool_blocks) = split_blocks(&message.blocks);
        // When each unanswered call started, for a running call's live time; only a working
        // session has running calls, and they are in the live rows.
        let owned_starts;
        let starts = if let Some(precomputed) = precomputed_starts {
            precomputed
        } else if working {
            owned_starts = crate::transcript::work_summary::tool_starts(message, [messages]);
            &owned_starts
        } else {
            owned_starts = Default::default();
            &owned_starts
        };
        if let Some(card) = crate::transcript::tool_card::tool_card(
            &tool_blocks,
            &rows,
            &files,
            spans,
            starts,
            working_directory,
            working,
        ) {
            projected.insert("toolCard".to_string(), card);
        }
    }
    projected.insert(
        "fileCard".to_string(),
        crate::transcript::file_change_rows::file_change_card(&files),
    );
    projected.insert("files".to_string(), Value::Array(files));
    projected.insert(
        "simpleFileLabel".to_string(),
        file_edit_label(
            changed_paths.len(),
            failed_paths.len(),
            pending_paths.len(),
            any_file_running,
        )
        .into(),
    );
    /* React counts only the work rows for this label: an answered question is conversation, so its
    card sits outside the group and is not one of the "N tool calls". */
    let call_rows: Vec<&Value> = rows
        .iter()
        .filter(|row| {
            row.get("hasCall") == Some(&Value::Bool(true))
                && row.get("exchange") != Some(&Value::Bool(true))
                && row.get("sentMessage") != Some(&Value::Bool(true))
        })
        .collect();
    projected.insert(
        "simpleToolLabel".to_string(),
        calls_label(&call_rows).into(),
    );
    projected.insert(
        "simpleToolOpenLabel".to_string(),
        calls_open_label(&call_rows).into(),
    );
    // The pictures the message's calls opened from disk, which its turn's fold keeps showing
    // (`read_images.rs`).
    projected.insert(
        "readImages".to_string(),
        Value::Array(crate::transcript::read_images::message_read_images(&rows)),
    );
    projected.insert("tools".to_string(), Value::Array(rows));
    projected.insert("toolFold".to_string(), tool_fold(&tool_pairs));
    projected.insert(
        "toolsShowAllRows".to_string(),
        tool_run_shows_all_rows(!body.is_empty()).into(),
    );
    projected.insert(
        "terminalTool".to_string(),
        if is_terminal_tool_message(message) {
            terminal_tool_activity(message)
        } else {
            Value::Null
        },
    );
    // A `!` command the user ran: drawn as its tool card where the user's message sits.
    projected.insert(
        "shellCommand".to_string(),
        crate::transcript::local_command::is_shell_command_message(message).into(),
    );
    // What that card draws: its header, status and output.
    projected.insert(
        "shellCard".to_string(),
        crate::transcript::local_command::shell_card(message),
    );
    let mut projected = Value::Object(projected);
    crate::transcript::agent_message_card::dress_received(&mut projected);
    projected
}

/// CDXC:SessionChat 2026-09-18 WHY:
/// Projecting a message parses its markdown twice (bare file paths, then references), and a
/// 139-message transcript took about 800ms of QuickJS before its first item existed. The transcript
/// follows its tail, so only the newest items are projected before the first publish; older ones
/// ship as plain-text placeholders and are backfilled in batches on the runtime's timer, newest
/// first, each batch republishing.
fn placeholder(message: &ChatMessage) -> Value {
    let message = &*background_task_source(message);
    let text = js_trim(
        &message
            .blocks
            .iter()
            .filter_map(|block| match block {
                ChatBlock::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .to_string();
    let mut projected = message_keys(message);
    projected.insert("text".to_string(), text.clone().into());
    projected.insert("copyText".to_string(), text.into());
    projected.insert("pending".to_string(), true.into());
    Value::Object(projected)
}

/// The projection pass, with the placeholder queue it filled.
pub struct Projection {
    pub items: Vec<TranscriptItem>,
    pub final_ids: Vec<String>,
    /// Pages answered in this transcript or confirmed by gxserver.
    pub answered_pages: Vec<String>,
    /// The question forms the agent's replies hold (`question_forms.rs`).
    pub question_forms: Vec<QuestionForm>,
    /// The answers that arrived, for pages and forms alike.
    pub page_answers: Vec<PageAnswers>,
    /// The forms and question pages, oldest first (`open_questions.rs`).
    pub askers: Vec<Asker>,
    /// Ids that shipped as placeholders and want a backfill batch.
    pub backfill: Vec<ChatRow>,
    /// The minimap rail for this pass.
    ///
    /// `NativeChatPresentation.update` builds the rail inside the same result object as the items
    /// (native-presentation.ts:326), off the SUMMARY turns whichever mode the transcript is in,
    /// pointing at the row index of the list it just built. Family f owns the rail's rules; this
    /// pass is where the TypeScript calls them, so it is where the core calls them too.
    pub minimap: Vec<crate::extras::minimap_rail::MinimapMarkerRow>,
    /// The newest turn a user row opened, its id and its "Worked for 2m 13s", once it has finished
    /// and nothing was sent after it: the working card's line above the composer
    /// (`extras::working_card`, `latest_worked_turn`).
    pub worked_turn: Option<(String, String)>,
    /// The sent messages whose text gxserver is asked for (`sent_texts.rs`), oldest first.
    pub text_asks: Vec<crate::transcript::sent_texts::TextAsk>,
}

/// When a finished turn ended, as its "Worked for" label times it. `loaded` is the turn's part of
/// the rows a deferred read brought back (`section_part`), if they are here.
fn turn_end(
    turn: &crate::transcript::turns::CompletedWorkTurn,
    loaded: Option<&[ChatRow]>,
) -> Option<i64> {
    turn.final_message
        .as_ref()
        .and_then(|message| message.timestamp)
        .or_else(|| {
            turn.user
                .deferred_work
                .as_ref()
                .and_then(|deferred| deferred.completed_at)
        })
        // An interrupted turn, or a wake-up the agent answered only with work, has no final
        // reply; it ran until its last row, the loaded ones included.
        .or_else(|| {
            let kept = turn.work.iter().rev().find_map(|row| row.timestamp);
            let loaded = loaded.and_then(|rows| rows.iter().filter_map(|row| row.timestamp).max());
            kept.max(loaded)
        })
}

/// "Worked for 2m 5s" for a finished turn, the label on its fold; `later` are the render items
/// after it. A turn a user row opened runs on through the turns of the OMP wake-ups after it
/// (`turns::opens_omp_turn`) to the newest of their replies; a wake-up's own turn is timed alone.
///
/// CDXC:SessionChat 2026-11-03 WHY: an OMP background job's result, IRC message or advisor note that wakes the agent after its reply opens a turn of its own, so the reply before it stays in view. Timed alone, the newest such turn took the working card's "Worked for" line and the "Previous turn" fold from the prompt, and the card read the wake-up's few seconds instead of the run. The prompt's turn keeps both and is timed from the prompt to the agent's newest reply, which is the time the chat showed when OMP rows opened no turn; a wake-up answered without a reply adds nothing, as it did not then either. A Claude background task's end arrives as a user row and keeps its own turn's line, as before.
fn turn_worked_label(
    turn: &crate::transcript::turns::CompletedWorkTurn,
    loaded: Option<&[ChatRow]>,
    later: &[RenderItem],
) -> String {
    let mut end = turn_end(turn, loaded);
    if !is_omp_wake_kind(&turn.user) {
        for item in later {
            match item {
                RenderItem::Message(message) if message.role == ChatRole::User => break,
                RenderItem::Message(_) => {}
                RenderItem::CompletedWork(wake) if is_omp_wake_kind(&wake.user) => {
                    end = end.max(
                        wake.final_message
                            .as_ref()
                            .and_then(|reply| reply.timestamp),
                    );
                }
                RenderItem::CompletedWork(_) => break,
            }
        }
    }
    worked_duration_label(turn.user.timestamp, end)
}

/// The times a Reduced line reads off `turn` (`grouped_work.rs`): when it started, when it ended,
/// and how far it carries a line an earlier turn opened, which for an OMP wake-up is its reply
/// alone, as [`turn_worked_label`] runs a prompt's time on through them.
fn turn_times(
    turn: &crate::transcript::turns::CompletedWorkTurn,
    loaded: Option<&[ChatRow]>,
) -> (Option<i64>, Option<i64>, Option<i64>) {
    let end = turn_end(turn, loaded);
    let extends_to = if is_omp_wake_kind(&turn.user) {
        turn.final_message
            .as_ref()
            .and_then(|reply| reply.timestamp)
    } else {
        end
    };
    (turn.user.timestamp, end, extends_to)
}

/// The Worked line of the newest turn a user row opened, when it has finished, timed, with no
/// prompt after it. The turns of the OMP wake-ups after it continue its run (`turn_worked_label`).
pub(crate) fn latest_worked_turn(items: &[RenderItem], working: bool) -> Option<(String, String)> {
    if working {
        return None;
    }
    for (at, item) in items.iter().enumerate().rev() {
        match item {
            RenderItem::Message(message) if message.role == ChatRole::User => return None,
            RenderItem::Message(_) => continue,
            RenderItem::CompletedWork(turn) if is_omp_wake_kind(&turn.user) => continue,
            RenderItem::CompletedWork(turn) => {
                let label = turn_worked_label(turn, None, &items[at + 1..]);
                // A turn with no length to show says only "Worked", which would be no news.
                return (label != "Worked").then(|| (turn.user.id.clone(), label));
            }
        }
    }
    None
}

/// The inputs of ONE `NativeChatPresentation` instance.
///
/// Two exist: the session's own, whose scope is [`scope`] over [`ChatState`], and the subagent
/// viewer's, whose scope is the page it read (`native-subagent.ts:175` builds its own projector and
/// calls `update(page.messages, this.working, false, NO_DEFERRED_WORK, 0)`). Both run the same
/// rules over different messages, a different `agentPath` and a cache of their own, which is why
/// the pass is parameterised rather than reading `ChatState` directly.
pub struct ProjectionScope<'a> {
    pub messages: &'a [ChatRow],
    /// The quotes whose sent pill Expand text turned back into plain words
    /// (`TranscriptViewState::expanded_quotes`).
    pub expanded_quotes: &'a [String],
    pub working: bool,
    pub summary: bool,
    /// The chat's agent as the user knows it, or "The agent" (`api_error_tries.rs`).
    pub agent_name: String,
    /// The rows a `loadWork` read brought back, keyed by the turn's user-message id. A child
    /// transcript has none of its own.
    pub deferred: &'a BTreeMap<String, Vec<ChatRow>>,
    /// `/root` for the session, the child's own path inside the subagent viewer.
    pub agent_path: &'a str,
    /// Shortens the paths on file-change cards. Module level in the TypeScript, so both instances
    /// read the same one.
    pub working_directory: Option<&'a str>,
    pub line_breaks: AgentLineBreaks,
    /// The side question whose card is open above the composer; its row waits for Close.
    pub live_side_question: Option<String>,
    /// The tool approval the agent is blocked on, whose call the list draws open.
    pub approval_wait: Option<crate::transcript::approval_wait::ApprovalWait>,
    /// The Subagents roster, which names the background agents whose messages the session gets.
    pub agent_fleet: Option<&'a Value>,
    /// The host's session list, which names the other session on a message between agents.
    pub session_directory: &'a [crate::event::KnownSession],
    /// [`TranscriptViewState::session_directory_revision`]: moves when [`Self::session_directory`]
    /// names a session differently, which is when the settled chunks check their names again.
    pub session_directory_revision: u64,
    /// The forms and question pages these messages hold, before their answers are read
    /// (`open_questions.rs`), and the tags a reply's words link to.
    pub askers: Vec<Asker>,
    pub question_tags: Vec<QuestionTag>,
    /// How the messages this session sent other agents and left waiting ended, by send id.
    pub agent_message_deliveries: Option<&'a Value>,
    /// The texts of the messages this session sent, where only gxserver knows them
    /// (`sent_texts.rs`), and the revision that moves with them.
    pub sent_texts: Option<&'a crate::transcript::sent_texts::FoundTexts>,
    pub sent_texts_revision: u64,
    /// The ids this instance's backfill batches already projected
    /// ([`TranscriptViewState::backfilled`]).
    pub backfilled: &'a std::collections::BTreeSet<String>,
    /// `question_forms(messages)`, read once per pass the first time an answers card needs it
    /// (or handed in already read, `transcript/settled.rs`).
    pub question_forms: std::cell::OnceCell<Vec<QuestionForm>>,
    /// Settings > Chat > Tool call cards (`chatToolCallCards`): each message's calls project as one
    /// card (`tool_card.rs`).
    pub tool_cards: bool,
    /// Agent work is Reduced or Quiet (`transcript/chat_look.rs`): the finished turns for each message of
    /// the user's fold into one `grouped-work` row (`grouped_work.rs`).
    pub grouped_work: bool,
    /// Agent work is Quiet (`transcript/chat_look.rs`): the grouped rows move every reply's calls
    /// into their work.
    pub hidden_work: bool,
    /// [`crate::session::working::hides_running_response`]: the running response draws only what
    /// needs the user (`grouped_work::hide_work`).
    pub hides_running: bool,
    /// Under Agent work Quiet while the agent works but [`Self::hides_running`] doubts it is
    /// mid-response: its words stay and its running calls are hidden (`grouped_work::hide_live_calls`).
    /// The main chat's scopes set it; the subagent viewer, opened to read what the subagent does,
    /// keeps its running calls.
    pub hides_live_calls: bool,
    /// [`crate::session::working::quiet_finished_before`].
    pub quiet_finished_before: Option<i64>,
    /// [`TranscriptViewState::picture_digests`]: which pictures read from disk the user already
    /// showed (`read_images.rs`).
    pub picture_digests: &'a std::collections::HashMap<String, u64>,
    /// [`ProjectionScope::seen_pictures`], read once per pass.
    pub seen_pictures: std::cell::OnceCell<crate::transcript::read_images::SeenPictures>,
    /// `page_answers_in(messages)`, cached across `scope()` and `build_scope()` so a cold pass
    /// never scans every message twice.
    pub page_answers: std::cell::OnceCell<Vec<PageAnswers>>,
    /// Lazily materialized O(1) lookup index for `tool_times` and `image_blocks`.
    pub timeline_index: std::cell::OnceCell<TimelineIndex<'a>>,
    /// Number of timeline lookups performed in this pass before materializing [`Self::timeline_index`].
    pub timeline_lookups: std::cell::Cell<usize>,
    /// Cached slice or id-set of the running turn (rows after the newest turn opener) so
    /// [`edits_run`] avoids O(turn_len) rescans on long active turns.
    pub running_turn: std::cell::OnceCell<RunningTurnIndex<'a>>,
    /// Settings > Chat > Expand the last turn in Quiet View, which the Summary view's open "Active
    /// work" follows (`quiet_view::summary_work_lines`).
    pub quiet_expand_last: bool,
    /// The chat is a coordinator's: a quiet line counts "reports", else "messages received".
    pub coordinator: bool,
    /// Pages reported `answered: true` by `readVisualPageSource` (`PanelsState::answered_page_ids`).
    pub server_answered_pages: Option<&'a std::collections::BTreeSet<String>>,
    /// Broadcast mode's screen mask (`transcript::screen_mask::mask_key`): `Some` masks each
    /// projected row's words.
    pub screen_mask: Option<u64>,
    /// This session's index, absent in the separate subagent viewer.
    pub resource_index: Option<&'a crate::questions::resource_index::IndexView>,
    /// Each answered page's questions as its gxserver said (`transcript::page_labels`), absent in
    /// the separate subagent viewer.
    pub page_forms: Option<
        &'a std::collections::BTreeMap<
            String,
            std::sync::Arc<crate::transcript::question_forms::QuestionForm>,
        >,
    >,
}

/// Fast membership check for the rows after the newest turn opener.
pub enum RunningTurnIndex<'a> {
    Slice(&'a [ChatRow]),
    Set(std::collections::HashSet<&'a str>),
}

impl<'a> RunningTurnIndex<'a> {
    fn from_messages(messages: &'a [ChatRow]) -> Self {
        let len = messages
            .iter()
            .rev()
            .take_while(|message| !crate::transcript::turns::opens_turn(message))
            .count();
        let tail = &messages[messages.len() - len..];
        if tail.len() <= 16 {
            Self::Slice(tail)
        } else {
            Self::Set(tail.iter().map(|message| message.id.as_str()).collect())
        }
    }

    #[inline]
    fn contains(&self, id: &str) -> bool {
        match self {
            Self::Slice(rows) => rows.iter().any(|row| row.id == id),
            Self::Set(ids) => ids.contains(id),
        }
    }
}

impl<'a> ProjectionScope<'a> {
    /// What the cards of the messages this session sent are completed with.
    pub fn sent_facts(&self) -> crate::transcript::sent_message::SentFacts<'a> {
        crate::transcript::sent_message::SentFacts {
            deliveries: self.agent_message_deliveries,
            texts: self.sent_texts,
            line_breaks: self.line_breaks,
            masked: self.screen_mask.is_some(),
        }
    }

    /// Materializes [`Self::timeline_index`] once a pass does enough lookups over a non-trivial
    /// transcript to amortize building the `HashMap` (leaving single-message streaming deltas at
    /// zero allocation cost while turning cold loads and backfill passes from O(N^2) to O(N)).
    #[inline]
    pub fn timeline_index_for_lookup(&self) -> Option<&TimelineIndex<'a>> {
        if let Some(index) = self.timeline_index.get() {
            return Some(index);
        }
        if self.messages.len() <= 32 {
            return None;
        }
        let next = self.timeline_lookups.get().saturating_add(1);
        self.timeline_lookups.set(next);
        if next < 3 {
            return None;
        }
        Some(self.timeline_index.get_or_init(|| {
            TimelineIndex::build(self.messages, self.deferred.values().map(Vec::as_slice))
        }))
    }

    /// The pictures the user's own messages show, which a closed fold's strip leaves out
    /// (`read_images.rs`), read off every user message once per pass.
    ///
    /// CDXC:SessionChat 2026-11-06 WHY: User: "bro why is the app laggy now??". `build_items` read
    /// them for each chunk it built, and settling the prefix builds one chunk per turn, so a
    /// 14,828-row coordinator chat scanned every user message for picture paths once per turn: 70%
    /// of a 25-second settle on the chat host thread, which every chat and every paste waits on.
    /// Every chunk of a pass reads the same messages and digests, so one read serves them all.
    pub fn seen_pictures(&self) -> &crate::transcript::read_images::SeenPictures {
        self.seen_pictures.get_or_init(|| {
            crate::transcript::read_images::SeenPictures::new(self.messages, self.picture_digests)
        })
    }
}

/// The session's line-break rule, which the subagent viewer shares: a child runs the same agent.
pub fn line_breaks(state: &ChatState) -> AgentLineBreaks {
    AgentLineBreaks::for_agent(
        state.session.agent.as_deref(),
        state.session.session_agent_id.as_deref(),
    )
}

/// The session's own scope, off the composed list family a builds.
pub fn scope<'a>(state: &'a ChatState, view: &'a TranscriptViewState) -> ProjectionScope<'a> {
    // The answers are read here too, so each tag's link carries whether its question is answered
    // or skipped; answers still sending or queued count already.
    let raw_answers = page_answers_in(crate::state::messages_of(&state.messages.composed));
    let mut sent = raw_answers.clone();
    for pending in crate::questions::open_questions::answers_on_the_way(state) {
        if !sent.iter().any(|known| known.page_id == pending.page_id) {
            sent.push(pending);
        }
    }
    let answered: Vec<String> = sent.iter().map(|answers| answers.page_id.clone()).collect();
    let mut found = askers(&state.messages.composed, &answered);
    crate::transcript::open_questions::mark_skipped(&mut found, &sent);
    crate::questions::resource_index::settle_loaded_by(
        &mut found,
        state.session.resource_index.view(),
    );
    crate::questions::resource_index::add_linked_pages(
        &mut found,
        state.session.resource_index.view(),
    );
    if !state.extras.panels.answered_page_ids.is_empty() {
        for asker in found.iter_mut() {
            if asker.kind == crate::transcript::open_questions::AskerKind::Page
                && state
                    .extras
                    .panels
                    .answered_page_ids
                    .contains(&asker.id.to_ascii_lowercase())
            {
                asker.answered = true;
            }
        }
    }
    crate::transcript::open_questions::share_answers(&mut found);
    crate::transcript::open_questions::mark_inherited(
        &mut found,
        &state.messages.composed,
        state.session.forked_at,
    );
    ProjectionScope {
        messages: &state.messages.composed,
        expanded_quotes: &view.expanded_quotes,
        working: is_working(state),
        summary: view.summary_mode,
        agent_name: crate::announcements::agent_display_name(state),
        deferred: &view.deferred,
        agent_path: &view.agent_path,
        working_directory: view.working_directory.as_deref(),
        line_breaks: line_breaks(state),
        live_side_question: crate::transcript::side_question::live_side_question(state),
        approval_wait: crate::transcript::approval_wait::approval_wait(state),
        agent_fleet: state.session.agent_fleet.as_ref(),
        session_directory: &view.session_directory,
        session_directory_revision: view.session_directory_revision,
        question_tags: linkable_tags(&found),
        askers: found,
        agent_message_deliveries: state.session.agent_message_deliveries.as_ref(),
        sent_texts: Some(&view.sent_texts.found),
        sent_texts_revision: view.sent_texts.revision,
        backfilled: &view.backfilled,
        question_forms: std::cell::OnceCell::new(),
        tool_cards: view.effective_tool_cards(),
        grouped_work: view.grouped_work(),
        hidden_work: view.hidden_work(),
        hides_running: crate::session::working::hides_running_response(state),
        hides_live_calls: true,
        quiet_finished_before: crate::session::working::quiet_finished_before(state),
        picture_digests: &view.picture_digests,
        seen_pictures: std::cell::OnceCell::new(),
        page_answers: std::cell::OnceCell::from(raw_answers),
        timeline_index: std::cell::OnceCell::new(),
        timeline_lookups: std::cell::Cell::new(0),
        running_turn: std::cell::OnceCell::new(),
        quiet_expand_last: crate::transcript::quiet_view::expand_last(state),
        coordinator: crate::transcript::quiet_view::is_coordinator_chat(state),
        server_answered_pages: Some(&state.extras.panels.answered_page_ids),
        screen_mask: crate::transcript::screen_mask::mask_key(state),
        resource_index: Some(state.session.resource_index.view()),
        page_forms: Some(&state.extras.panels.page_forms),
    }
}

/// The per-message cache one presentation instance owns (`modelsById`), keyed by message id.
pub type ProjectionCache = BTreeMap<String, ProjectedMessage>;

/// `NativeChatPresentation.message`: the cached projection when the source is data-identical,
/// otherwise a fresh one, which is cached in its place.
pub fn project_cached(
    cache: &mut ProjectionCache,
    scope: &ProjectionScope<'_>,
    context: &ChatContext,
    message: &ChatRow,
) -> Arc<Value> {
    Arc::clone(&cached_entry(cache, scope, context, message).model)
}

/// [`project_cached`]'s cache entry.
fn cached_entry<'c>(
    cache: &'c mut ProjectionCache,
    scope: &ProjectionScope<'_>,
    context: &ChatContext,
    message: &ChatRow,
) -> &'c mut ProjectedMessage {
    let stale = cache
        .get(&message.id)
        .is_none_or(|entry| !fresh(entry, message, scope));
    if stale {
        cache.insert(message.id.clone(), project_entry(scope, context, message));
    }
    cache
        .get_mut(&message.id)
        .expect("an entry just checked or cached")
}

/// How a row draws a model.
#[derive(Clone, Copy, PartialEq)]
enum Draw {
    /// As projected.
    Row,
    /// Inside a turn's work fold, with the fold's marks (`list_tools_in_work_fold`).
    InWorkFold,
    /// Not drawn, only read for keys the work-fold marks never touch (`files`, `questions`,
    /// `sentMessages`, `workflows`): either form does.
    Read,
}

/// The cached model in the form `draw` asks for. A row turns the entry to its own form, so the rows
/// that draw it share the cached model until one changes it (`ProjectedMessage::in_work_fold`).
fn drawn_from(entry: &mut ProjectedMessage, draw: Draw) -> Arc<Value> {
    match draw {
        Draw::Row => {
            if let Some(marks) = entry.in_work_fold.take() {
                unmark_work_fold(Arc::make_mut(&mut entry.model), marks);
            }
        }
        Draw::InWorkFold => {
            if entry.in_work_fold.is_none() {
                entry.in_work_fold = Some(mark_work_fold(Arc::make_mut(&mut entry.model)));
            }
        }
        Draw::Read => {}
    }
    Arc::clone(&entry.model)
}

/// A model no cache entry holds (a placeholder, a row projected off the cache) in the form `draw`
/// asks for.
fn drawn(mut model: Arc<Value>, draw: Draw) -> Arc<Value> {
    if draw == Draw::InWorkFold {
        list_tools_in_work_fold(Arc::make_mut(&mut model));
    }
    model
}

/// One message's full projection with the facts its cache entry is judged by.
fn project_entry(
    scope: &ProjectionScope<'_>,
    context: &ChatContext,
    message: &ChatRow,
) -> ProjectedMessage {
    // A background task's end is projected (and its details read) as the tool calls it reports;
    // an OMP job's call ran as long as OMP recorded, which no row's time says.
    let task_spans = crate::transcript::background_rows::background_task_spans(message);
    let arrived = message;
    let source = background_task_source(arrived);
    // The entry shares the row it was projected from (`ChatRow`); only a background row turned
    // into its tool calls holds a row of its own beside the one that arrived.
    let (source_row, arrived_row) = match &source {
        std::borrow::Cow::Borrowed(_) => (Arc::clone(arrived), None),
        std::borrow::Cow::Owned(turned) => (Arc::new(turned.clone()), Some(Arc::clone(arrived))),
    };
    let message = &*source;
    // How long each call ran comes from the rows as they arrived, before the fold merged them.
    let need_starts = scope.tool_cards && scope.working;
    let (mut spans, precomputed_starts) = if !has_identified_tool_call(message) {
        (
            std::collections::HashMap::new(),
            need_starts.then(std::collections::HashMap::new),
        )
    } else if let Some(index) = scope.timeline_index_for_lookup() {
        if need_starts && scope.deferred.is_empty() {
            let times = index.tool_times(message, false);
            let mut spans = std::collections::HashMap::new();
            let mut starts = std::collections::HashMap::new();
            for (id, (called, answered)) in times {
                match answered {
                    Some(end) => {
                        spans.insert(id, (called, end));
                    }
                    None => {
                        starts.insert(id, called);
                    }
                }
            }
            (spans, Some(starts))
        } else {
            let spans = index.tool_spans(message);
            let starts = need_starts.then(|| index.tool_starts_in_main(message));
            (spans, starts)
        }
    } else if need_starts && scope.deferred.is_empty() {
        let times = tool_times(message, [scope.messages]);
        let mut spans = std::collections::HashMap::new();
        let mut starts = std::collections::HashMap::new();
        for (id, (called, answered)) in times {
            match answered {
                Some(end) => {
                    spans.insert(id, (called, end));
                }
                None => {
                    starts.insert(id, called);
                }
            }
        }
        (spans, Some(starts))
    } else {
        let times = tool_times(
            message,
            std::iter::once(scope.messages).chain(scope.deferred.values().map(Vec::as_slice)),
        );
        let spans = times
            .into_iter()
            .filter_map(|(id, (called, answered))| Some((id, (called, answered?))))
            .collect();
        (spans, None)
    };
    spans.extend(task_spans);
    let is_edits_run = edits_run(scope, &arrived.id);
    let model = project_message_quoting(
        message,
        &scope.question_forms,
        scope.messages,
        scope.agent_path,
        scope.working_directory,
        scope.line_breaks,
        context,
        &spans,
        precomputed_starts.as_ref(),
        Some(scope),
        &scope.question_tags,
        scope.tool_cards,
        scope.working,
        is_edits_run,
        scope.expanded_quotes,
    );
    // A prompt that quotes is drawn from the messages before it (`quote_pills::collapse_quotes`),
    // so it is projected again when the chat's messages or the expanded quotes change.
    let quote_key = (message.role == ChatRole::User
        && prose_markdown(&message.blocks)
            .lines()
            .any(|line| line.starts_with('>')))
    .then_some((scope.messages.len(), scope.expanded_quotes.len()));
    let words = if message.role == ChatRole::Assistant {
        tag_words(&prose_markdown(&message.blocks))
    } else {
        Vec::new()
    };
    let mut model = model;
    if scope.screen_mask.is_some() {
        crate::transcript::screen_mask::mask_model(&mut model);
    }
    let page_facts = crate::transcript::page_labels::facts_of(scope, &model);
    ProjectedMessage {
        page_facts,
        arrived: arrived_row,
        unanswered: crate::transcript::tool_card::has_unanswered_call(&message.blocks),
        edits_run: is_edits_run,
        source: source_row,
        model: Arc::new(model),
        in_work_fold: None,
        line_breaks: scope.line_breaks,
        linked_tags: linked_words(&words, &scope.question_tags),
        tag_words: words,
        quote_key,
        screen_mask: scope.screen_mask,
    }
}

/// The cached model still stands: the same message, projected under the same line-break rule, and
/// the same of its words are question tags (a new question links words an older reply already had).
///
/// CDXC:SessionChat 2026-10-30 WHY: the message is compared as it arrived, not as the tool calls a background row is turned into. Turning an unchanged OMP job row again on every check copied and split each job's whole result just to find nothing had changed.
fn fresh(entry: &ProjectedMessage, message: &ChatRow, scope: &ProjectionScope<'_>) -> bool {
    let projected = entry.arrived.as_ref().unwrap_or(&entry.source);
    (Arc::ptr_eq(projected, message) || **projected == **message)
        && entry.line_breaks == scope.line_breaks
        && linked_words(&entry.tag_words, &scope.question_tags) == entry.linked_tags
        && crate::transcript::tool_card::card_fresh(&entry.model, entry.unanswered, scope.working)
        && (!entry.unanswered || entry.edits_run == edits_run(scope, &message.id))
        && entry
            .quote_key
            .is_none_or(|key| key == (scope.messages.len(), scope.expanded_quotes.len()))
        && entry.screen_mask == scope.screen_mask
        && entry.page_facts.iter().all(|fact| fact.holds(scope))
}

/// Whether an edit of the row `id` that has no result yet draws as running: the row is in the
/// running turn (after the newest prompt the agent took) and the agent works or waits on an
/// approval. Otherwise the edit draws as it did before it waited for its result.
///
/// CDXC:SessionChat 2026-11-25 WHY: An edit whose result never comes (the agent stopped or was killed, an agent that records no result for edits, a Deny written after a message the reader typed, which lands in the next turn) read "Editing 1 file" with no mark for good once the turn was over. A turn a newer prompt closed is settled once (`settled_build.rs`) while the agent works on that prompt, so judging by `working` alone would keep its edit running too.
fn edits_run(scope: &ProjectionScope<'_>, id: &str) -> bool {
    (scope.working || scope.approval_wait.is_some())
        && scope
            .running_turn
            .get_or_init(|| RunningTurnIndex::from_messages(scope.messages))
            .contains(id)
}

/// `pruneModels`: once the cache is well past the transcript's size, drop every entry whose id is
/// no longer in the transcript or its deferred rows.
///
/// CDXC:SessionChat 2026-10-23 WHY: An entry the pass just drew from (`used`) is kept whatever its
/// id. A row the fold derives (a Codex `!` command's `:command` and `:output` halves, a side
/// question) has an id no transcript message carries, so once loaded work rows held the cache past
/// the bound, every pass dropped those rows again; with more than one batch of them outside the
/// eager tail, each batch re-queued what the previous prune had dropped and the zero-delay backfill
/// re-ran the whole projection for as long as the chat was retained.
pub(crate) fn prune_cache(
    cache: &mut ProjectionCache,
    scope: &ProjectionScope<'_>,
    used: &std::collections::HashSet<String>,
) {
    if cache.len() <= scope.messages.len() * 2 + 64 {
        return;
    }
    let mut live: std::collections::BTreeSet<&str> = scope
        .messages
        .iter()
        .map(|message| message.id.as_str())
        .collect();
    for rows in scope.deferred.values() {
        live.extend(rows.iter().map(|row| row.id.as_str()));
    }
    live.extend(used.iter().map(String::as_str));
    let stale: Vec<String> = cache
        .keys()
        .filter(|id| !live.contains(id.as_str()))
        .cloned()
        .collect();
    for id in stale {
        cache.remove(&id);
    }
}

pub(crate) struct Builder<'a, 's> {
    pub(crate) scope: &'a ProjectionScope<'s>,
    context: &'a ChatContext,
    cache: &'a mut ProjectionCache,
    eager_from: usize,
    pub(crate) backfill: Vec<ChatRow>,
    /// Every id this pass has drawn a row for, so a second, different message with the same id
    /// never evicts the first one's cache entry.
    pub(crate) used: std::collections::HashSet<String>,
    /// The ids the settled turns drew (`transcript/settled.rs`), which count as drawn already,
    /// except those in `own_used`: the ones these same rows drew when they were built before.
    prior_used: Option<&'a std::collections::HashSet<String>>,
    own_used: Option<&'a std::collections::HashSet<String>>,
    /// Where each queued id sits in `backfill`, so a message drawn several times (a completed
    /// turn's row feeds its files, questions, sent messages, workflows and its own row) is queued
    /// once.
    queued: std::collections::HashMap<String, usize>,
    /// The row number being built, and the last one that drew a placeholder.
    current: usize,
    pub(crate) last_queued: Option<usize>,
    /// Some row was projected outside the cache, which every pass does again.
    pub(crate) off_cache: bool,
}

impl<'a, 's> Builder<'a, 's> {
    pub(crate) fn new(
        scope: &'a ProjectionScope<'s>,
        context: &'a ChatContext,
        cache: &'a mut ProjectionCache,
        eager_from: usize,
        prior_used: Option<&'a std::collections::HashSet<String>>,
        own_used: Option<&'a std::collections::HashSet<String>>,
    ) -> Self {
        Self {
            scope,
            context,
            cache,
            eager_from,
            backfill: Vec::new(),
            used: std::collections::HashSet::new(),
            prior_used,
            own_used,
            queued: std::collections::HashMap::new(),
            current: 0,
            last_queued: None,
            off_cache: false,
        }
    }

    /// `projected`: the cached model when the cache holds this exact message.
    fn projected(&mut self, message: &ChatRow, draw: Draw) -> Option<Arc<Value>> {
        let scope = self.scope;
        self.cache
            .get_mut(&message.id)
            .filter(|entry| fresh(entry, message, scope))
            .map(|entry| drawn_from(entry, draw))
    }

    /// The full projection when it is cheap or the row is near the tail; otherwise a stable
    /// plain-text stand-in queued for backfill.
    ///
    /// A row the cache cannot hold is projected on the spot rather than queued: a second message
    /// with an id this pass already drew (the cache keeps one entry per id, so the two would evict
    /// each other on every batch), or a row a batch of this run already projected and that is
    /// still out of date. Queuing either kept the zero-delay backfill re-running the whole
    /// projection for ever.
    fn message_or_placeholder(&mut self, message: &ChatRow, eager: bool, draw: Draw) -> Arc<Value> {
        if let Some(model) = self.projected(message, draw) {
            self.used.insert(message.id.clone());
            return model;
        }
        if let Some(&at) = self.queued.get(&message.id) {
            if Arc::ptr_eq(&self.backfill[at], message) || *self.backfill[at] == **message {
                return drawn(Arc::new(placeholder(message)), draw);
            }
        }
        let drawn_before = self
            .prior_used
            .is_some_and(|used| used.contains(&message.id))
            && !self.own_used.is_some_and(|own| own.contains(&message.id));
        let first = self.used.insert(message.id.clone()) && !drawn_before;
        if !first || self.scope.backfilled.contains(&message.id) {
            self.off_cache = true;
            return drawn(project_entry(self.scope, self.context, message).model, draw);
        }
        if eager || self.holds_waiting_call(message) {
            let entry = cached_entry(self.cache, self.scope, self.context, message);
            return drawn_from(entry, draw);
        }
        self.queued.insert(message.id.clone(), self.backfill.len());
        self.backfill.push(Arc::clone(message));
        self.last_queued = Some(self.current);
        drawn(Arc::new(placeholder(message)), draw)
    }

    fn eager(&self, index: usize) -> bool {
        index >= self.eager_from
    }

    /// Agent work Reduced or Quiet: the row holding the call an approval names, which is drawn whole
    /// however far up the list it sits (`chat_look::needs_the_user`).
    fn holds_waiting_call(&self, message: &ChatMessage) -> bool {
        if !self.scope.grouped_work || self.scope.summary {
            return false;
        }
        let Some(id) = self
            .scope
            .approval_wait
            .as_ref()
            .and_then(|wait| wait.tool_use_id.as_deref())
        else {
            return false;
        };
        message.blocks.iter().any(
            |block| matches!(block, ChatBlock::ToolCall { call_id: Some(call), .. } if call == id),
        )
    }
}

pub(crate) fn message_id(item: &TranscriptItem) -> String {
    match item {
        TranscriptItem::Message { message } => message
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        TranscriptItem::Summary { id, .. }
        | TranscriptItem::CompletedWork { id, .. }
        | TranscriptItem::GroupedWork { id, .. } => id.clone(),
        TranscriptItem::Unknown(_) => String::new(),
    }
}

/// The whole transcript list for the state as it stands, against a copy of its cache.
///
/// For the pure readers (`rows`, `document`) on the turns before the first refresh; the refresh
/// itself builds against the state's own cache so what it projects is kept.
pub fn build(state: &ChatState, context: &ChatContext) -> Projection {
    let mut cache = state.transcript_view.projected.clone();
    build_scope(&scope(state, &state.transcript_view), context, &mut cache)
}

/// The whole transcript list for one presentation instance's scope, projecting through (and
/// into) that instance's cache.
pub fn build_scope(
    scope: &ProjectionScope,
    context: &ChatContext,
    cache: &mut ProjectionCache,
) -> Projection {
    let projection: TranscriptProjection = project_chat_transcript(
        scope.messages,
        scope.working,
        &[],
        scope.live_side_question.as_deref(),
        scope.grouped_work && !scope.summary,
    );
    let summary = scope.summary;
    let worked_turn = latest_worked_turn(&projection.items, scope.working);
    let running_thinking =
        crate::transcript::thinking_card::RunningThinking::new(scope.messages, scope.working);
    let length = if summary {
        projection.summary_turns.len()
    } else {
        projection.items.len()
    };
    let mut builder = Builder::new(
        scope,
        context,
        cache,
        length.saturating_sub(EAGER_TAIL_ITEMS),
        None,
        None,
    );
    // CDXC:SessionChat 2026-09-26 DECISION: User: when summary mode is enabled, don't collapse the last agent reply. The newest turn with a reply keeps it open (it stays open while the next prompt is working), and the reader can still fold it.
    let latest_reply = projection
        .summary_turns
        .iter()
        .rposition(|turn| turn.final_message.is_some());
    let mut items = build_items(
        &mut builder,
        &projection,
        &running_thinking,
        0,
        latest_reply,
    );

    drop_hidden_rows(&mut items, &projection);
    draw_scope_tries(&mut items, &projection, scope, context);
    let text_asks = resolve_recipients(
        &mut items,
        scope.agent_fleet,
        scope.session_directory,
        scope.sent_facts(),
    );

    let Builder { backfill, used, .. } = builder;
    crate::transcript::approval_wait::open_waiting_call(
        &mut items,
        cache,
        scope.approval_wait.as_ref(),
    );
    hide_running_work(&mut items, scope, &projection);

    // `itemIndex`: the first row that draws a given id, which is what a dash jumps to.
    let item_index = item_index(&items, 0);
    let turns: Vec<_> = projection
        .summary_turns
        .iter()
        .map(|turn| (&*turn.user, turn.final_message.as_deref()))
        .collect();
    let minimap = crate::extras::minimap::project_minimap_turns(&turns, &item_index);
    prune_cache(cache, scope, &used);
    let page_answers = scope
        .page_answers
        .get_or_init(|| page_answers_in(crate::state::messages_of(scope.messages)))
        .clone();
    let (answered_pages, askers) = scope.page_states(&page_answers);
    let forms = scope
        .question_forms
        .get_or_init(|| question_forms(scope.messages))
        .clone();
    Projection {
        items,
        final_ids: projection.final_ids,
        answered_pages,
        question_forms: forms,
        page_answers,
        askers,
        backfill,
        minimap,
        worked_turn,
        text_asks,
    }
}

/// `reply` without the tool calls (and their results) that `work` already holds, for counting a
/// finished turn's calls.
///
/// CDXC:SessionChat 2026-11-18 WHY: a reply whose words came before its calls takes in the calls
/// after them (they draw folded behind its words), while the turn's work keeps the same rows (see
/// `sent_message::without_turn_sends`), so counting the work and the reply counted those calls
/// twice: a turn of four calls, two of them sends, said "6 tool calls" on its "Worked for" row and
/// "3 tool calls" on its Quiet View line instead of 2. A call is the same call when its id is.
///
/// The same rows drew each edit made after the reply's words twice in the turn's "N files changed"
/// fold, and summed its lines twice on the fold's card; the turn's files skip them the same way.
fn calls_not_in(reply: &ChatMessage, work: &[ChatRow]) -> ChatMessage {
    let held = held_call_ids(work);
    let mut reply = reply.clone();
    if !held.is_empty() {
        reply
            .blocks
            .retain(|block| block_call_id(block).is_none_or(|call| !held.contains(&call)));
    }
    reply
}

/// The id of the call a tool call or result block belongs to.
fn block_call_id(block: &ChatBlock) -> Option<String> {
    match block {
        ChatBlock::ToolCall { call_id, .. } | ChatBlock::ToolResult { call_id, .. } => {
            call_id.clone()
        }
        _ => None,
    }
}

/// The ids of the calls a turn's work holds: their call blocks, not only a result (the reply's own
/// call can have its result in a tool row of the work).
fn held_call_ids(work: &[ChatRow]) -> std::collections::HashSet<String> {
    work.iter()
        .flat_map(|row| {
            row.blocks.iter().filter_map(|block| match block {
                ChatBlock::ToolCall { call_id, .. } => call_id.clone(),
                _ => None,
            })
        })
        .collect()
}

/// `itemIndex` for `items`, which start at row `first` of the list: the first row that draws each
/// id.
pub(crate) fn item_index(items: &[TranscriptItem], first: usize) -> Vec<(String, usize)> {
    let mut item_index: Vec<(String, usize)> = Vec::with_capacity(items.len());
    let mut indexed: std::collections::HashSet<String> =
        std::collections::HashSet::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let id = message_id(item);
        if indexed.insert(id.clone()) {
            item_index.push((id, first + index));
        }
    }
    item_index
}

/// The rows for `projection`'s render items (or its summary turns), the first of which is row
/// `first` of the whole list; `latest_reply` is the whole list's newest summary turn with a reply.
pub(crate) fn build_items(
    builder: &mut Builder<'_, '_>,
    projection: &TranscriptProjection,
    running_thinking: &crate::transcript::thinking_card::RunningThinking,
    first: usize,
    latest_reply: Option<usize>,
) -> Vec<TranscriptItem> {
    let mut items = turn_items(builder, projection, running_thinking, first, latest_reply);
    crate::transcript::read_images::bubble_read_images(&mut items, builder.scope.seen_pictures());
    // Where the work is grouped, a finished turn's messages and answers fold into its row
    // (`folded_cards.rs`); Quiet draws no row and Summary no turn rows, so they keep their cards.
    if (builder.scope.tool_cards || builder.scope.grouped_work)
        && !builder.scope.hidden_work
        && !builder.scope.summary
    {
        items = crate::transcript::folded_cards::fold_cards(items);
    }
    // A settled chunk starts at a prompt the user sent (`settled::opens_turn`), whose row comes
    // before its turn's fold, and a running turn's rows fold nothing, so no run of finished turns
    // spans two chunks: grouping each chunk's rows alone groups the whole list.
    if builder.scope.grouped_work && !builder.scope.summary {
        crate::transcript::grouped_work::calls_as_lines(&mut items);
        let hidden = builder.scope.hidden_work;
        items = crate::transcript::grouped_work::group_work(
            items,
            hidden.then_some(projection.final_ids.as_slice()),
        );
    }
    items
}

/// Agent work Quiet, while the agent works: the running response draws only what needs the user
/// (`grouped_work::hide_work`). Runs once the waiting call is marked, never inside `build_items`
/// (`chat_look::needs_the_user`).
pub(crate) fn hide_running_work(
    items: &mut Vec<TranscriptItem>,
    scope: &ProjectionScope,
    projection: &TranscriptProjection,
) {
    let live = hidden_live(scope, projection);
    if !live.is_empty() {
        if scope.hides_running {
            crate::transcript::grouped_work::hide_work(items, &live, scope.quiet_finished_before);
        } else {
            crate::transcript::grouped_work::hide_live_calls(items, &live);
        }
    }
    if scope.grouped_work && scope.summary {
        crate::transcript::grouped_work::keep_in_view_while_shut(items);
    }
    if scope.summary && !scope.grouped_work {
        for item in items.iter_mut() {
            if let TranscriptItem::Summary {
                active: true,
                final_message: None,
                work,
                work_lines,
                ..
            } = item
            {
                *work_lines = crate::transcript::quiet_view::summary_work_lines(
                    work,
                    scope.working,
                    scope.quiet_expand_last,
                    scope.coordinator,
                );
            }
        }
    }
}

/// The rows [`hide_running_work`] judges: the running response's, while Quiet hides it (all of
/// it, or only its calls when a working signal doubts the agent is mid-response).
fn hidden_live<'p>(
    scope: &ProjectionScope,
    projection: &'p TranscriptProjection,
) -> std::collections::HashSet<&'p str> {
    if scope.hidden_work && scope.working && (scope.hides_running || scope.hides_live_calls) {
        projection.live_ids.iter().map(String::as_str).collect()
    } else {
        Default::default()
    }
}

/// The rows for `projection`: its summary turns in the Summary view, else its render items.
///
/// CDXC:SessionChat 2026-11-09 WHY: the contributor of the chat look (sebastianarena) chose that Agent work Reduced and Quiet win over the Summary view's open running work (the 2026-10-13 decision on `summary_mode_turns`): under Reduced and Quiet the running turn's "Active work" starts shut and its newest row's calls start shut, and under Quiet its rows are hidden while the agent runs, as outside the Summary view (`grouped_work::hide_work`); what needs the user still shows at once (`grouped_work::keep_in_view_while_shut`). Default keeps the 2026-10-13 behaviour.
fn turn_items(
    builder: &mut Builder<'_, '_>,
    projection: &TranscriptProjection,
    running_thinking: &crate::transcript::thinking_card::RunningThinking,
    first: usize,
    latest_reply: Option<usize>,
) -> Vec<TranscriptItem> {
    let scope = builder.scope;
    let live_card = scope
        .tool_cards
        .then(|| crate::transcript::tool_card::live_card_id(scope.messages, scope.working))
        .flatten();
    if scope.summary {
        // Agent work Quiet reads the running turn's rows themselves (`grouped_work::hide_work`).
        let hidden_live = hidden_live(scope, projection);
        projection
            .summary_turns
            .iter()
            .enumerate()
            .map(|(index, turn)| {
                let index = first + index;
                builder.current = index;
                let eager = builder.eager(index);
                // Agent work Reduced and Quiet: the running turn's work starts shut, as their
                // lines do (`grouped_work::hide_work`). Default draws it as Quiet View would
                // (`quiet_view::summary_work_lines`): each row as the full view draws it.
                let opens_running = !scope.grouped_work;
                let quiet_rows = opens_running && turn.active;
                // A running turn's work starts past a reply it already gave
                // (`summary_mode_turns`); the reports after that reply sit with it.
                let earlier_ids: Vec<&str> = turn
                    .earlier_replies
                    .iter()
                    .map(|row| row.id.as_str())
                    .collect();
                let running_work = turn.active_work
                    [turn.running_from.min(turn.active_work.len())..]
                    .iter()
                    .filter(|row| !earlier_ids.contains(&row.id.as_str()));
                // Pages and charts, and questions still waiting on the reader (`summary_cards`).
                let cards =
                    crate::transcript::turns::summary_cards(&turn.active_work, &turn.cards, |id| {
                        scope.askers.iter().any(|asker| {
                            asker.message_id == id
                                && !asker.answered
                                && !asker.obsolete
                                && !asker.inherited
                                && !asker.answered_in_words()
                                && !asker.waiting_tags().is_empty()
                        })
                    });
                let carded = |row: &ChatRow| cards.iter().any(|card| card.id == row.id);
                let shown_earlier: Vec<&ChatMessage> = turn
                    .earlier_replies
                    .iter()
                    .filter(|row| !carded(row))
                    .map(|row| &**row)
                    .collect();
                let has_reply = turn.final_message.is_some();
                let earlier_label =
                    if (has_reply && latest_reply == Some(index)) || (turn.active && !has_reply) {
                        crate::transcript::turns::earlier_label(&shown_earlier)
                    } else {
                        String::new()
                    };
                TranscriptItem::Summary {
                    id: turn.user.id.clone(),
                    user: builder.message_or_placeholder(&turn.user, eager, Draw::Row),
                    final_message: turn
                        .final_message
                        .as_ref()
                        .map(|message| builder.message_or_placeholder(message, eager, Draw::Row)),
                    earlier_replies: turn
                        .earlier_replies
                        .iter()
                        .map(|message| builder.message_or_placeholder(message, eager, Draw::Row))
                        .collect(),
                    active: turn.active,
                    work_open: opens_running && turn.active && turn.final_message.is_none(),
                    work: running_work
                        .map(|message| {
                            let eager = eager || hidden_live.contains(message.id.as_str());
                            let draw = if quiet_rows {
                                Draw::Row
                            } else {
                                Draw::InWorkFold
                            };
                            let mut row = builder.message_or_placeholder(message, eager, draw);
                            running_thinking.mark(message, &mut row);
                            row
                        })
                        .collect(),
                    outcome: turn
                        .outcome
                        .iter()
                        .map(|message| builder.message_or_placeholder(message, eager, Draw::Row))
                        .collect(),
                    latest_reply: latest_reply == Some(index),
                    cards: cards
                        .iter()
                        .map(|message| builder.message_or_placeholder(message, eager, Draw::Row))
                        .collect(),
                    earlier_label,
                    work_lines: Vec::new(),
                    read_images: Vec::new(),
                }
            })
            .collect()
    } else {
        // Agent work Quiet hides the running response's rows by what they hold, so it reads the
        // rows themselves: a stand-in would show their words and could hold a form.
        let hidden_live = hidden_live(scope, projection);
        projection
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                builder.current = first + index;
                let eager = builder.eager(first + index);
                let turn = match item {
                    RenderItem::Message(message) => {
                        let eager = eager || hidden_live.contains(message.id.as_str());
                        let mut row = builder.message_or_placeholder(message, eager, Draw::Row);
                        running_thinking.mark(message, &mut row);
                        crate::transcript::tool_card::mark_live_card(
                            live_card.as_deref(),
                            message,
                            &mut row,
                        );
                        return TranscriptItem::Message { message: row };
                    }
                    RenderItem::CompletedWork(turn) => turn,
                };
                // The section, read through this fold or the prompt's that owns it.
                let section = scope.deferred.get(&turn.user.id).or_else(|| {
                    turn.section
                        .as_ref()
                        .and_then(|section| scope.deferred.get(&section.start_id))
                });
                let work = completed_chat_work(turn, section.map(Vec::as_slice));
                let (visible_artifacts, collapsed_work) =
                    partition_completed_work(&work, scope.grouped_work);
                /*
                A finished turn's writes leave their rows and collect under one "N files changed"
                fold. The rows come back through the per-message projection so an unchanged turn
                keeps the same cards and ships nothing.
                */
                let mut files: Vec<Value> = Vec::new();
                let held = held_call_ids(&work);
                let sources: Vec<&ChatRow> = work.iter().chain(turn.final_message.iter()).collect();
                for message in sources {
                    if let Value::Array(mut rows) = builder
                        .message_or_placeholder(message, eager, Draw::Read)
                        .get("files")
                        .cloned()
                        .unwrap_or(Value::Null)
                    {
                        // The reply's edits the work already holds are listed once, from the work
                        // (`calls_not_in`).
                        if Some(&message.id) == turn.final_message.as_ref().map(|reply| &reply.id)
                            && !held.is_empty()
                        {
                            let calls =
                                crate::transcript::file_changes::file_change_call_ids(message);
                            rows.retain(|row| {
                                let call = row["index"]
                                    .as_u64()
                                    .and_then(|at| calls.get(at as usize))
                                    .and_then(Option::as_ref);
                                call.is_none_or(|call| !held.contains(call))
                            });
                        }
                        files.extend(rows);
                    }
                }
                let (edited, failed, pending, any_file_running) =
                    file_edit_paths(files.iter().filter_map(|file| {
                        let path = file.get("path").and_then(Value::as_str)?;
                        Some((path, file_call_status_of(file)))
                    }));
                let mut changed: Vec<String> = edited.iter().map(|path| path.to_string()).collect();
                let failed_files = failed.len();
                let pending_files = pending.len();
                // The range's file paths stand in for rows still on the server. A range the
                // wake-ups after the prompt share holds their files too, so the prompt counts only
                // the files of its own rows.
                if let Some(deferred) = turn
                    .user
                    .deferred_work
                    .as_ref()
                    .filter(|_| turn.next_opener.is_none())
                {
                    for path in &deferred.file_paths {
                        if !changed.iter().any(|seen| seen == path) {
                            changed.push(path.clone());
                        }
                    }
                }
                let changed_files = changed.len();
                let (tool_calls, sent_calls) =
                    if turn.user.deferred_work.is_some() && work.is_empty() {
                        // The rows are still on the server: only the files are known until it opens.
                        (0, 0)
                    } else {
                        // The reply's calls the work already holds count once (`calls_not_in`).
                        let reply = turn
                            .final_message
                            .as_ref()
                            .map(|reply| calls_not_in(reply, &work));
                        let rows: Vec<&ChatMessage> =
                            work.iter().map(|row| &**row).chain(reply.iter()).collect();
                        (
                            tool_call_count(&rows),
                            crate::transcript::work_summary::sent_call_count(&rows),
                        )
                    };
                let stats = counted_work_stats(tool_calls, changed_files);
                let loaded =
                    section.map(|rows| crate::transcript::transcript::section_part(turn, rows));
                let (started_ms, ended_ms, extends_to_ms) = turn_times(turn, loaded);
                let deferred_value = turn
                    .section
                    .as_ref()
                    .and_then(|deferred| serde_json::to_value(deferred).ok());
                /* Only the folded rows' cards: an artifact row draws its own. */
                let sent_messages: Vec<Value> = collapsed_work
                    .iter()
                    .flat_map(|row| {
                        match builder
                            .message_or_placeholder(row, eager, Draw::Read)
                            .get("sentMessages")
                            .cloned()
                        {
                            Some(Value::Array(cards)) => cards,
                            _ => Vec::new(),
                        }
                    })
                    .collect();
                // The reply draws no send the turn already carries (`without_turn_sends`).
                let final_message = turn.final_message.as_ref().map(|message| {
                    crate::transcript::sent_message::without_turn_sends(
                        builder.message_or_placeholder(message, eager, Draw::Row),
                        &sent_messages,
                    )
                });
                TranscriptItem::CompletedWork {
                    id: turn.user.id.clone(),
                    label: turn_worked_label(turn, loaded, &projection.items[index + 1..]),
                    stats,
                    files_card: crate::transcript::file_change_rows::file_change_card(&files),
                    files,
                    files_label: if changed_files == 0 && (failed_files > 0 || any_file_running) {
                        file_edit_label(
                            changed_files,
                            failed_files,
                            pending_files,
                            any_file_running,
                        )
                    } else {
                        format!(
                            "{changed_files} {} changed",
                            if changed_files == 1 { "file" } else { "files" }
                        )
                    },
                    simple_files_label: file_edit_label(
                        changed_files,
                        failed_files,
                        pending_files,
                        any_file_running,
                    ),
                    // A section read back with nothing of this turn's in it opens onto nothing.
                    expandable: !collapsed_work.is_empty()
                        || (turn.section.is_some() && section.is_none()),
                    deferred: deferred_value,
                    work: collapsed_work
                        .iter()
                        .map(|message| {
                            builder.message_or_placeholder(message, eager, Draw::InWorkFold)
                        })
                        .collect(),
                    /* The turn's answered question cards, hoisted out of the fold. Only the
                    folded rows' cards: a row kept in view (a picture's) draws its own, and hoisting
                    it too drew the card twice. */
                    questions: collapsed_work
                        .iter()
                        .flat_map(|row| {
                            match builder
                                .message_or_placeholder(row, eager, Draw::Read)
                                .get("questions")
                                .cloned()
                            {
                                Some(Value::Array(rows)) => rows,
                                _ => Vec::new(),
                            }
                        })
                        .collect(),
                    sent_messages,
                    /* The folded rows' "GBot added" cards, hoisted like the sent messages. */
                    gbot_cards: collapsed_work
                        .iter()
                        .flat_map(|row| {
                            match builder
                                .message_or_placeholder(row, eager, Draw::Read)
                                .get("gbotCards")
                                .cloned()
                            {
                                Some(Value::Array(cards)) => cards,
                                _ => Vec::new(),
                            }
                        })
                        .collect(),
                    /* The folded rows' workflow cards, hoisted like the sent messages. */
                    workflows: collapsed_work
                        .iter()
                        .flat_map(|row| {
                            match builder
                                .message_or_placeholder(row, eager, Draw::Read)
                                .get("workflows")
                                .cloned()
                            {
                                Some(Value::Array(ids)) => ids,
                                _ => Vec::new(),
                            }
                        })
                        .collect(),
                    plans: collapsed_work
                        .iter()
                        .flat_map(|row| {
                            match builder
                                .message_or_placeholder(row, eager, Draw::Read)
                                .get("plans")
                                .cloned()
                            {
                                Some(Value::Array(cards)) => cards,
                                _ => Vec::new(),
                            }
                        })
                        .collect(),
                    artifacts: visible_artifacts
                        .iter()
                        .map(|message| builder.message_or_placeholder(message, eager, Draw::Row))
                        .collect(),
                    final_message,
                    read_images: Vec::new(),
                    cards_in_fold: false,
                    tally: Box::new(WorkTally {
                        started_ms,
                        ended_ms,
                        extends_to_ms,
                        unread: turn.section.is_some() && section.is_none(),
                        tool_calls,
                        sent_calls,
                        changed,
                        // A section still on the server, with gxserver's count of its calls.
                        held: turn
                            .section
                            .as_ref()
                            .filter(|_| section.is_none())
                            .and_then(|held| {
                                Some((held.start_id.clone(), held.tool_call_count? as usize))
                            })
                            .into_iter()
                            .collect(),
                        ..WorkTally::default()
                    }),
                }
            })
            .collect()
    }
}

/// [`crate::transcript::api_error_tries::draw_tries`] for a stretch of `scope`'s list.
pub(crate) fn draw_scope_tries(
    items: &mut [TranscriptItem],
    projection: &TranscriptProjection,
    scope: &ProjectionScope<'_>,
    context: &ChatContext,
) {
    crate::transcript::api_error_tries::draw_tries(
        items,
        &projection.tries,
        &scope.agent_name,
        scope.screen_mask.is_some(),
        context,
    );
}

/// Takes the rows that keep their place in the turns but draw nothing out of the list: redone
/// forms and the prompts Ghostex typed for the agent (`internal_wake.rs`). Such a prompt still
/// opens its turn, so the reply before it stays a reply of its own and the work gxserver holds
/// under it still loads.
pub(crate) fn drop_hidden_rows(items: &mut Vec<TranscriptItem>, projection: &TranscriptProjection) {
    use crate::transcript::internal_wake::{is_opening_prompt, is_system_prompt};
    let mut openings: std::collections::HashSet<&str> = Default::default();
    let mut prompts: std::collections::HashSet<&str> = Default::default();
    for row in &projection.normalized {
        if is_system_prompt(row) {
            prompts.insert(row.id.as_str());
            if is_opening_prompt(row) {
                openings.insert(row.id.as_str());
            }
        }
    }
    if !openings.is_empty() {
        unfold_opening_turns(items, &openings);
    }
    let mut hidden = prompts.clone();
    hidden.extend(projection.hidden_rows.iter().map(String::as_str));
    if hidden.is_empty() {
        return;
    }
    let shown = |row: &Arc<Value>| {
        !row.get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| hidden.contains(id))
    };
    items.retain(|item| match item {
        TranscriptItem::Message { message } => shown(message),
        _ => true,
    });
    for item in items.iter_mut() {
        match item {
            TranscriptItem::Summary {
                user,
                work,
                outcome,
                earlier_replies,
                cards,
                ..
            } => {
                // Only the list's first turn can open with one (`turns::summary_mode_turns`), and
                // its folds hang under the prompt: a quiet line stands in for the words.
                if user["id"].as_str().is_some_and(|id| prompts.contains(id)) {
                    *user = Arc::new(json!({
                        "id": user["id"],
                        "role": "user",
                        "timestamp": user["timestamp"],
                        "text": "",
                        "copyText": "",
                        "suppressed": {
                            "kind": "inline",
                            "label": if openings.contains(user["id"].as_str().unwrap_or_default()) {
                                "Ghostex started this chat"
                            } else {
                                "Ghostex checked in"
                            },
                            "text": "",
                        },
                    }));
                }
                work.retain(shown);
                outcome.retain(shown);
                earlier_replies.retain(shown);
                cards.retain(shown);
            }
            TranscriptItem::CompletedWork {
                work, artifacts, ..
            } => {
                work.retain(shown);
                artifacts.retain(shown);
            }
            TranscriptItem::GroupedWork { work, turns, .. } => {
                work.retain(shown);
                for turn in turns {
                    turn.artifacts.retain(shown);
                }
            }
            _ => {}
        }
    }
}

/// A role's first instructions ask the agent to read its playbook. With nothing above it, a
/// "Worked for 1m 30s" line for that reading would answer a message nobody sees, so the turn
/// shows only what it leaves in view: its reply and cards. A turn that did more than read (it
/// changed files, asked, or sent messages) keeps its line.
fn unfold_opening_turns(
    items: &mut Vec<TranscriptItem>,
    openings: &std::collections::HashSet<&str>,
) {
    if !items.iter().any(|item| {
        matches!(item, TranscriptItem::CompletedWork { id, .. } if openings.contains(id.as_str()))
    }) {
        return;
    }
    *items = std::mem::take(items)
        .into_iter()
        .flat_map(|item| match item {
            TranscriptItem::CompletedWork {
                id,
                files,
                questions,
                sent_messages,
                gbot_cards,
                workflows,
                plans,
                artifacts,
                final_message,
                ..
            } if openings.contains(id.as_str())
                && files.is_empty()
                && questions.is_empty()
                && sent_messages.is_empty()
                && gbot_cards.is_empty()
                && workflows.is_empty()
                && plans.is_empty() =>
            {
                artifacts
                    .into_iter()
                    .chain(final_message)
                    .map(|message| TranscriptItem::Message { message })
                    .collect()
            }
            other => vec![other],
        })
        .collect();
}

/// What an open row shows, read from the message the row was projected from: a tool's arguments and
/// result, or a file card's diff.
pub fn row_detail(
    state: &ChatState,
    context: &ChatContext,
    kind: &str,
    message_id: &str,
    index: usize,
) -> Option<Value> {
    let _ = context;
    let working_directory = state.transcript_view.working_directory.as_deref();
    let detail = row_detail_scope(
        &state.transcript_view.projected,
        kind,
        message_id,
        index,
        working_directory,
    )?;
    if kind != "tool" {
        return Some(detail);
    }
    // A cut output's open row: the full text once it has been read (output_cut.rs), else today's
    // clipped text, which the cut keeps exactly, and no copy text until the full text is here.
    let source = &state.transcript_view.projected.get(message_id)?.source;
    let (_, tools) = message_tool_rows(source);
    let pair = tools.get(index)?;
    let Some(ChatBlock::ToolResult {
        output,
        is_error,
        call_id,
        patch,
    }) = pair.result
    else {
        return Some(detail);
    };
    if !crate::transcript::output_cut::is_cut(output) {
        return Some(detail);
    }
    match crate::transcript::output_cut::full_output(
        &state.transcript_view.full_tool_outputs,
        call_id.as_deref(),
    ) {
        Some(full) => {
            let whole = ChatBlock::ToolResult {
                output: crate::transcript::output_cut::as_held(output, full),
                is_error: *is_error,
                call_id: call_id.clone(),
                patch: patch.clone(),
            };
            Some(open_tool_detail(
                &ToolPair {
                    call: pair.call,
                    result: Some(&whole),
                },
                working_directory,
            ))
        }
        None => {
            let mut detail = detail;
            detail["copyText"] = "".into();
            detail["loadingFullOutput"] = true.into();
            Some(detail)
        }
    }
}

/// The call id of an open tool row whose output was cut and is not read back yet.
pub fn open_tool_call_id(state: &ChatState, message_id: &str, index: usize) -> Option<String> {
    let source = &state.transcript_view.projected.get(message_id)?.source;
    let (_, tools) = message_tool_rows(source);
    match tools.get(index)?.result {
        Some(ChatBlock::ToolResult {
            output,
            call_id: Some(call_id),
            ..
        }) if crate::transcript::output_cut::is_cut(output) => Some(call_id.clone()),
        _ => None,
    }
}

/// The same detail, read against one presentation instance's own cache.
///
/// `rowDetail` reads `this.modelsById.get(messageId)?.source`: the message as it was PROJECTED,
/// which for a folded tool-only message is the anchor's merged blocks, and nothing at all for a row
/// still drawn as a placeholder. `native-host.ts:424` is `presentation.rowDetail(...) ??
/// subagentViewer.rowDetail(...)`: the open row belongs to whichever of the two transcripts
/// projected a message with that id, and only the viewer's own cache can answer for a child's row.
pub fn row_detail_scope(
    cache: &ProjectionCache,
    kind: &str,
    message_id: &str,
    index: usize,
    working_directory: Option<&str>,
) -> Option<Value> {
    let source = &cache.get(message_id)?.source;
    let (files, tools) = message_tool_rows(source);
    if kind == "file" {
        let change = files.get(index)?;
        return Some(serde_json::json!({
            "lines": change.lines,
            // How many of `lines` a row shows until "Show all" is pressed.
            "preview": crate::transcript::file_change_rows::file_change_preview_end(&change.lines),
        }));
    }
    tools
        .get(index)
        .map(|pair| open_tool_detail(pair, working_directory))
}

/// "2 held notes went in with this message" under a user's message, with each note (who sent it
/// and its words) for the line to open onto; `null` on a row that carried none
/// (`session::appended_notes::held_notes`, CDXC:SessionChat 2026-11-20 there).
fn held_notes_line(message: &ChatMessage) -> Value {
    let Some(notes) = message
        .held_notes
        .as_ref()
        .filter(|notes| !notes.is_empty())
    else {
        return Value::Null;
    };
    let notes: Vec<Value> = notes
        .iter()
        .map(
            |note| match crate::transcript::agent_message::parse_inter_agent_message(note) {
                Some(inter) => {
                    let from = [inter.session_title.as_str(), inter.agent_name.as_str()]
                        .into_iter()
                        .find(|name| !name.trim().is_empty());
                    serde_json::json!({ "from": from, "body": inter.body })
                }
                None => serde_json::json!({ "from": Value::Null, "body": note }),
            },
        )
        .collect();
    serde_json::json!({
        "label": format!(
            "{} held {} went in with this message",
            notes.len(),
            if notes.len() == 1 { "note" } else { "notes" }
        ),
        "notes": notes,
    })
}
