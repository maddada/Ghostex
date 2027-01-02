//! Family d's part of the document: the queue, the draft, the composer chrome, suggestions,
//! references, the note and the host-action menu.
//!
//! The twenty keys below are the ones `publish` in
//! `packages/shared/session-chat-controller/native-host.ts` built from composer state; everything
//! they read comes out of [`ChatState`], never out of the half-built document.

use ghostex_gx_protocol::Tri;
use serde_json::Value;

use crate::composer::host_actions::composer_host_actions;
use crate::composer::policy::{
    composer_placeholder, send_blocked_reason, send_refused_reason, SendGate,
    DESKTOP_COMPOSER_PLACEHOLDER, INTERRUPTED_TOAST_TEXT, INTERRUPT_CONFIRM_TEXT,
    STOP_BUTTON_COOLDOWN_MS, TOUCH_COMPOSER_PLACEHOLDER,
};
use crate::composer::queue::{
    is_queue_row_busy, next_in_queue, next_status, queue_capabilities, queue_row_detail,
    queue_row_detail_markdown, queue_row_more, queue_row_pictures, queue_row_pictures_not_in_text,
    queue_row_preview, QUEUE_LONG_PRESS_MS,
};
use crate::composer::queue_early;
use crate::composer::suggestions::{composer_native_command, suggestion_popup};
use crate::composer::view::{composer_sources, current_matches};
use crate::document::{
    ComposerActions, Document, Draft, Interaction, InterruptToast, Queue, QueuedPrompt,
};
use crate::questions::gates::{notice_visible, terminal_choice_pending};
use crate::questions::model::TerminalNotice;
use crate::state::{ChatContext, ChatState};
use crate::transcript::ghostex_words::Words;

