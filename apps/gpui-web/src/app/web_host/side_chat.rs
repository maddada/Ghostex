//! The page's side chat: the side chat a chat opened (`openSideChat`), a tab of the side panel as on
//! the desktop (`side_panel.rs` draws the strip). The page holds one side chat at a time.
//!
//! SEE-ALSO: apps/desktop/src/app/side_chat_panel/ (the desktop's side chat tabs).

use ghostex_gx_core::SessionKey;
use gpui::{AnyElement, Context, IntoElement as _};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// Opens `session`'s side chat in the panel, in place of the one it showed.
    pub(crate) fn web_open_side_chat(&mut self, session: SessionKey, cx: &mut Context<Self>) {
        self.side_chat_open = Some(session);
        self.web_show_side_chat_tab(cx);
    }

    /// Closes the side chat's tab when it holds `session`, or whatever it holds with `None`.
    pub(crate) fn web_close_side_chat(
        &mut self,
        session: Option<&SessionKey>,
        cx: &mut Context<Self>,
    ) {
        if session.is_none() || self.side_chat_open.as_ref() == session {
            self.web_drop_side_chat();
            self.web_side_panel_changed(cx);
        }
    }

    /// The side chat on screen, for the shown-sessions and chat grid reports.
    pub(crate) fn web_side_chat_shown(&self) -> Option<&SessionKey> {
        self.side_chat_open
            .as_ref()
            .filter(|_| self.side_chat_front && self.web_side_panel_open())
    }

    /// The side chat's chat, while its tab shows.
    pub(crate) fn render_web_side_chat(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let session = self.web_side_chat_shown().cloned()?;
        Some(self.ensure_native_chat(&session, cx).into_any_element())
    }

    pub(crate) fn web_side_chat_title(&self, session: &SessionKey) -> String {
        self.web_session_title(session)
            .unwrap_or_else(|| "Side chat".to_string())
    }

    /// A session's title as the store has it now.
    pub(crate) fn web_session_title(&self, session: &SessionKey) -> Option<String> {
        self.gx_store
            .core
            .presentation()
            .session(session)
            .and_then(|record| {
                record
                    .display_title
                    .as_deref()
                    .map(str::trim)
                    .filter(|title| !title.is_empty())
                    .or_else(|| Some(record.title.trim()).filter(|title| !title.is_empty()))
                    .map(str::to_string)
            })
    }
}
