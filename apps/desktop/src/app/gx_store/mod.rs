//! The Rust store (`ghostex-gx-core`) running inside the desktop app. Per-concern files:
//! `host.rs` owns the core, the client and the pump; `effects.rs` performs what the core asks
//! for; `local_focus.rs` makes selections local and draws the row highlight; `burst.rs` finishes a
//! selection once and releases deferred work when it settles; `focus_publish.rs` hands the store's
//! focus to the workspace and `focus_perform.rs` performs a session or group focus;
//! `session_walk.rs` walks the rendered sidebar rows for the previous and next session hotkeys;
//! `remote_clients.rs` runs one client per connected remote machine and owns the machine tabs,
//! and `remote_last_seen.rs` keeps the last-seen copy of every remote machine, reading one back to
//! seed a machine that has not connected in this run and writing it as the machine's rows move,
//! through `records_storage.rs`, the door to the `records` table an indexeddb-catalogued store
//! lives in rather than the `preferences` one every other door here uses;
//! `layout_persist.rs` writes the shell layout on a timer; `sidebar_list.rs` builds the sidebar
//! list (`_inputs` mirrors what it reads from outside the store, `sidebar_ui_storage.rs` reads the
//! hidden projects) and `sidebar_self_check.rs` rebuilds it from scratch every so often to catch a
//! cache that failed to invalidate, and writes the store's periodic counters;
//! `sidebar_menus.rs` builds the menus, hover buttons and header buttons the drawn list carries;
//! `sidebar_actions.rs` performs what a menu row, hover button or header button does, and
//! `sidebar_lifecycle.rs` the ones with a daemon round trip in the middle (sleep, wake, close
//! and fork), `sidebar_flags.rs` the four that are one call with different fields,
//! `sidebar_modals.rs` the two that only open a dialog,
//! `sidebar_accounts.rs` the two account pages (the agent launcher's and a row's Switch Account), `sidebar_open.rs` the family whose whole
//! answer is an app-modal-host message (the More menu's rows, a machine's Configure, the Space
//! editor, a project's Add Worktree and History), `sidebar_state_actions.rs` a row's Delayed Send,
//! the agent launcher's run and a machine tab's Hide Machine, and `sidebar_snooze.rs` the two that read
//! the clock and the local calendar, `sidebar_reload.rs` Full Reload,
//! `sidebar_bulk.rs` the plural payloads and the renderer's
//! batch envelope, `sidebar_remote.rs` every per-session action of a row on a remote machine,
//! `sidebar_remote_focus.rs` the one remote payload that is not a call at all, a row click,
//! `sidebar_drag.rs` the session moves and what their order messages write, with
//! `sidebar_drop_queue.rs` holding a drop made before the document it edits was read, and
//! `workspace_groups.rs` the client-owned groups document those writes land in, with its stored
//! key, its debounced push and the guard that refuses the daemon's echo while one is outstanding;
//! `project_docs.rs` the PROJECT moves (reorder, into and out of a collection, Space membership)
//! and the two documents they write, on the generic `client_document.rs` host that owns the stored
//! key, the debounced push and the echo funnel for any client-owned document, with
//! `collection_menu.rs` holding the three Project Group menu items that write the same collections
//! document (Rename, a colour, Ungroup), `space_editor.rs` the New/Edit Space dialog's result,
//! `remote_project_docs.rs` the same two documents on a REMOTE machine, which are held rather than
//! owned and go back down that machine's own tunnel,
//! `space_switch.rs` the row a Space switch restores the focus to, `machine_switch.rs` the same
//! for the machine picker (and the session every machine switch remembers),
//! `added_project.rs` the Space and the order a newly added project joins, and
//! `diagnostics_project_docs.rs` their record lines;
//! `sidebar_ui_paths.rs` holds the three routes into the sidebar's own state that are NOT
//! sidebar commands (the per-Space session memory, the Space-editor delete, and the project slot
//! hotkey), and `sidebar_slot_jump.rs` the rest of that hotkey's jump, its focus and its reveal;
//! `sidebar_runtime_route.rs` counts a command the store did not perform itself (it went to the
//! runtime until QuickJS was deleted on 2026-09-25);
//! `runtime_facts.rs` holds the facts the list borrows from outside the store (the HUD, a
//! project's git numbers, the armed timers and a reveal request), which the old runtime's one-way
//! channel carried until each moved to a Rust writer, with `diagnostics_runtime_facts.rs` writing its
//! periodic line, and `sidebar_clock.rs` owns the once-a-second tick the armed-timer labels and
//! the menu-host re-read ride;
//! `diagnostics.rs` writes the log lines.