/// Writes family d's keys into `into`.
///
/// `queue.capabilities.supported` stays false until family a has folded a `queue` field, even an
/// empty one: that presence is the daemon capability probe, and every control hides rather than
/// calling an endpoint that would answer 404.
pub fn document(state: &ChatState, context: &ChatContext, into: &mut Document) {
    let composer = &state.composer;
    let notice = TerminalNotice::parse(state.session.terminal_notice.as_ref());

    into.queue = queue(state);
    into.queue_take_back_ids = crate::composer::queue_take_back::takeable_ids(state);
    into.queue_take_back_busy = composer
        .queue_take_back
        .as_ref()
        .map(|take_back| take_back.message_id.clone());
    into.queue_take_back_hotkey =
        crate::composer::queue_take_back::TAKE_BACK_HOTKEY_LABEL.to_string();
    into.first_message_card = crate::composer::first_message::card(state);
    into.attaching_messages = crate::composer::attaching::attaching_messages(state, context);
    into.unsending = crate::composer::unsend::document(state, context);
    into.draft = Draft {
        can_sync: into.queue.capabilities.can_sync_draft,
        client_id: state.identity.client_id.clone(),
        synced: state.session.synced_draft.clone(),
    };
    into.returned_prompt = match &state.session.returned_prompt {
        Some(prompt) => Tri::Value(prompt.clone()),
        None => Tri::Null,
    };

    let sources = composer_sources(state);
    let matches = current_matches(state, &sources);
    let popup = suggestion_popup(
        &matches,
        &sources,
        &composer.suggestions.text,
        composer.suggestions.index,
    );
    into.suggestions = match &popup {
        Some(popup) => serde_json::to_value(popup)
            .map(Tri::Value)
            .unwrap_or(Tri::Null),
        None => Tri::Null,
    };
    into.composer_command =
        composer_native_command(state.session.agent.as_deref(), &composer.text).map(str::to_string);

    into.composer_row = crate::composer::row::document(state);
    into.composer_overflow = crate::document::ComposerOverflow {
        overflowed: crate::composer::row::with_folded(
            composer.overflow.overflowed.clone(),
            &into.composer_row,
        ),
        options_overflowed: composer.overflow.options_overflowed,
    };
    // The actions read the host's own capability block, so a transport narrower than the
    // desktop's can clear one.
    into.composer_actions = ComposerActions {
        summary: composer.actions.summary,
        note: composer.actions.note && state.session.agent_session_id.is_some(),
        stash: composer.actions.stash,
        attach: composer.actions.attach,
        // On a Native chat the terminal control is Switch to Terminal-based, which Regular leaves
        // out (extras/native_switch.rs).
        terminal: composer.actions.terminal
            && !crate::extras::native_switch::switch_to_terminal_based_hidden(state),
        files: state.session.agent_session_id.is_some(),
    };
    into.composer_chrome = composer.chrome.projection(
        &composer.note,
        crate::transcript::view_level::is_summary(&state.transcript_view),
    );
    into.note = composer.note.document();
    into.catch_up = crate::composer::catch_up::document(state);
    into.files_links = crate::composer::files_links::document(state, context);
    into.sent_history = crate::composer::sent_history::document(state, context);

    let card_visible = notice_visible(state);
    let choice_pending = terminal_choice_pending(state, notice.as_ref());
    into.send_will_queue =
        crate::composer::send::ordinary_send_queues(state, &composer.text, false);
    into.send_blocked_reason = send_refused(state);
    into.send_hold_reason = send_hold(state);
    into.send_held = crate::composer::delivery::held_words(state);
    into.submissions_received = state.composer.submissions_received;
    into.sends_taken = state.composer.taken_send_ids.clone();
    into.draft_kept_on_device = state.composer.transport.set_draft
        && crate::composer::draft_sync::keeps_out_of_drafts(&state.composer.text);
    into.hands_off = crate::menus::chat_switch::hands_off(state);
    into.composer_placeholder = composer_placeholder(
        true,
        choice_pending,
        controls_only(notice.as_ref()),
        card_visible,
        option_switching(state),
    )
    .or(state
        .session
        .cloud_box_asleep
        .then_some(crate::session::cloud_box::ASLEEP_PLACEHOLDER))
    .or(crate::composer::first_message::waiting(state)
        .then_some(crate::composer::first_message::PLACEHOLDER))
    .or(
        crate::extras::coordinator_threads::is_chief(state.session.coordinator_threads.as_deref())
            .then_some(crate::extras::chief_welcome::PLACEHOLDER),
    )
    .unwrap_or(
        if state
            .session
            .boot_config
            .as_ref()
            .is_some_and(|config| config.touch_composer)
        {
            TOUCH_COMPOSER_PLACEHOLDER
        } else {
            DESKTOP_COMPOSER_PLACEHOLDER
        },
    )
    .to_string();
    // A Ghostex Collab guest has no files, skills, agents or queue to mention.
    if crate::extras::collab::is_guest(state) {
        into.composer_placeholder = "Write a message".to_string();
    }
    // Only over the box's usual hint: a held box, a question or a guest's box keeps its words.
    into.composer_next_message = matches!(
        into.composer_placeholder.as_str(),
        DESKTOP_COMPOSER_PLACEHOLDER | TOUCH_COMPOSER_PLACEHOLDER
    )
    .then(|| crate::composer::next_message::suggestion(state))
    .flatten();

    into.history_active = composer.history.is_active();
    // A picture a send already took is that message's now, not the chat box's (attaching.rs).
    into.pending_attachments = composer.pending_attachments.saturating_sub(
        composer
            .attachment_slots
            .iter()
            .filter(|slot| slot.hold.is_some())
            .count() as u32,
    );
    into.incoming_draft = composer.incoming_draft.clone();
    into.saved_draft_pill = crate::extras::chat_pills::saved_draft_pill(
        composer.incoming_draft.as_ref(),
        &composer.text,
        state.session.is_native(),
    );
    into.compact_before_send = crate::composer::compact_prompt::compact_before_send(state, context);
    into.clear_armed = composer
        .clear_armed
        .then(|| crate::document::ClearArmedLine {
            text: crate::composer::clear_arm::ARMED_TEXT.to_string(),
            keep_label: crate::composer::clear_arm::KEEP_LABEL.to_string(),
        });
    into.interaction = Interaction {
        queue_long_press_ms: QUEUE_LONG_PRESS_MS,
        stop_button_cooldown_ms: STOP_BUTTON_COOLDOWN_MS,
    };
    into.interrupt_toast = if composer.interrupt_confirm_armed {
        Some((INTERRUPT_CONFIRM_TEXT, "notice"))
    } else if composer.interrupted_toast {
        Some((INTERRUPTED_TOAST_TEXT, "error"))
    } else {
        None
    }
    .map(|(text, tone)| InterruptToast {
        text: text.to_string(),
        tone: tone.to_string(),
    });
    into.host_actions = composer_host_actions()
        .into_iter()
        .filter(|action| {
            action.id != "fork" || crate::composer::host_actions::session_supports_fork(state)
        })
        // CDXC:Sessions 2026-10-21 (server/src/close_after_done.rs `is_orchestrator`): an
        // orchestrator never takes Close After Done.
        .filter(|action| {
            let coordinator = crate::extras::coordinator_threads::is_coordinator(
                state.session.coordinator_threads.as_deref(),
            );
            match action.id.as_str() {
                // CDXC:SessionSleep 2026-11-27 DECISION: User: "don't show sleep as an option if a chat is a native chat please". Ghostex stops a Native chat's idle agent by itself (server/src/session_native_release.rs).
                "sleep" => !state.session.is_native(),
                "closeAfterDone" => !coordinator,
                // Only a coordinator has a playbook to show.
                "viewPlaybook" => coordinator,
                _ => true,
            }
        })
        .collect();
    into.side_chat = crate::composer::side_chat::side_chat_prefix(state);
    into.ghostex_skills = crate::composer::ghostex_skills::ghostex_skills(state);
    into.skills_loading = composer.sources.skills_loading;
    into.files_loading = composer.sources.files_loading;
}

