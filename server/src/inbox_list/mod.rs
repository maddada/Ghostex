//! The Inbox of every project on this computer: what waits for the user in every chat, in one list
//! grouped by project (`/api/readInbox`), and what a click on it does (`/api/updateInbox`).
//!
//! Every client shows the same list, so it is made here once: [`read`] looks over the sessions,
//! reads a chat only when something it lists may have changed, and gx-chat-core says what is in it
//! (`ghostex_gx_chat_core::headless`), exactly as that chat's own Inbox does. [`watch`] keeps it
//! current while a client is connected and announces a change (`inboxChanged`, which carries no
//! rows: clients read again). [`projects`] keeps which projects are muted or left out.
//!
//! CDXC:Inbox 2026-12-23 DECISION:
//! User: "I want also to have ability to catch up on a bunch of projects at once from the sidebar
//! (button there to open inbox view which brings everything from all the projects)", then "im
//! waiting for the inbox in the sidebar". They picked a sidebar row under New session, "Mute a
//! project", "Remember projects" (the Projects menu keeps its choice) and "Count only pings". The
//! choice is kept here, not in one app, so the phone and the desktop leave out the same projects.
//! A coordinator's threads are not listed on their own: what they need is in their coordinator's
//! Inbox already.
//! SEE-ALSO: packages/gx-core/src/inbox_list.rs (joins the computers),
//! apps/desktop/src/app/native_inbox/, apps/mobile/app/src/inbox/ (the views),
//! server/src/server/inbox_http.rs (the endpoints and the answers).

mod approvals;
mod mutes;
mod projects;
mod read;
mod watch;

pub(crate) use approvals::row_id as approval_row_id;
pub(crate) use mutes::{
    insert_mute, is_muted, mute_of, muted_ids, muted_spaces, mutes_generation, refresh_mutes,
    take_in_worktrees, take_marked_projects,
};
pub(crate) use projects::{set_answers_removed, set_left_out, set_muted};
use read::list;
pub(crate) use read::{
    answered_page, chat_of, is_answering, leave_out, let_land, mark_answered, note_refusal,
    offer_print, page_answers_item, put_back, unmark, unread_pings, Answering,
};
pub(crate) use watch::{hurry, refresh, wanted};

pub(crate) const INBOX_READ_ENDPOINT: &str = "/api/readInbox";
pub(crate) const INBOX_UPDATE_ENDPOINT: &str = "/api/updateInbox";
pub(crate) const INBOX_CHANGED_EVENT_TYPE: &str = "inboxChanged";
