//! Coordinators: one agent session the user talks to, which starts, briefs and supervises thread
//! sessions and reports back. The supervisor's clock is `server/coordinator_runtime/`.

mod active_pipeline;
pub mod agent_room;
mod answer_change;
mod ask_guard;
mod auto_sleep;
mod board;
mod brief;
mod brief_import;
mod card_wake;
mod card_words;
mod clear_yes;
mod close;
mod coming_pages;
mod compaction_policy;
mod completion_gate;
pub(crate) mod control;
mod control_direct;
mod control_history;
pub use control::{apply_controls, launch_work, AUTO_COMPUTER};
mod copy_from;
mod create;
mod customize;
mod delivery;
mod digest;
mod dismissed_cards;
mod done_guard;
mod drift;
mod earlier_turns;
mod endpoint;
mod finished_workers;
mod guide_changes;
mod handoff;
mod held_done_cards;
mod held_reports;
mod huge_prompt;
mod idle_compaction;
mod idle_progress;
mod idle_wait;
mod import;
pub(crate) mod joined_main;
pub use joined_main::JOINED_MAIN_ENDPOINT;
mod kept;
pub mod kinds;
mod last_line;
mod later_hygiene;
mod launch_env;
mod left_over_points;
mod left_workers;
mod link_purpose;
mod live;
mod long_task;
mod main_coordinator;
pub(crate) mod main_import_confirm;
mod open_points;
mod own_rows;
mod panel;
mod playbook;
mod presentation;
mod progress_row;
mod project_checks;
pub(crate) mod project_shared;
mod promote;
mod question_ping;
mod question_waits;
mod quiet_turn_end;
mod read_grants;
mod read_only;
mod records;
mod relay;
mod remote_agent_change;
mod remote_relay;
mod remote_stall;
mod remote_threads;
mod remote_undelivered;
mod rename;
mod reopen;
mod report_page;
mod restore;
mod role;
mod role_addresses;
pub(crate) mod rollover;
mod screen_questions;
mod seen_threads;
mod session_cache;
mod session_work;
mod settings;
mod setup;
pub(crate) mod setup_lineup;
mod setup_options;
mod skill_to_thread;
mod sleep_threads;
mod smoke_sessions;
mod stale_report;
mod stall;
pub(crate) mod standing_rules;
mod state;
pub(crate) mod stays_here;
mod step_lines;
mod stop_guard;
mod stopped_by_restart;
mod stuck_told;
mod subagent_output;
mod suggestion_sections;
pub mod task_wait;
mod thread_messages;
mod thread_models;
mod thread_reads;
mod thread_rules;
mod thread_shelves;
mod title;
mod turn_work;
mod turns;
mod unread_answer;
mod unseen_news;
pub(crate) mod user_first;
mod user_handoff;
mod user_lists;
mod v2_numbers_page;
mod v2_rollout;
mod version_upgrades;
mod versions;
mod waiting_asks;
mod work;
pub mod work_makers;
mod work_prune;
mod work_reports;
mod work_requests;
mod worker_question_ping;
mod worker_words;
mod workers_run;

