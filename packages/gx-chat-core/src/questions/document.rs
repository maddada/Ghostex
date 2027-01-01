//! Family c's part of the document: `prompt`, `terminalNotice`, `questionCard`, `asyncQuestions`
//! and the two notice flags.
//!
//! Port of the question, notice and async-strip slice of `publish` in
//! `packages/shared/session-chat-controller/native-host.ts`.

use ghostex_gx_protocol::Tri;
use serde_json::{json, Value};

use crate::document::{Document, QuestionCard, QuestionDraft};
use crate::questions::async_controller;
use crate::questions::gates;
use crate::questions::interactive::question_answer_controls;
use crate::questions::model::{InteractivePrompt, TerminalNotice};
use crate::questions::notice_choices::{
    collapsed_choice_label, collapsed_choice_positions, COLLAPSED_CHOICE_COUNT,
};
use crate::questions::notice_tone;
use crate::questions::terminal_prompts::{
    terminal_dialog_presentation, terminal_notice_action_answer, terminal_notice_choice_answer,
};
use crate::state::{ChatContext, ChatState};

/// Writes family c's keys into `into`.
///
/// `prompt` and `terminalNotice` are folded by family a with CLEARED-on-omission semantics; this
/// is where they are projected for drawing. `prompt` goes out exactly as it was folded, and
/// `terminalNotice` is the folded value plus the decorations the card draws, added onto the
/// original object so a field this build does not model still reaches the renderer.
pub fn document(state: &ChatState, context: &ChatContext, into: &mut Document) {
    document_with(state, context, into, &mut None);
}

