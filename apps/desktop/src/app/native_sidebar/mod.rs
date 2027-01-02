mod achievement_notice;
pub(crate) mod actions;
mod active_projects;
mod agent_launcher_menu;
mod agentbox;
mod agents_in_terminal_card;
pub(crate) mod appearance;
pub(crate) mod automations_row;
mod bots;
mod bottom_rows;
#[cfg(not(ghostex_web))]
mod check_out_flow;
pub(crate) mod chief;
pub(crate) mod chief_agents;
pub(crate) mod chief_row_view;
mod claude_cloud;
mod cloud_box;
mod collections;
pub(crate) mod commit_lines;
pub(crate) mod computer_mark;
pub(crate) mod computers_line;
mod decorations;
mod delete_chat;
pub(crate) mod device_checks;
pub(crate) mod disclosure;
pub(crate) mod drag;
mod drag_source;
mod drop_lines;
mod empty;
pub(crate) mod extension_panel;
#[cfg(not(ghostex_web))]
pub(crate) mod flow;
pub(crate) mod focus_order;
mod fold_all;
pub(crate) mod folder_mark;
pub(crate) mod gbot_face;
mod gbots_departments;
mod gbots_main_card;
pub(crate) mod gbots_rows;
pub(crate) mod gbots_space;
pub(crate) mod getting_started;
pub(crate) mod github_star;
mod header_click;
mod hint_rows;
mod host;
pub(crate) mod hover_actions;
pub(crate) mod icons;
pub(crate) mod images;
pub(crate) mod import_card;
mod inbox_row;
pub(crate) mod keyboard;
pub(crate) mod link_chips;
pub(crate) mod links_list;
mod listed;
mod machine_notice;
mod machines;
mod menu_state;
mod menu_tile_fit;
mod move_to_project;
mod muted;
pub(crate) mod open_in_flow;
mod own_line;
#[cfg(not(ghostex_web))]
pub(crate) mod page_answers_notice;
mod rail_pin;
/// The sidebar menu's row metrics, which the coordinator board's card menu takes too.
pub(crate) use menu_state::{
    MENU_MAX_WIDTH, MENU_MIN_WIDTH, SIDEBAR_MENU_ROW_HEIGHT, SIDEBAR_MENU_SEPARATOR_HEIGHT,
};
mod feedback_bar;
pub(crate) mod menus;
pub(crate) mod model;
#[cfg(not(ghostex_web))]
mod narrow_column;
pub(crate) mod navigation;
mod new_session_row;
pub(crate) mod pending_actions;
pub(crate) mod phone_card;
#[cfg(all(target_os = "macos", not(ghostex_web)))]
mod pointer;
pub(crate) mod project_folders;
mod project_header;
pub(crate) mod project_hover;
pub(crate) mod project_status;
pub(crate) mod project_tile;
mod project_tooltip;
mod rename;
pub(crate) mod render;
pub(crate) mod row_drag;
pub(crate) mod rows;
mod scroll;
pub(crate) use scroll::{FLASH_SECONDS, paint_flash_ring};
mod scroll_fade;
mod section_move;
mod section_rows;
mod sections;
mod selection_drag;
pub(crate) mod selectors;
mod session_group_tree;
mod session_hover;
mod session_list;
pub(crate) mod sessions;
mod space_drag;
mod space_gesture;
mod space_hold;
mod space_row_fit;
#[cfg(not(ghostex_web))]
pub(crate) mod space_start;
mod space_tabs;
mod space_tint;
pub(crate) mod state;
pub(crate) mod status;
mod sticky;
pub(crate) mod threads;
mod unsend_card;
// The Unified store builds the Project sidebar's "N older threads" row for its cards (gx_store/unified_sidebar.rs).
pub(crate) use threads::OlderThreadsRow;
#[cfg(not(ghostex_web))]
pub(crate) mod file_drop;
mod screenshot_chip;
mod toasts;
pub(crate) mod tooltips;
mod top_rows;
#[cfg(not(ghostex_web))]
pub(crate) mod undo;
pub(crate) mod unified;
pub(crate) mod usage;
pub(crate) mod work_chips;
pub(crate) mod workspace_tile;

/// The web build takes no files dropped on a row (file_drop.rs is the desktop's).
#[cfg(ghostex_web)]
impl crate::GhostexGpuiApp {
    pub(crate) fn sidebar_file_drop_target(
        &self,
        row: gpui::Stateful<gpui::Div>,
        _session: &model::NativeSidebarSession,
        _stale: bool,
        _scale: f32,
        _cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        row
    }
}
