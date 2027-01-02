//! Broadcast mode in the chat: each projected row's words are masked while it is on, so every
//! renderer (the desktop, the web build and the phone, which all draw this document) shows dots
//! where a key, an email, an IP or a private value was.
//!
//! CDXC:ScreenshotMode 2026-12-16 WHY:
//! The mask runs on the projected model, after the projection, not on the message before it: the message's own text feeds Copy (`copyText` and the other `copy*` keys), the agent's prompt and the actions (paths, links, ids), which keep the real text (Broadcast mode is display only). Only words a renderer draws are masked; ids, copy text, paths, links and action payloads are left alone. The key is part of every cache the rows are kept in (`ProjectedMessage::screen_mask`, `ProjectionInputs::screen_mask`), so turning the switch rebuilds the chat at once.
//! SEE-ALSO: packages/gx-chat-core/src/screen_mask/ (the detector), apps/desktop/src/app/screenshot_mode.rs (the switch), event.rs `ChatSettings::screenshot_mode` (how a host turns it on, the phone included).

use serde_json::Value;

use std::borrow::Cow;
use std::ops::Range;

use crate::screen_mask::{
    apply_spans, command_spans, known_values_generation, markdown_spans, mask_piece, MaskSpan,
    MaskStyle,
};
use crate::state::ChatState;
use crate::transcript::native_markdown::{NATIVE_IMAGE_OPEN, NATIVE_MARK};
use crate::transcript::run_command::{RUN_COMMAND_HREF_PREFIX, SHAPE_COMMAND_HREF_PREFIX};

/// `Some` (with the private values' generation) while Broadcast mode is on, which is what every
/// cached row is compared on.
pub fn mask_key(state: &ChatState) -> Option<u64> {
    state.core.screenshot_mode.then(known_values_generation)
}

/// Masks every drawn string of a projected row in place.
pub fn mask_model(model: &mut Value) {
    mask_value(model, None, &[]);
}

/// Where the real text of a masked `command` goes, for Copy and Paste.
///
/// CDXC:ScreenshotMode 2026-12-16 WHY: a command is drawn in many places (a work card's strip, the
/// Recent drawer's handled approvals, a running command's line, an approval row), so it is masked
/// like any drawn text. Keeping it real for the Copy button left those draws unmasked on every
/// client; the real text rides beside it instead, as a `copy*` key (never masked), and only while
/// the mask changed it. The Run button never reads either: it sends its own action.
pub const COPY_COMMAND_KEY: &str = "copyCommand";

/// [`mask_model`], leaving the values under `keep` as they are (a form's typed drafts and notes,
/// which seed the fields whose text is sent).
///
/// CDXC:ScreenshotMode 2026-12-16 WHY: these are kept only in the parts whose actions use them.
/// Kept everywhere, a shell card's command and a file-change card's folder (drawn, never run)
/// showed in full.
pub fn mask_model_keeping(model: &mut Value, keep: &[&str]) {
    mask_value(model, None, keep);
}

/// What one document kept between documents while Broadcast mode is on: each part as it was
/// built and as it was masked, by its wire name, so an unchanged part is not masked again and keeps
/// its allocation (the renderers compare shared parts by allocation and draw nothing again).
#[derive(Clone, Default)]
pub struct MaskedParts {
    parts: std::collections::HashMap<&'static str, std::sync::Arc<dyn std::any::Any + Send + Sync>>,
}

impl std::fmt::Debug for MaskedParts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MaskedParts")
            .field("parts", &self.parts.len())
            .finish()
    }
}

/// One part as it was built, as it was masked, and the real text of a part that is one string.
struct KeptPart<T> {
    from: T,
    masked: T,
    twin: Option<Value>,
}