pub use active_pipeline::*;
pub use answer_change::*;
pub use ask_guard::*;
pub use auto_sleep::*;
pub use board::*;
pub use brief::*;
pub(crate) use card_wake::*;
pub use card_words::*;
pub(crate) use clear_yes::{approval_on_page, approval_with_note, note_agrees, Approval};
pub use close::*;
pub use coming_pages::*;
pub use compaction_policy::*;
pub(crate) use completion_gate::*;
pub(crate) use control_history::drop_shared_changes;
pub use copy_from::{
    handle_copy_coordinator_settings, CopyOutcome, COPY_COORDINATOR_SETTINGS_ENDPOINT,
};
pub use create::*;
pub use customize::*;
pub use delivery::*;
pub use digest::*;
pub(crate) use dismissed_cards::{
    dismissed_cards_generation, dismissed_remote_card, dismissed_wait, refuse_dismissal,
    set_dismissed, take_quiet_changes, DISMISSED_CARD_PARAM, DISMISS_CARD_KIND,
};
pub(crate) use done_guard::*;
pub use drift::*;
pub(crate) use earlier_turns::*;
pub use endpoint::*;
pub use finished_workers::*;
pub use handoff::{
    find_imported_item, handoff_item_fingerprint, list_handoffs, read_handoff,
    record_imported_item, session_in_active_handoff, ReceiptEntry, RoleHandoffRecord,
    TransferReceipt, ROLE_HANDOFF_ENDPOINT,
};
pub(crate) use handoff::{handle_role_handoff_http, on_a_handoff};
pub(crate) use held_done_cards::*;
pub use held_reports::*;
pub use huge_prompt::*;
pub use idle_compaction::*;
pub use idle_progress::*;
pub use idle_wait::*;
pub(crate) use import::{deliver_old_coordinator_note, run_coordinator_import};
pub use import::{
    is_reminder_memory_note, ImportOptions, OldCoordinatorNote, IMPORT_COORDINATOR_WORK_ENDPOINT,
};
#[cfg(test)]
pub(crate) use import::{is_summary_reservation_in_flight, run_coordinator_import_in_transaction};
pub(crate) use last_line::gx_air_on;
pub use later_hygiene::*;
pub use launch_env::*;
pub use left_over_points::*;
pub(crate) use left_workers::rows_placed_by;
pub use link_purpose::*;
pub use live::*;
pub use long_task::*;
pub use main_coordinator::*;
pub(crate) use open_points::*;
pub(crate) use own_rows::*;
pub use panel::*;
pub use playbook::*;
pub(crate) use playbook::{read_metadata, write_metadata};
pub(crate) use presentation::insert_coordinator_presentation_payload_with_raw_sessions;
pub use presentation::*;
pub(crate) use progress_row::{
    note_remote_thread_progress, note_thread_progress, set_thread_progress_line,
};
pub use project_checks::*;
pub use project_shared::*;
pub use promote::*;
pub(crate) use question_ping::*;
pub(crate) use question_waits::*;
pub(crate) use quiet_turn_end::*;
pub use read_grants::*;
pub use read_only::*;
pub(crate) use records::coordinator_threads_active_writers;
pub use records::*;
pub use relay::*;
pub(crate) use remote_agent_change::*;
pub use remote_relay::*;
pub use remote_stall::*;
pub(crate) use remote_stall::{forget_unwatched_remote_stuck, note_remote_stuck};
#[cfg(test)]
pub(crate) use remote_threads::cached_remote_threads_presentation_by_coordinator;
pub use remote_threads::*;
pub(crate) use remote_threads::{
    note_remote_threads_write_finished, note_remote_threads_write_started,
    note_remote_threads_written,
};
pub use remote_undelivered::*;
pub use rename::*;
pub use reopen::*;
pub use restore::*;
pub use role::*;
pub(crate) use role_addresses::handle_role_addresses_http;
pub use role_addresses::{
    carry_role_addresses_on_restore, ensure_default_coordinator_role_address, is_role_address_ref,
    is_session_retired_owner, is_verified_successor_of, list_role_addresses, read_role_by_id,
    read_role_by_scope_slug, repoint_roles_for_handoff, resolve_role_query,
    resolve_verified_successor, roles_pointing_at_target, slugify_role, sync_chief_role_address,
    PreviousRoleTarget, RoleAddressRecord, RolePolicy, VerifiedSuccessor, ROLE_ADDRESSES_ENDPOINT,
};
pub use rollover::{lookup_rollover_chain, RolloverHop, ROLLOVER_DIVIDER_TEXT};
pub(crate) use screen_questions::*;
pub(crate) use seen_threads::*;
pub use session_cache::*;
pub(crate) use session_work::session_work_fingerprint_digest;
pub use session_work::{
    carry_session_work, forget_remote_threads, insert_session_work, read_topic,
    session_work_summary, take_summary_changes, work_items_extension_on, write_topic,
    WORK_ITEMS_EXTENSION, WORK_ITEMS_OFF,
};
pub use settings::*;
pub use setup::*;
pub(crate) use setup_lineup::MODELS_MAX;
pub use setup_options::*;
pub(crate) use skill_to_thread::*;
pub use sleep_threads::*;
pub use smoke_sessions::*;
pub use stale_report::*;
pub use stall::*;
pub use standing_rules::*;
pub use state::*;
pub(crate) use step_lines::{
    forget as forget_line, note_answer as note_answer_line, note_next_model, updates_on,
    write_due_lines, Sender as NewsSender,
};
pub(crate) use stop_guard::*;
pub use stopped_by_restart::*;
pub(crate) use stuck_told::*;
pub(crate) use suggestion_sections::suggestion_bullets;
pub use thread_messages::*;
pub use thread_models::THREAD_MODELS_KEY;
pub(crate) use thread_models::{after_move, thread_models, ListModel};
pub(crate) use thread_reads::*;
pub use thread_rules::*;
pub use thread_shelves::*;
pub use title::*;
#[cfg(test)]
pub(crate) use turn_work::turn_work as turn_work_for_test;
pub(crate) use turns::read_turn_starts;
pub(crate) use unread_answer::{
    follow_unread_answer, keep_answer_unread, note_send, report_turn_keeps_unread,
    seen_with_turn_end,
};
pub(crate) use unseen_news::{seen as news_seen, unseen_news_at};
pub use user_lists::*;
pub use v2_numbers_page::*;
#[cfg(test)]
pub(crate) use v2_rollout::create_successor_session_params;
pub use v2_rollout::*;
pub(crate) use v2_rollout::{rollout_write_generation, Allowed};
pub use version_upgrades::*;
pub use versions::*;
pub(crate) use waiting_asks::*;
pub use work::*;
pub(crate) use work::{
    clear_window_target_for_coordinator, is_unique_constraint_error, open_window_targets,
    work_items_active_writers,
};
#[cfg(test)]
pub(crate) use work::{insert_new_work_item, insert_work_item_strict, write_work_item};
pub use work_prune::prune;
pub(crate) use work_reports::report_on_item;
pub use work_requests::*;
pub(crate) use worker_question_ping::*;
pub use worker_words::*;
pub(crate) use workers_run::worker_failure_still_open;
