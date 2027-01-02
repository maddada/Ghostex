//! Family d's user actions: everything the composer does, from a keystroke to a send.
//!
//! The arms follow the `action` switch in
//! `packages/shared/session-chat-controller/native-host.ts`. What the TypeScript did with an
//! `await` the core does with an [`Effect`] and a later event, so nothing here performs I/O.

use serde_json::{json, Value};

use crate::action::{ActionKind, UserAction};
use crate::composer::links::{classify_link_href, file_position_from_href, LinkTarget};
use crate::composer::queue::{is_queue_row_busy, move_queue_row, queue_drop_place, queue_row_kind};
use crate::composer::queue_press::{self, QueueMutation, QueuePress};
use crate::composer::reference_pills::{composer_references, ReferenceKind};
use crate::composer::references::{insert_path_references, remove_reference};
use crate::composer::submission::{restore_undelivered_text, SubmissionMode};
use crate::composer::suggestions::{
    complete_composer_mention, complete_spaced_mention, composer_native_command, suggestion_popup,
    suggestion_replacement, SuggestionKind,
};
use crate::composer::transcript_menu::append_draft_text;
use crate::composer::view::{current_matches, suggestion_sources};
use crate::effect::Effect;
use crate::jsnum::js_number_of;
use crate::state::{ChatContext, ChatState};
use crate::wire::ChatRpcMethod;