/// Masks the whole document for drawing, by default, as the last step of assembling it: every
/// part, the work cards and dock and every row added to them included, each masked string with its
/// `real<Field>` twin beside it. Each field of the document is named here (the destructuring is
/// exhaustive, so a new field does not build until it is masked or set aside with its reason).
/// Inside a part, only the keys no renderer draws as words are kept: `kept_key`, typed action
/// objects, and the part's own [`part`] keeps (what the reader types, the picks a menu sends).
///
/// CDXC:ScreenshotMode 2026-12-18 WHY: the document used to list the parts to mask, and later it
/// masked the rest but took some parts out as "masked upstream"; both missed drawn words (the
/// queue, the Resources chart, rows the dock gains after it is built, a folded turn's read error).
/// Nothing is masked early now and nothing is exempted as already masked. A part that cannot be
/// read back masked is dropped (drawn empty), never sent as it was. Each part is masked again
/// only when it changed (`MaskedParts`), so a rebuild that moved nothing does no masking work.
pub fn mask_document(document: &mut crate::document::Document, kept: &mut MaskedParts) {
    let crate::document::Document {
        view,
        status,
        lifecycle,
        prompt,
        retired_async_question_ids,
        working,
        transcript_working,
        session_working,
        selected_options,
        terminal_notice,
        returned_prompt,
        terminal_activity,
        agent_fleet,
        agent_tasks,
        screen_probed,
        non_cli_mode,
        quote_pills,
        cloud_box_asleep,
        computer_notice,
        issue_link_base,
        agent,
        agent_session_id,
        available_agents,
        switchable_agents,
        run_location,
        worktree_tray,
        session_agent_id,
        error,
        has_more,
        earlier_page_cursor,
        loading_earlier,
        older_rows_owed,
        final_ids,
        answered_pages,
        page_answered_at,
        page_sent_at,
        page_answer,
        answers_below,
        withdrawn_pages,
        page_open_questions,
        later_questions,
        starred_pages,
        deferred_work,
        workflow_cards,
        gbot_card_states,
        queue,
        queue_take_back_ids,
        queue_take_back_busy,
        queue_take_back_hotkey,
        attaching_messages,
        unsending,
        draft,
        composer_placeholder,
        composer_next_message,
        draft_kept_on_device,
        hands_off: _,
        send_will_queue: _,
        send_blocked_reason,
        send_hold_reason,
        send_held,
        submissions_received,
        sends_taken,
        composer_overflow,
        composer_actions,
        composer_row,
        composer_chrome,
        composer_command,
        suggestions,
        history_active,
        pending_attachments,
        incoming_draft,
        saved_draft_pill,
        compact_before_send,
        clear_armed,
        native_switch,
        note,
        catch_up,
        files_links,
        sent_history,
        interaction,
        interrupt_toast,
        host_actions,
        side_chat,
        ghostex_skills,
        question_card,
        safety_stop,
        async_questions,
        question_forms,
        resource_modal,
        open_questions,
        notice_visible,
        send_failure_card_prompt_id,
        delivery_cards,
        notice_error,
        approval_pending,
        operation_error,
        operation_error_code,
        operation_error_resend,
        operation_error_card,
        option_labels,
        option_menus,
        session_options,
        model_menu_context,
        model_menu,
        model_provider,
        model_selection,
        option_dispatch_id,
        accounts,
        account_error,
        account_status,
        account_panel,
        account_switch_card,
        account_switch,
        pending_model_selection,
        model_hold_card,
        first_message_card,
        context_meter,
        context_editor,
        working_strip,
        terminal_tail,
        agent_fleet_strip,
        agent_tasks_panel,
        coordinator_threads_panel,
        coordinator_board,
        side_chats_panel,
        side_chat_of,
        secret_requests,
        can_attach_secret: _,
        composer_cards,
        coordinator_v2,
        coordinator_control,
        collab,
        relayed_approvals,
        approval_in_dock,
        inbox_reply_in_chat,
        answers_go_in_chat,
        answers_in_box,
        agent_message_bubbles,
        work_cards,
        work_ask_tags,
        work_dock,
        inbox_past,
        work_asks_settled,
        question_states,
        reply_cards,
        background_tasks_panel,
        chat_pills,
        view_chips,
        working_card,
        subagent,
        transcript_search,
        fork_branches,
        save_markdown,
        session_details,
        where_pill,
        boosts,
        chat_extension_slots,
        chat_extension_busy,
        chat_extension_undo,
        api_error_card,
        rewind,
        rewind_available,
        rewind_enabled,
        fork_from_message_available,
        saved_prompts,
        marked_heading_strength,
        chat_text_strength,
        chat_look,
        reply_sender,
        quiet_view,
        reply_folds,
        summary_mode,
        view_level,
        collapse_page_cards,
        verbose_override,
        simple_override,
        empty_state,
        new_session_welcome,
        chief_welcome,
        gbot_desk,
        loading_stage,
        loading_notice,
        transcript_skeleton,
        saved_copy,
        skills_loading,
        files_loading,
        read_aloud,
        announcement,
        extra,
    } = document;
    // Never drawn as words: switches, counts and sizes.
    let _ = (
        working,
        transcript_working,
        session_working,
        screen_probed,
        non_cli_mode,
        quote_pills,
        cloud_box_asleep,
        has_more,
        earlier_page_cursor,
        loading_earlier,
        older_rows_owed,
        draft_kept_on_device,
        submissions_received,
        history_active,
        pending_attachments,
        notice_visible,
        inbox_reply_in_chat,
        answers_go_in_chat,
        agent_message_bubbles,
        rewind_available,
        rewind_enabled,
        fork_from_message_available,
        marked_heading_strength,
        chat_text_strength,
        summary_mode,
        collapse_page_cards,
        verbose_override,
        simple_override,
        transcript_skeleton,
        skills_loading,
        files_loading,
    );
    // Ids and page lists the renderers match on.
    let _ = (
        reply_folds,
        answers_in_box,
        retired_async_question_ids,
        agent,
        agent_session_id,
        session_agent_id,
        final_ids,
        answered_pages,
        page_answered_at,
        page_sent_at,
        page_answer,
        answers_below,
        page_open_questions,
        later_questions,
        starred_pages,
        queue_take_back_ids,
        queue_take_back_busy,
        unsending,
        sends_taken,
        send_failure_card_prompt_id,
        model_provider,
        option_dispatch_id,
    );
    // What the reader types and edits, sent as it is (the chat box masks its own text as it draws it,
    // and the agent note is drawn masked by its renderer), and the fixed words and settings the
    // renderers compare.
    let _ = (
        status,
        issue_link_base,
        queue_take_back_hotkey,
        draft,
        composer_overflow,
        composer_command,
        incoming_draft,
        note,
        interaction,
        side_chat,
        operation_error_code,
        operation_error_resend,
        approval_in_dock,
        work_asks_settled,
        saved_prompts,
        chat_look,
        view_level,
        loading_stage,
    );
    let mut twins = Vec::new();
    part(kept, "view", &[], view, &mut twins);
    part(kept, "lifecycle", &[], lifecycle, &mut twins);
    part(kept, "prompt", &["drafts", "tool"], prompt, &mut twins);
    part(
        kept,
        "selectedOptions",
        &["value"],
        selected_options,
        &mut twins,
    );
    part(
        kept,
        "terminalNotice",
        &[
            "answer",
            "inputValue",
            "query",
            "input",
            "page",
            "detectedAt",
        ],
        terminal_notice,
        &mut twins,
    );
    part(kept, "returnedPrompt", &[], returned_prompt, &mut twins);
    part(kept, "terminalActivity", &[], terminal_activity, &mut twins);
    part(kept, "agentFleet", &[], agent_fleet, &mut twins);
    part(kept, "agentTasks", &[], agent_tasks, &mut twins);
    part(kept, "computerNotice", &[], computer_notice, &mut twins);
    part(kept, "availableAgents", &[], available_agents, &mut twins);
    part(kept, "switchableAgents", &[], switchable_agents, &mut twins);
    part(
        kept,
        "runLocation",
        &["selected", "runLocation"],
        run_location,
        &mut twins,
    );
    part(kept, "worktreeTray", &[], worktree_tray, &mut twins);
    part(kept, "error", &[], error, &mut twins);
    part(kept, "withdrawnPages", &[], withdrawn_pages, &mut twins);
    part(kept, "deferredWork", &[], deferred_work, &mut twins);
    part(kept, "workflowCards", &[], workflow_cards, &mut twins);
    part(
        kept,
        "gbotCardStates",
        &["pauseOp"],
        gbot_card_states,
        &mut twins,
    );
    part(kept, "queue", &[], queue, &mut twins);
    part(
        kept,
        "attachingMessages",
        &[],
        attaching_messages,
        &mut twins,
    );
    part(
        kept,
        "composerPlaceholder",
        &[],
        composer_placeholder,
        &mut twins,
    );
    part(
        kept,
        "composerNextMessage",
        &[],
        composer_next_message,
        &mut twins,
    );
    part(
        kept,
        "sendBlockedReason",
        &[],
        send_blocked_reason,
        &mut twins,
    );
    part(kept, "sendHoldReason", &[], send_hold_reason, &mut twins);
    part(kept, "sendHeld", &[], send_held, &mut twins);
    part(kept, "composerActions", &[], composer_actions, &mut twins);
    part(kept, "composerRow", &["folded"], composer_row, &mut twins);
    part(
        kept,
        "composerChrome",
        &["stashBadge"],
        composer_chrome,
        &mut twins,
    );
    part(kept, "suggestions", &[], suggestions, &mut twins);
    part(kept, "savedDraftPill", &[], saved_draft_pill, &mut twins);
    part(
        kept,
        "compactBeforeSend",
        &["choice"],
        compact_before_send,
        &mut twins,
    );
    part(kept, "clearArmed", &[], clear_armed, &mut twins);
    part(
        kept,
        "nativeSwitch",
        &["family", "agentName"],
        native_switch,
        &mut twins,
    );
    part(kept, "catchUp", &[], catch_up, &mut twins);
    part(kept, "filesLinks", &["query"], files_links, &mut twins);
    part(
        kept,
        "sentHistory",
        &["query", "draft"],
        sent_history,
        &mut twins,
    );
    part(kept, "interruptToast", &[], interrupt_toast, &mut twins);
    part(
        kept,
        "hostActions",
        &["hotkey", "group"],
        host_actions,
        &mut twins,
    );
    part(kept, "ghostexSkills", &["name"], ghostex_skills, &mut twins);
    part(kept, "questionCard", &["drafts"], question_card, &mut twins);
    part(kept, "safetyStop", &[], safety_stop, &mut twins);
    part(
        kept,
        "asyncQuestions",
        &["draft"],
        async_questions,
        &mut twins,
    );
    part(
        kept,
        "questionForms",
        &["drafts", "notes"],
        question_forms,
        &mut twins,
    );
    part(kept, "resourceModal", &[], resource_modal, &mut twins);
    part(
        kept,
        "openQuestions",
        &["newest", "target", "question", "filter"],
        open_questions,
        &mut twins,
    );
    part(kept, "deliveryCards", &[], delivery_cards, &mut twins);
    part(kept, "noticeError", &[], notice_error, &mut twins);
    part(
        kept,
        "approvalPending",
        &["card"],
        approval_pending,
        &mut twins,
    );
    part(kept, "operationError", &[], operation_error, &mut twins);
    part(
        kept,
        "operationErrorCard",
        &[],
        operation_error_card,
        &mut twins,
    );
    part(
        kept,
        "optionLabels",
        &["modeValue"],
        option_labels,
        &mut twins,
    );
    part(kept, "optionMenus", &[], option_menus, &mut twins);
    part(kept, "sessionOptions", &[], session_options, &mut twins);
    part(
        kept,
        "modelMenuContext",
        &[],
        model_menu_context,
        &mut twins,
    );
    part(
        kept,
        "modelMenu",
        &["query", "tab", "effort", "value"],
        model_menu,
        &mut twins,
    );
    part(kept, "modelSelection", &[], model_selection, &mut twins);
    part(kept, "accounts", &[], accounts, &mut twins);
    part(kept, "accountError", &[], account_error, &mut twins);
    part(kept, "accountStatus", &[], account_status, &mut twins);
    part(
        kept,
        "accountPanel",
        &["policy", "provider"],
        account_panel,
        &mut twins,
    );
    part(
        kept,
        "accountSwitchCard",
        &["provider"],
        account_switch_card,
        &mut twins,
    );
    part(kept, "accountSwitch", &[], account_switch, &mut twins);
    part(
        kept,
        "pendingModelSelection",
        &[],
        pending_model_selection,
        &mut twins,
    );
    part(kept, "modelHoldCard", &[], model_hold_card, &mut twins);
    part(
        kept,
        "firstMessageCard",
        &[],
        first_message_card,
        &mut twins,
    );
    part(kept, "contextMeter", &[], context_meter, &mut twins);
    part(kept, "contextEditor", &[], context_editor, &mut twins);
    part(kept, "workingStrip", &[], working_strip, &mut twins);
    part(
        kept,
        "terminalTail",
        &["readiness"],
        terminal_tail,
        &mut twins,
    );
    part(kept, "agentFleetStrip", &[], agent_fleet_strip, &mut twins);
    part(
        kept,
        "agentTasksPanel",
        &["group"],
        agent_tasks_panel,
        &mut twins,
    );
    part(
        kept,
        "coordinatorThreadsPanel",
        &["activeAt"],
        coordinator_threads_panel,
        &mut twins,
    );
    part(
        kept,
        "coordinatorBoard",
        &["mention", "reference"],
        coordinator_board,
        &mut twins,
    );
    part(kept, "sideChatsPanel", &[], side_chats_panel, &mut twins);
    part(kept, "sideChatOf", &[], side_chat_of, &mut twins);
    part(kept, "secretRequests", &[], secret_requests, &mut twins);
    part(kept, "composerCards", &[], composer_cards, &mut twins);
    part(kept, "coordinatorV2", &[], coordinator_v2, &mut twins);
    part(
        kept,
        "coordinatorControl",
        &[],
        coordinator_control,
        &mut twins,
    );
    part(kept, "collab", &[], collab, &mut twins);
    part(kept, "relayedApprovals", &[], relayed_approvals, &mut twins);
    part(
        kept,
        "workCards",
        &["mention", "reference"],
        work_cards,
        &mut twins,
    );
    part(kept, "workAskTags", &[], work_ask_tags, &mut twins);
    part(
        kept,
        "workDock",
        &["mention", "reference"],
        work_dock,
        &mut twins,
    );
    part(kept, "inboxPast", &["word"], inbox_past, &mut twins);
    part(kept, "questionStates", &[], question_states, &mut twins);
    part(kept, "replyCards", &[], reply_cards, &mut twins);
    part(
        kept,
        "backgroundTasksPanel",
        &[],
        background_tasks_panel,
        &mut twins,
    );
    part(
        kept,
        "chatPills",
        &["waiting", "count"],
        chat_pills,
        &mut twins,
    );
    part(kept, "viewChips", &[], view_chips, &mut twins);
    part(
        kept,
        "workingCard",
        &["pills", "labelKind"],
        working_card,
        &mut twins,
    );
    part(kept, "subagent", &[], subagent, &mut twins);
    part(
        kept,
        "transcriptSearch",
        &["query"],
        transcript_search,
        &mut twins,
    );
    part(kept, "forkBranches", &["dot"], fork_branches, &mut twins);
    part(
        kept,
        "saveMarkdown",
        &["folder", "fileName"],
        save_markdown,
        &mut twins,
    );
    part(kept, "sessionDetails", &[], session_details, &mut twins);
    part(kept, "wherePill", &[], where_pill, &mut twins);
    part(kept, "boosts", &["category"], boosts, &mut twins);
    part(
        kept,
        "chatExtensionSlots",
        &["extension"],
        chat_extension_slots,
        &mut twins,
    );
    part(
        kept,
        "chatExtensionBusy",
        &[],
        chat_extension_busy,
        &mut twins,
    );
    part(
        kept,
        "chatExtensionUndo",
        &[],
        chat_extension_undo,
        &mut twins,
    );
    part(kept, "apiErrorCard", &[], api_error_card, &mut twins);
    part(kept, "rewind", &[], rewind, &mut twins);
    part(kept, "replySender", &[], reply_sender, &mut twins);
    part(
        kept,
        "quietView",
        &["titleKind", "work", "cards"],
        quiet_view,
        &mut twins,
    );
    part(kept, "emptyState", &[], empty_state, &mut twins);
    part(
        kept,
        "newSessionWelcome",
        &[],
        new_session_welcome,
        &mut twins,
    );
    part(
        kept,
        "chiefWelcome",
        &["fill", "card"],
        chief_welcome,
        &mut twins,
    );
    part(
        kept,
        "gbotDesk",
        &["folder", "face", "colorHex"],
        gbot_desk,
        &mut twins,
    );
    part(kept, "loadingNotice", &[], loading_notice, &mut twins);
    part(kept, "savedCopy", &[], saved_copy, &mut twins);
    part(kept, "readAloud", &["autoReadHeld"], read_aloud, &mut twins);
    part(
        kept,
        "announcement",
        &["politeness"],
        announcement,
        &mut twins,
    );
    part(kept, "extra", &[], extra, &mut twins);
    for (twin, real) in twins {
        extra.entry(twin).or_insert(real);
    }
}

