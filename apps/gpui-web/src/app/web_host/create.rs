//! The page's answers to what the desktop's create files (`gx_store/create/`) hand to its native side: a browser open becomes a new browser tab of the page's own browser, a Windows or onboarding create path the page never takes is answered honestly, and the agent launch placeholder (a desktop pane tab) is not drawn.
use gpui::{Context, Window};
use serde_json::Value;

use crate::GhostexGpuiApp;
use crate::app::model::{
    GpuiSidebarOpenBrowserUrlMessage, GpuiSidebarWorkspaceTerminalFocusMessage,
};

impl GhostexGpuiApp {
    /// New Browser Tab and Quick Browser Tab open a Browser pane on the desktop; the page opens the URL in a new tab of the browser it runs in.
    pub(crate) fn open_browser_url_from_renderer_command(
        &mut self,
        message: GpuiSidebarOpenBrowserUrlMessage,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        if let Some(window) = web_sys::window() {
            let address = self.browser_open_address(&message);
            let _ = window.open_with_url_and_target(&address, "_blank");
        }
    }

    /// The page switches projects at once (`project_switch_pending_requests` is never filled), so there is nothing to land.
    pub(crate) fn flush_coalesced_project_switch_requests(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    /// The Windows (WSL) project agent create: `cfg!(target_os = "windows")` is false in a page.
    pub(crate) fn receive_sidebar_create_project_agent_payload(
        &mut self,
        _payload: &str,
        cx: &mut Context<Self>,
    ) {
        self.dispatch_gpui_workspace_action_toast("warning", "Agent unavailable", "", cx);
    }

    pub(crate) fn receive_sidebar_create_project_agent_payload_with_draft_move(
        &mut self,
        payload: &str,
        _draft_move: Option<crate::app::gx_store::unified_new_session::PendingDraftMove>,
        cx: &mut Context<Self>,
    ) {
        self.receive_sidebar_create_project_agent_payload(payload, cx);
    }

    /// The Windows (WSL) project terminal create: `cfg!(target_os = "windows")` is false in a page.
    pub(crate) fn receive_sidebar_create_project_terminal_payload(
        &mut self,
        _payload: &str,
        cx: &mut Context<Self>,
    ) {
        self.dispatch_gpui_workspace_action_toast("warning", "Terminal unavailable", "", cx);
    }

    /// The first-launch onboarding's result; the page has no onboarding.
    pub(crate) fn dispatch_gpui_first_launch_create_project_session_result(
        &mut self,
        _request_id: &str,
        _ok: bool,
        _error: Option<&str>,
        _cx: &mut Context<Self>,
    ) {
    }

    /// The store's answer to a board request (agents and links, Start work, Go to agent), checked
    /// and handed to the Board by the same code as on the desktop (`gx_store/create/board.rs`);
    /// the page has no Automate view or CEF page to pass anything else to.
    pub(crate) fn receive_sidebar_project_board_conversation_response_payload(
        &mut self,
        payload: &str,
        cx: &mut Context<Self>,
    ) {
        let _ = self.gx_store_route_board_conversation_response(payload, cx);
    }

    /// The desktop draws a placeholder tab while an agent starts; the page shows the session once it opens.
    pub(crate) fn adopt_agent_launch_placeholder(
        &mut self,
        _message: &GpuiSidebarWorkspaceTerminalFocusMessage,
        _cx: &mut Context<Self>,
    ) {
    }

    pub(crate) fn adopt_remote_agent_launch_placeholder(
        &mut self,
        _remote_machine_id: &str,
        _project_id: &str,
        _session_id: &str,
        _cx: &mut Context<Self>,
    ) -> bool {
        false
    }

    pub(crate) fn cancel_agent_launch_placeholder_for_group(
        &mut self,
        _group_id: Option<&str>,
        _cx: &mut Context<Self>,
    ) {
    }

    pub(crate) fn discard_created_session_if_placeholder_closed_by_user(
        &mut self,
        _remote_machine_id: Option<&str>,
        _project_id: &str,
        _session_id: &str,
        _cx: &mut Context<Self>,
    ) -> bool {
        false
    }

    /// The desktop selects a new terminal's tab before its attach returns; the page's open already shows the session.
    pub(crate) fn show_created_terminal_tab_while_attaching(
        &mut self,
        _project_id: &str,
        _session_id: &str,
        _cx: &mut Context<Self>,
    ) {
    }

    /// The desktop's pane tab switches to Chat through a launch intent; the page opens the session on the surface the focus prefers.
    pub(crate) fn arm_created_session_chat_launch_intent(
        &mut self,
        _key: crate::app::model::GpuiLocalWorkspaceSessionKey,
    ) {
    }

    /// The same for an open that names no view: the page shows an agent session in Chat unless its terminal toggle is on.
    pub(crate) fn arm_local_default_view_chat_launch_intent(
        &mut self,
        _key: crate::app::model::GpuiLocalWorkspaceSessionKey,
    ) {
    }

    /// The desktop drops its cached menu inputs after a write; the page builds its menu inputs on every update.
    pub(crate) fn gx_store_note_menu_host_write(&mut self, _command: &Value) {}

    /// The desktop keeps the last-used agent in a field; the page reads the stored key whenever it builds its menus.
    pub(crate) fn note_primary_agent_launcher(
        &mut self,
        _agent_id: &str,
        _choices: &ghostex_gx_core::AgentChoices,
    ) {
    }
}

impl GhostexGpuiApp {
    /// A daemon toast (Load Sessions); the page shows it like any other.
    pub(crate) fn show_gpui_gxserver_bootstrap_toast(
        &mut self,
        level: &str,
        title: &str,
        description: &str,
        _persistent: bool,
        cx: &mut Context<Self>,
    ) {
        self.dispatch_gpui_workspace_action_toast(level, title, description, cx);
    }

