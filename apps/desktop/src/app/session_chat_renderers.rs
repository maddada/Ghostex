use crate::app::core::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::native_chat::state::NativeChatView;

/// A chat's in-flight native request (file picker or Downloads image save).
///
/// CDXC:SessionChat 2026-12-28 WHY:
/// Flow chats (`islands.chats`), popped-out Flow windows (also in `islands.chats`) and Side Chat
/// tabs (`side_panel_chats`) have no `agents_chat_page_states` entry, which belongs only to
/// Classic Agents tabs. Looking up only `agents_chat_page_states` silently dropped Attach a file
/// or folder and Save Image in every Flow chat, Side Chat and popped-out Flow window on every OS
/// (GitHub #3073). Resolving the chat once through `native_chat_view_for_shell_session` and
/// holding its weak entity lands the result in the exact chat that asked even when another pane,
/// lane or project is in front by then, while still pinning a Classic tab's
/// `pending_native_requests` against warm-pool eviction when it has one.
pub(crate) struct SessionChatNativeRequest {
    view: gpui::WeakEntity<NativeChatView>,
    generation: Option<u64>,
}

impl GhostexGpuiApp {
    pub(crate) fn begin_session_chat_native_request(
        &mut self,
        session_id: TerminalSessionId,
    ) -> Option<SessionChatNativeRequest> {
        let view = self.native_chat_view_for_shell_session(session_id)?;
        let generation = self
            .agents_chat_page_states
            .get_mut(&session_id)
            .map(|state| {
                state.pending_native_requests += 1;
                state.generation
            });
        Some(SessionChatNativeRequest {
            view: view.downgrade(),
            generation,
        })
    }

    pub(crate) fn finish_session_chat_native_request(
        &mut self,
        request: &SessionChatNativeRequest,
    ) {
        let Some(generation) = request.generation else {
            return;
        };
        for state in self.agents_chat_page_states.values_mut().chain(
            self.parked_agents_chat_runtimes_by_project
                .values_mut()
                .flat_map(|parked| parked.page_states.values_mut()),
        ) {
            if state.generation == generation {
                state.pending_native_requests = state.pending_native_requests.saturating_sub(1);
                break;
            }
        }
    }

    pub(crate) fn deliver_session_chat_native_response(
        &mut self,
        request: SessionChatNativeRequest,
        callback: &str,
        payload: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        self.finish_session_chat_native_request(&request);
        let Some(view) = request.view.upgrade() else {
            return;
        };
        view.update(cx, |view, cx| view.receive_callback(callback, payload, cx));
    }
}
