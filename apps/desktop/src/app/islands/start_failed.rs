//! The pane of a chat or terminal that did not start: the card alone. It is in the strip under the
//! id its row in the sidebar has, and goes on as the session once that exists.

use std::rc::Rc;

use ghostex_gx_core::SessionKey;
use ghostex_islands_core::{Content, ContentId};
use gpui::Context;

use super::chats::shell_id;
use crate::GhostexGpuiApp;
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::GpuiGxserverRpcError;
use crate::app::native_chat::start_failure_card::StartFailurePane;
use crate::app::terminal_open_failure::terminal_open_failure_words;

impl GhostexGpuiApp {
    /// Opens its pane. Behind, the strip and the keyboard stay where they are.
    pub(crate) fn islands_show_failed_start(
        &mut self,
        key: &SessionKey,
        front: bool,
        cx: &mut Context<Self>,
    ) {
        self.island_pick_failed(key, cx);
        if !front && self.islands_fill_waiting_pane(key, None, cx) {
            return;
        }
        let before = self.islands.focused.filter(|_| !front);
        self.islands_open(key.clone(), None, false, cx);
        if let (Some(before), Some(stage)) = (before, self.islands.stage.clone()) {
            stage.update(cx, |stage, cx| stage.focus_content(before, cx));
            self.islands_reconcile(cx);
        }
    }

    /// The session exists now, and goes on in its pane. Whether the user is looking at it.
    pub(crate) fn islands_failed_start_was_made(
        &mut self,
        pending: &SessionKey,
        real: &SessionKey,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(island) = self.islands.contents.id_of(pending) else {
            return false;
        };
        let in_front = self.islands.focused == Some(island);
        self.gx_store_note_created_attach(real);
        self.islands_go_on_as(island, real.clone(), cx);
        in_front
    }

    pub(crate) fn islands_failed_start_ended(&mut self, key: &SessionKey, cx: &mut Context<Self>) {
        let Some(island) = self.islands.contents.id_of(key) else {
            return;
        };
        if let Some(stage) = self.islands.stage.clone() {
            stage.update(cx, |stage, cx| stage.remove_contents(&[island], cx));
        }
        // With nothing open now, a new message box would likely fail as this one did, and its card
        // would come up for the one just closed.
        self.islands_expect_chat();
        self.popped_out_ended(island, cx);
        self.islands_reconcile(cx);
    }

    pub(super) fn island_is_failed_start(&self, id: ContentId) -> bool {
        let key = self.islands.contents.key(id);
        key.is_some_and(|key| self.failed_start(key).is_some())
    }

    /// Closes the ones among `closing` that did not start. Whether any other is left to close.
    pub(super) fn islands_close_failed_starts(
        &mut self,
        closing: &[Content],
        cx: &mut Context<Self>,
    ) -> bool {
        let failed = closing
            .iter()
            .filter(|content| self.island_is_failed_start(content.id));
        let failed: Vec<_> = failed
            .filter_map(|content| self.islands.contents.key(content.id).cloned())
            .collect();
        for key in &failed {
            self.close_failed_start(key, cx);
        }
        // One that asks first is still there, and what it is a tab of with it.
        let asks = failed.iter().any(|key| self.failed_start(key).is_some());
        !asks && failed.len() < closing.len()
    }

    /// The card has the keyboard in the pane in front.
    pub(super) fn island_start_failure_focus(&self) -> Option<gpui::FocusHandle> {
        let island = self.islands.focused?;
        if let Some(terminal) = self.islands.terminals.get(&island) {
            return terminal.refused.as_ref().map(|card| card.focus.clone());
        }
        let key = self.islands.contents.key(island)?;
        Some(self.failed_start(key)?.focus().clone())
    }

    /// The terminal of `island`, which is there, could not be attached: its pane says so.
    pub(super) fn island_terminal_refused(
        &mut self,
        island: ContentId,
        error: &GpuiGxserverRpcError,
        cx: &mut Context<Self>,
    ) {
        let words = terminal_open_failure_words(
            error.code.as_deref(),
            &error.message,
            error.missing_folder.as_deref(),
        );
        let app = cx.weak_entity();
        let its = app.clone();
        let try_again = Rc::new(move |_: &mut gpui::Window, cx: &mut gpui::App| {
            let _ = its.update(cx, |app, cx| {
                app.retry_island_terminal(shell_id(island), cx);
            });
        });
        let close = Rc::new(move |_: &mut gpui::Window, cx: &mut gpui::App| {
            let _ = app.update(cx, |app, cx| {
                app.close_island_content(island, "tabCloseButton", cx);
            });
        });
        let words = words.for_card(&error.message);
        let card = StartFailurePane::new(words, try_again, close, cx);
        if let Some(terminal) = self.islands.terminals.get_mut(&island) {
            terminal.refused = Some(card);
        }
        if self.islands.focused == Some(island) {
            self.islands_hand_over_keyboard();
        }
    }
}
