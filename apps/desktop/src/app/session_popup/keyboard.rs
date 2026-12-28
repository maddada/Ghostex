//! The chat or terminal a popup shows has its window's keyboard, without a click.
//!
//! CDXC:SessionPopup 2026-12-28 WHY:
//! A popup's root holds its window's focus, so that its shortcuts work before a click. Nothing passed it on: after Popout the new window was in front and typing went nowhere, in Flow and in Classic. What the popup shows takes it now whenever that changes: the window opens, a session joins it, a tab is picked, moved or closed. The popup's state holds the wish, because the chat or terminal may be made a moment later, and it is granted once the window has drawn: a focus given while it draws doesn't draw everything anew, and what was typed went on into the chat of the tab just left.

use ghostex_gx_core::SessionKey;
use gpui::{App, Context, FocusHandle, Focusable as _, Window};

use super::SessionPopupId;
use crate::{GhostexGpuiApp, TerminalSessionId};

/// What takes the keyboard for a session.
enum Taker {
    Chat(TerminalSessionId),
    Terminal(FocusHandle),
}

impl GhostexGpuiApp {
    /// Whether popup `id` waits to give its session the keyboard, and can now.
    pub(super) fn session_popup_can_hand_over_keyboard(
        &self,
        id: SessionPopupId,
        cx: &App,
    ) -> bool {
        self.session_popup_keyboard_taker(id, cx).is_some()
    }

    /// Gives popup `id`'s selected session the keyboard, once, when it was asked for, the session's
    /// view is there and the user is in the window: a web page takes the keyboard from any other.
    pub(super) fn session_popup_hand_over_keyboard(
        &mut self,
        id: SessionPopupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !window.is_window_active() {
            return;
        }
        let Some(taker) = self.session_popup_keyboard_taker(id, cx) else {
            return;
        };
        if let Some(popup) = self.session_popups.get_mut(id) {
            popup.wants_keyboard = false;
        }
        match taker {
            // Leaves the keyboard in a text field of the chat, its search for one.
            Taker::Chat(session) => self.focus_session_chat_composer(session, window, cx),
            Taker::Terminal(focus) => {
                // Or a page in this window keeps the keys (`focus_gpui_engine_terminal_view`).
                self.reclaim_gpui_root_for_native_chat_composer(window);
                window.focus(&focus, cx);
            }
        }
    }

    fn session_popup_keyboard_taker(&self, id: SessionPopupId, cx: &App) -> Option<Taker> {
        let popup = self.session_popups.get(id)?;
        let key: SessionKey = popup.wants_keyboard.then(|| popup.active_key())??;
        let session = self.session_popup_shell_session(&key)?;
        if self.session_shows_chat(session, cx) {
            let there = match self.claude_cloud_chat_page_expected(session) {
                true => self.claude_cloud_chat_page_surface(session).is_some(),
                false => self.chat_shown_for(session).is_some(),
            };
            return there.then_some(Taker::Chat(session));
        }
        if self.is_island_shell_session(session) {
            return self
                .popped_out_terminal_focus(session, cx)
                .map(Taker::Terminal);
        }
        let terminal = self.agents_gpui_engine_terminals.get(&session)?;
        Some(Taker::Terminal(terminal.view.read(cx).focus_handle(cx)))
    }
}