/// The queue as the renderer draws it: the daemon's rows, minus the ones an optimistic echo
/// already stands for, each with the single line its row shows.
pub fn queue(state: &ChatState) -> Queue {
    let mut capabilities = queue_capabilities(
        state.session.queue_prompts.is_some(),
        &state.composer.transport,
    );
    capabilities.can_stash = capabilities.can_queue && state.session.queue_paused;
    let mut prompts: Vec<QueuedPrompt> = state
        .session
        .queue_prompts
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .filter(|prompt| {
            // A startup send is drawn in the transcript with its own delivery status, not above the
            // composer, and a row an accepted send already echoes would be drawn twice.
            prompt.get("startupSend") != Some(&Value::Bool(true))
                && prompt.get("compactReason").is_none_or(Value::is_null)
                && crate::transcript::page_answers::answers_page_ids(
                    prompt
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                )
                .is_empty()
                && !state.pending.sends.iter().any(|entry| {
                    entry.queued_prompt_id.is_some()
                        && entry.queued_prompt_id.as_deref()
                            == prompt.get("id").and_then(Value::as_str)
                })
        })
        .filter_map(queued_prompt)
        .filter_map(|mut row| {
            row.key = queue_early::key(state, &row);
            // gxserver's row of a message whose own call is still out (`queue_early::advance`).
            queue_early::draw(state, &mut row).then_some(row)
        })
        .map(|mut row| {
            row.can_pause = capabilities.can_retry && !row.paused.is_absent() && !row.busy;
            if let (true, Tri::Value(reason)) = (state.core.screenshot_mode, &mut row.wait_reason) {
                if let Some(words) = crate::questions::removed_account::unnamed_wait_reason(reason)
                {
                    *reason = words.to_string();
                }
            }
            row
        })
        .collect();
    crate::extras::suggestion_queue::put_in_queue(
        state,
        state.session.queue_prompts.as_deref().unwrap_or(&[]),
        capabilities.can_retry,
        &mut prompts,
    );
    let own = queueing_prompts(state, &prompts)
        .into_iter()
        .chain(unsending_prompts(state));
    let can_pause = queue_early::can_pause(state);
    for mut row in own {
        if !queue_early::draw(state, &mut row) {
            continue;
        }
        row.can_pause = can_pause && !row.busy;
        // Where gxserver will have it: ahead of the paused rows, or last when it is one.
        let paused = |row: &QueuedPrompt| row.paused == Tri::Value(true);
        let at = (!paused(&row))
            .then(|| prompts.iter().position(paused))
            .flatten()
            .unwrap_or(prompts.len());
        prompts.insert(at, row);
    }
    for row in &mut prompts {
        if row.key.is_empty() {
            row.key = row.id.clone();
        }
    }
    // One paused before gxserver answered stands where it will have it.
    prompts.sort_by_key(|row| row.paused == Tri::Value(true));
    if let Some(next) = next_in_queue(&prompts) {
        prompts[next].next = true;
        prompts[next].next_status = next_status(&prompts[next]);
    }
    Queue {
        capabilities,
        prompts,
    }
}