    /// The empty list's Try now. Starting Ghostex is the app's job and a page cannot do it, so the
    /// page only stops waiting and connects again at once.
    pub(crate) fn start_gpui_local_gxserver_bootstrap(
        &mut self,
        _show_loading_toast: bool,
        _cx: &mut Context<Self>,
    ) {
        self.gx_store_retry_now();
    }

    /// The desktop's Resources panel; the page has none.
    pub(crate) fn dispatch_gpui_titlebar_resources_project_state_update(
        &mut self,
        _cx: &mut Context<Self>,
    ) {
    }

    /// A Settings patch (a machine tab's Hide Machine). gxserver has no settings write the page could call, so the change is refused with a toast.
    pub(crate) fn handle_gpui_app_modal_update_settings_patch_message(
        &mut self,
        _message: &Value,
        cx: &mut Context<Self>,
    ) {
        self.dispatch_gpui_workspace_action_toast(
            "info",
            "Change this in the Ghostex app",
            "Settings are not saved from the browser.",
            cx,
        );
    }

    /// The desktop's agent launch placeholder tab; the page opens the session when it exists.
    pub(crate) fn stage_agent_launch_placeholder(
        &mut self,
        _command: &Value,
        _cx: &mut Context<Self>,
    ) {
    }
}

impl GhostexGpuiApp {
    /// The menus' facts as the desktop's `gx_store_menu_host` builds them; the page keeps them on the store (`gx_store/host.rs`).
    pub(crate) fn gx_store_menu_host(&self) -> ghostex_gx_core::MenuHost {
        self.gx_store.menu_host.clone()
    }

    /// A Switch Account's progress on the session's terminal; the page draws no pane bar to show it on, and the row's own state follows the switch.
    pub(crate) fn set_session_account_switch_progress(
        &mut self,
        _key: crate::app::helpers::GpuiWorkspaceTerminalSessionKey,
        _progress: &Value,
        _page_generation: Option<u64>,
        _cx: &mut Context<Self>,
    ) {
    }

    /// The terminal bar's menu; the page has none, so nothing opens it.
    pub(crate) fn close_terminal_agent_action_bar_menu(&mut self, _cx: &mut Context<Self>) {}
}