mod activation_focus;
mod added_project;
mod agentbox;
mod attention;
mod autopilot;
mod burst;
mod capture_targets;
mod chat_follow;
pub(crate) mod chat_move;
pub(crate) mod chat_places;
mod client_document;
pub(crate) mod client_presence;
mod client_storage_init;
mod cloud_boxes;
mod collection_menu;
mod computer_icons;
#[cfg(all(target_os = "windows", not(ghostex_web)))]
pub(crate) mod computer_input_report;
pub(crate) mod computer_presence;
pub(crate) mod coordinator_actions;
mod coordinator_carry;
mod coordinator_crew;
pub(crate) mod coordinator_move;
mod coordinator_move_finish;
mod create;
mod custom_tags_sync;
mod default_agent;
mod delayed_send_seed;
mod diagnostics;
mod diagnostics_open;
mod diagnostics_project_docs;
mod diagnostics_remote_last_seen;
mod diagnostics_runtime_facts;
mod draft_arrivals;
mod draft_send_move;
mod drag_rest;
mod effects;
mod flow_keys;
pub(crate) mod flow_lanes;
mod flow_new_chats;
mod flow_scope;
mod flow_sign_ins;
mod focus_perform;
mod focus_publish;
pub(crate) mod git;
mod host;
mod hud;
mod inbox;
mod indicators;
#[cfg(not(ghostex_web))]
/// The current Language's file and its download (CDXC:Languages 2026-12-03).
pub(crate) mod language_files;
mod layout_persist;
pub(crate) mod linked;
pub(crate) mod linked_drafts;
mod live_snapshot;
mod local_delayed_sends;
mod local_focus;
mod local_last_seen;
pub(crate) mod machine_short_names;
mod machine_switch;
#[cfg(not(ghostex_web))]
mod narrow_column;
mod notifications;
pub(crate) mod panel_refs;
mod presentation_ready;
mod primary_launcher;
mod project_activation;
mod project_docs;
mod project_folders;
mod pump_yield;
mod quick_access_data;
mod quick_access_files;
mod quick_access_search;
mod records_storage;
mod remote_clients;
mod remote_last_contact;
mod remote_last_seen;
mod remote_last_seen_prune;
mod remote_project_docs;
mod remote_recent_projects;
mod renderer_commands;
mod row_work;
mod rpc;
mod rpc_types;
mod runtime_facts;
pub(crate) mod security_notice;
mod session_deep_link;
mod session_hotkeys;
mod session_links;
mod session_mentions;
mod session_walk;
mod settings_sync;
mod sidebar_accounts;
mod sidebar_actions;
mod sidebar_bulk;
mod sidebar_clock;
mod sidebar_close_confirm;
pub(crate) use sidebar_close_confirm::close_confirm_mode;
mod manual_order_seed;
mod mute;
mod sidebar_close_project;
mod sidebar_command_run;
mod sidebar_drag;
mod sidebar_drop_queue;
mod sidebar_flags;
mod sidebar_focus_route;
mod sidebar_keyboard;
mod sidebar_lifecycle;
mod sidebar_list;
mod sidebar_list_inputs;
mod sidebar_menus;
mod sidebar_modals;
mod sidebar_more_menu;
mod sidebar_open;
mod sidebar_ready;
mod sidebar_reload;
mod sidebar_remote;
mod sidebar_remote_focus;
mod sidebar_runtime_route;
mod sidebar_scratch_compare;
mod sidebar_self_check;
mod sidebar_session_slot;
mod sidebar_slot_jump;
mod sidebar_snapshot;
mod sidebar_snooze;
mod sidebar_space_follow;
mod sidebar_state_actions;
mod sidebar_ui;
mod sidebar_ui_commands;
mod sidebar_ui_paths;
mod sidebar_ui_storage;
mod space_editor;
mod space_hide;
mod space_sleep;
#[cfg(not(ghostex_web))]
mod space_start;
mod space_switch;
pub(crate) mod terminal_lifecycle;
pub(crate) mod unified_new_session;
pub(crate) mod unified_sidebar;
mod work_links;
mod work_mode;
mod worker_resort;
mod workspace_groups;
mod workspace_return;
mod workspaces;

