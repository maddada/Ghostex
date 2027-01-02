//! Needs you to-dos for any session (`ghostex needs-you`): a step only the user can do (a sudo
//! command, a tap on the phone, a sign-in, a check by eye) as a lasting row above the chat box with
//! a Done button, numbered with the session's own Q tags.
//!
//! CDXC:SessionChat 2026-11-16 DECISION:
//! User, after asking an ordinary session to "always, in this kind of case, put a needs you work
//! item for me so I can do it", on the options page (docs/2026-11-15/needs-you-sessions), Q59 "B.
//! A to-do any session can add": `ghostex needs-you add "<what>" [--detail] [--command] [--answer
//! …]`, plus `list`, `done Q<n>` (the agent saw it happen) and `drop Q<n>`, numbered with the
//! session's own Q tags so a to-do and a question never share a number. The to-do shows as a row
//! in that session's dock above the chat box, stays until the user presses Done or the agent
//! clears it, and survives a cleared chat (it lives in the session's record, not its transcript).
//! A command shows as a chip the user clicks to copy. Q65 "no list across sessions for now" ended
//! on 2026-12-23 with the Inbox of every project (server/src/inbox_list).
//! SEE-ALSO: packages/gx-chat-core/src/extras/needs_you.rs (the dock rows),
//! apps/desktop/src/app/native_chat/work_cards/ and apps/mobile/app/src/chat/native/cards/WorkCards.tsx
//! (the rows' command chip), server/src/ghostex_cli/needs_you.rs (the verbs),
//! server/src/agents/ghostex_note.rs (`NEEDS_YOU_NOTE`).

mod answer_details;
mod api;
pub(crate) mod connect;
mod connect_watch;
mod merge_asks;
mod news;
mod recent_reply;
mod review;
mod review_old;
mod runner;
mod store;
mod suggestion_answers;
mod suggestion_cards;
mod suggestion_likeness;
mod suggestion_lines;
mod suggestion_pool;
mod suggestion_queue;
mod suggestion_rater;
mod suggestions;
mod thread;
pub(crate) mod window;

/// User-visible name of the group for items awaiting user action (one constant per codebase).
pub(crate) const ASKS_GROUP_NAME: &str = "Pings";
/// Full name of the Inbox dock in tooltips and notifications.
pub(crate) const INBOX_FULL_NAME: &str = "Session Inbox";

pub(crate) use answer_details::checked_answer_details;
pub use api::SESSION_NEEDS_YOU_ENDPOINT;
pub(crate) use api::{
    add_auto_status_note_with_extras, add_checked, add_ghostex_item, add_ghostex_question,
    add_ghostex_question_item, add_question_item, changed as notify_changed,
    changed_without_delta as notify_changed_without_delta, drop_ghostex_item, ghostex_item_open,
    handle_needs_you_request_with_window, highest_tag, hold_tags, hold_tags_locked,
    insert_needs_you, needs_you_identity, rate_suggestion, remind_of, reports_to, require_writer,
    reserve_tag, reserve_tag_in_tx, route_board_answer, settle_chat_answers,
    settle_done_statuses_for_page, todo_pill_answers, todo_question, todo_tag_state, todo_tags,
    turn_ended, update_ghostex_item, update_ghostex_question, withdraw_todos_with, GhostexQuestion,
    StatusNoteExtras,
};
pub(crate) use connect_watch::start as start_connect_watch;
pub(crate) use news::{is_filed, News, Stands, AUTO_CLOSED};
pub use review::what_to_check as review_what_to_check;
pub(crate) use review::{
    is_approval_message, note_opened as note_review_opened, resume as resume_approvals,
    settle_pull_requests as settle_review_pull_requests,
    watched_pull_requests as watched_review_pull_requests,
};
pub(crate) use runner::{command_runs, finish_elsewhere, handle_board_command_op};
pub(crate) use store::NewItem;
pub(crate) use store::{
    command_refusal, had_open_since as had_open_todo_since, has_any, is_snooze_active,
    is_status_reference, open_count, open_or_recent_todo_tags, open_tags, paste_refusal,
    snooze_end_iso, snooze_ended, waiting_items as waiting_todos, write as write_record,
    write_lock, NeedsYouItem, NeedsYouRecord, StatusAction, StatusNote, REMINDER_KIND, RUNTIME_KEY,
};
pub(crate) use suggestion_answers::resume as resume_suggestion_answers;
pub(crate) use suggestion_cards::Report as SuggestionReport;
pub(crate) use suggestion_lines::note_report as note_report_suggestions;
pub(crate) use suggestion_queue::{
    entry_left as queued_entry_left, follow_entry as follow_queued_entry, names_queued_suggestion,
    queue_edited_suggestion, queued_request, remove_queued_entry, sent_from_chat_box,
    settle_entry as settle_queued_entry, split_shared_rows, EntryLeaves,
};
pub(crate) use thread::{
    add_for_thread_with, coordinator_of, forward_answer, thread_ask_of, ThreadAsk, ThreadAskOptions,
};
pub(crate) use window::{clear_closed_window_target, resolve_http_window_for_request};
