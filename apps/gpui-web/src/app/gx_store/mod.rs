//! The Rust store (`ghostex-gx-core`) running in the browser. `host.rs` is this build's host: it owns the core, pumps the daemon's frames into it and installs the list. The symlinked files are the desktop's own executor files (`sidebar_snapshot.rs`, `sidebar_actions.rs`, `sidebar_modals.rs`, `terminal_lifecycle/`), which call gxserver only through `gx_rpc`; `sidebar_list.rs` and `diagnostics.rs` give them the desktop's names for the page's list and its (absent) record lines. The desktop files that drive its pane workspace are left out on purpose.
// The desktop's executor files are compiled here for the paths a page takes; their remote-machine, board and pane paths stay unused.
#![allow(dead_code, unused_imports)]
mod chat_follow;
pub(crate) mod chat_move;
pub(crate) mod chat_places;
mod client_document;
pub(crate) mod client_presence;
mod cloud_boxes;
mod collection_menu;
mod computer_icons;
mod computer_presence;
pub(crate) mod coordinator_actions;
mod create;
mod custom_tags_sync;
mod default_agent;
mod diagnostics;
mod draft_arrivals;
mod draft_send_move;
/// Items of desktop store files the page does not compile whole (`extracted-items.txt`).
#[allow(dead_code, unused_imports)]
mod gx_store_lifted {
    use crate::app::helpers::*;
    use crate::app::model::*;
    use crate::*;
    use ghostex_gx_core::PreferredInterfaceSettings;
    include!(concat!(env!("OUT_DIR"), "/gx_store_lifted.rs"));
}
pub(crate) mod git;
pub(crate) mod host;
mod hud;
mod inbox;
/// The current Language's file and its download (the desktop's file, CDXC:Languages 2026-12-03).
pub(crate) mod language_files;
pub(crate) mod machine_short_names;
pub(crate) mod panel_refs;
mod primary_launcher;
mod project_docs;
mod quick_access_data;
mod quick_access_files;
mod quick_access_search;
mod row_work;
mod rpc;
mod rpc_types;
mod runtime_facts;
mod shared_settings_sync;
/// The desktop's readers of the HUD's agent and Saved Action lists for the menus (`sidebar_menus.rs`).
#[allow(dead_code)]
mod menu_host_lifted {
    use ghostex_gx_core::{HeaderCommand, LauncherAgent};
    use serde_json::Value;
    use std::collections::BTreeMap;
    include!(concat!(env!("OUT_DIR"), "/menu_host_lifted.rs"));

    pub(crate) fn launcher_agents(value: &Value) -> Vec<LauncherAgent> {
        agents(value)
    }

    pub(crate) fn header_commands(value: &Value) -> Vec<HeaderCommand> {
        commands(value)
    }

    pub(crate) fn header_commands_by_project(
        value: &Value,
    ) -> BTreeMap<String, Vec<HeaderCommand>> {
        commands_by_project(value)
    }
}
mod autopilot;
mod project_folders;
mod session_hotkeys;
mod session_links;
mod session_mentions;
mod sidebar_accounts;
mod sidebar_actions;
mod sidebar_bulk;
mod sidebar_clock;
mod sidebar_close_confirm;
pub(crate) use sidebar_close_confirm::close_confirm_mode;
mod mute;
mod sidebar_close_project;
mod sidebar_drag;
mod sidebar_drop_queue;
mod sidebar_flags;
mod sidebar_keyboard;
mod sidebar_lifecycle;
mod sidebar_list;
mod sidebar_modals;
mod sidebar_open;
mod sidebar_reload;
mod sidebar_snapshot;
mod sidebar_snooze;
mod sidebar_state_actions;
mod sidebar_ui_storage;
mod space_hide;
pub(crate) mod terminal_lifecycle;
pub(crate) mod unified_new_session;
pub(crate) mod unified_sidebar;
mod web_commands;
pub(crate) mod web_transport;
mod work_links;
mod work_mode;
mod worker_resort;
mod workspace_groups;
mod workspace_return;
mod workspaces;

pub(crate) use cloud_boxes::{
    cloud_box_endpoint, cloud_box_request_target, cloud_box_send_target,
    resolve_remote_visual_page_url,
};
pub(crate) use computer_icons::computer_picked_short_name;
pub(crate) use create::AskedFrom;
pub(crate) use host::GxStoreHost;
pub(crate) use inbox::{
    AS_WORDS, InboxItemRef, InboxSweep, InboxWrite, PageAsk, SnoozeSection, can_read_pings,
    can_sweep, done_words, inbox_answer_can_be_undone, inbox_chat_opened, merge_picks, offered,
    queued_in, sweep_count, watch_inbox_page,
};
#[allow(unused_imports)]
pub(crate) use primary_launcher::{
    read_agent_choices, read_primary_agent_launcher_id, write_agent_choices,
};
#[allow(unused_imports)]
pub(crate) use quick_access_search::{QUICK_ACCESS_SEARCH_TYPES, why_unanswered};
pub(crate) use rpc::{gx_rpc, gx_rpc_with_timeout};
#[allow(unused_imports)]
pub(crate) use rpc_types::GxRpcError;
pub(crate) use shared_settings_sync::web_bind_configured_hotkeys;
#[allow(unused_imports)]
pub(crate) use sidebar_ui_storage::{read_preference_value, write_client_document_value};
pub(crate) use workspace_return::WorkspacePlace;