/// The client-storage doors, for the other Rust hosts in this app that own catalogued stores of
/// their own. The chat host (`src/app/gx_chat/storage.rs`) writes its own catalog rows through the
/// same connection pool rather than opening a second one: there is one client-storage database and
/// one busy timeout, and a second pool would deadlock against this one.
#[cfg(not(ghostex_web))]
pub(crate) use create::Start;
pub(crate) use records_storage::{
    RecordRead, RecordStore, RecordWrite, read_record_raw, remove_record, scan_record_raw,
    scan_record_raw_on, write_record,
};
pub(crate) use sidebar_ui_storage::{
    read_preference_value, with_read_connection, with_write_connection, write_client_document_value,
};

pub(crate) use activation_focus::{
    menu_bar_session_focus_id, palette_session_focus_id, system_notification_session,
};
pub(crate) use added_project::{NewProjectChoice, NewProjectStart, read_new_project_start};
pub(crate) use agentbox::{
    AGENTBOX_STATUS_ON_OPEN, cached_agentbox_locations, invalidate_agentbox_status,
};
pub(crate) use attention::{AlertSoundKind, attention_sound_choice, play_alert_sound};
pub(crate) use capture_targets::CaptureTargetProject;
pub(crate) use client_storage_init::initialize_client_storage_at_start;
pub(crate) use cloud_boxes::{cloud_box_request_target, cloud_box_send_target};
use computer_icons::saved_machine_shown;
pub(crate) use computer_icons::{
    COMPUTER_ICON_SETTINGS_SOURCE, ComputerMark, computer_icon_facts, computer_picked_short_name,
    saved_machine_of_server,
};
pub(crate) use create::AskedFrom;
pub(crate) use focus_perform::RowFocusOptions;
pub(crate) use host::GxStoreHost;
pub(crate) use inbox::{
    AS_WORDS, InboxItemRef, InboxSweep, InboxWrite, PageAsk, SnoozeSection, can_read_pings,
    can_sweep, done_words, inbox_answer_can_be_undone, inbox_chat_opened, merge_picks, offered,
    queued_in, sweep_count, watch_inbox_page,
};
pub(crate) use primary_launcher::{
    read_agent_choices, read_primary_agent_launcher_id, try_read_agent_choices, write_agent_choices,
};
pub(crate) use quick_access_search::{QUICK_ACCESS_SEARCH_TYPES, why_unanswered};
pub(crate) use remote_clients::enabled_remote_machines;
pub(crate) use remote_last_contact::remote_last_contact_ms;
pub(crate) use remote_last_seen::remote_last_connected_ms;
pub(crate) use rpc::{gx_rpc, gx_rpc_with_timeout};
#[cfg(not(ghostex_web))]
pub(crate) use rpc::{on_local_pool, on_remote_pool};
#[allow(unused_imports)]
pub(crate) use rpc_types::GxRpcError;
pub(crate) use session_deep_link::note_app_started_for_session_links;
pub(crate) use space_switch::space_switch_restores;
pub(crate) use workspace_groups::note_native_host_message_dropped;
pub(crate) use workspace_return::WorkspacePlace;

/// Drops large `Send + 'static` sidebar/store cache structures on a background thread so freeing
/// hundreds of `CachedGroup` / `GroupCore` / `ProjectContextInput` trees never stalls the GPUI
/// main thread under memory pressure.
pub(in crate::app::gx_store) fn defer_background_drop<T: Send + 'static>(
    value: T,
    cx: &mut gpui::Context<crate::GhostexGpuiApp>,
) {
    cx.background_executor()
        .spawn(async move {
            drop(value);
        })
        .detach();
}
