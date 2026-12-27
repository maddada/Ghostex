//! Which of Settings > Hotkeys work in the browser, and what they run there.
//! `gx_store/shared_settings_sync.rs` binds them at the person's own keys; the desktop runs the
//! same ids in `delayed_send/app_modal_sidebar_command/hotkey_action.rs`.
use gpui::Window;
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::hotkeys::{
    GPUI_DEFAULT_GHOSTEX_HOTKEYS, gpui_chat_owned_hotkey_action_id, gpui_configured_hotkey_key,
    gpui_hotkey_feature_enabled, gpui_keystroke_from_shared_hotkey,
};
use crate::app::model::{TitlebarMode, gpui_app_modal_kind_for_hotkey_action_id};

/// CDXC:Hotkeys 2026-12-25 DECISION:
/// User, on hotkeys in the browser (pick "Turn on the ones a browser allows"): "Sidebar, Search, Commands, Settings, Rename and others. The browser keeps Ctrl+N, Ctrl+T and Ctrl+W for itself, so those disappear from the menus." So the page binds every hotkey it can run, at the key Settings > Hotkeys gives it, and a menu or tooltip names a key only when pressing it here does something. An id outside this list is not bound, so its key keeps its meaning in the browser.
pub(crate) const WEB_HOTKEY_ACTION_IDS: &[&str] = &[
    "createAgentSession",
    "createSession",
    "reopenClosedSession",
    "openSearch",
    "openCommandPalette",
    "openSessionSearchPalette",
    "openProjectSearchPalette",
    "openQuickAccessFiles",
    "openFindPrompts",
    "openSettings",
    "openHotkeys",
    "toggleScreenshotMode",
    "toggleSidebarCollapsed",
    "navigateHistoryBack",
    "navigateHistoryForward",
    "toggleViewPanel",
    "switchKanbanView",
    "switchChangesView",
    "toggleChatView",
    "renameActiveSession",
    "sessionNote",
    "delayedSend",
    "closeAfterDone",
    "forkSession",
    "reloadSession",
    "sleepFocusedSession",
    "wakeFocusedSession",
    "closeFocusedSession",
    "pinFocusedSession",
    "snoozeFocusedSession",
    "parkFocusedSession",
    "copyFocusedSessionLink",
    "exportTranscript",
    "openModelPicker",
    "promptEditor",
    "attachFileOrFolder",
    "stashPrompt",
    "stashedPrompts",
    "toggleAgentActions",
    "focusChatComposer",
    "focusSessionInbox",
    "openCatchUp",
    "nextWaitingQuestion",
    "previousWaitingQuestion",
    "questionAnswerUp",
    "questionAnswerDown",
    "questionPick",
    "questionNote",
    "copyLastChatCodeBlock",
    "copyLastChatReply",
    "toggleChatSummaryMode",
    "toggleChatComposerMaximized",
    "toggleChatFilesLinks",
    "previousChatPrompt",
    "nextChatPrompt",
    "readAloudLastReply",
    "readAloudStop",
    "goToSpace1",
    "goToSpace2",
    "goToSpace3",
    "goToSpace4",
    "goToSpace5",
    "goToSpace6",
    "goToSpace7",
    "goToSpace8",
    "goToSpace9",
    "goToWorkspace1",
    "goToWorkspace2",
    "goToWorkspace3",
    "goToWorkspace4",
    "goToWorkspace5",
    "goToWorkspace6",
    "goToWorkspace7",
    "goToWorkspace8",
    "goToWorkspace9",
];

/// Hotkeys the page answers without a binding of its own here: the chat box's (its key context),
/// Find in a chat, and the keys of a notice that asks to switch (`toasts.rs`).
fn answered_elsewhere(action_id: &str) -> bool {
    gpui_chat_owned_hotkey_action_id(action_id)
        || matches!(
            action_id,
            "findInFocusedView" | "acceptSwitchRequestToast" | "openSwitchRequestExternal"
        )
}

/// Whether pressing `chord` (as Settings saves it) runs `action_id` in this page.
pub(crate) fn web_hotkey_works(action_id: &str, chord: &str) -> bool {
    (WEB_HOTKEY_ACTION_IDS.contains(&action_id) || answered_elsewhere(action_id))
        && web_chord_reaches_page(chord)
}