/// [`document`], reusing `kept_async` for `asyncQuestions` while its inputs hold.
pub fn document_with(
    state: &ChatState,
    context: &ChatContext,
    into: &mut Document,
    kept_async: &mut Option<async_controller::KeptAsyncQuestions>,
) {
    let questions = &state.questions;
    let prompt = InteractivePrompt::parse(state.session.prompt.as_ref());
    let notice = TerminalNotice::parse(state.session.terminal_notice.as_ref());

    into.prompt = match state.session.prompt.as_ref() {
        Some(value) => Tri::Value(decorate_prompt(value, prompt.as_ref())),
        None => Tri::Null,
    };
    into.terminal_notice = match (state.session.terminal_notice.as_ref(), notice.as_ref()) {
        (Some(raw), Some(notice)) => {
            let mut decorated = decorate_notice(raw, notice, state.session.agent.as_deref());
            if let Some(object) = decorated.as_object_mut() {
                crate::questions::trust_card::decorate(object);
                if state.core.screenshot_mode {
                    crate::questions::removed_account::unname(object);
                }
                crate::questions::account_wait::decorate(
                    object,
                    state.core.hide_account_emails,
                    context.now_ms,
                    context.utc_offset_minutes,
                    context.clock_format,
                );
                crate::questions::notice_checkboxes::decorate(object);
                crate::questions::other_agent::decorate(object, state);
                crate::questions::sign_in::decorate(
                    object,
                    state
                        .session
                        .boot_config
                        .as_ref()
                        .is_some_and(|config| config.touch_composer),
                    state
                        .session
                        .computer
                        .computer
                        .as_ref()
                        .is_some_and(|computer| computer.remote),
                    crate::questions::sign_in::CodeBox {
                        sending: questions.sign_in_code_request.is_some(),
                        error: questions.sign_in_code_error.as_ref(),
                    },
                );
                // The plan "Ready to code?" asks about is already its card in the conversation,
                // so the approval card keeps only the question and its choices (Q5376 in
                // transcript/plan_card.rs).
                if object.contains_key("plan")
                    && crate::transcript::plan_card::plan_card_waits(&state.messages.list)
                {
                    object.remove("plan");
                }
            }
            // A Native chat's cards offer no way to Terminal-based (native_switch.rs).
            crate::extras::native_switch::strip_switch_to_terminal(state, &mut decorated);
            Tri::Value(decorated)
        }
        _ => Tri::Null,
    };
    into.notice_visible = gates::notice_visible(state);
    into.approval_pending = crate::questions::pending_approval::project(state);
    // CDXC:SessionChat 2026-10-31 WHY: a failed row's own line carries Retry too, so while the card that stands for it is on screen the row says only that it was not sent. Two buttons that do the same thing would be one too many (GitHub #374).
    into.send_failure_card_prompt_id = notice
        .as_ref()
        .filter(|_| into.notice_visible)
        .and_then(|notice| notice.send_failure.as_ref())
        .and_then(|failure| failure.get("promptId"))
        .and_then(Value::as_str)
        .map(str::to_string);
    into.notice_error = match questions.notice_error.as_ref() {
        Some(error) => Tri::Value(error.clone()),
        None => Tri::Absent,
    };

    let card = gates::card_projection(state, prompt.as_ref());
    // gxserver's plain words for an approval.
    let plain = (state.session.prompt.as_ref())
        .filter(|prompt| prompt["kind"] == "approval")
        .and_then(|prompt| crate::questions::plain_step::read(&prompt["plain"]));
    let plain_title = plain.as_ref().and_then(crate::questions::plain_step::title);
    into.safety_stop = crate::questions::model_switch::project(state);
    into.question_card = QuestionCard {
        visible: into.safety_stop.is_none()
            && gates::question_card_visible(state, prompt.as_ref(), notice.as_ref()),
        question_index: card.index as u32,
        controls: question_answer_controls(
            &card.drafts,
            card.index,
            prompt
                .as_ref()
                .filter(|prompt| prompt.is_question())
                .map(|prompt| prompt.questions().len())
                .unwrap_or(0),
            card.answering,
        ),
        drafts: card.drafts,
        answering: card.answering,
        busy: card.answering || card.transition,
        reconnecting: questions
            .answer_request
            .as_ref()
            .is_some_and(|request| request.retry.reconnecting),
        autopilot: crate::extras::autopilot_card::line(state, context),
        real: Default::default(),
        loading: card.loading,
        permission: prompt
            .as_ref()
            .is_some_and(InteractivePrompt::is_permission_card),
        approval_ask: match prompt.as_ref() {
            Some(InteractivePrompt::Approval { tool, .. }) => approval_ask(tool).to_string(),
            _ => String::new(),
        },
        approval_title: match prompt.as_ref() {
            // A tool's name comes from the agent, so its hidden characters are written out.
            Some(InteractivePrompt::Approval { .. }) if plain_title.is_some() => {
                plain_title.unwrap_or_default()
            }
            Some(InteractivePrompt::Approval { tool, .. }) => {
                crate::questions::approval_text::plain_visible(&notice_tone::approval_title(
                    crate::extras::welcome::chat_agent_name(state, state.session.agent.as_deref())
                        .as_deref(),
                    tool,
                ))
            }
            _ => String::new(),
        },
        approval_detail: match prompt.as_ref() {
            Some(InteractivePrompt::Approval { tool, .. }) => notice_tone::approval_detail(
                tool,
                state.transcript_view.working_directory.as_deref(),
            ),
            _ => String::new(),
        },
        approval_why: crate::questions::approval_why::project(state),
        approval_step: plain
            .as_ref()
            .zip(state.session.prompt.as_ref())
            .map(|(plain, prompt)| {
                let cuts: Vec<_> = crate::questions::approval_text::ServerCut::of_summary(prompt)
                    .into_iter()
                    .collect();
                let cut =
                    crate::questions::approval_text::server_cut_note(&cuts).unwrap_or_default();
                let command = prompt["summary"].as_str().unwrap_or_default();
                crate::questions::plain_step::block(plain, command, &cuts, &cut)
            }),
        approval_reason: match prompt.as_ref() {
            Some(InteractivePrompt::Approval { reason, .. }) => reason
                .as_deref()
                .map(str::trim)
                .unwrap_or_default()
                .to_string(),
            _ => String::new(),
        },
        approval_display: match prompt.as_ref() {
            Some(InteractivePrompt::Approval {
                tool,
                summary,
                reason,
                ..
            }) => {
                let detail = notice_tone::approval_detail(
                    tool,
                    state.transcript_view.working_directory.as_deref(),
                );
                let reason = reason.as_deref().map(str::trim).unwrap_or_default();
                // gxserver's cut of a long summary (server/src/session_chat_interactive.rs).
                let cut: Vec<_> = state
                    .session
                    .prompt
                    .as_ref()
                    .and_then(crate::questions::approval_text::ServerCut::of_summary)
                    .into_iter()
                    .collect();
                Some(crate::questions::approval_text::ApprovalCardDisplay {
                    command: summary
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .map(|s| crate::questions::approval_text::inspect_cut(s, true, &cut)),
                    command_cut: crate::questions::approval_text::server_cut_note(&cut),
                    detail: (!detail.is_empty())
                        .then(|| crate::questions::approval_text::inspect(&detail, false)),
                    reason: (!reason.is_empty())
                        .then(|| crate::questions::approval_text::inspect_prose(reason)),
                })
            }
            _ => None,
        },
    };

    // `questionForms` is assembled beside this family (`document::assemble`), from a kept copy
    // while its inputs hold (`forms::project_kept`).
    // `openQuestions` is assembled beside this family too (`open_questions::project_with`).
    into.resource_modal = crate::questions::resource_modal::project(state, context);
    into.later_questions =
        crate::questions::open_questions::later_waiting_at(state, context.now_millis());
    into.page_open_questions = crate::questions::open_questions::page_open_question_counts(state);
    into.starred_pages = crate::questions::later::starred_page_ids(state)
        .into_iter()
        .collect();

    into.async_questions = async_controller::project_kept(
        &questions.async_questions,
        &state.messages.composed,
        state.messages.compose_generation,
        gates::async_questions_can_send(state, prompt.as_ref(), notice.as_ref()),
        gates::working(state),
        &state.session.retired_async_question_ids,
        kept_async,
    );
}