/// Handles one action family d owns.
pub fn handle(state: &mut ChatState, action: &UserAction, context: &ChatContext) -> Vec<Effect> {
    // A row still waiting for gxserver's answer has no id gxserver knows, and its buttons work.
    if matches!(
        action.kind,
        ActionKind::RetryQueue
            | ActionKind::PauseQueue
            | ActionKind::RemoveQueue
            | ActionKind::SendQueue
            | ActionKind::MoveQueue
    ) && [action.param("promptId"), action.param("targetId")]
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|id| id.starts_with(crate::composer::document::QUEUEING_PROMPT_ID_PREFIX))
    {
        return crate::composer::queue_early::press(state, action, context)
            .unwrap_or_else(|| crate::extras::suggestion_queue::press(state, action, context));
    }
    // Its row and its popup both have these buttons, and the first press decides.
    if matches!(action.kind, ActionKind::RemoveQueue | ActionKind::SendQueue)
        && queue_press::leaves(state, string_param(action, "promptId"))
    {
        return Vec::new();
    }
    match action.kind {
        ActionKind::CompleteComposerCommand => complete_command(state),
        ActionKind::ComposerSelection => {
            let text = text_param(action);
            let caret = caret_param(action);
            let same_text = text == state.composer.text;
            let had_active = crate::composer::trigger::detect_composer_trigger(
                &state.composer.suggestions.text,
                Some(state.composer.suggestions.caret),
            )
            .is_some()
                || crate::composer::slash_commands::slash_query(&state.composer.suggestions.text)
                    .is_some();
            let boost_started = selection_changed(state, text, caret);
            let has_active = crate::composer::trigger::detect_composer_trigger(text, Some(caret))
                .is_some()
                || crate::composer::slash_commands::slash_query(text).is_some();
            if same_text && !had_active && !has_active && !boost_started {
                state.core.skip_closing_publish = true;
                state.core.skip_probe_if_unrequested = true;
            }
            if boost_started {
                crate::extras::boosts::read_for_picker(state)
                    .into_iter()
                    .collect()
            } else {
                Vec::new()
            }
        }
        ActionKind::SuggestionKey
        | ActionKind::SuggestionPick
        | ActionKind::SuggestionHighlight
        | ActionKind::SuggestionRetry
        | ActionKind::SuggestionDismiss => suggestion_command(state, action),
        ActionKind::MeasureComposer => {
            // The measurement arrives as `Event::Measured`, which is where the overflow is folded
            // in; a renderer that sends it as an action carries the same payload.
            if let Some(measurements) = action.param("measurements") {
                if let Ok(measurements) = serde_json::from_value(measurements.clone()) {
                    let fit = crate::composer::layout::fit_composer_controls(&measurements);
                    state.composer.overflow = crate::document::ComposerOverflow {
                        overflowed: fit.overflowed,
                        options_overflowed: fit.options_overflowed,
                    };
                }
            }
            Vec::new()
        }
        ActionKind::AppendToDraft => {
            // `inline`: a pill that joins the words already there (a message's Reference in chat),
            // a space apart, rather than a quote on lines of its own.
            // The phone's message menu and History name no draft: the chat box's own text is the
            // draft, so what is added goes after the words already there instead of over them.
            let draft = action
                .param("draft")
                .and_then(Value::as_str)
                .unwrap_or(state.composer.text.as_str())
                .to_string();
            // A quote pill (Add to Chat) gets the message its words came from as its hidden link.
            let added = crate::composer::quote_pills::link_quote_sources(
                text_param(action),
                &state.messages.list,
                action.param("messageId").and_then(Value::as_str),
            );
            let content = if action.param("inline") == Some(&Value::Bool(true)) {
                crate::transcript::message_numbers::append_inline(&draft, &added)
            } else {
                append_draft_text(&draft, &added)
            };
            let caret = content.encode_utf16().count();
            vec![Effect::SetComposerText {
                content,
                caret: Some(caret),
                from_history: false,
            }]
        }
        ActionKind::EditDraft => edit_draft(state, action, context),
        ActionKind::SaveDraft => save_draft(state, action),
        ActionKind::RecallHistory => recall_history(state, action),
        ActionKind::AcceptNextMessage => crate::composer::next_message::accept(state),
        ActionKind::DismissNextMessage => crate::composer::next_message::dismiss(state),
        ActionKind::OpenComposerReference => open_reference(state, action),
        ActionKind::RefreshComposerChrome => refresh_chrome(state, action),
        ActionKind::Stash => stash(state, action),
        ActionKind::RestoreReturned => restore_returned(state, action),
        ActionKind::BoxAnswersPlaced => {
            crate::questions::box_answers::placed(state, action, context)
        }
        ActionKind::ApplyReturned => apply_returned(action),
        ActionKind::RestoreSubmission => {
            let content =
                restore_undelivered_text(text_param(action), string_param(action, "current"));
            state.composer.restored_text = Some(content.clone());
            vec![Effect::SetComposerText {
                content,
                caret: None,
                from_history: false,
            }]
        }
        ActionKind::KeepPictures => crate::composer::kept_pictures::keep(state, action, context),
        ActionKind::PicturesUploaded => crate::composer::kept_pictures::uploaded(state, action),
        ActionKind::AttachmentsStarted => {
            state.composer.pending_attachments += 1;
            crate::composer::attaching::started(state, action);
            Vec::new()
        }
        ActionKind::AttachPaths => attach_paths(state, action),
        ActionKind::AttachmentsFinished => attachments_finished(state, context, action),
        ActionKind::InsertAttachments => insert_attachments(action),
        ActionKind::InsertSkill => crate::composer::ghostex_skills::insert_skill(state, action),
        ActionKind::ToggleSideChat => {
            let content = crate::composer::side_chat::toggle_side_chat(text_param(action));
            let caret = content.encode_utf16().count();
            vec![Effect::SetComposerText {
                content,
                caret: Some(caret),
                from_history: false,
            }]
        }
        ActionKind::RemoveAttachment => {
            let edit = remove_reference(
                text_param(action),
                usize_param(action, "start"),
                usize_param(action, "end"),
            );
            vec![Effect::SetComposerText {
                content: edit.text,
                caret: Some(edit.caret),
                from_history: false,
            }]
        }
        ActionKind::DismissIncomingDraft => {
            state.composer.incoming_draft = None;
            crate::composer::draft_sync::answered(state);
            Vec::new()
        }
        ActionKind::UseIncomingDraft => {
            crate::composer::draft_sync::answered(state);
            let effects = state
                .composer
                .incoming_draft
                .as_ref()
                .map(|draft| {
                    vec![Effect::SetComposerText {
                        content: draft.content.clone(),
                        caret: None,
                        from_history: false,
                    }]
                })
                .unwrap_or_default();
            state.composer.incoming_draft = None;
            effects
        }
        // A row that was not sent (`composer/delivery.rs`): its words go back to the chat box.
        ActionKind::EditUnsent => {
            let prompt_id = string_param(action, "promptId");
            crate::composer::delivery::edit_unsent(state, context, prompt_id)
        }
        ActionKind::ToggleDeliveryDetails => {
            crate::composer::delivery_card::toggle_details(state, string_param(action, "promptId"));
            Vec::new()
        }
        ActionKind::RetryQueue
            if crate::composer::delivery::is_unsent(string_param(action, "promptId")) =>
        {
            crate::composer::delivery_card::note_retry(state, string_param(action, "promptId"));
            crate::composer::delivery::retry_unsent(
                state,
                context,
                string_param(action, "promptId"),
            )
        }
        ActionKind::RetryQueue => {
            crate::composer::delivery_card::note_retry(state, string_param(action, "promptId"));
            let prompt_id = string_param(action, "promptId");
            let effects = queue_rpc(
                state,
                ChatRpcMethod::UpdateSessionChatQueuedPrompt,
                json!({ "promptId": prompt_id, "retry": true }),
                state.composer.transport.update_queued_prompt,
                None,
            );
            show_press(state, effects, |_| queue_press::retry(prompt_id))
        }
        ActionKind::PauseQueue
            if crate::composer::unsend::is_waiting_row(string_param(action, "promptId")) =>
        {
            let paused = action.param("paused").and_then(Value::as_bool) == Some(true);
            let row = string_param(action, "promptId");
            crate::composer::unsend::pause(state, context, row, paused)
        }
        ActionKind::PauseQueue => {
            let prompt_id = string_param(action, "promptId");
            let paused = action.param("paused").and_then(Value::as_bool) == Some(true);
            let effects = queue_rpc(
                state,
                ChatRpcMethod::UpdateSessionChatQueuedPrompt,
                json!({ "promptId": prompt_id, "paused": paused }),
                state.composer.transport.update_queued_prompt,
                None,
            );
            show_press(state, effects, |_| queue_press::pause(prompt_id, paused))
        }
        // Removing a failed message also closes the notice that stood for it, which its card
        // replaced, so the notice cannot come back once the message is gone (and gxserver drops
        // the sidebar's dot and the notification with it).
        ActionKind::Unsend => crate::composer::unsend::unsend(
            state,
            context,
            action.param("messageId").and_then(Value::as_str),
        ),
        ActionKind::SendWaitingNow if action.param("appLeft") == Some(&Value::Bool(true)) => {
            crate::composer::unsend::send_uncopied(state, context)
        }
        ActionKind::SendWaitingNow => crate::composer::unsend::send_now(
            state,
            context,
            action.param("messageId").and_then(Value::as_str),
        ),
        ActionKind::QueueWaiting => {
            let message = action.param("messageId").and_then(Value::as_str);
            match message.filter(|_| action.param("paused") == Some(&Value::Bool(true))) {
                Some(message) => crate::composer::unsend::queue_paused(state, context, message),
                None => crate::composer::unsend::queue(state, context, message),
            }
        }
        ActionKind::HoldWaiting => crate::composer::unsend::hold(
            state,
            context,
            action.param("messageId").and_then(Value::as_str),
            action.param("held") == Some(&Value::Bool(true)),
        ),
        // A row of the queue strip that has not left yet: Edit is its Unsend.
        ActionKind::RemoveQueue
            if crate::composer::unsend::is_waiting_row(string_param(action, "promptId")) =>
        {
            let row = string_param(action, "promptId").to_string();
            if action.param("edit") == Some(&Value::Bool(true)) {
                crate::composer::unsend::unsend(state, context, Some(&row))
            } else {
                crate::composer::unsend::remove(state, &row)
            }
        }
        ActionKind::RemoveQueue => {
            let prompt_id = string_param(action, "promptId").to_string();
            let mut effects = remove_queue(state, context, action);
            effects.extend(crate::questions::actions::dismiss_send_failure(
                state, context, &prompt_id,
            ));
            effects
        }
        ActionKind::TakeBackQueued => {
            crate::composer::queue_take_back::begin(state, context, action)
        }
        ActionKind::FirstMessageStart
        | ActionKind::FirstMessageEdit
        | ActionKind::FirstMessageToggle
        | ActionKind::FirstMessageConfirmModel => {
            crate::composer::first_message::act(state, action)
        }
        ActionKind::SendQueue
            if crate::composer::unsend::is_waiting_row(string_param(action, "promptId")) =>
        {
            crate::composer::unsend::send_now(
                state,
                context,
                Some(string_param(action, "promptId")),
            )
        }
        ActionKind::SendQueue => {
            let prompt_id = string_param(action, "promptId");
            let effects = queue_rpc(
                state,
                ChatRpcMethod::SendSessionChatQueuedPrompt,
                json!({ "promptId": prompt_id }),
                state.composer.transport.send_queued_prompt,
                None,
            );
            show_press(state, effects, |state| {
                queue_press::send_now(state, context, prompt_id)
            })
        }
        ActionKind::ReorderQueue => reorder_queue(
            state,
            action
                .param("promptIds")
                .and_then(Value::as_array)
                .map(|ids| {
                    ids.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
        ),
        ActionKind::MoveQueue => move_queue(state, action),
        ActionKind::ToggleNote => toggle_note(state),
        ActionKind::EditNote => {
            state.composer.note.edited = true;
            state.composer.note.value = text_param(action).to_string();
            Vec::new()
        }
        // `clearNote` falls through into `saveNote` in the TypeScript switch, so clearing also
        // flushes the empty body.
        ActionKind::ClearNote => {
            state.composer.note.edited = true;
            state.composer.note.value = String::new();
            save_note(state)
        }
        ActionKind::SaveNote => save_note(state),
        ActionKind::CatchUp => crate::composer::catch_up::toggle(state),
        ActionKind::CatchUpRefresh => crate::composer::catch_up::run(state),
        ActionKind::CatchUpClose => crate::composer::catch_up::close(state),
        ActionKind::FilesLinks => crate::composer::files_links::toggle(state),
        ActionKind::FilesLinksRefresh => crate::composer::files_links::run(state),
        ActionKind::FilesLinksClose => crate::composer::files_links::close(state),
        ActionKind::FilesLinksFilter => {
            crate::composer::files_links::set_query(state, text_param(action))
        }
        ActionKind::FilesLinksShowAll => {
            crate::composer::files_links::toggle_section(state, string_param(action, "section"))
        }
        ActionKind::FilesLinksJump => crate::composer::files_links::jump(
            state,
            context,
            string_param(action, "messageId"),
            action.param("timestamp").and_then(Value::as_i64),
        ),
        ActionKind::SentHistory => crate::composer::sent_history::toggle(state),
        ActionKind::SentHistoryClose => crate::composer::sent_history::close(state),
        ActionKind::SentHistoryFilter => {
            crate::composer::sent_history::set_query(state, text_param(action))
        }
        ActionKind::SentHistoryKind => {
            crate::composer::sent_history::set_filter(state, string_param(action, "filter"))
        }
        ActionKind::SentHistoryMore => crate::composer::sent_history::more(state),
        ActionKind::SentHistoryJump => crate::composer::sent_history::jump(
            state,
            context,
            string_param(action, "messageId"),
            action.param("timestamp").and_then(Value::as_i64),
            action.param("mark") == Some(&Value::Bool(true)),
        ),
        ActionKind::SendKey => {
            crate::composer::send::send_key(
                state,
                string_param(action, "key"),
                action
                    .param("marker")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            )
            .1
        }
        ActionKind::Interrupt => crate::composer::send::interrupt(
            state,
            context,
            action.param("confirm").and_then(Value::as_bool) == Some(true),
        ),
        ActionKind::CompactPromptOpen => crate::composer::compact_prompt::open(state, context),
        ActionKind::CompactPromptClose => crate::composer::compact_prompt::close(state),
        ActionKind::CompactPromptDismiss => {
            crate::composer::compact_prompt::dismiss(state, string_param(action, "scope"))
        }
        ActionKind::CompactPromptHold => {
            crate::composer::compact_prompt::hold(state);
            Vec::new()
        }
        ActionKind::CompactPromptHover => {
            crate::composer::compact_prompt::hover(
                state,
                context,
                action.param("over").and_then(Value::as_bool) == Some(true),
            );
            Vec::new()
        }
        ActionKind::ClearKeep => crate::composer::clear_arm::keep(state),
        ActionKind::Send | ActionKind::Queue | ActionKind::Compact => {
            // A Send or Compact while the card is open is the user's pick, kept app-wide for the
            // card's countdown next time (composer/compact_prompt.rs).
            let mut effects = crate::composer::compact_prompt::remember_pick(
                state,
                &action.kind,
                text_param(action),
            );
            state.composer.compact_prompt_open = false;
            crate::composer::compact_prompt::hold(state);
            effects.extend(submit(state, action, context));
            effects
        }
        // Text holding a key is not handed to the terminal's input, where the agent's screen,
        // its scrollback and the Terminal View would show it: it stays in the chat box
        // (`secret_like.rs`; the desktop's Terminal View button checks first,
        // session_chat/drafts_and_attachments.rs).
        ActionKind::Handoff
            if crate::composer::secret_like::has_key_fragment(text_param(action)) =>
        {
            vec![Effect::Toast {
                level: "warning".to_string(),
                message: SECRET_HANDOFF_KEPT.to_string(),
            }]
        }
        ActionKind::Handoff => crate::composer::send::handoff(
            state,
            context,
            text_param(action),
            draft_version(action),
        ),
        ActionKind::ReceiveHandoff => crate::composer::send::receive_handoff(
            state,
            context,
            string_param(action, "handoffId"),
            string_param(action, "content"),
            string_param(action, "current"),
            draft_version(action),
        ),
        _ => Vec::new(),
    }
}

/// Why a draft stayed in the chat box when the chat switched to its terminal.
pub const SECRET_HANDOFF_KEPT: &str =
    "Message kept in the chat box. It looks like it holds a password or key: remove it, then send.";

/// The revision the composer's field is on, which every send and transfer carries.
fn draft_version(action: &UserAction) -> Option<crate::composer::queue::DraftVersion> {
    action
        .param("draftVersion")
        .and_then(|value| serde_json::from_value(value.clone()).ok())
}

fn complete_command(state: &mut ChatState) -> Vec<Effect> {
    // `suggestions.nativeCommand(chat)` reads the controller's own text, not the composer's.
    match composer_native_command(
        state.session.agent.as_deref(),
        &state.composer.suggestions.text,
    ) {
        Some(content) => {
            let content = content.to_string();
            let caret = content.encode_utf16().count();
            apply_suggestion_completion(state, content, caret, false)
        }
        None => Vec::new(),
    }
}

/// Applies a completed picker choice to the core's suggestion state right away so the same
/// presentation snapshot that delivers `SetComposerText` already closes the picker and lets the
/// next Enter send without waiting for a second `composerSelection` round-trip.
fn apply_suggestion_completion(
    state: &mut ChatState,
    content: String,
    caret: usize,
    dismiss_slash: bool,
) -> Vec<Effect> {
    selection_changed(state, &content, caret);
    if dismiss_slash {
        state.composer.suggestions.dismissed.slash = true;
    }
    vec![Effect::SetComposerText {
        content,
        caret: Some(caret),
        from_history: false,
    }]
}

/// `NativeComposerSuggestions.update`: which dismissals survive the new draft and caret. True when
/// a `*` Boost token starts here (it was not one before, or it is a new one), the moment the `*`
/// picker opens.
pub fn selection_changed(state: &mut ChatState, text: &str, caret: usize) -> bool {
    let composer = &mut state.composer;
    let previous = crate::composer::trigger::detect_composer_trigger(
        &composer.suggestions.text,
        Some(composer.suggestions.caret),
    );
    let next = crate::composer::trigger::detect_composer_trigger(text, Some(caret));
    let previous_start = previous.as_ref().map(|trigger| trigger.start);
    let next_start = next.as_ref().map(|trigger| trigger.start);
    if next
        .as_ref()
        .map(|trigger| trigger.kind != crate::composer::trigger::TriggerKind::Skill)
        .unwrap_or(true)
        || next_start != previous_start
    {
        composer.suggestions.dismissed.skill = false;
    }
    if next
        .as_ref()
        .map(|trigger| trigger.kind != crate::composer::trigger::TriggerKind::Path)
        .unwrap_or(true)
        || next_start != previous_start
    {
        composer.suggestions.dismissed.file = false;
    }
    if next
        .as_ref()
        .map(|trigger| trigger.kind != crate::composer::trigger::TriggerKind::Session)
        .unwrap_or(true)
        || next_start != previous_start
    {
        composer.suggestions.dismissed.session = false;
    }
    if next
        .as_ref()
        .map(|trigger| trigger.kind != crate::composer::trigger::TriggerKind::Message)
        .unwrap_or(true)
        || next_start != previous_start
    {
        composer.suggestions.dismissed.message = false;
    }
    if next
        .as_ref()
        .map(|trigger| trigger.kind != crate::composer::trigger::TriggerKind::Boost)
        .unwrap_or(true)
        || next_start != previous_start
    {
        composer.suggestions.dismissed.boost = false;
    }
    if next
        .as_ref()
        .map(|trigger| trigger.kind != crate::composer::trigger::TriggerKind::PullRequest)
        .unwrap_or(true)
        || next_start != previous_start
    {
        composer.suggestions.dismissed.pull_request = false;
    }
    let is_boost = |trigger: &crate::composer::trigger::ComposerTrigger| {
        trigger.kind == crate::composer::trigger::TriggerKind::Boost
    };
    let boost_started = next.as_ref().is_some_and(is_boost)
        && (!previous.as_ref().is_some_and(is_boost) || next_start != previous_start);
    if crate::composer::slash_commands::slash_query(text).is_none() {
        composer.suggestions.dismissed.slash = false;
    }
    if composer.suggestions.text != text
        || previous.as_ref().map(|trigger| trigger.query.clone())
            != next.as_ref().map(|trigger| trigger.query.clone())
        || previous_start != next_start
    {
        composer.suggestions.index = 0;
    }
    composer.suggestions.text = text.to_string();
    composer.suggestions.caret = caret;
    composer.text = text.to_string();
    composer.caret = caret;
    boost_started
}

fn suggestion_command(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    let sources = suggestion_sources(state);
    let matches = current_matches(state, &sources);
    let Some(popup) = suggestion_popup(
        &matches,
        &sources,
        &state.composer.suggestions.text,
        state.composer.suggestions.index,
    ) else {
        return Vec::new();
    };
    let key = action.param("key").and_then(Value::as_str);
    if action.kind == ActionKind::SuggestionRetry {
        // `sources.requestSkills()` and nothing else (`native-suggestions.ts:157`). It used to
        // clear the list itself and issue a read under `request_id: 0`, which
        // `allocate_request_id` never hands out, so `settle_catalog` could not match the answer
        // and Retry emptied the picker for good.
        return crate::composer::settle::load_skills(state);
    }
    if action.kind == ActionKind::SuggestionHighlight {
        // `Math.max(0, Math.min(command.index ?? 0, projection.rows.length - 1))`, in that order:
        // an empty popup answers 0, where `i64::clamp(0, -1)` panics. `suggestion_popup` does
        // return an empty one (the skill list still loading, the file list not read yet), so a
        // hover on a loading picker took the chat window down.
        let index = js_number_of(action.param("index")).unwrap_or(0.0);
        let last = popup.rows.len() as f64 - 1.0;
        state.composer.suggestions.index = index.min(last).max(0.0) as usize;
        return Vec::new();
    }
    if key == Some("escape") || action.kind == ActionKind::SuggestionDismiss {
        match popup.kind {
            SuggestionKind::Slash => state.composer.suggestions.dismissed.slash = true,
            SuggestionKind::Skill => state.composer.suggestions.dismissed.skill = true,
            SuggestionKind::File => state.composer.suggestions.dismissed.file = true,
            SuggestionKind::Session => state.composer.suggestions.dismissed.session = true,
            SuggestionKind::Message => state.composer.suggestions.dismissed.message = true,
            SuggestionKind::Boost => state.composer.suggestions.dismissed.boost = true,
            SuggestionKind::PullRequest => state.composer.suggestions.dismissed.pull_request = true,
        }
        return Vec::new();
    }
    if popup.rows.is_empty() {
        return Vec::new();
    }
    if key == Some("up") || key == Some("down") {
        let step = if key == Some("up") { -1 } else { 1 };
        let count = popup.rows.len() as i64;
        state.composer.suggestions.index =
            ((popup.selected as i64 + step + count) % count) as usize;
        return Vec::new();
    }
    // `const index = command.index ?? projection.selected`, with the JavaScript reading of a
    // number: `2.0` is 2, and an index off the end simply finds no row below.
    let index = match js_number_of(action.param("index")) {
        Some(index) if index >= 0.0 && index < usize::MAX as f64 => index as usize,
        Some(_) => usize::MAX,
        None => popup.selected,
    };
    if popup.kind == SuggestionKind::Slash {
        let rows = crate::composer::suggestions::slash_rows(&matches);
        let command = match rows.get(index) {
            Some(crate::composer::suggestions::SlashRow::Command(command)) => *command,
            Some(crate::composer::suggestions::SlashRow::Skill(skill)) => {
                // A skill picked from the `/` list at the start of the draft: its pill replaces
                // the `/query` the whole draft holds.
                let content = format!("{} ", crate::composer::trigger::linked_skill_mention(skill));
                let caret = content.encode_utf16().count();
                return apply_suggestion_completion(state, content, caret, false);
            }
            None => return Vec::new(),
        };
        if command.name == "secret" && state.session.can_attach_secret {
            crate::extras::secret_requests::open_attachment(state);
            return apply_suggestion_completion(state, String::new(), 0, true);
        }
        if command.insert_text.is_none()
            && key == Some("enter")
            && state.composer.suggestions.text == format!("/{}", command.name)
        {
            // The picker sends rather than completing: the draft is already the whole command.
            return vec![Effect::HostAction {
                action: "suggestionSend".to_string(),
                params: Box::new(json!({})),
            }];
        }
        let content = command
            .insert_text
            .map(str::to_string)
            .unwrap_or_else(|| format!("/{}", command.name));
        let caret = content.encode_utf16().count();
        return apply_suggestion_completion(state, content, caret, command.insert_text.is_none());
    }
    let Some(replacement) = suggestion_replacement(
        &matches,
        popup.kind,
        index,
        &state.composer.suggestions.text,
    ) else {
        return Vec::new();
    };
    let completed = if matches!(
        popup.kind,
        SuggestionKind::Session | SuggestionKind::Message
    ) {
        complete_spaced_mention(
            &state.composer.suggestions.text,
            state.composer.suggestions.caret,
            &replacement,
        )
    } else {
        complete_composer_mention(
            &state.composer.suggestions.text,
            state.composer.suggestions.caret,
            &replacement,
        )
    };
    match completed {
        Some((content, caret)) => apply_suggestion_completion(state, content, caret, false),
        None => Vec::new(),
    }
}

/// Send, Queue or Compact from the chat box.
fn submit(state: &mut ChatState, action: &UserAction, context: &ChatContext) -> Vec<Effect> {
    // The chat box names its message at Enter and sends the action again while it cannot
    // see it taken: the second arrival is the same message, not another one.
    let named = action
        .param("sendRequestId")
        .and_then(Value::as_str)
        .filter(|named| !named.is_empty())
        .map(str::to_string);
    if !crate::composer::delivery::take(state, named.as_deref()) {
        return Vec::new();
    }
    state.composer.submissions_received += 1;
    if crate::composer::page_box::is_page_box(state) {
        let version = draft_version(action);
        return crate::composer::page_box::submit(state, context, action, version, named);
    }
    if action.kind == ActionKind::Send {
        crate::menus::draft_worktree_ask::take(state, action);
    }
    // A message from a chat box that offers Unsend waits first (unsend.rs).
    if let Some(effects) =
        crate::composer::unsend::intercept(state, context, action, named.as_deref())
    {
        return effects;
    }
    submit_now(state, action, context, named)
}

/// [`submit`] once the message goes: at Enter, or when its Unsend has run out.
pub(super) fn submit_now(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
    named: Option<String>,
) -> Vec<Effect> {
    let image_paths: Vec<String> = action
        .param("imagePaths")
        .and_then(Value::as_array)
        .map(|paths| {
            paths
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    // A typed `/clear` waits for the next message, which sets it off (clear_arm.rs).
    if action.kind == ActionKind::Send {
        if let Some(effects) = crate::composer::clear_arm::intercept(
            state,
            context,
            text_param(action),
            &image_paths,
            draft_version(action),
            action.param("interrupt").and_then(Value::as_bool) == Some(true),
            action.param("clearArm").and_then(Value::as_bool) == Some(true),
        ) {
            return effects;
        }
    }
    // A new chat whose worktree tray says a worktree: its first message moves it there.
    if action.kind == ActionKind::Send {
        if let Some(effects) = crate::menus::draft_worktree::intercept_send(
            state,
            context,
            text_param(action),
            &image_paths,
        ) {
            let mut effects = effects;
            crate::menus::draft_worktree_along::name_version(&mut effects, draft_version(action));
            return effects;
        }
    }
    let interrupt = action.param("interrupt") == Some(&Value::Bool(true));
    let start_paused =
        action.kind == ActionKind::Queue && action.param("paused") == Some(&Value::Bool(true));
    if start_paused && !state.session.queue_paused {
        state
            .core
            .fail("Update Ghostex on this computer to stash messages.", None);
        return vec![crate::composer::send::submission_failed(
            SubmissionMode::Queue,
            text_param(action),
        )];
    }
    // A side chat message never reaches the main agent, and Resume or Send now on a stashed one
    // would take it there, so its words stay in the chat box. A picture still on its way may stand
    // before them, and the send reads the message without it.
    let (words, _) = crate::composer::upload_tokens::strip_upload_tokens(text_param(action));
    if start_paused && crate::composer::side_chat::starts_side_chat(state, &words) {
        return vec![
            Effect::Toast {
                level: "warning".to_string(),
                message: SIDE_CHAT_NOT_STASHED.to_string(),
            },
            crate::composer::send::submission_failed(SubmissionMode::Queue, text_param(action)),
        ];
    }
    let mode = match action.kind {
        ActionKind::Queue if start_paused => SubmissionMode::Queue,
        ActionKind::Queue if !crate::questions::model_switch::is_open(state) => {
            SubmissionMode::Queue
        }
        // Paused while it waited out its Unsend: it goes to the queue, never to the agent.
        _ if crate::composer::queue_early::holds(state, named.as_deref()) => SubmissionMode::Queue,
        ActionKind::Compact => SubmissionMode::Compact,
        _ if !interrupt
            && action.param("sendNow") != Some(&Value::Bool(true))
            && crate::composer::send::ordinary_send_queues(
                state,
                text_param(action),
                !image_paths.is_empty(),
            ) =>
        {
            SubmissionMode::Queue
        }
        _ => SubmissionMode::Send,
    };
    let effects = crate::composer::send::begin_with_pause(
        state,
        context,
        mode,
        text_param(action),
        draft_version(action),
        image_paths,
        interrupt,
        action
            .param("caret")
            .and_then(Value::as_u64)
            .map(|caret| caret as usize),
        named,
        start_paused,
    );
    // The first message has left the box: the worktree tray goes now, not when the agent
    // gets it (CDXC:Worktrees 2026-11-02 in menus/draft_worktree.rs). A send refused on
    // the spot comes straight back and left nothing.
    let refused = effects.iter().any(|effect| {
            matches!(effect, Effect::HostAction { action, .. } if action == "submissionFailed")
        });
    crate::menus::draft_worktree::note_first_message(state, !refused, &[]);
    effects
}

fn edit_draft(state: &mut ChatState, action: &UserAction, context: &ChatContext) -> Vec<Effect> {
    let text = text_param(action);
    let caret = action
        .param("caret")
        .and_then(Value::as_u64)
        .map(|caret| caret as usize);
    let prev_attachments = state.composer.draft_attachment_count;
    let prev_command = crate::composer::suggestions::composer_native_command(
        state.session.agent.as_deref(),
        &state.composer.text,
    );
    let prev_secret = state.composer.transport.set_draft
        && crate::composer::draft_sync::keeps_out_of_drafts(&state.composer.text);
    let had_trigger = caret.is_some()
        && (crate::composer::trigger::detect_composer_trigger(
            &state.composer.suggestions.text,
            Some(state.composer.suggestions.caret),
        )
        .is_some()
            || crate::composer::slash_commands::slash_query(&state.composer.suggestions.text)
                .is_some());

    if crate::composer::send::ordinary_send_queues(state, &state.composer.text, false)
        != crate::composer::send::ordinary_send_queues(state, text, false)
    {
        state.core.request_publish();
    }
    track_draft_attachments(state, text);
    crate::composer::draft_sync::edited(state, text, action.param("draftVersion"), context);
    let from_history = action.param("history") == Some(&Value::Bool(true));
    let history_changed = !from_history && state.composer.history.index.is_some();
    if !from_history {
        state.composer.history.reset_index();
    }
    // Typing stops the compact-before-sending countdown, so it never sends mid-edit.
    if state.composer.compact_prompt_open && text != state.composer.text {
        crate::composer::compact_prompt::hold(state);
    }
    state.composer.text = text.to_string();
    let closed_compact_prompt = state.composer.compact_prompt_open
        && text.trim().is_empty()
        && state.composer.pending_attachments == 0;
    if closed_compact_prompt {
        state.composer.compact_prompt_open = false;
        state.core.request_publish();
    }
    let mut boost_started = false;
    let mut selection_may_change_doc = false;
    if let Some(caret) = caret {
        boost_started = selection_changed(state, text, caret);
        let has_trigger = crate::composer::trigger::detect_composer_trigger(text, Some(caret))
            .is_some()
            || crate::composer::slash_commands::slash_query(text).is_some();
        let next_command = crate::composer::suggestions::composer_native_command(
            state.session.agent.as_deref(),
            text,
        );
        let next_secret = state.composer.transport.set_draft
            && crate::composer::draft_sync::keeps_out_of_drafts(text);
        selection_may_change_doc = had_trigger
            || has_trigger
            || boost_started
            || next_command != prev_command
            || next_secret != prev_secret
            || state.composer.draft_attachment_count != prev_attachments
            || state.composer.incoming_draft.is_some();
        if selection_may_change_doc {
            state.core.request_publish();
        }
    }
    let record = crate::composer::storage::StoredDraftRecord {
        text: text.to_string(),
        updated_at: Some(context.now_millis() as f64),
        version: action
            .param("draftVersion")
            .and_then(|value| serde_json::from_value(value.clone()).ok()),
        submitted: false,
        parked: false,
    };
    state.composer.version = record.version.clone();
    state.composer.stored_draft = Some(record.clone());
    // `if (!clearedError && !historyChanged) return;`: every keystroke writes the draft, and the
    // write answering is not on its own a reason to ship a snapshot.
    if !state.core.cleared_error
        && !history_changed
        && !closed_compact_prompt
        && !selection_may_change_doc
    {
        state.core.skip_closing_publish = true;
        if caret.is_some() && !state.composer.compact_prompt_open {
            state.core.skip_probe_if_unrequested = true;
        }
    }
    // Anything that could be part of a key is stored masked, so a long message survives a restart
    // without it (`secret_like::mask_key_fragments`).
    let stored = match crate::composer::secret_like::mask_key_fragments(text) {
        Some(masked) => crate::composer::storage::StoredDraftRecord {
            text: masked,
            ..record.clone()
        },
        None => record,
    };
    let mut effects = vec![Effect::WriteStorage {
        key: draft_key(state),
        value: Some(crate::composer::storage::encode_stored_draft(&stored)),
        durable: false,
    }];
    if boost_started {
        effects.extend(crate::extras::boosts::read_for_picker(state));
    }
    // A shared chat shows who is typing (Ghostex Collab).
    effects.extend(crate::extras::collab::typing(state, text, context));
    effects
}

fn save_draft(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    let content = string_param(action, "content");
    track_draft_attachments(state, content);
    // Text that looks like a key is never saved as a draft (`draft_sync::keeps_out_of_drafts`).
    if !state.composer.transport.set_draft
        || crate::composer::draft_sync::keeps_out_of_drafts(content)
        || crate::composer::kept_pictures::local_draft(state, content)
    {
        crate::composer::draft_sync::cancel_pending_push(state);
        return Vec::new();
    }
    // `pushDraft` folds `result.draft` back onto the synced draft, so the write needs an id of its
    // own to be settled by.
    let version = action.param("draftVersion").cloned().unwrap_or(Value::Null);
    vec![crate::composer::draft_sync::push(state, content, version)]
}

/// `recallHistory`: Up walks back through what this session has sent, Down walks forward.
///
/// CDXC:SessionChat 2026-09-22 WHY:
/// The ring is read lazily, on the FIRST Up with no entry showing, and the arm awaits that read
/// (`native-host.ts:1209`). `ComposerHistory::entries` had no writer at all until then, so Up and
/// Down did nothing and `historyActive` was permanently false.
fn recall_history(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    let up = action.param("direction").and_then(Value::as_str) == Some("up");
    if up && state.composer.history.index.is_none() {
        // CDXC:SessionChat 2026-11-14 DECISION: User: Up must not start history over text the user
        // wrote. Only an empty box starts a walk (a recalled entry already has an index), whatever
        // client asks, so a typed draft is never replaced.
        if !state.composer.text.trim().is_empty() {
            return Vec::new();
        }
        state.composer.history.loading = true;
        // Down past the newest entry gives this back (a draft Up started from at its start).
        state.composer.history.draft = state.composer.text.clone();
        return vec![Effect::ReadStorage {
            key: crate::composer::storage::composer_history_key(&state.identity.session_key),
        }];
    }
    apply_recall(state, up)
}

/// The half of the arm that runs once the ring is known.
pub(crate) fn apply_recall(state: &mut ChatState, up: bool) -> Vec<Effect> {
    let recalled = if up {
        state.composer.history.recall_previous()
    } else {
        state.composer.history.recall_next()
    };
    match recalled {
        Some(draft) => {
            selection_changed(state, &draft, draft.encode_utf16().count());
            // A recall closes every picker: the text was not typed, so nothing under the caret is
            // a mention the user is writing.
            let trigger = crate::composer::trigger::detect_composer_trigger(&draft, None);
            state.composer.suggestions.dismissed =
                crate::composer::suggestions::SuggestionDismissals {
                    slash: true,
                    skill: trigger.as_ref().is_some_and(|trigger| {
                        trigger.kind == crate::composer::trigger::TriggerKind::Skill
                    }),
                    file: trigger.as_ref().is_some_and(|trigger| {
                        trigger.kind == crate::composer::trigger::TriggerKind::Path
                    }),
                    session: trigger.as_ref().is_some_and(|trigger| {
                        trigger.kind == crate::composer::trigger::TriggerKind::Session
                    }),
                    message: trigger.as_ref().is_some_and(|trigger| {
                        trigger.kind == crate::composer::trigger::TriggerKind::Message
                    }),
                    boost: trigger.as_ref().is_some_and(|trigger| {
                        trigger.kind == crate::composer::trigger::TriggerKind::Boost
                    }),
                    pull_request: trigger.as_ref().is_some_and(|trigger| {
                        trigger.kind == crate::composer::trigger::TriggerKind::PullRequest
                    }),
                };
            vec![Effect::SetComposerText {
                content: draft,
                caret: None,
                from_history: true,
            }]
        }
        None => Vec::new(),
    }
}

/// A pill opens only when its destination is a local file, as React's composer did, or another
/// session; a web link pill is inert.
fn open_reference(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    let href = string_param(action, "href");
    // A board item shows on the board, as its pill does in the transcript.
    if let Some(item) = crate::extras::coordinator_board::board_item(href) {
        return crate::extras::coordinator_board::show_item(state, item);
    }
    // What a Reply in chat box answers, or a model picked in the `@` list: a label, never a
    // place to open.
    if crate::questions::answer_pills::parse_href(href).is_some()
        || crate::composer::model_mentions::is_model_href(href)
    {
        return Vec::new();
    }
    // A mention of another session switches to it, as its pill does in the transcript.
    if let Some(target) = ghostex_gx_protocol::parse_global_session_ref(href.trim()) {
        return vec![crate::transcript::actions::open_session_effect(
            state,
            target.project_id,
            target.session_id,
            target.server_id,
        )];
    }
    match classify_link_href(href) {
        LinkTarget::File(path) if crate::composer::links::private_secret_file(&path) => Vec::new(),
        LinkTarget::File(path) => {
            let position = file_position_from_href(href);
            vec![Effect::Open(crate::effect::OpenTarget::File {
                near: crate::transcript::touched_folders::near_folders_for(state, &path),
                path,
                line: position.map(|position| position.line),
                column: position.and_then(|position| position.column),
            })]
        }
        _ => Vec::new(),
    }
}

fn refresh_chrome(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    let session_id = action
        .param("sessionId")
        .map(|value| value.as_str().map(str::to_string));
    state.composer.chrome.begin_refresh(session_id);
    let prompts_request = state.core.allocate_request_id();
    let mut effects = vec![Effect::SendRpc {
        request_id: prompts_request,
        method: ChatRpcMethod::ListStashedPrompts,
        params: Box::new(json!({})),
    }];
    let note_request = state.composer.chrome.wants_note_read().then(|| {
        let request_id = state.core.allocate_request_id();
        effects.push(Effect::SendRpc {
            request_id,
            method: ChatRpcMethod::ReadSessionAgentNote,
            params: Box::new(json!({})),
        });
        request_id
    });
    state
        .composer
        .chrome
        .await_refresh(prompts_request, note_request);
    effects
}

fn stash(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    let text = text_param(action);
    if text.trim().is_empty() {
        return Vec::new();
    }
    state.composer.chrome.begin_refresh(None);
    vec![
        Effect::SendRpc {
            request_id: 0,
            method: ChatRpcMethod::SaveStashedPrompt,
            params: Box::new(json!({ "content": text })),
        },
        Effect::ClearComposerIfUnchanged {
            text: text.to_string(),
        },
    ]
}

fn restore_returned(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    let Some(returned) = action.param("returned") else {
        return Vec::new();
    };
    let Some(id) = returned.get("id").and_then(Value::as_str) else {
        return Vec::new();
    };
    let text = returned
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    state.composer.claiming_returned = Some((id.to_string(), text));
    vec![Effect::ReadStorage {
        key: crate::composer::storage::returned_prompts_key(),
    }]
}

fn apply_returned(action: &UserAction) -> Vec<Effect> {
    let text = text_param(action);
    let current = string_param(action, "current");
    let content = if current.contains(text) {
        current.to_string()
    } else {
        restore_undelivered_text(text, current)
    };
    vec![Effect::SetComposerText {
        content,
        caret: None,
        from_history: false,
    }]
}

/// `attachPaths`: the host picked files, so gxserver copies them in and hands back the references.
///
/// The arm counts the read, publishes so the composer spins at once, and resumes on the answer.
/// `settle_attachment_import` is its `try`/`finally`.
fn attach_paths(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    state.composer.pending_attachments += 1;
    // `publish(chat)` before the await: the spinner shows on this turn.
    state.core.request_publish();
    let request_id = state.core.allocate_request_id();
    state.composer.attachment_imports.push(request_id);
    crate::composer::attaching::import_started(state, request_id);
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::ImportNativeAttachments,
        params: Box::new(json!({ "paths": action.param("paths").cloned().unwrap_or(Value::Null) })),
    }]
}

fn attachments_finished(
    state: &mut ChatState,
    context: &ChatContext,
    action: &UserAction,
) -> Vec<Effect> {
    state.composer.pending_attachments = state.composer.pending_attachments.saturating_sub(1);
    // A send made while this was on its way takes it (composer/attaching.rs).
    if let Some(slot) = crate::composer::attaching::take_slot(state, action) {
        let paths: Vec<String> = action
            .param("paths")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let error = action.param("error").and_then(Value::as_str);
        if let Some(effects) =
            crate::composer::attaching::landed(state, context, &slot, &paths, error)
        {
            return effects;
        }
    }
    if let Some(error) = action.param("error").and_then(Value::as_str) {
        state.core.fail(error, None);
    }
    match action.param("paths").and_then(Value::as_array) {
        Some(paths) if !paths.is_empty() => vec![Effect::HostAction {
            action: "attachmentReferences".to_string(),
            params: Box::new(json!({ "paths": paths })),
        }],
        _ => Vec::new(),
    }
}

fn insert_attachments(action: &UserAction) -> Vec<Effect> {
    let paths: Vec<&str> = action
        .param("paths")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let edit = insert_path_references(
        text_param(action),
        &paths,
        usize_param(action, "start"),
        usize_param(action, "end"),
    );
    vec![Effect::SetComposerText {
        content: edit.text,
        caret: Some(edit.caret),
        from_history: false,
    }]
}

const SIDE_CHAT_NOT_STASHED: &str = "Side chats can't be stashed. Send the message instead.";

/// The chat box takes the text back, but the row's pictures are the queue's own copies.
pub(super) const PICTURES_NOT_EDITED: &str =
    "A message with pictures cannot be edited while it waits. Delete it and send it again.";

fn remove_queue(state: &mut ChatState, context: &ChatContext, action: &UserAction) -> Vec<Effect> {
    let prompt_id = string_param(action, "promptId");
    // Remove on a message that was not sent (`composer/delivery.rs`), or Edit as the phone sends
    // it (`edit: true`, the queue row's own way of moving a row's text back to the chat box).
    if crate::composer::delivery::is_unsent(prompt_id) {
        return if action.param("edit").and_then(Value::as_bool) == Some(true) {
            crate::composer::delivery::edit_unsent(state, context, prompt_id)
        } else {
            crate::composer::delivery::remove_unsent(state, context, prompt_id)
        };
    }
    // Cancel on a message this device keeps for an offline computer.
    if let Some(effects) = crate::session::computer::cancel_kept(state, context, prompt_id) {
        return effects;
    }
    // Cancel on a message held for an offline computer.
    if prompt_id.starts_with(crate::session::computer::HELD_PREFIX) {
        return crate::session::computer::cancel(state, prompt_id);
    }
    // The row already left (`settle_rows_gone_from_queue`): the card is all there is to remove.
    let row_left = !state
        .session
        .queue_prompts
        .iter()
        .flatten()
        .any(|row| row.get("id").and_then(Value::as_str) == Some(prompt_id));
    let left_words = row_left
        .then(|| {
            state
                .pending
                .sends
                .iter()
                .find(|entry| entry.queued_prompt_id.as_deref() == Some(prompt_id))
                .map(|entry| entry.text.clone())
        })
        .flatten();
    if let Some(words) = left_words {
        crate::session::sends::drop_queued_send(state, prompt_id);
        state.core.request_publish();
        // Edit on a message the chat never showed (`composer/delivery_card.rs`).
        return if action.param("edit") == Some(&Value::Bool(true)) {
            vec![crate::composer::send::submission_failed(
                crate::composer::submission::SubmissionMode::Queue,
                &crate::extras::reply_cards::for_editing(state, words),
            )]
        } else {
            Vec::new()
        };
    }
    let document = crate::composer::document::queue(state);
    let mut edit = None;
    if action.param("edit") == Some(&Value::Bool(true)) {
        // A startup send waiting for the agent is drawn in the transcript, not in the strip, so
        // its Edit reads the row from the daemon's whole queue (CDXC:SessionChat 2026-10-11 in
        // server/src/session_chat_send_wake.rs).
        let row = document
            .prompts
            .iter()
            .find(|prompt| prompt.id == prompt_id)
            .map(|row| (row.state.clone(), row.text.clone()))
            .or_else(|| {
                let row = state
                    .session
                    .queue_prompts
                    .as_deref()?
                    .iter()
                    .find(|row| row.get("id").and_then(Value::as_str) == Some(prompt_id))?;
                let field = |key: &str| row.get(key).and_then(Value::as_str).unwrap_or_default();
                Some((field("state").to_string(), field("text").to_string()))
            });
        let Some((row_state, row_text)) = row else {
            return Vec::new();
        };
        // One edit at a time: the one under way holds the only copy of its message.
        if !document.capabilities.can_edit
            || is_queue_row_busy(&row_state)
            || crate::composer::queue_early::editing(state)
        {
            return Vec::new();
        }
        // On an older gxserver that deletes queued image copies on remove, Editing a row carrying
        // `imagePaths` would lose the pictures. Newer gxservers (`queue_paused`) copy them into
        // `i/returned/<promptId>` and return their paths so `queue_edit::advance` restores them.
        let carries_images = !state.session.queue_paused
            && state.session.queue_prompts.as_deref().is_some_and(|queue| {
                queue.iter().any(|row| {
                    row.get("id").and_then(Value::as_str) == Some(prompt_id)
                        && row
                            .get("imagePaths")
                            .and_then(Value::as_array)
                            .is_some_and(|paths| !paths.is_empty())
                })
            });
        if carries_images {
            state.core.fail(PICTURES_NOT_EDITED, None);
            return Vec::new();
        }
        edit = Some(row_text);
    }
    let prompt_id = prompt_id.to_string();
    let effects = queue_rpc(
        state,
        ChatRpcMethod::RemoveSessionChatQueuedPrompt,
        // Queued suggestions that are edited go on in the chat box, not back to the Inbox.
        json!({ "promptId": prompt_id, "edit": edit.is_some() }),
        state.composer.transport.remove_queued_prompt,
        Some(prompt_id.clone()),
    );
    let sent = effects.first().and_then(|effect| match effect {
        Effect::SendRpc { request_id, .. } => Some(*request_id),
        _ => None,
    });
    match (edit, sent) {
        // Edit's row leaves with the answer that brings its words.
        (Some(original), Some(request_id)) => {
            crate::composer::queue_edit::begin(state, request_id, original);
            show_press(state, effects, |_| queue_press::take_back(&prompt_id))
        }
        _ => show_press(state, effects, |state| {
            queue_press::delete(state, &prompt_id)
        }),
    }
}

/// Takes a waiting message out of the queue, gone here at once and in every snapshot from before
/// gxserver's answer.
pub(crate) fn delete_waiting(state: &mut ChatState, prompt_id: &str) -> Vec<Effect> {
    let effects = queue_rpc(
        state,
        ChatRpcMethod::RemoveSessionChatQueuedPrompt,
        json!({ "promptId": prompt_id, "edit": false }),
        state.composer.transport.remove_queued_prompt,
        Some(prompt_id.to_string()),
    );
    show_press(state, effects, |state| {
        queue_press::delete(state, prompt_id)
    })
}

/// Draws a press on a waiting message at once, when its call went out.
fn show_press(
    state: &mut ChatState,
    effects: Vec<Effect>,
    press: impl FnOnce(&mut ChatState) -> QueuePress,
) -> Vec<Effect> {
    if !effects.is_empty() {
        let press = press(state);
        if let Some(mutation) = state.composer.queue_mutations.last_mut() {
            mutation.press = Some(press);
        }
        queue_press::show(state);
    }
    effects
}

/// The strip's own order, applied optimistically and then confirmed.
fn reorder_queue(state: &mut ChatState, visible: Vec<String>) -> Vec<Effect> {
    if !state.composer.transport.reorder_queue || state.session.queue_prompts.is_none() {
        state.core.fail("This session cannot queue prompts.", None);
        return Vec::new();
    }
    let known = (*state.session.queue_prompts).clone();
    if state.session.server_queue_prompts.is_none() {
        // What the answers of other presses are drawn onto meanwhile.
        state.session.server_queue_prompts = known;
    }
    let order = reorder_optimistically(state, &visible);
    let effects = queue_rpc(
        state,
        ChatRpcMethod::ReorderSessionChatQueue,
        json!({ "promptIds": order }),
        state.composer.transport.reorder_queue,
        None,
    );
    if let Some(mutation) = state.composer.queue_mutations.last_mut() {
        mutation.press = Some(queue_press::reorder(order));
    }
    effects
}

fn move_queue(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    let prompts = crate::composer::document::queue(state).prompts;
    let prompt_id = string_param(action, "promptId");
    let target_id = string_param(action, "targetId");
    let from = prompts.iter().position(|prompt| prompt.id == prompt_id);
    let to = prompts.iter().position(|prompt| prompt.id == target_id);
    let (Some(from), Some(to)) = (from, to) else {
        return Vec::new();
    };
    if is_queue_row_busy(&prompts[from].state) {
        return Vec::new();
    }
    let kinds: Vec<_> = (prompts.iter())
        .map(|prompt| queue_row_kind(&prompt.id, prompt.paused.value() == Some(&true)))
        .collect();
    let to = queue_drop_place(&kinds, from, to);
    if to == from {
        return Vec::new();
    }
    let order: Vec<String> = move_queue_row(&prompts, from as isize, to as isize)
        .into_iter()
        .map(|prompt| prompt.id)
        .filter(|id| !id.starts_with(crate::composer::document::QUEUEING_PROMPT_ID_PREFIX))
        .collect();
    reorder_queue(state, order)
}

/// A queue mutation, refused outright when the capability is off rather than calling an endpoint
/// that would answer 404.
///
/// Every mutation answers with the WHOLE authoritative queue, so an optimistic step that lost a
/// race self-corrects on the next answer instead of needing a rollback path (`queueMutation` in
/// `controller.ts`). The answer is adopted in `crate::composer::send::settle_queue_mutation`.
fn queue_rpc(
    state: &mut ChatState,
    method: ChatRpcMethod,
    params: Value,
    available: bool,
    removed: Option<String>,
) -> Vec<Effect> {
    if !available || state.session.queue_prompts.is_none() {
        state.core.fail("This session cannot queue prompts.", None);
        return Vec::new();
    }
    let request_id = state.core.allocate_request_id();
    state.composer.queue_mutations.push(QueueMutation {
        request_id,
        removed,
        press: None,
    });
    vec![Effect::SendRpc {
        request_id,
        method,
        params: Box::new(params),
    }]
}

/// The order the strip settles into before the answer lands.
///
/// `reorder` in `controller.ts` moves the rows itself first, because the drag must land where the
/// user dropped it rather than a round trip later, and the ids the strip shows are only the
/// VISIBLE ones: `sessionChatFullQueueOrder` folds them back into the whole queue.
fn reorder_optimistically(state: &mut ChatState, visible: &[String]) -> Vec<String> {
    let Some(queue) = (*state.session.queue_prompts).clone() else {
        return visible.to_vec();
    };
    let order = crate::session::startup_sends::full_queue_order(&queue, visible);
    let mut next = queue;
    for (target, id) in order.iter().enumerate() {
        let from = next
            .iter()
            .position(|prompt| prompt.get("id").and_then(Value::as_str) == Some(id.as_str()));
        if let Some(from) = from {
            next = move_queue_row(&next, from as isize, target as isize);
        }
    }
    *state.session.queue_prompts = Some(next);
    // `setQueuePrompts((current) => { let next = [...current]; ... })`: a copy either way.
    state.messages.new_composition_identity();
    order
}

fn toggle_note(state: &mut ChatState) -> Vec<Effect> {
    if state.composer.note.open {
        let effects = save_note(state);
        state.composer.note.open = false;
        return effects;
    }
    state.composer.note.open = true;
    state.composer.note.loading = true;
    state.composer.note.edited = false;
    // `publish(chat)` before the await: the sheet opens and spins on this turn.
    state.core.request_publish();
    let request_id = state.core.allocate_request_id();
    state.composer.note.read_request = Some(request_id);
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::ReadSessionAgentNote,
        params: Box::new(json!({})),
    }]
}

