//! `ghostex cloud run` and `ghostex cloud look`: the agent stays on this computer and one command of
//! its work runs on a box. gxserver does all of it, so the provider keys never reach an agent and a
//! long command goes on when the agent's own command limit ends or its chat closes. The rules of the
//! boxes are `ghostex_gx_cloud::run_box`, of the files `ghostex_gx_cloud::run_files`.
//!
//! CDXC:CloudBoxes 2026-12-25 DECISION:
//! User: "the idea isn't just to run my agents there on those machines. I also like my main machine here having the agent editing work and then give my agent here. knowledge that i have cloud boxes it can run work remotely on to save on local resources", "i dont want ui for it, max we add is a boost maybe that tells the agent what a key was added for". On the page of options they chose the command, the line and the Boosts for every service ("all three", services "all"), "ask per project" (one card the first time in a project), and for when agents use a box: "we need good boosts about this i believe that can be used for these cases". So agents know about the boxes and use one when the user, a Boost or their brief says so, never by themselves, and there is no new screen. (Superseded for the screen on 2026-12-28: "list them", so these boxes are rows of Settings › Cloud Boxes › Your boxes; the DECISION is in apps/desktop cloud_boxes/cloud_box_list.rs.)

mod boxes;
mod chat_boxes;
mod endpoint;
mod guide;
mod hold;
mod housekeeping;
mod job;
mod limits;
mod owner_answer;
mod project;
mod project_ask;
mod published;
mod raise;
mod remote;
mod returned;
mod source;
mod store;

pub(super) use boxes::drop_provider;
pub(super) use chat_boxes::{begin as begin_chat_box, check_inside, note_stopped, Start};
pub(crate) use chat_boxes::{starter, Asked, Starter};
pub(super) use endpoint::dispatch;
pub(crate) use guide::agent_note;
pub(super) use housekeeping::{resume_after_start, tick};
pub(crate) use job::begin_early;
pub(super) use limits::{known_boxes, midnight_ms};
pub(crate) use owner_answer::{ask_approved, ask_denied, ask_is_moot, ask_words, Told};
pub(crate) use project::approval_for;
pub(crate) use project::can_run;
pub(crate) use raise::{
    asked as raise_asked, hold as hold_raises, may_ask as may_raise, one_line, own_raise,
    refusal as raise_refusal, request as raise_request,
};
pub(crate) use store::{
    cloud_run_outcome_from_paths, open_cloud_runs_for_db, open_cloud_runs_from_paths, OpenCloudRun,
};