/// [`mask_document`]'s step for one part: the masked copy kept for it while it is unchanged, else
/// masked again through its wire shape.
fn part<T>(
    kept: &mut MaskedParts,
    name: &'static str,
    keep: &[&str],
    part: &mut T,
    twins: &mut Vec<(String, Value)>,
) where
    T: serde::Serialize
        + serde::de::DeserializeOwned
        + Clone
        + PartialEq
        + Default
        + Send
        + Sync
        + 'static,
{
    if let Some(hit) = kept
        .parts
        .get(name)
        .and_then(|hit| hit.downcast_ref::<KeptPart<T>>())
    {
        if hit.from == *part {
            *part = hit.masked.clone();
            if let Some(twin) = &hit.twin {
                twins.push((real_twin_key(name), twin.clone()));
            }
            return;
        }
    }
    let from = std::mem::take(part);
    let (masked, twin) = masked_part(&from, name, keep);
    *part = masked.clone();
    if let Some(twin) = &twin {
        twins.push((real_twin_key(name), twin.clone()));
    }
    kept.parts
        .insert(name, std::sync::Arc::new(KeptPart { from, masked, twin }));
}

/// `part` masked through its wire shape, with its real text when it is one string. A part that
/// cannot be written or read back is dropped (its empty value), so nothing private is drawn.
fn masked_part<T>(part: &T, name: &str, keep: &[&str]) -> (T, Option<Value>)
where
    T: serde::Serialize + serde::de::DeserializeOwned + Default,
{
    let Ok(mut value) = serde_json::to_value(part) else {
        return (T::default(), None);
    };
    let mut twin = None;
    match &mut value {
        Value::String(text) => {
            if let Cow::Owned(masked) = mask_field_text(command_field(None, name), text) {
                twin = Some(Value::String(std::mem::replace(text, masked)));
            }
        }
        _ => mask_value(&mut value, Some(name), keep),
    }
    match serde_json::from_value(value) {
        Ok(masked) => (masked, twin),
        Err(_) => (T::default(), None),
    }
}