/// Decorates `prompt` for display without altering its original fields (so `Copy` and
/// approve/deny RPCs keep the exact original text). Connector approval prompts (`connectorcard:*`)
/// carry tool arguments in `questions[].question`, so each question gets a `questionDisplay`
/// projection with hidden/control/escape markers. It is never shortened: each argument is part
/// of what is asked, and gxserver already shortens long values field by field
/// (server/src/connectors/agent/calls.rs `card_input`).
fn decorate_prompt(raw: &Value, parsed: Option<&InteractivePrompt>) -> Value {
    let is_connector_approval = parsed.is_some_and(InteractivePrompt::is_permission_card);
    if !is_connector_approval {
        return raw.clone();
    }
    let mut decorated = raw.clone();
    if let Some(questions) = decorated.get_mut("questions").and_then(Value::as_array_mut) {
        for question in questions {
            let text = question
                .get("question")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !text.is_empty() {
                question["questionDisplay"] =
                    crate::questions::approval_text::inspect_value(text, false);
            }
        }
    }
    decorated
}

/// What an approval card asks, by the kind of tool waiting: a file write is an edit, not a command.
fn approval_ask(tool: &str) -> &'static str {
    match crate::transcript::tool_rows::tool_glyph(tool) {
        "edit" => "Allow this edit?",
        "terminal" => "Allow this command?",
        "web" => "Allow this request?",
        "file" => "Allow reading this?",
        _ => "Allow this tool?",
    }
}

