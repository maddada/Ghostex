//! gxserver HTTP server unit tests, grouped by what they cover. Shared fixtures
//! (`test_app_state`, git helpers, RPC helpers) live in `helpers.rs`.
mod account_login_thread;
mod acp_channel_state_cache;
mod acp_cpu_bench;
mod agent_controls;
mod agent_default_model_saves;
mod agent_messages_in_order;
mod answers_while_working;
mod approval_cards;
mod atomic_cascade_close;
mod attention_stint;
mod built_in_switch_routes;
mod calls_from_computers;
mod chat_agents_record;
mod chat_linked_files;
mod computer_link_from_phone;
mod computer_mesh;
mod connected_computers_routes;
mod coordinator_handoff_locking;
mod coordinator_import_questions;
mod coordinator_main_merge_import;
mod coordinator_panel_history;
mod coordinator_panel_switches;
mod coordinator_says_finished;
mod coordinator_v2_handoff;
mod delete_chat;
mod draft_worktree_routes;
mod easy_connect_addresses_routes;
mod event_streams;
mod executor_phone_approval;
mod failure_episodes;
mod file_link_routes;
mod folder_back;
mod freefall_remote_routes;
mod gbots_for_the_user;
mod headless_settings_routes;
pub(crate) mod helpers;
mod hook_ingest_locking;
mod inbox_after_start;
mod kept_apart_stays;
mod left_workers;
mod limit_carry_on;
mod limit_hold;
pub(crate) mod live_page_compression;
mod live_page_gone;
mod live_page_linked_rows;
mod live_page_pings;
mod live_page_reply_routing;
mod live_page_unsent_changes;
mod login_expired_hold;
mod moved_chat_asks;
mod named_session_reads;
mod next_model_at_limit;
mod notification_failures;
mod old_codex_questions;
#[cfg(unix)]
mod omp_screen_approval;
mod omp_subagent_viewer;
mod omp_waits;
mod opencode_coordinator_lock;
mod outside_apps_calls;
mod own_terminal;
mod owner_key_asks;
mod page_owner_clicks;
mod presentation_snapshot_cache;
mod project_chat;
mod project_directories;
mod project_leads;
mod protocol_and_routes;
mod push;
mod push_delivery;
mod queue_comes_back;
mod queue_pause_delivery;
mod queued_messages;
mod queued_suggestions;
mod queued_wake;
mod remote_screen_switch;
mod remote_thread_stall;
mod removed_account_own_login;
mod renderer_and_titles;
mod restart_interrupted_thinking;
mod rewind_wakes_stopped;
mod session_chat_agent_gone;
mod sessions_list_stream;
mod settings_sync_appearance;
mod settings_sync_follow_main;
mod settings_sync_for_the_user;
mod settings_sync_new_app;
mod settings_sync_not_deleted;
mod settings_sync_not_seen;
mod settings_sync_session_tags;
mod settings_sync_space_places;
mod settings_sync_unsend;
mod sleep_until_compaction;
mod sleeping_coordinator_questions;
mod slept_while_waiting;
mod ssh_pairing_easy_connect;
mod stall_subagent_output;
mod stop_asking_callers;
mod stop_asking_everywhere;
mod taken_back_messages;
mod theme_save;
mod tracker_sign_in_gate;
mod unattended_chat;
mod voice_remote_sessions;
mod work_item_number_race;
#[cfg(unix)]
mod work_mode_pass;
mod worker_folders;
mod worktree_projects;
mod worktree_session_routes;
mod zmx_and_sidecars;

use helpers::*;

use super::*;

static PRESENTATION_OVERLAY_TEST_LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> =
    std::sync::OnceLock::new();

pub(super) fn presentation_overlay_test_lock() -> &'static tokio::sync::Mutex<()> {
    PRESENTATION_OVERLAY_TEST_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}