/// The key a masked field's real text rides under: `copyCommand` for `command` (the name the
/// contract gave it first), `real<Field>` for every other field (`text` → `realText`).
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: Broadcast mode is display only (OrcDev's decision: Copy
/// copies the real text, agents get the real text), but the renderers act on the same strings they
/// draw: a shell card copies its `fullCommand`, a plan card its text, a reply's code block its
/// code. So wherever the mask changes a string (or a list of strings), the real value rides beside
/// it under this key, which is never masked (`kept_key`): a renderer draws the field and acts on
/// its twin. A piece cut out of a drawn field (a code block, a table, a selection) is found in the
/// twin of that same field only, by structure or position (`real_selection.rs`), never by looking
/// its masked text up anywhere else.
pub fn real_twin_key(key: &str) -> String {
    if key == "command" {
        return COPY_COMMAND_KEY.to_string();
    }
    let mut chars = key.chars();
    match chars.next() {
        Some(first) => format!("real{}{}", first.to_ascii_uppercase(), chars.as_str()),
        None => "real".to_string(),
    }
}

/// A twin made by [`real_twin_key`] (`realText`, not a word such as `really`).
fn is_real_twin(key: &str) -> bool {
    key.strip_prefix("real")
        .and_then(|rest| rest.chars().next())
        .is_some_and(|first| first.is_ascii_uppercase())
}

fn mask_value(value: &mut Value, key: Option<&str>, keep: &[&str]) {
    match value {
        Value::String(text) => {
            if key.is_some_and(kept_key) {
                return;
            }
            if let Cow::Owned(masked) =
                mask_field_text(key.is_some_and(|key| command_field(None, key)), text)
            {
                *text = masked;
            }
        }
        Value::Array(items) => {
            for item in items {
                mask_value(item, key, keep);
            }
        }
        Value::Object(entries) => {
            if is_display(entries) {
                mask_display(entries, key.is_some_and(|key| command_field(None, key)));
                return;
            }
            let command_input = holds_command_input(entries);
            let message_text = entries.contains_key("markdownReferences");
            let marked_body = holds_marked_body(entries);
            let mut twins: Vec<(String, Value)> = Vec::new();
            for (name, entry) in entries.iter_mut() {
                if is_action_payload(name, entry) {
                    continue;
                }
                if keep.contains(&name.as_str()) {
                    continue;
                }
                // A kept name keeps its words; an object under it (an error card's `status`
                // with its label) is still walked.
                if kept_key(name) && !holds_objects(entry) {
                    continue;
                }
                match entry {
                    Value::String(text) => {
                        let command = command_field(Some(command_input), name);
                        let masked = if marked_field(name, message_text, marked_body) {
                            mask_marked_text(text)
                        } else {
                            mask_field_text(command, text)
                        };
                        if let Cow::Owned(masked) = masked {
                            let real = std::mem::replace(text, masked);
                            twins.push((real_twin_key(name), Value::String(real)));
                        }
                    }
                    Value::Array(items) if items.iter().all(Value::is_string) => {
                        let real = items.clone();
                        let mut changed = false;
                        for item in items.iter_mut() {
                            if let Value::String(text) = item {
                                let command = command_field(Some(command_input), name);
                                if let Cow::Owned(masked) = mask_field_text(command, text) {
                                    *text = masked;
                                    changed = true;
                                }
                            }
                        }
                        if changed {
                            twins.push((real_twin_key(name), Value::Array(real)));
                        }
                    }
                    _ => mask_value(entry, Some(name), keep),
                }
            }
            for (twin, real) in twins {
                entries.entry(twin).or_insert(real);
            }
        }
        _ => {}
    }
}

/// An object, or a list holding one.
fn holds_objects(entry: &Value) -> bool {
    match entry {
        Value::Object(_) => true,
        Value::Array(items) => items.iter().any(holds_objects),
        _ => false,
    }
}

/// An action's payload, sent back to the core or the host and never drawn: an `action` or
/// `payload` object, and a `command` object that names what it does (`type`).
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: every object under `command` used to be skipped, which also
/// skipped what a card draws under that name (`approvalDisplay.command`, an approval's command as
/// text runs). A command an action sends always carries its `type`.
fn is_action_payload(name: &str, entry: &Value) -> bool {
    match name {
        "action" | "payload" => entry.is_object(),
        // An approval card's `approvalWhy` names its presses (questions/approval_why.rs).
        "command" | "stopCommand" | "confirmCommand" | "cancelCommand" | "settingsCommand" => {
            entry.get("type").is_some_and(Value::is_string)
        }
        _ => false,
    }
}

/// The drawn runs of a text with hidden characters shown (`questions::approval_text::ApprovalDisplay`:
/// an approval's command, path, reason, a dialog's body), wherever it sits in the document.
pub fn is_display(entries: &serde_json::Map<String, Value>) -> bool {
    entries.get("full").is_some_and(Value::is_array)
        && entries.get("fullText").is_some_and(Value::is_string)
}

/// Masks a display's runs as parts of its whole text: the masks are found on `fullText` and each
/// run of `full` takes its part of them; the shortened `short` and `compact` take the start's part
/// from the front of the text and the end's from its back ([`mask_shortened`]); the flattened
/// `previewText` is built again from the masked runs.
fn mask_display(entries: &mut serde_json::Map<String, Value>, command: bool) {
    let full_text = entries
        .get("fullText")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let spans = if command {
        command_spans(&full_text)
    } else {
        chat_spans(&full_text)
    };
    if spans.is_empty() {
        return;
    }
    let style = MaskStyle::Fixed;
    let masked_full_text = apply_spans(&full_text, &spans, style);
    if let Some(Value::Array(runs)) = entries.get_mut("full") {
        let mut at = 0;
        for run in runs.iter_mut() {
            let Some(text) = run.get("text").and_then(Value::as_str).map(str::to_string) else {
                continue;
            };
            if full_text.get(at..at + text.len()) == Some(text.as_str()) {
                if let Cow::Owned(masked) = mask_piece(&spans, at, &text, style) {
                    run["text"] = Value::String(masked);
                }
            } else {
                // Not where the whole text has it: no words of it are drawn.
                run["text"] = Value::String(whole_mask(&text, &spans, style));
            }
            at += text.len();
        }
    }
    for field in ["short", "compact"] {
        if let Some(Value::Array(runs)) = entries.get_mut(field) {
            mask_shortened(runs, &full_text, &spans, style);
        }
    }
    let preview = match entries.get("short").and_then(Value::as_array) {
        Some(runs) => runs
            .iter()
            .filter_map(|run| run.get("text").and_then(Value::as_str))
            .collect::<String>(),
        None => masked_full_text.clone(),
    };
    entries.insert("previewText".to_string(), Value::String(preview));
    entries.insert("fullText".to_string(), Value::String(masked_full_text));
}

/// A shortened display's runs (start, gap, end): the runs that read as the front of `full_text`
/// take their part of its masks from there and the runs that read as its back from there. The
/// shortener adds a space or a line break beside its gap, which is let through. When any run with
/// words is neither front nor back, the whole shortened text is masked, gap included.
///
/// CDXC:ScreenshotMode 2026-12-18 WHY: a run that could not be placed used to be masked as text of
/// its own; the end of a key cut at the gap has no prefix the detector knows, so its tail half was
/// drawn as it is. Placing a run is now all or nothing, and nothing placed draws no words.
fn mask_shortened(runs: &mut [Value], full_text: &str, spans: &[MaskSpan], style: MaskStyle) {
    let texts: Vec<String> = runs
        .iter()
        .map(|run| {
            run.get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    let is_gap = |index: usize| runs[index].get("kind").and_then(Value::as_str) == Some("gap");
    // Where each placed run's words start in `full_text`, and the words (without the
    // shortener's own space or line break).
    let mut placed: Vec<Option<(usize, Range<usize>)>> = vec![None; runs.len()];
    let mut front = 0;
    let mut first_unplaced = runs.len();
    for (index, text) in texts.iter().enumerate() {
        if is_gap(index) {
            first_unplaced = index;
            break;
        }
        if full_text.get(front..front + text.len()) == Some(text.as_str()) {
            placed[index] = Some((front, 0..text.len()));
            front += text.len();
            continue;
        }
        let words = text.trim_end();
        if !words.is_empty() && full_text.get(front..front + words.len()) == Some(words) {
            placed[index] = Some((front, 0..words.len()));
            front += words.len();
        }
        first_unplaced = index + 1;
        break;
    }
    let mut back = full_text.len();
    for index in (first_unplaced..runs.len()).rev() {
        if is_gap(index) {
            break;
        }
        let text = &texts[index];
        if let Some(start) = back
            .checked_sub(text.len())
            .filter(|start| *start >= front && full_text.get(*start..back) == Some(text.as_str()))
        {
            placed[index] = Some((start, 0..text.len()));
            back = start;
            continue;
        }
        let words = text.trim_start();
        if let Some(start) = back
            .checked_sub(words.len())
            .filter(|start| *start >= front && !words.is_empty())
            .filter(|start| full_text.get(*start..back) == Some(words))
        {
            placed[index] = Some((start, text.len() - words.len()..text.len()));
        }
        break;
    }
    let aligned = (0..runs.len())
        .all(|index| placed[index].is_some() || is_gap(index) || texts[index].trim().is_empty());
    for (index, run) in runs.iter_mut().enumerate() {
        let text = &texts[index];
        let masked = if !aligned {
            Some(whole_mask(text, spans, style))
        } else {
            placed[index].clone().and_then(|(at, words)| {
                match mask_piece(spans, at, &text[words.clone()], style) {
                    Cow::Owned(masked) => Some(format!(
                        "{}{masked}{}",
                        &text[..words.start],
                        &text[words.end..]
                    )),
                    Cow::Borrowed(_) => None,
                }
            })
        };
        if let Some(masked) = masked {
            run["text"] = Value::String(masked);
        }
    }
}

/// `text` drawn as one mask, for a run whose place in the whole text is not known.
fn whole_mask(text: &str, spans: &[MaskSpan], style: MaskStyle) -> String {
    let Some(kind) = spans.first().map(|span| span.kind) else {
        return text.to_string();
    };
    if text.trim().is_empty() {
        return text.to_string();
    }
    apply_spans(
        text,
        &[MaskSpan {
            start: 0,
            end: text.len(),
            keep: 0,
            kind,
        }],
        style,
    )
}

/// The masks of a chat string: the screen detector's, without the parts no renderer draws and
/// whose text an action runs (an inline command's `ghostex-run:` address, a fence header's `run`).
///
/// CDXC:ScreenshotMode 2026-12-19 WHY: a fence header's `href` (the file Open file opens) is masked like any text again. Keeping it real let any string holding a `NATIVE_MARK` and `{"href":"…"}` (raw tool output, which no Markdown pass cleans) draw a key whole (17 Dec review of #1771). Open file reads the same block's header from the field's real twin instead (`real_selection::real_code_block_info`).
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: Run in terminal, Paste in terminal and an inline command's
/// Copy act on those addresses, and the label the reader sees is masked on its own. Masking the
/// addresses too made each renderer turn dots back into a command by looking the masked text up
/// in every string the core had masked, which could hand one message's key to another. They are
/// action payloads, like a card's `command` object, so they keep the real command.
pub fn chat_spans(text: &str) -> Vec<MaskSpan> {
    spans_outside(text, action_ranges)
}

/// [`chat_spans`] of a field [`marked_field`] names, without its pictures' addresses either.
fn marked_spans(text: &str) -> Vec<MaskSpan> {
    spans_outside(text, |text| {
        let mut kept = action_ranges(text);
        kept.extend(picture_address_ranges(text));
        kept.sort_by_key(|range| range.start);
        kept
    })
}

fn spans_outside(text: &str, kept: impl Fn(&str) -> Vec<Range<usize>>) -> Vec<MaskSpan> {
    // Read as Markdown, so markup that splits a value does not hide it (`screen_mask/markup.rs`).
    let spans = markdown_spans(text);
    if spans.is_empty() {
        return spans;
    }
    let kept = kept(text);
    if kept.is_empty() {
        return spans;
    }
    let mut out = Vec::with_capacity(spans.len());
    // Both are in order, so each span looks only at the ranges from the first one not before it.
    let mut first = 0;
    for span in spans {
        while kept.get(first).is_some_and(|range| range.end <= span.start) {
            first += 1;
        }
        let mut start = span.start;
        let mut keep = span.keep;
        for range in kept[first..]
            .iter()
            .take_while(|range| range.start < span.end)
        {
            if range.start > start {
                out.push(MaskSpan {
                    start,
                    end: range.start,
                    keep: keep.min(range.start - start),
                    kind: span.kind,
                });
            }
            start = start.max(range.end);
            keep = 0;
        }
        if start < span.end {
            out.push(MaskSpan {
                start,
                keep,
                ..span
            });
        }
    }
    out
}

/// A card field masked for drawing: a command ([`command_field`]) read as code a shell runs,
/// anything else as chat.
fn mask_field_text(command: bool, text: &str) -> Cow<'_, str> {
    if command {
        return mask_command_text(text);
    }
    // A waiting message draws gxserver's sentence in many places (its row, its bubble's card, an
    // answered question), and no known value holds the name of an account that is gone.
    match crate::questions::removed_account::unnamed_sentence(text) {
        Some(unnamed) => Cow::Owned(mask_chat_text(&unnamed).into_owned()),
        None => mask_chat_text(text),
    }
}

/// The flag an open tool row sets when its `input` is a command line
/// (`transcript_rows::tool_detail`), so the row's input is masked as one.
pub const COMMAND_INPUT_KEY: &str = "inputIsCommand";

/// Whether an object's `input` is a command line ([`COMMAND_INPUT_KEY`]).
pub(crate) fn holds_command_input(entries: &serde_json::Map<String, Value>) -> bool {
    entries.get(COMMAND_INPUT_KEY).and_then(Value::as_bool) == Some(true)
}

/// Whether field `key` draws a command, the one place every masking path asks: a shell card's
/// `command`, `fullCommand` and `commandBody`, an approval's `command`, `commandDisplay` and
/// `commandPreview` (dock approvals, a hook approval's `approvalDisplay.command`), a permission
/// or relayed approval's `code`, `codeDisplay` and `codePreview`, a Needs you `command`, and an
/// open tool row's `input` when `command_input` (its object holds [`COMMAND_INPUT_KEY`]).
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: A command was read as chat prose, where `;` and quotes do
/// not end a word, so `curl …?code=val123;./deploy` hid `;./deploy` in a shell card, then (tenth
/// review) in an approval the user was about to accept, a permission card and a Bash tool row,
/// while Run, Copy and Accept act on the whole command. Fixing each surface in turn kept missing
/// one, so every surface that draws a command is named here and masked with
/// `screen_mask::command_spans` (runnable rules).
pub(crate) fn command_field(command_input: Option<bool>, key: &str) -> bool {
    matches!(
        key,
        "command"
            | "fullCommand"
            | "commandBody"
            | "commandDisplay"
            | "commandPreview"
            | "code"
            | "codeDisplay"
            | "codePreview"
    ) || (key == "input" && command_input == Some(true))
}

/// A shell command masked for drawing ([`command_spans`], fixed-width masks). Borrowed when
/// nothing is masked.
pub fn mask_command_text(text: &str) -> Cow<'_, str> {
    let spans = command_spans(text);
    if spans.is_empty() {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(apply_spans(text, &spans, MaskStyle::Fixed))
    }
}

/// A chat string masked for drawing ([`chat_spans`], fixed-width masks). Borrowed when nothing is
/// masked.
pub fn mask_chat_text(text: &str) -> Cow<'_, str> {
    let spans = chat_spans(text);
    if spans.is_empty() {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(apply_spans(text, &spans, MaskStyle::Fixed))
    }
}

