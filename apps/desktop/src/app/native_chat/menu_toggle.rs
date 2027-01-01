//! One toggle rule shared by every chat-box trigger that opens a menu, popup or picker.

use super::state::NativeChatView;
use crate::app::window::menu_press::{MenuClosed, left_press};
use gpui::Context;
use serde_json::Value;

/// The trigger ids of the composer's option pills, one per `optionMenus` kind.
pub(in crate::app::native_chat) fn option_pill_trigger_id(kind: &str) -> &'static str {
    match kind {
        "model" => "chat-model-pill",
        "mode" => "chat-mode-pill",
        _ => "chat-options-pill",
    }
}

/// Which trigger owns the menu on screen, and which one owned the menu the last press dismissed.
#[derive(Default)]
pub(in crate::app::native_chat) struct ChatMenuToggle {
    open: Option<&'static str>,
    dismissed: Option<(&'static str, MenuClosed)>,
    pending: Option<&'static str>,
    /// A trigger whose menu reads its rows before it opens: a second click meanwhile (a fast
    /// double click) drops it, so it never opens.
    loading: Option<(&'static str, gpui::Task<()>)>,
    /// The rows of the menu on screen, and of the one the last press dismissed: the same rows
    /// asked for again by that press come from the same button (`open_chat_menu`).
    rows: Vec<Value>,
    dismissed_rows: Option<(Vec<Value>, MenuClosed)>,
}

/// `rows` without the place the pointer was at, which differs between two clicks on one button.
fn without_place(rows: &[Value]) -> Vec<Value> {
    let mut rows = rows.to_vec();
    for row in &mut rows {
        if let Some(command) = row["command"].as_object_mut() {
            command.remove("at");
        }
    }
    rows
}

impl ChatMenuToggle {
    /// The pointer press that just took the main window dismissed the menu: remember whose it was.
    pub(in crate::app::native_chat) fn note_dismissed(&mut self) {
        let closed = MenuClosed::now();
        self.dismissed = self.open.take().map(|trigger| (trigger, closed));
        self.dismissed_rows = Some((std::mem::take(&mut self.rows), closed));
    }

    /// The menu closed by a row, by Escape, or because another menu replaced it.
    pub(in crate::app::native_chat) fn note_closed(&mut self) {
        self.open = None;
    }

    /// The press now landing on `trigger` dismissed its own menu (without consuming that).
    pub(in crate::app::native_chat) fn just_dismissed(&self, trigger: &'static str) -> bool {
        self.dismissed
            .is_some_and(|(owner, at)| owner == trigger && at.by_this_press())
    }

    /// The menu about to go up belongs to `trigger`, opened by something other than a press on
    /// it (a count opening the Work panel's card under the header's button).
    pub(in crate::app::native_chat) fn arm(&mut self, trigger: &'static str) {
        self.pending = Some(trigger);
    }

    /// `trigger`'s menu opens when `task` has its rows.
    pub(in crate::app::native_chat) fn note_loading(
        &mut self,
        trigger: &'static str,
        task: gpui::Task<()>,
    ) {
        self.loading = Some((trigger, task));
    }

    /// A menu is going up now: it belongs to the trigger the guard armed, if any.
    pub(in crate::app::native_chat) fn note_opened(&mut self, rows: Vec<Value>) {
        self.open = self.pending.take();
        self.rows = rows;
    }

    /// Whether a menu of `rows` is about to open again by the very click whose press closed it,
    /// from a button that names no trigger. Right-click menus open again at the pointer.
    pub(in crate::app::native_chat) fn reopens_by_same_click(&mut self, rows: &[Value]) -> bool {
        let same = self
            .dismissed_rows
            .take()
            .is_some_and(|(dismissed, closed)| {
                closed.by_this_press() && left_press() && dismissed == without_place(rows)
            });
        if same {
            self.pending = None;
        }
        same
    }

    /// The rows of a menu going up, as `note_opened` keeps them.
    pub(in crate::app::native_chat) fn rows_of(rows: &[Value]) -> Vec<Value> {
        without_place(rows)
    }
}

impl NativeChatView {
    /// True when this press on `trigger` only has to shut the menu the same trigger owns.
    ///
    /// CDXC:SessionChat 2026-09-19 DECISION:
    /// User: "please make clicking again on any of the buttons that trigger showing a menu or a
    /// submenu hide that menu or submenu if it's already shown. ex. switch account button, model
    /// button, effort button, mode button, context button". A chat menu is a native child window
    /// that dismisses itself as soon as the main window takes the press, so the press that closes
    /// it is an outside click and the click that lands on mouse up would find no menu and open a
    /// fresh one. Reading the open state alone therefore cannot toggle. The dismissal records the
    /// trigger it belonged to and the press that did it (`MenuClosed`, window/menu_press.rs), and
    /// that press's own click on the same trigger opens nothing; a different trigger consumes the
    /// record without matching it, so one click still swaps one menu for another. A button that
    /// names no trigger is recognised by its rows (`reopens_by_same_click`).
    pub(in crate::app::native_chat) fn chat_menu_toggled_shut(
        &mut self,
        trigger: &'static str,
        cx: &mut Context<Self>,
    ) -> bool {
        let dismissed = self
            .menu_toggle
            .dismissed
            .take()
            .is_some_and(|(owner, at)| owner == trigger && at.by_this_press());
        if self.menu_toggle.open == Some(trigger)
            && let Some(menu) = self.option_menu.take()
        {
            self.menu_toggle.open = None;
            menu.update(cx, |menu, cx| menu.close(None, cx));
            cx.notify();
            return true;
        }
        if dismissed {
            return true;
        }
        // Any other trigger's menu takes the place of one still reading its rows.
        if let Some((owner, task)) = self.menu_toggle.loading.take()
            && !task.is_ready()
            && owner == trigger
        {
            self.menu_toggle.pending = None;
            return true;
        }
        self.menu_toggle.pending = Some(trigger);
        false
    }

    /// Whether `trigger`'s menu is the one on screen, for its pressed look.
    pub(in crate::app::native_chat) fn chat_menu_is_open(&self, trigger: &'static str) -> bool {
        self.option_menu.is_some() && self.menu_toggle.open == Some(trigger)
    }
}
