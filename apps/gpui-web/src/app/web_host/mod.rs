//! The browser's answers to the app-level services the desktop's shared executor files call: toasts, app modals, and the workspace a created or focused session opens in. The desktop performs these with native child windows, CEF pages and its pane workspace; here they are the page's own canvas. Per-concern files; this barrel stays thin.
mod achievements;
mod agent_pages;
mod app_modal_commands;
mod beads;
mod bot_feed;
pub(crate) mod browser_files;
mod changes;
mod composer_drop;
mod coordinator_v2_offer;
mod create;
mod delayed_send;
mod extension_buttons;
mod find_prompts;
mod git_menu;
mod header;
pub(crate) mod header_menu;
mod host_messages;
pub(crate) mod hotkeys;
mod inbox;
pub(crate) mod kanban;
mod live_pages;
mod main_hub_card;
mod media_gen;
mod menu_panels;
mod merged_pr_popup;
pub(crate) mod modals;
mod new_thread_picker;
pub(crate) mod page_history;
mod path_links;
mod project_path_actions;
pub(crate) mod resize;
mod session_links;
mod settings;
mod side_chat;
pub(crate) mod side_panel;
mod sidebar_rail;
mod storage;
mod toasts;
mod work_view;
mod workspace;

pub(crate) use header::arrows::GpuiNavigationHistoryState;
pub(crate) use path_links::{install_path_links, page_app};
pub(crate) use toasts::WebToasts;

/// What this page holds for those services.
#[derive(Default)]
pub(crate) struct WebHostState {
    pub(crate) toasts: WebToasts,
    /// The page's one window, for work that needs it after an await (`defer_in_main_window`).
    pub(crate) main_window: Option<gpui::AnyWindowHandle>,
    /// Where the header's Commit button was last painted, for the Git menu to hang from.
    pub(crate) git_button_bounds: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// The project the Git state was last read for, so a session switch inside it reads nothing.
    pub(crate) git_active_project: Option<String>,
    /// Whether the header's Git dropdown is open (`git_menu.rs`).
    pub(crate) git_menu_open: bool,
    /// The links card opened from the chat's links pill: where its bottom left goes, and when a
    /// press outside last closed it (`session_links.rs`).
    pub(crate) links_card_anchor: Option<gpui::Point<gpui::Pixels>>,
    pub(crate) links_card_closed_at: Option<crate::app::window::menu_press::MenuClosed>,
    /// The sessions being woken for their terminal, so opening one asks once (`web_wake_shown_terminal`).
    pub(crate) waking_terminals: std::collections::HashSet<ghostex_gx_core::SessionKey>,
}