/// A field `native_markdown` wrote, masked for drawing with its pictures' addresses left real
/// ([`marked_field`]). Borrowed when nothing is masked.
fn mask_marked_text(text: &str) -> Cow<'_, str> {
    let spans = marked_spans(text);
    if spans.is_empty() {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(apply_spans(text, &spans, MaskStyle::Fixed))
    }
}

/// The flag an object sets when its `body` went through `native_markdown` (a held Collab message,
/// `dock_stack::held_body`); every other `body` is somebody's raw text.
pub const MARKED_BODY_KEY: &str = "bodyIsMarked";

fn holds_marked_body(entries: &serde_json::Map<String, Value>) -> bool {
    entries.get(MARKED_BODY_KEY).and_then(Value::as_bool) == Some(true)
}

/// Whether field `name` holds Markdown `native_markdown` wrote, whose picture marks are the
/// core's own: a `…Markdown` field, a projected message's `text` and `collapsedText` (its object
/// carries `markdownReferences`, `message_text`), and a `body` flagged [`MARKED_BODY_KEY`].
///
/// CDXC:ScreenshotMode 2026-12-23 WHY: a picture's address sits in its mark inside the text
/// (`native_markdown::image_mark`), so hiding the home folder and the user name in the text hid
/// them there too: the renderers then read `~/…` or `/home/•••/…`, and every picture written into
/// a message showed as "Image not found. The file was moved or deleted." while Broadcast mode was
/// on. The address loads the picture and is never drawn from the text (the preview's card masks
/// the one it shows), so it stays real like an `images` entry's `path`; the picture's words are
/// still masked. Only in these fields: raw text (a tool's output) can hold a mark somebody wrote,
/// drawn as it is, while `native_markdown` drops those before it writes its own.
fn marked_field(name: &str, message_text: bool, marked_body: bool) -> bool {
    name == "markdown"
        || name.ends_with("Markdown")
        || (message_text && matches!(name, "text" | "collapsedText"))
        || (marked_body && name == "body")
}

