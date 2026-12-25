//! The shortcuts pressed in a popup that are about a chat.
//!
//! CDXC:SessionPopup 2026-12-25 WHY:
//! Every shortcut of a popup ran in the main window, so Dictate, Stash Prompt, Saved Prompts, Attach and the like went to the chat in front there: words meant for one chat landed in another, also one of another project. Those about a chat or its terminal are for the one this window shows. When it shows only a card, because the main window is at another project, they do nothing.

use gpui::{Context, Window};

use super::SessionPopupId;
use crate::GhostexGpuiApp;
use crate::app::helpers::GpuiEngineTerminalEventTarget;
use crate::app::hotkeys::{gpui_focused_chat_hotkey_action_id, gpui_hotkey_feature_enabled};

/// SEE-ALSO: `run_gpui_terminal_toolbar_hotkey_action` (terminal_input/paste_and_shortcuts.rs), which answers these for the main window.
fn is_about_the_session(action_id: &str) -> bool {
    gpui_focused_chat_hotkey_action_id(action_id)
        || matches!(
            action_id,
            "promptEditor"
                | "attachFileOrFolder"
                | "exportTranscript"
                | "sessionNote"
                | "stashPrompt"
                | "stashedPrompts"
                | "toggleAgentActions"
                | "scrollTerminalToTop"
                | "scrollTerminalToBottom"
                | "openModelPicker"
        )
}

impl GhostexGpuiApp {
    /// Returns false for a shortcut that is the main window's.
    pub(super) fn run_session_popup_hotkey(
        &mut self,
        popup: SessionPopupId,
        action_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !is_about_the_session(action_id) || !gpui_hotkey_feature_enabled(action_id) {
            return false;
        }
        if self.step_question_in_live_page(action_id, cx) {
            return true;
        }
        let shown = self.session_popups.get(popup);
        let key = shown.and_then(|popup| popup.active_key());
        let Some(session) = key.and_then(|key| self.session_popup_shell_session(&key)) else {
            return true;
        };
        match action_id {
            "sessionNote" => {
                self.dispatch_gpui_workspace_terminal_runtime_action(
                    "openSessionNote",
                    session,
                    cx,
                );
                return true;
            }
            "openModelPicker" => {
                self.request_session_model_picker(session, window, cx);
                return true;
            }
            _ => {}
        }
        if let Some(chat) = self.chat_shown_for(session) {
            let action_id = match action_id {
                "promptEditor" => "toggleChatComposerMaximized",
                other => other,
            };
            self.run_chat_hotkey(session, chat, action_id, window, cx);
            return true;
        }
        let terminal = self.agents_terminal_record(session);
        let Some(runtime) = terminal.map(|terminal| terminal.runtime_session_id) else {
            return true;
        };
        let target = GpuiEngineTerminalEventTarget::Agents(session);
        match action_id {
            "promptEditor" => self.handle_gpui_engine_prompt_editor_shortcut(target, runtime, cx),
            _ => self.run_terminal_hotkey(target, runtime, action_id, window, cx),
        }
        true
    }
}
