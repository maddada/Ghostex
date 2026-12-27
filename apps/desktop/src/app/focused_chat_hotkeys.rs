//! Focus Chat Box, Copy Last Code Block, Copy Last Reply, Toggle Summary Mode, Maximize Chat Box,
//! Files & Links, Dictate and Read Last Reply Aloud, answered for the chat of the focused session. The per-chat work is in `native_chat/chat_hotkeys.rs`.
use crate::app::core::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::model::app_modal_kind::*;
use crate::prelude::*;

impl GhostexGpuiApp {
    /// The chat on screen that has the focus: the focused pane's while it shows its chat, or the
    /// focused island's.
    pub(crate) fn focused_native_chat(
        &self,
    ) -> Option<gpui::Entity<crate::app::native_chat::state::NativeChatView>> {
        self.chat_shown_for(self.focused_agents_or_companion_shell_session_id()?)
    }

    /// The chat of `session_id` while it shows that and not its terminal.
    pub(crate) fn chat_shown_for(
        &self,
        session_id: TerminalSessionId,
    ) -> Option<gpui::Entity<crate::app::native_chat::state::NativeChatView>> {
        if self.is_island_shell_session(session_id) {
            return self.island_chat_view_for_shell_session(session_id);
        }
        self.agents_chat_mode_sessions
            .contains(&session_id)
            .then(|| self.native_chat_views.get(&session_id).cloned())
            .flatten()
    }

    /// CDXC:Hotkeys 2026-09-25 WHY:
    /// The chat's key context only covers its chat box, so binding these there made Shift+Esc fire only when the chat box already had focus (the user found it did nothing). They are app hotkeys instead, acting on the chat shown for the focused session from anywhere in the window. Returns false when that session is not in chat view, so the key keeps its ordinary meaning.
    pub(crate) fn run_focused_chat_hotkey(
        &mut self,
        action_id: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.step_question_in_live_page(action_id, cx) {
            return true;
        }
        let (Some(session_id), Some(view)) = (
            self.focused_agents_or_companion_shell_session_id(),
            self.focused_native_chat(),
        ) else {
            return false;
        };
        self.run_chat_hotkey(session_id, view, action_id, window, cx)
    }

    pub(crate) fn step_question_in_live_page(
        &mut self,
        action_id: &str,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        // The question keys step the Live page shown in its window, if one is (CDXC:Hotkeys
        // 2026-12-03 DECISION in packages/settings-catalog/src/hotkey_definitions.rs).
        crate::app::hotkeys::gpui_question_step_for_action(action_id).is_some()
            && self
                .update_native_app_modal(
                    GpuiAppModalKind::VisualPage,
                    cx,
                    |modal: &mut crate::app::window::visual_page_modal::GpuiVisualPageModalWindow,
                     _,
                     cx| modal.run_question_step(action_id, cx),
                )
                .unwrap_or_else(|| {
                    self.gx_air_page_shown(cx).is_some_and(|page| {
                        page.update(cx, |page, cx| page.run_question_step(action_id, cx))
                    })
                })
    }

    /// The same for the chat of `session_id`, which `window` shows.
    pub(crate) fn run_chat_hotkey(
        &mut self,
        session_id: TerminalSessionId,
        view: gpui::Entity<crate::app::native_chat::state::NativeChatView>,
        action_id: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        // The chat's own Session Inbox and forms (native_chat/question_steps.rs).
        if let Some(step) = crate::app::hotkeys::gpui_question_step_for_action(action_id) {
            return view.update(cx, |view, cx| {
                view.question_step_from_hotkey(step, window, cx)
            });
        }
        match action_id {
            "focusChatComposer" => {
                self.reclaim_gpui_root_for_native_chat_composer(window);
                view.update(cx, |view, cx| view.focus_composer_from_hotkey(window, cx));
                true
            }
            "focusSessionInbox" => {
                self.reclaim_gpui_root_for_native_chat_composer(window);
                view.update(cx, |view, cx| view.focus_inbox_from_hotkey(window, cx))
            }
            "openCatchUp" => {
                self.reclaim_gpui_root_for_native_chat_composer(window);
                view.update(cx, |view, cx| view.open_catch_up_from_hotkey(window, cx))
            }
            "copyLastChatCodeBlock" => {
                view.update(cx, |view, cx| view.copy_last_reply_from_hotkey(true, cx))
            }
            "copyLastChatReply" => {
                view.update(cx, |view, cx| view.copy_last_reply_from_hotkey(false, cx))
            }
            "toggleChatSummaryMode" => {
                view.update(cx, |view, cx| {
                    view.invoke(serde_json::json!({"type":"toggleSummary"}), cx)
                });
                true
            }
            "toggleChatComposerMaximized" => {
                view.update(cx, |view, cx| view.toggle_maximized(window, cx));
                true
            }
            // The minimap's arrows (native_chat/minimap.rs).
            "previousChatPrompt" => {
                view.update(cx, |view, cx| view.step_prompt_from_hotkey(true, cx))
            }
            "nextChatPrompt" => view.update(cx, |view, cx| view.step_prompt_from_hotkey(false, cx)),
            "toggleChatFilesLinks" => {
                view.update(cx, |view, cx| {
                    view.invoke(serde_json::json!({"type":"filesLinks"}), cx)
                });
                true
            }
            // Like pressing the chat box's microphone (native_chat/dictation.rs).
            // Tap or hold (voice_agent/dictate_hotkey.rs).
            "toggleDictation" => self.dictate_hotkey_pressed(session_id, view, window, cx),
            // Like Stash prompt in the chat box's More actions menu (native_chat/toolbar.rs).
            "stashPrompt" => view.update(cx, |view, cx| view.stash_prompt_from_hotkey(cx)),
            // Like Stash prompt on an empty chat box: Saved Prompts for this chat's project.
            "stashedPrompts" => self.open_gpui_stashed_prompts_modal_for_session(session_id, cx),
            // The chat's own Export transcript (session_chat/host_actions.rs), a daemon call that
            // needs no terminal.
            "exportTranscript" => {
                let _ = self.dispatch_gpui_workspace_terminal_runtime_action(
                    "exportTranscript",
                    session_id,
                    cx,
                );
                true
            }
            // Like the chat box's Attach button (native_chat/toolbar.rs).
            "attachFileOrFolder" => view.update(cx, |view, cx| view.attach_from_hotkey(window, cx)),
            // The chat box's More actions menu stands in for the terminal's Agent Actions buttons.
            "toggleAgentActions" => {
                view.update(cx, |view, cx| {
                    view.toggle_more_actions_from_hotkey(window, cx)
                });
                true
            }
            "scrollTerminalToTop" => {
                view.update(cx, |view, cx| view.scroll_to_top_from_hotkey(cx));
                true
            }
            "scrollTerminalToBottom" => {
                view.update(cx, |view, cx| view.scroll_to_bottom_from_hotkey(cx));
                true
            }
            // The newest final reply of the chat on screen, from the start (the core picks it).
            "readAloudLastReply" => {
                view.update(cx, |view, cx| {
                    view.invoke(serde_json::json!({"type":"readAloudLastReply"}), cx)
                });
                true
            }
            _ => false,
        }
    }