/// Where the addresses of the pictures marked into `text` sit: the `path`, `url` and `copyPath`
/// values of each picture mark's JSON (`native_markdown::image_mark`).
fn picture_address_ranges(text: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find(NATIVE_IMAGE_OPEN) {
        let start = from + at + NATIVE_IMAGE_OPEN.len();
        let Some(len) = text[start..].find(NATIVE_MARK) else {
            break;
        };
        let json = &text[start..start + len];
        from = start + len + NATIVE_MARK.len_utf8();
        let Ok(Value::Object(mark)) = serde_json::from_str::<Value>(json) else {
            continue;
        };
        for key in ["path", "url", "copyPath"] {
            let Some(address) = mark
                .get(key)
                .and_then(Value::as_str)
                .filter(|address| !address.is_empty())
            else {
                continue;
            };
            // Found as it was written, key and value together: a quote inside a value is escaped,
            // so no label can hold this text.
            let written = format!("\"{key}\":{}", Value::from(address));
            if let Some(found) = json.find(&written) {
                let end = start + found + written.len() - 1;
                ranges.push(start + found + key.len() + 4..end);
            }
        }
    }
    ranges
}

/// Where the commands a reply's Markdown carries for its buttons sit: the address of each
/// `[label](ghostex-run:…)` link and the `run` of each fence header the core wrote
/// (`native_markdown::fence_header`, a `NATIVE_MARK` and its JSON on the fence line).
fn action_ranges(text: &str) -> Vec<Range<usize>> {
    fn encoded(text: &str, start: usize) -> Range<usize> {
        let len = text[start..]
            .bytes()
            .take_while(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'%')
            })
            .count();
        start..start + len
    }
    let mut ranges = Vec::new();
    for prefix in [RUN_COMMAND_HREF_PREFIX, SHAPE_COMMAND_HREF_PREFIX] {
        let opener = format!("]({prefix}");
        for (at, _) in text.match_indices(&opener) {
            ranges.push(encoded(text, at + opener.len()));
        }
    }
    const RUN_KEY: &str = "\"run\":\"";
    for (at, _) in text.match_indices(NATIVE_MARK) {
        let header_start = at + NATIVE_MARK.len_utf8();
        let header = &text[header_start..];
        if !header.starts_with('{') {
            continue;
        }
        let header = &header[..header.find('\n').unwrap_or(header.len())];
        if let Some(run) = header.find(RUN_KEY) {
            ranges.push(encoded(text, header_start + run + RUN_KEY.len()));
        }
    }
    ranges.sort_by_key(|range| range.start);
    ranges
}

