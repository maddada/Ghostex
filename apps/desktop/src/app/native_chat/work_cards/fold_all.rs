//! The open Inbox's button that folds all of its sections or opens them again, beside its ⋯. The
//! full Inbox page has the same one (native_inbox/folds.rs, with the user's decision), and both do
//! what the sidebar's Collapse All does (gx-core `fold_all.rs`).

use std::collections::BTreeSet;

use ghostex_gx_core::toggle_fold_all;

use super::*;

const PINGS: &str = "pings";
const BEING_BUILT: &str = "beingBuilt";

impl NativeChatView {
    /// Every section the open Inbox shows, and whether each is open.
    fn dock_sections(&self, lists: &DockLists) -> Vec<(&'static str, bool)> {
        let mut sections = Vec::new();
        if lists.pings_head.is_object() {
            let open = lists.pings_head["folded"] != true;
            sections.push((PINGS, self.effective_dock_section_open(PINGS, open)));
        }
        for section in &lists.statuses {
            let name = super::inbox_statuses::section_name(&section.id);
            let open = section.value["folded"] != true;
            sections.push((name, self.effective_dock_section_open(name, open)));
        }
        if lists.being_built.is_object() {
            let open = lists.being_built["open"] == true;
            let open = self.effective_dock_section_open(BEING_BUILT, open);
            sections.push((BEING_BUILT, open));
        }
        if !lists.snoozed.is_empty() {
            let open = self.expanded.contains(DOCK_SNOOZED_ROWS);
            sections.push((DOCK_SNOOZED_ROWS, open));
        }
        if !lists.recent.is_empty() {
            sections.push((DOCK_RECENT_ROWS, self.dock_recent_open()));
        }
        sections
    }

    /// Opens or folds one of `dock_sections`, as a press on its header does. `open` is how it is now.
    pub(in crate::app::native_chat) fn press_dock_section(
        &mut self,
        name: &'static str,
        open: bool,
        cx: &mut Context<Self>,
    ) {
        let word = if open { "fold" } else { "unfold" };
        let command = match name {
            PINGS => json!({ "type": "inboxPings", "op": word }),
            BEING_BUILT => {
                json!({ "type": "beingBuilt", "op": if open { "close" } else { "open" } })
            }
            DOCK_SNOOZED_ROWS | DOCK_RECENT_ROWS => {
                self.free_inbox_height();
                if name == DOCK_RECENT_ROWS {
                    self.expanded.remove(DOCK_LEGACY_DONE_ROWS);
                    self.expanded.remove(DOCK_LEGACY_ANSWERED_ROWS);
                }
                if open {
                    self.expanded.remove(name);
                } else {
                    self.expanded.insert(name.to_string());
                }
                self.notify_composer(cx);
                return;
            }
            _ => {
                let mut command = json!({ "type": "inboxStatuses", "op": word });
                if let Some(id) = name.strip_prefix("statuses:") {
                    command["section"] = json!(id);
                }
                command
            }
        };
        self.toggle_optimistic_dock_section(name, open, cx);
        self.invoke(command, cx);
    }

    fn fold_all_dock_sections(&mut self, cx: &mut Context<Self>) {
        let sections = self.dock_sections(&self.dock_lists());
        let mut folded: BTreeSet<String> = (sections.iter())
            .filter(|(_, open)| !open)
            .map(|(name, _)| name.to_string())
            .collect();
        let names = sections.iter().map(|(name, _)| name.to_string()).collect();
        toggle_fold_all(&mut folded, names, &mut self.board.dock_open_before);
        for (name, open) in sections {
            if open == folded.contains(name) {
                self.press_dock_section(name, open, cx);
            }
        }
    }

    /// `None` with a single section, whose own chevron does the same.
    pub(super) fn work_dock_fold_all_button(
        &self,
        lists: &DockLists,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let sections = self.dock_sections(lists);
        if sections.len() < 2 {
            return None;
        }
        let any_open = sections.iter().any(|(_, open)| *open);
        let (label, icon) = crate::app::native_inbox::fold_all_picture(any_open);
        let button =
            super::inbox_pings::dock_header_icon_button("work-dock-fold-all", icon, label, p);
        Some(
            button
                .on_click(cx.listener(|this, _: &gpui::ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.fold_all_dock_sections(cx);
                }))
                .into_any_element(),
        )
    }
}