fn save_note(state: &mut ChatState) -> Vec<Effect> {
    match state.composer.note.begin_flush() {
        Some((_, next)) => {
            let request_id = state.core.allocate_request_id();
            vec![Effect::SendRpc {
                request_id,
                method: ChatRpcMethod::SaveSessionAgentNote,
                params: Box::new(json!({ "note": next })),
            }]
        }
        None => Vec::new(),
    }
}

/// The draft leaves with its pictures, and a refusal counts them again.
fn track_draft_attachments(state: &mut ChatState, text: &str) {
    state.composer.draft_attachment_count = composer_references(text)
        .into_iter()
        .filter(|reference| reference.kind == ReferenceKind::Image)
        .count() as u32;
}

fn draft_key(state: &ChatState) -> crate::event::StorageKey {
    crate::composer::storage::draft_key(&state.identity.session_key)
}

fn text_param(action: &UserAction) -> &str {
    string_param(action, "text")
}

fn string_param<'a>(action: &'a UserAction, name: &str) -> &'a str {
    action
        .param(name)
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn caret_param(action: &UserAction) -> usize {
    usize_param(action, "caret")
}

fn usize_param(action: &UserAction, name: &str) -> usize {
    action
        .param(name)
        .and_then(Value::as_u64)
        .unwrap_or_default() as usize
}