/// A key whose strings no renderer draws as words ([`kept_key`]), so a selection is never cut out
/// of them.
pub fn is_kept_string_key(key: &str) -> bool {
    kept_key(key)
}

/// Keys whose strings are not drawn as words: ids, copy text, paths, links, kinds and styles.
fn kept_key(key: &str) -> bool {
    key == "id"
        || is_real_twin(key)
        || key.ends_with("Icon")
        || key.ends_with("Id")
        || key.ends_with("Ids")
        || key.starts_with("copy")
        || matches!(
            key,
            "path"
                // A message's reference (Copy reference, Reference in chat): put in the clipboard
                // or the chat box, never drawn.
                | "referenceLink"
                | "referencePill"
                | "filePath"
                | "absolutePath"
                | "url"
                | "href"
                | "src"
                | "kind"
                | "type"
                | "role"
                | "icon"
                | "iconPath"
                | "tone"
                | "status"
                | "state"
                | "agent"
                | "language"
                | "lang"
                | "digest"
                | "hash"
                | "key"
                // The worktree a draft starts in: compared and sent back, never drawn.
                | "worktreeKey"
                | "time"
                | "timestamp"
                | "createdAt"
                | "updatedAt"
                | "color"
                // Fixed words a renderer compares or sends (`dialogAction`, a Reconnect action, a
                // card's stage and phase), never private text.
                | "action"
                | "actions"
                | "phase"
                | "stage"
                | "mode"
                | "selector"
                | "transport"
        )
}