/// The hotkeys whose saved key does nothing in this page, for Quick Access's Commands rows.
pub(crate) fn web_dead_hotkeys() -> std::collections::BTreeSet<String> {
    GPUI_DEFAULT_GHOSTEX_HOTKEYS
        .iter()
        .map(|(action_id, _)| *action_id)
        .filter(|action_id| {
            gpui_configured_hotkey_key(action_id)
                .is_none_or(|chord| !web_hotkey_works(action_id, &chord))
        })
        .map(str::to_string)
        .collect()
}

/// Whether the browser hands `chord` to the page as the key it was saved as.
pub(crate) fn web_chord_reaches_page(chord: &str) -> bool {
    // A key without Ctrl, Alt or Cmd (the Session Inbox's arrows) is an ordinary key press.
    let Some(keystrokes) = gpui_keystroke_from_shared_hotkey(chord) else {
        return true;
    };
    keystrokes.split_whitespace().all(|keystroke| {
        // `ctrl-shift-p`; the key itself may be the minus sign.
        let split = keystroke.trim_end_matches('-').len();
        let (modifiers, key) = match keystroke[..split].rfind('-') {
            _ if split < keystroke.len() => (&keystroke[..split], "-"),
            Some(dash) => (&keystroke[..dash], &keystroke[dash + 1..]),
            None => ("", keystroke),
        };
        let held = |name: &str| modifiers.split('-').any(|modifier| modifier == name);
        let (alt, shift) = (held("alt"), held("shift"));
        let command = held("ctrl") || held("cmd");
        // New window, new tab, close, quit and the browser's own tab switching (and their
        // Shift twins: a private window, the last closed tab) never reach a page.
        let kept_by_browser = command
                && !alt
                && matches!(key, "n" | "t" | "w" | "q" | "tab" | "pageup" | "pagedown")
                // Firefox's private window.
                || command && shift && key == "p" && !alt && is_firefox()
                || alt && key == "f4";
        let typed_character = key.chars().count() == 1;
        // CDXC:Hotkeys 2026-12-25 WHY:
        // A page is told the character a key types, not the key: Shift+1 arrives as "!" and Option+S on a Mac as "ß", so a chord saved as Alt+Shift+1 or Alt+S never matches there.
        let arrives_as_another_character = typed_character
            && (shift && !key.chars().all(char::is_alphabetic)
                || alt && crate::terminal_element::uses_macos_text_editing());
        !kept_by_browser && !arrives_as_another_character
    })
}

fn is_firefox() -> bool {
    web_sys::window()
        .and_then(|window| window.navigator().user_agent().ok())
        .is_some_and(|agent| agent.contains("Firefox"))
}

/// The number at the end of `goToSpace3` or `goToWorkspace3`.
fn slot(action_id: &str, prefix: &str) -> Option<usize> {
    action_id.strip_prefix(prefix)?.parse().ok()
}

impl GhostexGpuiApp {
    /// The chat on screen: none while the work area shows its terminal or one of the hub pages.
    pub(crate) fn web_focused_chat(
        &self,
    ) -> Option<gpui::Entity<crate::app::native_chat::state::NativeChatView>> {
        let open = self
            .web_visible_session()
            .filter(|open| !self.web_hub_page_open() && !self.web_shows_terminal(open))?;
        self.native_chats.get(open).map(|(_, view)| view.clone())
    }

    /// Runs a hotkey pressed in the page. False when it had nothing to act on, so the key keeps its
    /// ordinary meaning in the chat box or terminal that has the keyboard.
    pub(crate) fn web_run_pressed_hotkey(
        &mut self,
        action_id: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        // These have arms of their own in `app_modal_commands.rs`.
        if matches!(action_id, "openFindPrompts" | "reopenClosedSession")
            || ghostex_gx_core::FocusedSessionMenuAction::from_hotkey_action_id(action_id).is_some()
        {
            return self.run_configured_ghostex_hotkey(action_id, window, cx);
        }
        gpui_hotkey_feature_enabled(action_id) && self.web_run_hotkey_action(action_id, window, cx)
    }

