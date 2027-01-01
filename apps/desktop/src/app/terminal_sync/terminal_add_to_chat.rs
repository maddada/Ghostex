//! The terminal's right-click Add to Chat: which chat takes the selection, and putting it there as
//! a terminal pill (gx-chat-core `composer/terminal_snippets.rs`).
//!
//! CDXC:SessionChat 2026-11-29 WHY:
//! The selection goes to the chat this terminal belongs to when it has one (an agent session shown
//! as its terminal switches to its chat, as the view toggle does), else to the chat on screen the
//! user used last: clicking a shell's pane makes that shell the sidebar's latest session, so the
//! sidebar's choice that Changes comments and Files annotations follow
//! (`docs_annotation_feedback_target`) would always name the terminal itself here. Only a session
//! on this computer's gxserver gets the pill: one on another computer may run a gxserver too old
//! to expand it on send, so it gets the block as text.

use ghostex_gx_chat_core::composer::terminal_snippets::TerminalSnippet;

use crate::app::core::*;
use crate::app::docs_annotation_feedback::DocsAnnotationFeedbackRpcTarget;
use crate::app::helpers::project::terminal_state_types::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::model::terminal_session_state::*;

impl GhostexGpuiApp {
    /// The agent session whose chat takes text added from `target`'s terminal, or `None` when no
    /// chat can (the row is then left out of the menu).
    pub(crate) fn terminal_add_to_chat_target(
        &self,
        target: GpuiEngineTerminalEventTarget,
    ) -> Option<TerminalSessionId> {
        // The panes and their chats are out of sight: only the island's own session can take it.
        if self.islands_on() {
            let GpuiEngineTerminalEventTarget::Agents(session_id) = target else {
                return None;
            };
            return self.island_chat_agent(session_id).map(|_| session_id);
        }
        let has_chat = |session_id: TerminalSessionId| {
            self.agents_workspace
                .session(session_id)
                .is_some_and(|session| {
                    session.presentation_state == TerminalSessionPresentationState::Running
                })
                && self
                    .agents_session_chat_transcript_agent(session_id)
                    .is_some()
        };
        if let GpuiEngineTerminalEventTarget::Agents(session_id) = target
            && has_chat(session_id)
        {
            return Some(session_id);
        }
        let shows_chat = |session_id: TerminalSessionId| {
            self.agents_chat_mode_sessions.contains(&session_id) && has_chat(session_id)
        };
        let pane_id = self.agents_workspace.most_recent_pane_where(|leaf| {
            leaf.tab_group
                .active_session_id()
                .is_some_and(|session_id| shows_chat(session_id))
        })?;
        self.agents_workspace.active_session_in_pane(pane_id)
    }

    /// Adds `selection` from `target`'s terminal to its chat's box as a terminal pill.
    pub(crate) fn add_terminal_selection_to_chat(
        &mut self,
        target: GpuiEngineTerminalEventTarget,
        selection: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(snippet) = TerminalSnippet::from_selection(selection) else {
            return;
        };
        let Some(session_id) = self.terminal_add_to_chat_target(target) else {
            return;
        };
        if self.islands_on() {
            self.islands_switch_view(session_id, cx);
        } else if !self.agents_chat_mode_sessions.contains(&session_id) {
            self.request_terminal_handoff_to_session_chat(session_id, cx);
        }
        if let Some(pane_id) = self.agents_workspace.pane_id_for_session(session_id) {
            self.agents_workspace.select_tab(pane_id, session_id);
            self.scroll_workspace_pane_active_tab(pane_id);
        }
        // The computer's own gxserver is this build and expands the pill on send; a session on
        // another computer may run an older one that would type the pill's raw link, so it gets
        // the block itself.
        let content = match self.docs_annotation_feedback_rpc_target(session_id) {
            Some(DocsAnnotationFeedbackRpcTarget::Local { .. }) => snippet.reference(),
            _ => snippet.block(),
        };
        self.append_to_session_chat_composer(session_id, &content, cx);
        cx.notify();
    }
}