/// The messages that still wait out their Unsend.
fn unsending_prompts(state: &ChatState) -> Vec<QueuedPrompt> {
    crate::composer::unsend::strip_rows(state)
        .into_iter()
        .map(|(id, text, image_paths)| {
            let (images, pictures_label) = queue_row_pictures(&image_paths);
            QueuedPrompt {
                key: id
                    .trim_start_matches(crate::composer::unsend::UNSENDING_PROMPT_ID_PREFIX)
                    .to_string(),
                id,
                images,
                pictures_label,
                preview: queue_row_preview(&crate::transcript::page_change::preview_line(&text)),
                text,
                state: "queued".to_string(),
                ..Default::default()
            }
        })
        .collect()
}

/// The id prefix of a queued row drawn before gxserver has answered the queue call.
pub const QUEUEING_PROMPT_ID_PREFIX: &str = "queueing:";

/// Rows for the queues Enter or Tab made that gxserver has not answered yet, so the text leaves
/// the composer and shows in the strip at once (the `CDXC:SessionChat` decision on
/// `crate::composer::send::draw_at_enter`).
///
/// It has every button from this first frame (`queue_early`), and goes when the queue call answers
/// with the authoritative strip, or as soon as a frame already carries the message: by its name, or
/// by its text from a gxserver that does not name it.
fn queueing_prompts(state: &ChatState, queued: &[QueuedPrompt]) -> Vec<QueuedPrompt> {
    let composer = &state.composer;
    composer
        .submitting
        .iter()
        .chain(composer.waiting.iter())
        .enumerate()
        .filter(|(_, submission)| {
            !submission.handoff
                && submission
                    .phases
                    .contains(&crate::composer::send::SendPhase::QueueText)
        })
        .filter_map(|(index, submission)| {
            // A new coordinator's first line goes with the user's request; the row shows the request.
            let text = crate::session::appended_notes::without_notes(&submission.text)
                .trim()
                .to_string();
            let name = submission.send_request_id.as_deref();
            let taken = |row: &QueuedPrompt| match row.send_request_id.as_str() {
                "" => row.text.trim() == text,
                named => name == Some(named),
            };
            if (text.is_empty() && submission.image_paths.is_empty()) || queued.iter().any(taken) {
                return None;
            }
            let key = submission
                .send_request_id
                .clone()
                .or_else(|| {
                    submission
                        .version
                        .as_ref()
                        .map(|version| version.draft_id.clone())
                })
                .unwrap_or_else(|| index.to_string());
            let (changes, change_rest) =
                crate::transcript::page_change::split_all_page_changes(&text);
            let preview_source = if !changes.is_empty() {
                crate::transcript::page_change::preview_line(&text)
            } else {
                text.clone()
            };
            let display_text = if !changes.is_empty() {
                crate::transcript::page_change::combine_user_words(&changes, &change_rest)
            } else {
                text
            };
            let (images, pictures_label) = queue_row_pictures(&submission.image_paths);
            let mut row = QueuedPrompt {
                id: format!("{QUEUEING_PROMPT_ID_PREFIX}{key}"),
                key,
                images,
                pictures_label,
                preview: queue_row_preview(&preview_source),
                text: display_text,
                state: "queued".to_string(),
                arriving: true,
                // Without a name no press could find it again.
                busy: name.is_none(),
                ..Default::default()
            };
            if submission.start_paused && name.is_none() {
                row.paused = Tri::Value(true);
                row.wait_label =
                    Tri::Value(crate::composer::queue_press::PAUSED_WAIT_LABEL.to_string());
                row.wait_reason =
                    Tri::Value(crate::composer::queue_press::PAUSED_WAIT_REASON.to_string());
            }
            Some(row)
        })
        .collect()
}

