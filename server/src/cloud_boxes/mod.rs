//! Cloud Boxes: sessions that run on an Instabox or Boat machine (or the `local` Docker provider
//! for development) with gxserver on the box. Home gxserver owns the registry and every provider
//! call here; `box_mode/` is what the same binary does on a box. The wire contract is
//! `ghostex_gx_protocol::cloud_box`, the provider rules are `ghostex_gx_cloud`. Split by concern;
//! see each file.

pub(crate) mod agent_logins;
mod boot_steps;
pub mod box_link;
pub mod box_mode;
mod connect;
mod costs;
mod create;
pub(crate) mod device_removal;
mod docker;
pub(crate) mod endpoint;
mod events;
pub(crate) mod for_gbots;
pub(crate) mod home_keys;
mod http;
mod kit;
mod lifecycle;
mod local_provider;
pub(crate) mod long_token;
mod ops;
mod params;
pub(crate) mod pasted_token;
pub(crate) mod presentation;
mod project;
mod providers;
mod reconcile;
mod registry;
mod runs;
mod scheduler;
mod secret_files;
mod snapshots;
mod spend;
mod store;
mod time;

pub(crate) use project::without_credentials;
pub(crate) use runs::{
    agent_note, approval_for as run_approval_for, ask_approved, ask_denied, ask_is_moot, ask_words,
    begin_early as begin_early_run, can_run, cloud_run_outcome_from_paths, hold_raises, may_raise,
    one_line, open_cloud_runs_for_db, open_cloud_runs_from_paths, own_raise, raise_asked,
    raise_refusal, raise_request, starter, Asked, OpenCloudRun, Starter, Told,
};
pub(crate) use scheduler::start_cloud_boxes_scheduler;

/// A Claude account's token, or who may use it, changed; clients read the logins again.
pub(crate) fn logins_changed(state: &crate::server::AppState) {
    events::broadcast_scope(state, &["agentLogins"]);
}

/// The daily limit changed; clients read it again.
pub(crate) fn spend_changed(state: &crate::server::AppState) {
    events::broadcast_scope(state, &["spend"]);
}
