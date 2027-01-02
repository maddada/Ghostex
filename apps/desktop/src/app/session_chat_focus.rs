use crate::app::core::*;
use crate::app::model::ShellKeyboardOwner;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::model::focus_and_keyboard::*;
use crate::app::model::titlebar_mode::*;
use crate::prelude::*;
use crate::support_logs;

impl GhostexGpuiApp {
    /// CDXC:FocusRouting 2026-12-03 WHY:
    /// GPUI sends a key along the focused element's path in the frame it last drew, and installs a text input handler only for a field drawn while focused. When the focused field is a chat box that is no longer drawn (its chat was switched away), a key reaches only the window's outermost element: not the root's routing that types into the chat in front or holds keys for one still loading, and not any text field, so it is silently lost (#1116, letters missing after switching chats). The render-time handoff moves focus off it only when it runs at the right moment; this is GPUI's own focus-lost signal (the focused element left the drawn frame), so every switch path is covered. It acts only when the shell's keyboard owner is a different chat, parks the keyboard on the root (drawn in every frame, so the very next key is routed) and asks for the handoff again so the next render focuses the new chat box.
    /// Logs how the root routed a key typed into a chat within a few seconds of a keyboard handoff (a chat switch): `chatBackground` typed it into the chat box, `buffered` held it for a chat still loading, `chatField` found that chat's own field focused, `otherFocus` left it to another focused element. Never the key itself.
    pub(crate) fn note_chat_key_route_after_handoff(
        &self,
        session_id: TerminalSessionId,
        route: &'static str,
    ) {
        let Some(since) = self
            .keyboard_handoff_requested_at
            .map(|at| at.elapsed())
            .filter(|since| since.as_secs() < 3)
        else {
            return;
        };
        support_logs::append(
            support_logs::GpuiSupportLog::TerminalFocus,
            "gpui.terminalFocus.chatKeyRouted",
            serde_json::json!({
                "sessionId": session_id.0,
                "route": route,
                "sinceHandoffMs": since.as_millis() as u64,
            }),
        );
    }

    /// What had the keyboard is not drawn any more: `note_chat_key_route_after_handoff` says why
    /// a chat box that had it has to let go.
    ///
    /// CDXC:FocusRouting 2026-12-24 WHY:
    /// With a chat or page in front that sleeps nothing takes the keyboard over, so it stayed with what was gone, and after picking a Space whose chat sleeps no hotkey worked until a click. The root has it then, whatever had it before.
    pub(crate) fn move_keyboard_off_hidden_chat_field(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let owner = self.shell_keyboard_owner();
        if self.root_keeps_the_keys(&owner) {
            self.park_keyboard_on_root_for_loading_chat(window, cx);
            return;
        }
        let ShellKeyboardOwner::ChatComposer(owner_session_id) = owner else {
            return;
        };
        // Side panel chats and islands are drawn in this window too (see
        // `sync_session_chat_pane_focus`).
        let Some(lost_session_id) = self
            .native_chat_views
            .values()
            .chain(self.side_panel_chat_views())
            .chain(self.island_chat_views())
            .map(|view| view.read(cx))
            .find(|view| view.chat_text_field_focused(window, cx))
            .map(|view| view.config.shell_session_id)
        else {
            return;
        };
        if lost_session_id == owner_session_id {
            // The chat in front holds focus before its box is drawn. Moving focus here would
            // fight the handoff that re-focuses it every frame, so it is only recorded.
            support_logs::append(
                support_logs::GpuiSupportLog::TerminalFocus,
                "gpui.terminalFocus.ownerChatFieldNotDrawn",
                serde_json::json!({
                    "sessionId": owner_session_id.0,
                    "handoffPending": self.pending_keyboard_handoff.is_some(),
                    "sinceHandoffMs": self
                        .keyboard_handoff_requested_at
                        .map(|at| at.elapsed().as_millis() as u64),
                }),
            );
            return;
        }
        window.focus(&self.root_action_focus_handle, cx);
        if self.pending_keyboard_handoff.is_none() {
            self.request_keyboard_handoff_for_shell_focus(cx);
        }
        support_logs::append(
            support_logs::GpuiSupportLog::TerminalFocus,
            "gpui.terminalFocus.hiddenChatFieldFocusMoved",
            serde_json::json!({
                "hiddenSessionId": lost_session_id.0,
                "ownerSessionId": owner_session_id.0,
                "sinceHandoffMs": self
                    .keyboard_handoff_requested_at
                    .map(|at| at.elapsed().as_millis() as u64),
            }),
        );
        cx.notify();
    }

    /// CDXC:SessionChat 2026-09-06 DECISION:
    /// User: a focused chat pane keeps the composer's focus outline and a steady caret even when the input itself is blurred.
    /// Share the native pane-focus rules with the chat view independently of the optional pane outline and attention colors.
    pub(crate) fn sync_session_chat_pane_focus(
        &self,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) {
        for (session_id, view) in &self.native_chat_views {
            let focused = window.is_window_active()
                && !self.islands_on()
                && self.agents_chat_mode_sessions.contains(session_id)
                && self
                    .agents_workspace
                    .pane_id_for_session(*session_id)
                    .and_then(|pane_id| self.agents_workspace.find_leaf(pane_id))
                    .is_some_and(|leaf| {
                        leaf.tab_group.active_session_id() == Some(*session_id)
                            && (self.sidebar_focus_border_handoff_holds_pane(leaf.pane_id)
                                || self.should_show_focused_agents_leaf_border(leaf, window, cx))
                    });
            view.update(cx, |view, cx| {
                if view.pane_focused != focused {
                    view.set_pane_focused(focused);
                    view.sync_suggestion_window(cx);
                    cx.notify();
                }
            });
        }
        // The side chat on screen is focused while the view panel holds the shell focus.
        let side_chat_focused = window.is_window_active()
            && self.shell_focus == ShellFocusTarget::ProjectEditorSurface(TitlebarMode::SideChat);
        let on_screen = self.side_panel_chat_on_screen_shell_session();
        for view in self.side_panel_chat_views() {
            view.update(cx, |view, cx| {
                let focused = side_chat_focused && on_screen == Some(view.config.shell_session_id);
                if view.pane_focused != focused {
                    view.set_pane_focused(focused);
                    view.sync_suggestion_window(cx);
                    cx.notify();
                }
            });
        }
        let island = self
            .islands_focused_shell_session()
            .filter(|_| window.is_window_active());
        for view in self.island_chat_views() {
            view.update(cx, |view, cx| {
                let shell_session_id = view.config.shell_session_id;
                let behind =
                    view.maximized_window.is_none() && self.island_is_behind(shell_session_id);
                if view.pane_behind != behind {
                    view.pane_behind = behind;
                    if view.focus_requested {
                        cx.notify();
                    }
                }
                let focused = island == Some(shell_session_id);
                if view.pane_focused != focused {
                    view.set_pane_focused(focused);
                    view.sync_suggestion_window(cx);
                    cx.notify();
                }
            });
        }
    }
}
