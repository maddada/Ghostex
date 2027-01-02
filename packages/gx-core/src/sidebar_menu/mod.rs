//! The sidebar's menus, hover buttons and header buttons, as data.
//!
//! CDXC:ContextMenus 2026-09-20 DECISION:
//! User (2026-09-19): the desktop app stops running product logic in QuickJS; one Rust store owns
//! it. The menus were the last part of the sidebar a host still had to take from the TypeScript
//! projection by row id, which meant a row the projection had not published drew with no menu and
//! no hover buttons, and every accepted publish forced the whole list to be reinstalled. They are
//! built here instead, on demand for the row or group the user opened, and nothing is cached that
//! could go stale. This supersedes nothing: the TypeScript builders kept running for the machines
//! this store did not hold yet, until they were deleted.
//!
//! Every builder is a port of one file of the deleted sidebar page, named in its
//! own module comment. The command payloads are unchanged, so a row built here and a row built there
//! reach the same handler.

mod agent_choice;
mod agent_logos;
mod bulk;
mod capabilities;
mod clipboard;
mod clone_on;
mod collection;
mod commands;
mod computers;
mod copy;
mod delete_chat;
#[cfg(test)]
mod delete_chat_tests;
mod group;
mod header;
mod host;
mod hover;
mod item;
mod layout;
mod link_menu;
#[cfg(test)]
mod make_coordinator_tests;
mod membership;
mod menus;
mod navigation;
mod project;
mod project_folders;
mod project_picker;
mod quick_fit;
mod run_in_box;
mod section;
mod session;
#[cfg(test)]
mod session_notes_tests;
mod text;
mod workspace;

pub use agent_choice::{
    starts_by_itself, AgentChoicePlace, AgentChoiceScope, AgentChoices, AGENT_CHOICES_STORAGE_KEY,
    AGENT_CHOICE_SCOPE_SETTING_KEY,
};
pub use agent_logos::{agent_logo_color, agent_logo_icons, agent_logo_svg, colored_agent_logo};
pub use clone_on::CLONE_PROJECT_ON_MACHINE;
pub use commands::MenuCommand;
pub use computers::{computers_shown, COMPUTERS_LIST_KEY, FOLD_MENU_ROWS, PICK_COMPUTERS};
pub use group::MenuGroup;
pub(crate) use header::account_provider;
pub use header::{
    agent_launcher_items, agent_launcher_items_with_accounts, project_header_actions,
    NEW_ORCHESTRATOR_BENEFITS,
};
pub use host::{HeaderCommand, LauncherAgent, MachineLauncher, MenuHost, MenuOpenTarget};
pub use hover::{
    hover_slots, hover_strip, unified_default_hover_buttons, unified_hover_buttons, HoverAction,
    HoverSlot, HoverStrip,
};
pub use item::{menu_to_json, MenuItem, MenuSecondary, MenuSplit};
pub use layout::entry as session_menu_entry;
pub use layout::{
    assemble_session_menu, project_menu_layout, session_menu_layout, session_menu_layout_json,
    tidy_separators, LayoutNode, ProjectMenuSpot, SessionMenuEntry, SessionMenuSpot,
    ENTRIES as SESSION_MENU_ENTRIES, MORE as SESSION_MENU_MORE,
};
pub use menus::{FocusedSessionMenuAction, SidebarMenus};
pub use navigation::GX_AIR_FOLD_MESSAGE_TYPE;
pub use navigation::{
    more_menu_row_rail_key, new_session_menu, ADD_PROJECT_ACTION, ASK_FOR_PROJECT_ACTION,
    CHECK_OUT_FLOW_ACTION, CHECK_OUT_FLOW_LABEL, COLLAPSE_ALL_ICON, COMMANDS_ACTION,
    EXPAND_ALL_ICON, GX_AIR_MESSAGE_TYPE, MENU_PANEL_DEV_SERVERS, MENU_PANEL_EXTENSIONS,
    MENU_PANEL_HELP, MENU_PANEL_MESSAGE_TYPE, MENU_PANEL_RESOURCES, NEW_COORDINATOR_ACTION,
    NEW_SPACE_ACTION, SHOW_ONLY_TAGGED_LABEL, TOGGLE_PROJECTS_ACTION, UNIFIED_TOGGLE_GROUPS_ACTION,
};
pub use project::unified_delete_worktree_menu;
pub use project_folders::{folder_display_name, project_folder_menu};
pub use project_picker::{same_name_notes, PROJECT_PICKER_PLACEHOLDER};
pub use quick_fit::{
    fit_quick_rows, is_quick_overflow, quick_tiles_that_fit, quick_tiles_that_fit_at,
    QUICK_TILE_GAP, QUICK_TILE_MIN_WIDTH,
};
pub(crate) use run_in_box::{run_in_box_agents_page, run_in_box_locations_page};
pub use session::SessionActions;
pub use workspace::{machine_workspace_menu, workspace_menu, workspace_switch_target};
