//! CDXC:WebGpui 2026-09-22 WHY: the entries in this folder that are symlinks ARE the desktop app's source files, compiled here unchanged. Symlinks rather than `#[path]` attributes because rustc resolves the nested `mod` lines of a `#[path]`-loaded file as if it were a `mod.rs`, which breaks every desktop file that has a sibling directory (`consts.rs` + `consts/`). Real files in this folder are the web replacements for the desktop's native-only halves.
mod agent_hooks_required_modal_lifecycle;
pub(crate) mod chat_host;
/// The page has no full-window Claude; opening a session has nothing to turn off.
pub(crate) mod claude_web;
/// Ghostex Collab's guest mode: one shared chat, nothing else.
pub(crate) mod collab_guest;
/// The slow computer warning chip's reading (the desktop's file).
pub(crate) mod computer_load_warning;
/// The desktop's constants, of which the page reads a subset.
#[allow(dead_code)]
pub(crate) mod consts;
mod create_worktree_modal_lifecycle;
mod delayed_send_modal_lifecycle;
mod delete_worktree_modal_lifecycle;
pub(crate) mod element;
mod feedback_modal_lifecycle;
pub(crate) mod floating_reveal;
mod gbot_settings_modal_lifecycle;
mod gbot_team_modal_lifecycle;
pub(crate) mod gx_chat;
pub(crate) mod gx_store;
pub(crate) mod helpers;
/// Hey Ghostex runs in the desktop app only. Its Settings rows and its setup are the desktop's
/// files, which ask how the shortcut does.
pub(crate) mod hey_ghostex {
    pub(crate) mod shortcut {
        /// No browser refuses one, because none asks for one.
        pub(crate) enum Refused {}

        impl Refused {
            pub(crate) fn words(self) -> (&'static str, &'static str) {
                match self {}
            }
        }

        pub(crate) fn refused() -> Option<Refused> {
            None
        }

        pub(crate) fn label() -> Option<String> {
            None
        }
    }
}
pub(crate) mod hotkeys;
/// The link menu's stand-in (the desktop's `link_menu.rs`).
pub(crate) mod link_menu;
pub(crate) mod model;
pub(crate) mod native_beads;
pub(crate) mod native_changes;
pub(crate) mod native_chat;
pub(crate) mod native_inbox;
pub(crate) mod native_kanban;
pub(crate) mod native_media_gen;
pub(crate) mod native_sidebar;
pub(crate) mod native_storage;
pub(crate) mod notice_modal_host;
/// A stand-in: the page has no owner key (`owner_security.rs`).
pub(crate) mod owner_security;
/// The chat box under a Live page (the desktop's file).
pub(crate) mod page_change_box;
/// The window panels' tween alone (the page has none of the desktop's panels), which the chat's
/// docked Session details column slides on.
#[allow(dead_code)]
#[path = "../../../desktop/src/app/panel_motion/tween.rs"]
pub(crate) mod panel_motion;
pub(crate) mod project_file_trust;
/// The rail at the window's left edge (the desktop's files; `web_host/sidebar_rail.rs` is its host).
pub(crate) mod sidebar_rail;
#[allow(dead_code, unused_imports)]
pub(crate) mod native_app_modal_lifecycle {
    use crate::app::helpers::*;
    use crate::app::window::*;
    use crate::*;
    use gpui::{AnyEntity, WindowHandle};
    use gpui_component::Root;
    include!(concat!(env!("OUT_DIR"), "/native_app_modal_lifecycle.rs"));
}
#[allow(dead_code, unused_imports)]
pub(crate) mod project_views {
    include!(concat!(env!("OUT_DIR"), "/project_views.rs"));
}
mod add_session_link_modal_lifecycle;
mod agent_update_password_modal_lifecycle;
pub(crate) mod broadcast_known_values;
mod coordinator_details_modal_lifecycle;
mod create_linear_ticket_modal_lifecycle;
/// Whether Session notes is on for the computer serving the page (the desktop's `app/session_notes.rs` twin).
/// Whether the Delayed Send and Close After Done Staff picks are on (CDXC:DelayedSend 2026-11-28).
pub(crate) mod delayed_actions;
mod edit_project_modal_lifecycle;
mod export_transcript_modal_lifecycle;
mod new_bot_modal_lifecycle;
mod new_coordinator_modal_lifecycle;
mod new_gbot_modal_lifecycle;
pub(crate) mod quick_access;
mod quick_access_modal_lifecycle;
/// Read aloud's speaker: the page's `speechSynthesis` (the desktop's `app/read_aloud/` twin).
pub(crate) mod read_aloud;
pub(crate) mod remote_conn;
/// A stand-in: the page draws no Remote screen entries (the desktop's `remote_screen_state.rs`).
pub(crate) mod remote_screen_state;
mod rename_session_modal_lifecycle;
mod rename_worktree_modal_lifecycle;
pub(crate) mod render;
pub(crate) mod screenshot_mode;
mod session_note_modal_lifecycle;
pub(crate) mod session_notes;
mod work_link_picker_modal_lifecycle;
#[allow(dead_code)]
pub(crate) mod sidebar_direct_focus {
    include!(concat!(env!("OUT_DIR"), "/sidebar_direct_focus.rs"));
}
/// The keys held to go between Spaces with a swipe or a mouse wheel (the desktop's file).
pub(crate) mod swipe_keys;
pub(crate) mod terminal_host;
pub(crate) mod titlebar;
pub(crate) mod voice_agent;
pub(crate) mod web_app;
pub(crate) mod web_host;
pub(crate) mod web_page;
pub(crate) mod window;
pub(crate) mod window_activation;
pub(crate) mod workspace_windows;
