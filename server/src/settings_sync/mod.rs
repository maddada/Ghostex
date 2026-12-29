//! Settings sync between the user's own computers (rules: gx-core `settings_sync`): this computer's
//! synced entries, the exchange another computer starts over the peer link, the rounds this one
//! starts, the bridges to the Spaces documents, the Session Tags and to Accounts, Agents and Skills, and Settings >
//! Sync's calls.

mod autopilot_bridge;
mod boosts_bridge;
mod categories;
mod engine;
mod exchange;
mod flow_bridge;
mod follow_main;
mod for_the_user;
mod group_view;
mod http;
mod lists_bridge;
mod main_computer;
mod not_seen;
mod own_report;
mod primary;
mod runner;
mod settings_file_owner;
mod sidebar_tags;
mod spaces_bridge;
mod store;
mod unsend_start;

pub(crate) use engine::AppPatchQueue;
pub(crate) use exchange::{handle_settings_sync_exchange, EXCHANGE_ENDPOINT};
#[cfg(test)]
pub(crate) use for_the_user::list_a_lost_change;
pub(crate) use for_the_user::{
    switches_turned_on, RISKY_SWITCH_REFUSAL, STEP_REFUSAL, SWITCH_REFUSAL,
};
pub(crate) use group_view::{
    group_view, main_computer_pick, take_main_computer_pick, GroupComputer, GroupView,
};
pub(crate) use http::{
    handle_settings_sync_http, look_again, once_the_app_has_it, set_main_computer,
    SETTINGS_SYNC_ENDPOINTS, STOP_ENDPOINT,
};
pub(crate) use lists_bridge::agents_synced_from_elsewhere;
pub(crate) use main_computer::{insert_main_computer, main_computer_generation};
pub(crate) use not_seen::{look_before_saving, Seen};
#[cfg(test)]
pub(crate) use runner::prepare_round;
pub(crate) use runner::{nudge_presence_sync, nudge_settings_sync, start_settings_sync};
pub(crate) use spaces_bridge::synced_project_spaces;

/// Whether this computer ever synced settings with another one.
pub(crate) fn synced_before(paths: &crate::paths::GxserverPaths) -> bool {
    crate::storage::open_gxserver_database(paths)
        .is_ok_and(|db| store::SyncStore::load(&db).is_ok_and(|store| store.met_a_computer()))
}
