//! The search's own keys: Tab goes through the kinds, Space shows a chat at the right, the right
//! arrow opens the row's actions, Cmd+Enter opens a closed chat and leaves the search open.
use super::model::{QuickAccessSnapshot, QuickAccessTabId};
use super::window::GpuiQuickAccessWindow;
use gpui::{Context, KeyDownEvent, Window};
use serde_json::json;

/// The kind `step` places after `tab` in the footer, around the ends.
pub(super) fn kind_after(
    snapshot: &QuickAccessSnapshot,
    tab: QuickAccessTabId,
    step: isize,
) -> Option<QuickAccessTabId> {
    let at = snapshot.tabs.iter().position(|entry| entry.id == tab)? as isize;
    let next = (at + step).rem_euclid(snapshot.tabs.len() as isize) as usize;
    snapshot.tabs.get(next).map(|entry| entry.id)
}

impl GpuiQuickAccessWindow {
    pub(super) fn show_kind(&mut self, tab: QuickAccessTabId, cx: &mut Context<Self>) {
        self.close_filter_menus();
        self.row_chosen = false;
        self.post(json!({ "type": "tab", "tab": tab.wire_name() }), cx);
    }

    /// Tab and Shift+Tab. The prompt editor and the tag form keep them for their own fields.
    pub(super) fn step_kind(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(snapshot) = self.snapshot.as_ref() else {
            return;
        };
        if snapshot.editor.is_some() || snapshot.tag_composer.is_some() {
            return;
        }
        cx.stop_propagation();
        if self.context_menu.is_some() {
            return;
        }
        if let Some(tab) = kind_after(snapshot, snapshot.tab, step) {
            self.show_kind(tab, cx);
        }
    }

    /// The keys of the search line and its list. True when the key was one of them.
    pub(super) fn search_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = event.keystroke.modifiers;
        let Some(snapshot) = self.snapshot.as_ref() else {
            return false;
        };
        match event.keystroke.key.as_str() {
            "enter" if modifiers.secondary(cx) && !modifiers.shift && !modifiers.alt => {
                self.activate_selected(true, cx)
            }
            _ if modifiers.modified() => false,
            // The field lets these two through only where the caret has nowhere to go.
            "backspace" if self.query.is_empty() && snapshot.tab != QuickAccessTabId::All => {
                self.show_kind(QuickAccessTabId::All, cx);
                true
            }
            "right" if !snapshot.selected_key.is_empty() => {
                self.open_actions_panel(window, cx);
                true
            }
            "space"
                if (snapshot.can_preview || snapshot.preview.is_some())
                    && (self.row_chosen || self.query.is_empty()) =>
            {
                self.post(json!({ "type": "preview" }), cx);
                true
            }
            _ => false,
        }
    }
}
