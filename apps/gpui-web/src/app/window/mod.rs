// The desktop's dialog files; the page opens a subset of their entry points.
#![allow(dead_code, unused_imports)]
pub(crate) mod add_session_link_modal;
pub(crate) mod agent_hooks_required_modal;
pub(crate) mod agent_update_password_modal;
pub(crate) mod chief_new_chat_modal;
pub(crate) mod close_sessions_confirm_modal;
pub(crate) mod coordinator_control;
pub(crate) mod coordinator_details_modal;
pub(crate) mod coordinators_v2_intro_modal;
pub(crate) mod create_linear_ticket_modal;
pub(crate) mod create_worktree_modal;
pub(crate) mod delayed_send_modal;
pub(crate) mod delete_worktree_modal;
pub(crate) mod easy_fallback;
pub(crate) mod edit_project_modal;
pub(crate) mod export_transcript_modal;
pub(crate) mod feedback_modal;
pub(crate) mod find_prompts;
pub(crate) mod flow_hello_modal;
pub(crate) mod frosted_host;
pub(crate) mod gbot_settings_modal;
pub(crate) mod gbot_team_modal;
pub(crate) mod hex_setup_modal;
pub(crate) mod hey_ghostex_setup_modal;
pub(crate) mod menu_press;
pub(crate) mod modal_popover_host;
pub(crate) mod modal_window_frame;
pub(crate) mod native_modal_kit;
pub(crate) mod native_mode_intro_modal;
pub(crate) mod new_bot_modal;
pub(crate) mod new_coordinator_modal;
pub(crate) mod new_gbot_modal;
pub(crate) mod notice_modal;
pub(crate) mod page_band_geometry;
pub(crate) mod page_controls;
pub(crate) mod popup_dismissal;
pub(crate) mod popup_frame;
pub(crate) mod quick_access;
pub(crate) mod remove_getting_started_modal;
pub(crate) mod rename_session_modal;
pub(crate) mod rename_worktree_modal;
pub(crate) mod round_close_button;
pub(crate) mod session_note_modal;
pub(crate) mod settings_modal;
pub(crate) mod snooze_picker;
pub(crate) mod text_field_menu;
pub(crate) mod toast;
pub(crate) mod work_kinds;
pub(crate) mod work_link_picker_modal;

pub(crate) use super::helpers::window_art_style;
pub(crate) use add_session_link_modal::*;
pub(crate) use agent_hooks_required_modal::*;
pub(crate) use agent_update_password_modal::*;
pub(crate) use chief_new_chat_modal::*;
pub(crate) use close_sessions_confirm_modal::*;
pub(crate) use coordinator_details_modal::*;
pub(crate) use coordinators_v2_intro_modal::*;
pub(crate) use create_linear_ticket_modal::*;
pub(crate) use create_worktree_modal::*;
pub(crate) use delayed_send_modal::*;
pub(crate) use delete_worktree_modal::*;
pub(crate) use edit_project_modal::*;
pub(crate) use export_transcript_modal::*;
pub(crate) use feedback_modal::*;
pub(crate) use find_prompts::*;
pub(crate) use flow_hello_modal::*;
pub(crate) use gbot_settings_modal::*;
pub(crate) use gbot_team_modal::*;
pub(crate) use hex_setup_modal::*;
pub(crate) use hey_ghostex_setup_modal::*;
pub(crate) use modal_window_frame::*;
pub(crate) use native_modal_kit::*;
pub(crate) use native_mode_intro_modal::*;
pub(crate) use new_bot_modal::*;
pub(crate) use new_coordinator_modal::*;
pub(crate) use new_gbot_modal::*;
pub(crate) use rename_session_modal::*;
pub(crate) use rename_worktree_modal::*;
pub(crate) use session_note_modal::*;
pub(crate) use toast::*;
pub(crate) use work_link_picker_modal::*;

/// AppKit child-window attachment on the desktop. The web platform's windows are canvases of one page, which the platform itself stacks.
pub(crate) fn attach_gpui_app_modal_window_to_main_window(
    _window: &mut gpui::Window,
    _main_window_native_view: *mut std::ffi::c_void,
) {
}
/// The Space editor dialog (the desktop's file): Settings' icon pickers and searchable lists use
/// its icon allowlist and scorer.
pub(crate) mod space_editor_modal;
pub(crate) mod window_name;

/// Where the Settings window was last left (the desktop's `visual_page_modal/frame.rs`, which moves
/// native windows across displays). A page's Settings opens centred over the page each time, so
/// there is no place to keep.
pub(crate) mod visual_page_modal {
    pub(crate) mod frame {
        pub(crate) struct FrameMemory;

        impl FrameMemory {
            pub(crate) fn save(&self) {}
        }

        pub(crate) static SETTINGS_WINDOW: FrameMemory = FrameMemory;

        pub(crate) fn keep_moved_frame<T: 'static>(
            _memory: &'static FrameMemory,
            _window: &mut gpui::Window,
            _cx: &mut gpui::Context<T>,
            _shown: fn(&T) -> bool,
        ) -> Option<gpui::Task<()>> {
            None
        }
    }
}

/// The 11.0.1 security notice's window size (`window/security_upgrade_modal.rs` on the desktop),
/// which `app_modal_kind.rs` reads; the page never opens that notice.
pub(crate) const SECURITY_UPGRADE_MODAL_WIDTH: f32 = 640.0;
pub(crate) const SECURITY_UPGRADE_MODAL_INITIAL_HEIGHT: f32 = 520.0;

/// The Linux Easy Connect helper notice's size (`window/easy_connect_helper_notice_modal.rs` on the
/// desktop), which `app_modal_kind.rs` reads; the page never opens it.
pub(crate) const EASY_CONNECT_HELPER_NOTICE_WIDTH: f32 = 440.0;
pub(crate) const EASY_CONNECT_HELPER_NOTICE_INITIAL_HEIGHT: f32 = 320.0;

/// The crash window's size (`window/crash_report_modal.rs` on the desktop), which
/// `app_modal_kind.rs` reads; the page never opens it.
pub(crate) const CRASH_REPORT_MODAL_WIDTH: f32 = 520.0;
pub(crate) const CRASH_REPORT_MODAL_INITIAL_HEIGHT: f32 = 300.0;

/// The Connect a device window's size (`window/connect_device_modal.rs` on the desktop), which
/// `app_modal_kind.rs` reads; the page never opens that window.
pub(crate) const CONNECT_DEVICE_MODAL_WIDTH: f32 = 560.0;
pub(crate) const CONNECT_DEVICE_MODAL_INITIAL_HEIGHT: f32 = 560.0;

/// The "Pick your main computer" window's size (`window/main_computer_modal.rs` on the desktop),
/// which [`crate::app::GpuiAppModalKind`] names; only the desktop app opens that window.
pub(crate) const MAIN_COMPUTER_MODAL_WIDTH: f32 = 440.0;
pub(crate) const MAIN_COMPUTER_MODAL_INITIAL_HEIGHT: f32 = 320.0;

/// The Move Coordinator window's size (`window/move_coordinator_modal.rs` on the desktop), named
/// the same way; a page is connected to its own computer only, so it moves none.
pub(crate) const MOVE_COORDINATOR_MODAL_WIDTH: f32 = 440.0;
pub(crate) const MOVE_COORDINATOR_MODAL_INITIAL_HEIGHT: f32 = 340.0;
