//! The shortcuts pressed in a popup that are about a chat.
//!
//! CDXC:SessionPopup 2026-12-25 WHY:
//! Every shortcut of a popup ran in the main window, so Dictate, Stash Prompt, Saved Prompts, Attach and the like went to the chat in front there: words meant for one chat landed in another, also one of another project, and Close After Done, Full Reload or Park closed, restarted or put away a chat the user was not looking at. Those about a chat or its terminal are for the one this window shows. When it shows only a card, because the main window is at another project, they do nothing.

use ghostex_gx_core::{FocusedSessionMenuAction, SessionKey};
use gpui::{Context, Window};

use super::SessionPopupId;
use crate::app::helpers::GpuiEngineTerminalEventTarget;
use crate::app::hotkeys::{gpui_focused_chat_hotkey_action_id, gpui_hotkey_feature_enabled};
use crate::{GhostexGpuiApp, TerminalSessionId};

/// Those the session itself answers, whether it shows its chat or its terminal.
///
/// SEE-ALSO: delayed_send/app_modal_sidebar_command/hotkey_action.rs, which answers these for the main window.
fn is_about_the_whole_session(action_id: &str) -> bool {
    matches!(
        action_id,
        "sessionNote"
            | "openModelPicker"
            | "toggleChatView"
            | "renameActiveSession"
            | "generateSessionTitle"
            | "delayedSend"
            | "closeAfterDone"
            | "forkSession"
            | "reloadSession"
            | "pinFocusedSession"
            | "snoozeFocusedSession"
            | "parkFocusedSession"
            | "copyFocusedSessionLink"
            | "voiceCallAboutSession"
    )
}

/// SEE-ALSO: `run_gpui_terminal_toolbar_hotkey_action` (terminal_input/paste_and_shortcuts.rs), which answers these for the main window.
fn is_about_the_session(action_id: &str) -> bool {
    is_about_the_whole_session(action_id)
        || gpui_focused_chat_hotkey_action_id(action_id)
        || matches!(
            action_id,
            "promptEditor"
                | "attachFileOrFolder"
                | "exportTranscript"
                | "stashPrompt"
                | "stashedPrompts"
                | "toggleAgentActions"
                | "scrollTerminalToTop"
                | "scrollTerminalToBottom"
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
        let key = key.and_then(|key| Some((self.session_popup_shell_session(&key)?, key)));
        let Some((session, key)) = key else {
            return true;
        };
        if is_about_the_whole_session(action_id) {
            self.run_hotkey_of_popup_session(session, key, action_id, window, cx);
            return true;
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

    fn run_hotkey_of_popup_session(
        &mut self,
        session: TerminalSessionId,
        key: SessionKey,
        action_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let of_the_row = match action_id {
            "pinFocusedSession" => FocusedSessionMenuAction::Pin,
            "snoozeFocusedSession" => FocusedSessionMenuAction::Snooze,
            "parkFocusedSession" => FocusedSessionMenuAction::Park,
            "copyFocusedSessionLink" => FocusedSessionMenuAction::CopyLink,
            "toggleChatView" => return self.handoff_agents_session_chat_mode(session, cx),
            "generateSessionTitle" => return self.gx_store_generate_session_title(&key, cx),
            "openModelPicker" => {
                self.request_session_model_picker(session, window, cx);
                return;
            }
            "renameActiveSession" => {
                self.open_gpui_rename_session_modal_for_agents_tab(session, cx);
                return;
            }
            "delayedSend" => {
                self.open_gpui_delayed_send_modal_for_agents_session(session, cx);
                return;
            }
            "closeAfterDone" => {
                self.toggle_gpui_close_after_done_for_agents_session(session, cx);
                return;
            }
            "voiceCallAboutSession" => {
                if let Some(target) = self.voice_call_target_for(key) {
                    self.voice_call_about(target, window, cx);
                }
                return;
            }
            _ => {
                let action = match action_id {
                    "sessionNote" => "openSessionNote",
                    "reloadSession" => "fullReloadSession",
                    other => other,
                };
                self.dispatch_gpui_workspace_terminal_runtime_action(action, session, cx);
                return;
            }
        };
        // Snooze and Park may ask with the sidebar's own menu, which the main window draws.
        let Some(main) = self.main_window_handle else {
            return;
        };
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, window, cx| {
                let _ = app.update(cx, |app, cx| {
                    let row = key.to_sidebar_session_id();
                    app.gx_store_run_focused_session_menu_action(&row, of_the_row, window, cx);
                });
            });
        });
    }
}
