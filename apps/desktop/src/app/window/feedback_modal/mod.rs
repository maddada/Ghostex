//! The Send Bug / Feedback pop-up the More options menu opens: write, review the exact issue,
//! send it through gxserver to the Ghostex feedback relay, then link to the issue it created.

mod agent_pill;
mod images;
mod offline_issue;
mod render;
mod state;
mod username;
mod waiting;

pub(crate) use agent_pill::{FEEDBACK_AGENT_PICK_STORAGE_KEY, FeedbackAgentPick};
#[cfg_attr(ghostex_web, allow(unused_imports))]
pub(crate) use images::{AttachedImages, FEEDBACK_MAX_IMAGES, TakesImages};
pub(crate) use offline_issue::FeedbackScrubContext;
// The crash report window cleans its report with the same rules (crash_report/report.rs), and what
// keeps someone on Classic opens in the browser the same way (app/flow_hello/reason.rs).
#[cfg_attr(ghostex_web, allow(unused_imports))]
pub(crate) use offline_issue::{issue_with_note, scrub_personal_data};
pub(crate) use state::*;
#[cfg_attr(ghostex_web, allow(unused_imports))]
pub(crate) use username::github_username;
