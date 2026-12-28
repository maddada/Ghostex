//! New session: the pane of the new chat is there from the click or the key on, and what is typed
//! goes to it, as in an empty pane that a chat was picked in (picked.rs).
//!
//! CDXC:Islands 2026-12-28 WHY:
//! The pane came with the session, half a second after New session and later on a busy computer. Until then the chat from before had the keyboard, so the first letters of the new message were typed there.

use ghostex_gx_core::{ProjectKey, SessionKey};
use gpui::{Context, KeyDownEvent, Window};

use crate::GhostexGpuiApp;
use crate::app::model::{ShellKeyboardOwner, TerminalSessionId};

impl GhostexGpuiApp {
    /// `start` asks for a chat in the project `group` is in the sidebar. It says whether Ghostex
    /// still finds out where agents can run, so that nothing stands for the chat yet.
    pub(crate) fn islands_start_chat(
        &mut self,
        group: &str,
        start: impl FnOnce(&mut Self, &mut Context<Self>) -> bool,
        cx: &mut Context<Self>,
    ) {
        let project = ProjectKey::parse_sidebar_group_id(group);
        let unused = project
            .as_ref()
            .and_then(|its| self.island_waits_unused(its));
        if let Some(unused) = unused {
            if let Some(row) = self.island_waits_for(unused).cloned() {
                self.islands_user_opened(&row);
            }
            self.islands_go_to(unused, cx);
            return;
        }
        let (comes_later, shown) = self.islands_show_start(start, cx);
        if shown {
            return;
        }
        if let Some(project) = project.filter(|_| comes_later)
            && !self.islands_pick_has_no_row()
        {
            let no_row = SessionKey {
                machine: project.machine,
                project_id: project.project_id,
                session_id: String::new(),
            };
            self.islands_wait_in_new_pane(&no_row, false, None, cx);
        }
    }

    /// New session goes to `chat`, which is open with nothing typed yet: now, and not at the end of
    /// the frame as after a click on its row, for the next letter is meant for it.
    pub(crate) fn islands_go_to_unused(&mut self, chat: &SessionKey, cx: &mut Context<Self>) {
        let pane = self.islands.contents.id_of(chat);
        if let Some(pane) = pane.filter(|pane| !self.is_popped_out(*pane)) {
            self.islands_user_opened(chat);
            self.islands_go_to(pane, cx);
        }
    }

    /// An agent of a project in the sidebar was clicked, and `start` launches it.
    pub(crate) fn islands_start_agent(
        &mut self,
        start: impl FnOnce(&mut Self, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) {
        if self.islands_on() {
            self.islands_show_start(start, cx);
        } else {
            start(self, cx);
        }
    }

    /// Opens the pane of the row that `start` puts up, if it does. What `start` said, and whether
    /// there is one.
    fn islands_show_start<R>(
        &mut self,
        start: impl FnOnce(&mut Self, &mut Context<Self>) -> R,
        cx: &mut Context<Self>,
    ) -> (R, bool) {
        let before = self.gx_store_newest_start().cloned();
        let said = start(self, cx);
        let newest = self.gx_store_newest_start().cloned();
        let row = newest.filter(|row| before.as_ref() != Some(row));
        if let Some(row) = &row {
            self.islands_wait_for_row(row, None, cx);
        }
        (said, row.is_some())
    }

    /// Keeps a key for the chat in front, which the keyboard moves to with the next frame, while
    /// the box of another one still has it.
    pub(super) fn island_keeps_key(
        &mut self,
        event: &KeyDownEvent,
        window: &Window,
        cx: &Context<Self>,
    ) -> bool {
        let Some(front) = self.chat_that_gets_keys() else {
            return false;
        };
        let in_another = self.island_chat_views_by_shell().any(|(chat, view)| {
            let input = view.read(cx).composer_focus_handle(cx);
            chat != front && input.is_some_and(|input| input.is_focused(window))
        });
        // Enter goes nowhere: it would send what stands in the box that still has the keyboard.
        in_another
            && (self.buffer_pending_session_chat_key(front, event)
                || event.keystroke.key == "enter")
    }

    /// The chat in front, when its box is there.
    fn chat_that_gets_keys(&self) -> Option<TerminalSessionId> {
        let ShellKeyboardOwner::ChatComposer(chat) = self.shell_keyboard_owner() else {
            return None;
        };
        let there = self.native_chat_view_for_shell_session(chat).is_some();
        (there && !self.claude_cloud_chat_page_expected(chat)).then_some(chat)
    }
}