fn queued_prompt(prompt: &Value) -> Option<QueuedPrompt> {
    let mut row: QueuedPrompt = serde_json::from_value(prompt.clone()).unwrap_or_default();
    if let ghostex_gx_protocol::Tri::Value(reason) = &mut row.error_message {
        *reason = crate::composer::delivery_words::note_words(reason);
    }
    if let Some(plain) = crate::session::appended_notes::without_system_blocks(&row.text) {
        if plain.is_empty() && row.image_paths.is_empty() {
            return None;
        }
        row.text = plain;
    }
    // Ghostex's own instructions wait unseen, as the chat will show them once they are sent
    // (`transcript/internal_wake.rs`); one that failed shows, so the user can act on it. A row that
    // also holds the user's words previews those and keeps its whole text, which Edit hands back.
    let shown = match crate::transcript::internal_wake::read(&row.text) {
        Words::Hidden if row.image_paths.is_empty() && row.state != "failed" => return None,
        Words::Mixed(kept) => kept,
        Words::Hidden | Words::Shown => row.text.clone(),
    };
    // Answers or change requests a Live page queued read cleanly as what the user wrote, never
    // as their raw XML envelopes.
    let (envelopes, rest) = crate::transcript::page_answers::split_all_page_answers(&shown);
    let (page_changes, change_rest) =
        crate::transcript::page_change::split_all_page_changes(&shown);
    if !envelopes.is_empty() && rest.is_empty() {
        row.preview = match envelopes.as_slice() {
            [only] => queue_row_preview(&format!("Answers to \u{201c}{}\u{201d}", only.title)),
            many => {
                let titles = many
                    .iter()
                    .map(|answers| format!("\u{201c}{}\u{201d}", answers.title))
                    .collect::<Vec<_>>()
                    .join(", ");
                queue_row_preview(&format!("Answers to {titles}"))
            }
        };
        (row.detail_title, row.detail_text) = queue_row_detail(&shown);
    } else if !page_changes.is_empty() {
        let words = crate::transcript::page_change::combine_user_words(&page_changes, &change_rest);
        let label = crate::transcript::page_change::page_change_label(&page_changes);
        row.preview = queue_row_preview(&crate::transcript::page_change::preview_line(&shown));
        if let Some(more) = queue_row_more(&words) {
            row.more_lines = more.label;
            row.full_text = more.full_text;
        }
        row.detail_title = label;
        row.detail_text = words;
    } else {
        if let Some(more) = queue_row_more(&shown) {
            row.more_lines = more.label;
            row.full_text = more.full_text;
        }
        row.preview = queue_row_preview(&shown);
        (row.detail_title, row.detail_text) = queue_row_detail(&shown);
    }
    row.busy = is_queue_row_busy(&row.state);
    (row.images, row.pictures_label) = queue_row_pictures(&row.image_paths);
    (row.detail_markdown, row.detail_references) = queue_row_detail_markdown(&row.detail_text);
    row.detail_images = queue_row_pictures_not_in_text(row.images.clone(), &row.detail_markdown);
    // A gxserver from before the status chip sends the sentence alone; its chip says this.
    if row
        .wait_label
        .value()
        .is_none_or(|label| label.trim().is_empty())
        && row
            .wait_reason
            .value()
            .is_some_and(|reason| !reason.trim().is_empty())
    {
        row.wait_label = Tri::Value(QUEUE_WAIT_FALLBACK_LABEL.to_string());
    }
    Some(row)
}