    /// Runs a hotkey, or the Quick Access Commands row of the same id. False when there is nothing
    /// for it to act on, so its key goes on to whatever has the keyboard.
    pub(super) fn web_run_hotkey_action(
        &mut self,
        action_id: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if let Some(position) = slot(action_id, "goToSpace") {
            self.go_to_native_space(position, cx);
            return true;
        }
        if let Some(position) = slot(action_id, "goToWorkspace") {
            self.gx_store_go_to_workspace(position, cx);
            return true;
        }
        match action_id {
            "createAgentSession" => self.start_new_agent_session(cx),
            "createSession" => self.gx_store_create_terminal(None, cx).detach(),
            "toggleScreenshotMode" => self.toggle_screenshot_mode(cx),
            "toggleSidebarCollapsed" => self.toggle_sidebar_from_user(cx),
            // The header's arrows (`page_history.rs`).
            "navigateHistoryBack" => self.request_navigation_history_navigation("back", cx),
            "navigateHistoryForward" => self.request_navigation_history_navigation("forward", cx),
            // The side panel and the views a page can draw in it (`side_panel.rs`).
            "toggleViewPanel" => self.toggle_view_panel(cx),
            "switchKanbanView" => return self.web_open_view(TitlebarMode::Kanban, cx),
            "switchChangesView" => return self.web_open_view(TitlebarMode::Changes, cx),
            "toggleChatView" => {
                if self.web_visible_session().is_none() {
                    return false;
                }
                self.web_show_terminal(!self.show_terminal, cx);
            }
            "openModelPicker" => return self.request_focused_session_model_picker(window, cx),
            "readAloudStop" => crate::app::gx_chat::read_aloud_stop(),
            // A chat box maximizes or restores (CDXC:Hotkeys 2026-10-25 DECISION in native_chat/maximized.rs).
            "promptEditor" => {
                return self.run_focused_chat_hotkey("toggleChatComposerMaximized", window, cx);
            }
            "renameActiveSession" => return self.web_run_open_session_control("rename", cx),
            "exportTranscript" => {
                return self.web_run_open_session_control("exportTranscript", cx);
            }
            "sessionNote" => return self.web_run_open_session_row("note", None, cx),
            "delayedSend" => return self.web_run_open_session_row("delayedSend", None, cx),
            "closeAfterDone" => return self.web_run_open_session_row("closeAfterDone", None, cx),
            "forkSession" => return self.web_run_open_session_row("fork", None, cx),
            "reloadSession" => return self.web_run_open_session_row("fullReload", None, cx),
            "closeFocusedSession" => return self.web_run_open_session_row("close", None, cx),
            "sleepFocusedSession" => {
                return self.web_run_open_session_row("sleep", Some(true), cx);
            }
            "wakeFocusedSession" => {
                return self.web_run_open_session_row("sleep", Some(false), cx);
            }
            _ => {
                if self.run_focused_chat_hotkey(action_id, window, cx) {
                    return true;
                }
                let Some(kind) = gpui_app_modal_kind_for_hotkey_action_id(action_id) else {
                    return false;
                };
                self.open_app_modal_from_bridge(kind.open_message(), cx);
            }
        }
        true
    }

    /// What the open chat's own More actions menu does for `action` (`chat_host.rs`).
    fn web_run_open_session_control(&mut self, action: &str, cx: &mut gpui::Context<Self>) -> bool {
        let Some(session) = self.web_visible_session().cloned() else {
            return false;
        };
        self.web_chat_session_control(&session, &json!({ "action": action }), cx)
    }

    /// Runs the open session's own menu row in `place` (gx-core `session_menu_places`), so a
    /// hotkey does what the row does and nothing where the menu offers no such row. `sleeping`
    /// picks which way the Sleep row has to go: Sleep on a sleeping session does nothing.
    fn web_run_open_session_row(
        &mut self,
        place: &str,
        sleeping: Option<bool>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(command) = self
            .web_visible_session()
            .cloned()
            .and_then(|session| self.gx_store_session_menu_places(&session))
            .and_then(|places| places.into_iter().find(|(id, _)| id == place))
            .and_then(|(_, rows)| rows.first().map(|row| row["command"].clone()))
            .filter(Value::is_object)
        else {
            return false;
        };
        if sleeping.is_none_or(|sleeping| command["message"]["sleeping"] == sleeping) {
            self.dispatch_native_sidebar_ui(command, cx);
        }
        true
    }
}