/// The folded notice plus what the card needs: the collapsed row count, the dialog's own
/// presentation, and the answer each row and each action sends.
fn decorate_notice(raw: &Value, notice: &TerminalNotice, agent: Option<&str>) -> Value {
    let mut object = raw.as_object().cloned().unwrap_or_default();
    object.insert("tone".to_string(), json!(notice_tone::notice_tone(notice)));
    // One wording for a message that did not go out, on every card (composer/delivery_card.rs).
    if notice.send_failure.is_some() {
        object.insert("title".to_string(), json!("Not sent"));
        if let Some(reason) = raw.get("detail").and_then(Value::as_str) {
            object.insert(
                "detail".to_string(),
                json!(crate::composer::delivery_words::note_words(reason)),
            );
        }
    }
    object.insert(
        "collapsedChoiceCount".to_string(),
        json!(COLLAPSED_CHOICE_COUNT),
    );
    // The exact rows a folded card shows (positions into `choices`), so every renderer folds the same way.
    object.insert(
        "collapsedChoices".to_string(),
        json!(collapsed_choice_positions(notice, agent)),
    );
    // The visible rows Cmd+Enter and Escape answer, so the card puts each hint on its row.
    object.insert(
        "primaryChoice".to_string(),
        json!(notice.primary_choice_position()),
    );
    object.insert(
        "secondaryChoice".to_string(),
        json!(notice.secondary_choice_position(agent)),
    );
    // CDXC:SessionChat 2026-09-29 WHY:
    // A collapsed command approval showed only "Would you like to run the following command?" and its buttons, so "Yes, proceed" was one click away from a command the card never named. The `$ ` lines of the dialog body are what is being approved; the renderers draw them under the title while the card is collapsed.
    // A picker card with no dialog (Grok Build's and OMP's) names its command in `approvalCommand` instead.
    // SEE-ALSO: apps/desktop/src/app/native_chat/notice.rs, apps/mobile/app/src/chat/native/cards/NoticeCard.tsx, server/src/session_chat_grok_permission.rs, server/src/session_chat_omp_blocking.rs.
    let mut commands: Vec<String> = raw
        .get("dialog")
        .and_then(|dialog| dialog.get("body"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("$ "))
        .map(str::to_string)
        .collect();
    // Where gxserver wrote lines of its own into `approvalCommand` (a count of what it left out, a
    // note that the start is not on the screen), at their places in the `$ ` lines drawn: they
    // keep no `$ `, and the pass draws them as gxserver's gaps, never as typed command lines.
    let mut command_cuts = Vec::new();
    if commands.is_empty() {
        let raw_command = raw
            .get("approvalCommand")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let sent_cuts = crate::questions::approval_text::ServerCut::of_approval_command(raw);
        let mut line_start = 0usize;
        let mut drawn = 0usize;
        for line in raw_command.split('\n') {
            let at = line_start;
            line_start += line.chars().count() + 1;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let cut = sent_cuts.iter().find(|cut| cut.at == at && line == trimmed);
            let shown = match cut {
                Some(cut) => {
                    command_cuts
                        .push(crate::questions::approval_text::ServerCut { at: drawn, ..*cut });
                    trimmed.to_string()
                }
                None => format!("$ {trimmed}"),
            };
            drawn += shown.chars().count() + 1;
            commands.push(shown);
        }
    }
    object.remove("approvalCommand");
    // The open terminal output shows only what is above the prompt the card draws (notice_tail.rs);
    // a permission prompt opens with its tool's header ("Bash command").
    let header = raw
        .get("permissionRequest")
        .and_then(|request| request.get("source"))
        .and_then(Value::as_str);
    match notice
        .screen_tail
        .as_deref()
        .and_then(|tail| crate::questions::notice_tail::above_the_prompt(tail, notice, header))
    {
        Some(tail) => {
            object.insert("screenTail".to_string(), json!(tail));
        }
        None => {
            object.remove("screenTail");
        }
    }
    // A Claude Code permission prompt read whole is drawn as the card's `approval` details, which
    // show its command already.
    let approval = raw.get("permissionRequest").and_then(|request| {
        crate::questions::permission_card::presentation(request, &notice.title)
    });
    object.remove("permissionRequest");
    match approval {
        Some(approval) => {
            object.insert("approval".to_string(), approval);
            commands.clear();
        }
        None => {
            object.remove("approval");
        }
    }
    object.remove("collapsedDetailAlways");
    if commands.is_empty() {
        object.remove("collapsedDetail");
        object.remove("collapsedDetailDisplay");
    } else {
        let joined = commands.join("\n");
        let display = crate::questions::approval_text::inspect_cut(&joined, true, &command_cuts);
        object.insert("collapsedDetail".to_string(), json!(display.preview_text));
        object.insert("collapsedDetailDisplay".to_string(), json!(display));
        // CDXC:SessionChat 2026-11-29 WHY: A card without choices never folds, so the command drawn only on a folded card never showed: a Hermes approval answers with buttons and named no command on the desktop, the web or the phone. Such a card draws the command block open, and gxserver also puts the command in the detail for phones whose chat core predates this, so the detail that repeats the command is dropped here (the command shows once).
        // SEE-ALSO: server/src/hermes_gateway.rs (enrich_notice), apps/desktop/src/app/native_chat/notice.rs, apps/mobile/app/src/chat/native/cards/NoticeCard.tsx.
        let has_choices = notice
            .choices
            .as_ref()
            .is_some_and(|choices| choices.iter().any(|choice| !choice.label.trim().is_empty()));
        if !has_choices && notice.dialog.is_none() {
            object.insert("collapsedDetailAlways".to_string(), json!(true));
            let command = raw
                .get("approvalCommand")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            if !command.is_empty() && notice.detail.as_deref().map(str::trim) == Some(command) {
                object.remove("detail");
            }
        }
    }
    // A card that asks before an agent goes on. Cursor's "Run this command?", Hermes' and OMP's
    // approvals and a Codex dialog are `…InputBlocked` cards with a warning's look, and their
    // detail holds the command, so they count too.
    let is_approval_notice = crate::extras::dock_approvals::approval_kind(notice).is_some()
        || notice_tone::notice_tone(notice) == "approval"
        || notice.kind.ends_with("InputBlocked");
    if is_approval_notice {
        if !notice.title.is_empty() {
            let title_display = crate::questions::approval_text::inspect_prose(&notice.title);
            if title_display.has_hidden {
                object.insert("titleDisplay".to_string(), json!(title_display));
            }
        }
        if let Some(detail) = notice
            .detail
            .as_deref()
            .filter(|d| !d.is_empty() && object.contains_key("detail"))
        {
            let detail_display = crate::questions::approval_text::inspect(detail, false);
            if detail_display.has_hidden {
                object.insert("detailDisplay".to_string(), json!(detail_display));
            }
        }
        // The terminal's output and the Details lines are drawn as plain text, so their hidden
        // characters are written out like the command's.
        for field in ["screenTail", "details", "errorLines"] {
            let visible = object
                .get(field)
                .and_then(Value::as_str)
                .map(crate::questions::approval_text::plain_visible);
            if let Some(visible) = visible {
                object.insert(field.to_string(), json!(visible));
            }
        }
    }
    match crate::questions::terminal_picker::passthrough_presentation(notice) {
        Some(passthrough) => {
            object.insert("passthrough".to_string(), passthrough);
        }
        None => {
            object.remove("passthrough");
        }
    }
    match notice
        .plan
        .as_deref()
        .filter(|plan| !plan.trim().is_empty())
    {
        Some(plan) => {
            object.insert("plan".to_string(), plan_presentation(plan));
        }
        None => {
            object.remove("plan");
        }
    }
    match notice.dialog.as_ref() {
        Some(dialog) => {
            let mut decorated = raw
                .get("dialog")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            decorated.insert(
                "presentation".to_string(),
                terminal_dialog_presentation(dialog),
            );
            if is_approval_notice && !dialog.body.is_empty() {
                decorated.insert(
                    "bodyDisplay".to_string(),
                    crate::questions::approval_text::inspect_value(&dialog.body, true),
                );
            }
            object.insert("dialog".to_string(), Value::Object(decorated));
        }
        None => {
            object.remove("dialog");
        }
    }
    match notice.choices.as_ref() {
        Some(choices) => {
            let raw_choices = raw.get("choices").and_then(Value::as_array);
            let rows: Vec<Value> = choices
                .iter()
                .enumerate()
                .filter(|(_, choice)| !choice.label.trim().is_empty())
                .map(|(position, choice)| {
                    let mut row = raw_choices
                        .and_then(|rows| rows.get(position))
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    // A dialog row's own label is the terminal's wording; the notice choice is a
                    // summary of it, so the collapsed button follows the dialog when there is one.
                    let label = notice
                        .dialog
                        .as_ref()
                        .and_then(|dialog| {
                            usize::try_from(choice.index)
                                .ok()
                                .and_then(|index| dialog.rows.get(index))
                        })
                        .map(|dialog_row| dialog_row.label.clone())
                        .unwrap_or_else(|| choice.label.clone());
                    // An answer's words can hold part of the command ("Yes, and don't ask again
                    // for … commands"), so their markers are written into them. The answer
                    // itself goes by the row's index.
                    row.insert(
                        "collapsedLabel".to_string(),
                        json!(crate::questions::approval_text::plain_visible(
                            &collapsed_choice_label(&label)
                        )),
                    );
                    row.insert(
                        "label".to_string(),
                        json!(crate::questions::approval_text::plain_visible(
                            crate::questions::notice_choices::without_key_hint(&choice.label)
                        )),
                    );
                    row.insert(
                        "answer".to_string(),
                        terminal_notice_choice_answer(Some(notice), choice.index),
                    );
                    Value::Object(row)
                })
                .collect();
            object.insert("choices".to_string(), Value::Array(rows));
        }
        None => {
            object.remove("choices");
        }
    }
    object.remove("numbered");
    object.remove("more");
    if let Some(dialog) = notice.dialog.as_ref() {
        crate::questions::dialog_rows::decorate(&mut object, dialog);
    }
    match notice.actions.as_ref() {
        Some(actions) => {
            let raw_actions = raw.get("actions").and_then(Value::as_array);
            let rows: Vec<Value> = actions
                .iter()
                .enumerate()
                .filter_map(|(position, action)| {
                    let answer = terminal_notice_action_answer(notice, action);
                    // `openLink` opens the action's `url` in the browser (the renderers do it).
                    if !matches!(
                        action.kind.as_str(),
                        "switchToTerminal" | "openModelPicker" | "openLink"
                    ) && answer.is_none()
                    {
                        return None;
                    }
                    let mut row = raw_actions
                        .and_then(|rows| rows.get(position))
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    row.insert("answer".to_string(), answer.unwrap_or(Value::Null));
                    if !crate::questions::terminal_prompts::terminal_notice_action_shortcut_eligible(
                        action,
                    ) {
                        row.insert("shortcutEligible".to_string(), json!(false));
                    }
                    if is_approval_notice {
                        let visible = row
                            .get("label")
                            .and_then(Value::as_str)
                            .map(crate::questions::approval_text::plain_visible);
                        if let Some(visible) = visible {
                            row.insert("label".to_string(), json!(visible));
                        }
                    }
                    Some(Value::Object(row))
                })
                .collect();
            object.insert("actions".to_string(), Value::Array(rows));
        }
        None => {
            object.remove("actions");
        }
    }
    Value::Object(object)
}

/// CDXC:SessionChat 2026-10-26 WHY: "Ready to code?" shows only a screenful of the plan in a pane the chat cannot scroll, so the card draws the plan file whole, as the side question card draws its answer: Markdown for the renderer, its file references, and the raw text Copy puts on the clipboard (GitHub #321).
/// SEE-ALSO: server/src/session_chat_claude_plan.rs, apps/desktop/src/app/native_chat/notice.rs, apps/mobile/app/src/chat/native/cards/NoticeCard.tsx.
fn plan_presentation(plan: &str) -> Value {
    let markdown = crate::transcript::native_markdown::native_markdown(
        &crate::transcript::line_breaks::agent_line_breaks(
            plan,
            crate::transcript::line_breaks::AgentLineBreaks::Every,
        ),
        false,
    );
    json!({
        "text": plan,
        "references": crate::transcript::markdown_links::markdown_references(&markdown),
        "markdown": markdown,
    })
}

/// The empty drafts a question set opens with.
pub(crate) fn blank_drafts(prompt: Option<&InteractivePrompt>) -> Vec<QuestionDraft> {
    match prompt.filter(|prompt| prompt.is_question()) {
        Some(prompt) => prompt
            .questions()
            .iter()
            .map(|_| QuestionDraft::default())
            .collect(),
        None => Vec::new(),
    }
}