/// The status chip's words on a row whose gxserver gave a reason but no label.
const QUEUE_WAIT_FALLBACK_LABEL: &str = "Waiting";

/// `sendBlockedReason(state)`: why the send button is off, or `None`.
///
/// Public because family b's `rewindEnabled` is exactly `sendBlockedReason(...) === null`, and
/// `document::assemble` runs family b before family d. Family b reads this predicate over
/// `ChatState`, never the half-built document.
pub fn send_blocked(state: &ChatState, _context: &ChatContext) -> Option<String> {
    // The message is for the chat in the worktree, whatever this draft's own terminal shows.
    if crate::menus::draft_worktree_along::goes_along(state) {
        return None;
    }
    send_blocked_reason(&send_gate(state)).map(str::to_string)
}

/// What a message held by the gate says while it waits (`hold_words`), or `None`.
pub fn send_hold(state: &ChatState) -> Option<String> {
    crate::composer::policy::hold_words(&send_gate(state)).map(str::to_string)
}

fn send_gate(state: &ChatState) -> SendGate {
    let notice = TerminalNotice::parse(state.session.terminal_notice.as_ref());
    SendGate {
        // The desktop brain never holds input on another device; the web and mobile hosts gate it
        // on their own transport, which answers through the same field.
        can_send: true,
        account_switch_busy: account_busy(state),
        conversation_locked: notice
            .as_ref()
            .is_some_and(|notice| notice.conversation_lock.is_some()),
        terminal_choice_pending: terminal_choice_pending(state, notice.as_ref()),
        notice_card_visible: notice_visible(state),
        session_option_switching: option_switching(state),
    }
}

/// Why a send is refused outright, or `None`; a send that is only blocked is held instead.
pub fn send_refused(state: &ChatState) -> Option<String> {
    if crate::composer::page_box::is_page_box(state) {
        return None;
    }
    if crate::extras::secret_requests::saving_attachment(state) {
        return Some("Wait for the secret to finish saving, then send again.".into());
    }
    let notice = TerminalNotice::parse(state.session.terminal_notice.as_ref());
    send_refused_reason(&SendGate {
        can_send: true,
        conversation_locked: notice
            .as_ref()
            .is_some_and(|notice| notice.conversation_lock.is_some()),
        terminal_choice_pending: terminal_choice_pending(state, notice.as_ref()),
        notice_card_visible: notice_visible(state),
        ..SendGate::default()
    })
    .or_else(|| crate::composer::first_message::start_blocked(state))
    .map(str::to_string)
}

/// A dialog with no rows offers controls only, so the placeholder points at them.
fn controls_only(notice: Option<&TerminalNotice>) -> bool {
    notice
        .and_then(|notice| notice.dialog.as_ref())
        .is_some_and(|dialog| dialog.rows.is_empty())
}

/// Whether an option switch is in flight.
///
/// `optionSwitching` is family e's, set by the switching callback the option dispatch installs.
/// Family c's `questions::gates` asks the same two questions through the same pair.
pub fn option_switching(state: &ChatState) -> bool {
    state.menus.option_switching
}

/// Whether an account switch is in flight, which is family e's `accountStatus.busy`.
///
/// The switch machine's own answer, not "a switch record exists": a finished switch stays on the
/// wire, and gating the composer on its presence would leave the send button off for good.
pub fn account_busy(state: &ChatState) -> bool {
    let progress = crate::menus::controls::switch_progress(state);
    state
        .menus
        .account_switch
        .status(
            progress.as_ref(),
            crate::menus::controls::switch_ready(state),
            state.menus.account_switch.now_ms.unwrap_or_default(),
        )
        .busy
}