    /// How many items the focused chat's Session Inbox lists (`NativeChatView::waiting_inbox_count`);
    /// zero when the focused session shows no chat. The GPUI web build has its own twin in
    /// apps/gpui-web/src/app/web_app.rs.
    pub(crate) fn focused_chat_waiting_count(&self, cx: &gpui::App) -> u32 {
        let Some(view) = self.focused_native_chat() else {
            return 0;
        };
        view.read(cx).waiting_inbox_count()
    }

    /// An Inbox key run from Cmd+Shift+P (gx-core quick_access/commands.rs): the keyboard goes to
    /// the focused chat's Session Inbox first, then the key acts there. False when the focused
    /// session shows no chat.
    pub(crate) fn run_inbox_hotkey_from_palette(
        &mut self,
        action_id: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(view) = self.focused_native_chat() else {
            return false;
        };
        self.reclaim_gpui_root_for_native_chat_composer(window);
        // Next and Previous Item land on the first row, where the Inbox's own arrows go on from;
        // the other actions act on the row already highlighted, the first when none is.
        view.update(cx, |view, cx| {
            let highlighted = view.inbox_focus();
            if !view.focus_inbox_from_hotkey(window, cx) {
                return false;
            }
            if matches!(action_id, "inboxNextItem" | "inboxPreviousItem") {
                return true;
            }
            if let Some(index) = highlighted {
                view.set_inbox_focus(index);
            }
            view.run_inbox_action(action_id, window, cx)
        })
    }

    /// Cmd+F that reached the window root while the focused session shows its chat: the chat's own
    /// search opens, never a search in the terminal parked behind it. Returns false when that
    /// session is not in chat view.
    ///
    /// CDXC:SessionChat 2026-10-01 WHY:
    /// The chat claims Cmd+F with its own binding, and the shell's terminal Find is bound at the root with no context, which GPUI ranks as deep as the focused field's own context, so the two are separated only by the order they were registered in. Whenever the root's Find got the keystroke for a chat pane it searched the terminal parked behind the chat, and the user saw Cmd+F do nothing.
    pub(crate) fn open_search_in_focused_chat(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(view) = self.focused_native_chat() else {
            return false;
        };
        self.reclaim_gpui_root_for_native_chat_composer(window);
        view.update(cx, |view, cx| view.open_search(window, cx));
        true
    }
}

#[cfg(test)]
mod tests {
    use ghostex_settings_catalog::Platform;

    use crate::app::hotkeys::{RunConfiguredGhostexHotkey, gpui_normal_hotkey_context};

    /// Stash Prompt is Alt+S on every platform and binds outside a terminal, which is where the
    /// chat view's keystrokes arrive (the chat view's Alt+S was swallowed by the terminal branch).
    #[test]
    fn stash_prompt_is_alt_s_outside_a_terminal_on_every_platform() {
        for platform in [Platform::MacOs, Platform::Windows, Platform::Linux] {
            let key = ghostex_settings_catalog::platform_hotkey("stashPrompt", "alt+s", platform);
            assert_eq!(key, "alt+s", "{platform:?}");
            assert_eq!(
                ghostex_settings_catalog::hotkey_keystroke(key, platform).as_deref(),
                Some("alt-s")
            );
        }
        assert!(ghostex_settings_catalog::hotkey_has_normal_binding(
            "stashPrompt"
        ));
        assert_eq!(
            gpui_normal_hotkey_context("stashPrompt"),
            "!GhostexGpuiTerminal"
        );
    }

    /// macOS types Option+S as "ß": the press still matches the Alt+S binding by its key, so the
    /// hotkey runs before any text reaches the chat box.
    #[test]
    fn option_s_typing_a_special_character_still_matches_alt_s() {
        let binding = gpui::KeyBinding::new(
            "alt-s",
            RunConfiguredGhostexHotkey {
                action_id: "stashPrompt".to_string(),
            },
            None,
        );
        for typed in ["alt-s", "alt-s->ß"] {
            let typed = gpui::Keystroke::parse(typed).expect("keystroke");
            assert_eq!(binding.match_keystrokes(&[typed]), Some(false));
        }
    }
}
