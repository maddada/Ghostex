//! Shows a fold or a tick at once, before the core answers.

use super::*;
use ghostex_gx_chat_core::extras::work_panel::AGENT_FOLD;

/// One in-flight optimistic UI toggle: shows `target` immediately while `pending_flips` core
/// transitions are still in flight, then hands control cleanly back to the core's snapshot.
#[derive(Clone, Debug)]
pub(in crate::app::native_chat) struct OptimisticToggle {
    pub(in crate::app::native_chat) target: bool,
    pub(in crate::app::native_chat) last_core: bool,
    pub(in crate::app::native_chat) pending_flips: u32,
    pub(in crate::app::native_chat) updated_at: web_time::Instant,
}

impl OptimisticToggle {
    pub(in crate::app::native_chat) fn new(target: bool, core: bool) -> Self {
        Self {
            target,
            last_core: core,
            pending_flips: 1,
            updated_at: web_time::Instant::now(),
        }
    }

    pub(in crate::app::native_chat) fn flip(&mut self, next_target: bool) {
        self.target = next_target;
        self.pending_flips = self.pending_flips.saturating_add(1);
        self.updated_at = web_time::Instant::now();
    }

    /// Reconciles against a newly arrived snapshot's core value. Returns `true` when the core
    /// has caught up and this override can be dropped.
    pub(in crate::app::native_chat) fn reconcile(&mut self, core: bool) -> bool {
        if core != self.last_core {
            self.last_core = core;
            self.pending_flips = self.pending_flips.saturating_sub(1);
        }
        self.pending_flips == 0
            || (self.target == core
                && self.updated_at.elapsed() >= std::time::Duration::from_secs(2))
    }
}

/// Optimistic Inbox collapse state plus the row keys present when collapsed, so a brand-new row
/// arriving before the core confirms `hideWorkDock` still auto-opens the Inbox immediately.
#[derive(Clone, Debug)]
pub(in crate::app::native_chat) struct OptimisticDockHidden {
    pub(in crate::app::native_chat) toggle: OptimisticToggle,
    pub(in crate::app::native_chat) row_keys: Vec<String>,
}

impl NativeChatView {
    /// Reconciles optimistic Inbox and Work Items toggle overrides against a newly arrived
    /// snapshot so once `gx-chat-core` catches up (or auto-opens on a new ping / approval /
    /// board focus jump) the core's snapshot seamlessly takes over.
    pub(in crate::app::native_chat) fn reconcile_optimistic_toggles(&mut self, before: &Value) {
        let dock = &self.snapshot["workDock"];
        if let Some(ov) = self.board.dock_hidden_override.as_mut() {
            let core_hidden = dock["hidden"] == true;
            let caught_up = ov.toggle.reconcile(core_hidden);
            let auto_open = ov.toggle.target
                && dock["rows"].as_array().is_some_and(|rows| {
                    rows.iter().any(|row| {
                        stops_agent(row)
                            || !ov
                                .row_keys
                                .iter()
                                .any(|key| key == text(row, "key").as_str())
                    })
                });
            if caught_up || auto_open {
                self.board.dock_hidden_override = None;
            }
        }
        if !self.board.dock_section_overrides.is_empty() {
            let section_core = |name: &str| match name {
                "pings" => dock["pings"]
                    .is_object()
                    .then(|| dock["pings"]["folded"] != true),
                "statuses" => dock["statuses"]
                    .is_object()
                    .then(|| dock["statuses"]["folded"] != true),
                // One kind's own section of Statuses (inbox_statuses.rs `statuses_kind`).
                kind if kind.starts_with("statuses:") => dock["statuses"]["sections"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|section| {
                        Some(section["id"].as_str().unwrap_or_default())
                            == kind.strip_prefix("statuses:")
                    })
                    .map(|section| section["folded"] != true),
                "beingBuilt" => dock["beingBuilt"]
                    .is_object()
                    .then(|| dock["beingBuilt"]["open"] == true),
                _ => None,
            };
            self.board
                .dock_section_overrides
                .retain(|name, ov| match section_core(name) {
                    Some(core_open) => !ov.reconcile(core_open),
                    None => false,
                });
        }
        let board = &self.snapshot["coordinatorBoard"];
        if board["focus"] != before["coordinatorBoard"]["focus"] && board["focus"].is_object() {
            let focused_group = text(&board["focus"], "group");
            if !focused_group.is_empty() {
                self.board.board_group_open_overrides.remove(&focused_group);
                self.board.board_group_open_overrides.remove(AGENT_FOLD);
            } else {
                // Card jump may open any folded group holding that card.
                self.board.board_group_open_overrides.clear();
            }
        }
        if !self.board.board_group_open_overrides.is_empty()
            || !self.board.board_group_expanded_overrides.is_empty()
        {
            if let Some(groups) = board["groups"].as_array() {
                self.board.board_group_open_overrides.retain(|id, ov| {
                    if id == AGENT_FOLD {
                        let fold = &board["agentFold"];
                        return fold.is_object() && !ov.reconcile(fold["open"] == true);
                    }
                    groups
                        .iter()
                        .find(|group| group["id"] == id.as_str())
                        .is_some_and(|group| !ov.reconcile(group["open"] == true))
                });
                self.board.board_group_expanded_overrides.retain(|id, ov| {
                    groups
                        .iter()
                        .find(|group| group["id"] == id.as_str())
                        .is_some_and(|group| {
                            if group["open"] != true {
                                true
                            } else {
                                let core_expanded = text(group, "moreLabel") == "Show fewer";
                                !ov.reconcile(core_expanded)
                            }
                        })
                });
            } else {
                self.board.board_group_open_overrides.clear();
                self.board.board_group_expanded_overrides.clear();
            }
        }
    }

    /// Effective `workDock["hidden"]`, honoring an in-flight optimistic Inbox header toggle.
    pub(in crate::app::native_chat) fn effective_dock_hidden(&self) -> bool {
        self.board
            .dock_hidden_override
            .as_ref()
            .map_or(self.snapshot["workDock"]["hidden"] == true, |ov| {
                ov.toggle.target
            })
    }

    /// Collapses or expands the Inbox immediately on the UI thread, while sending `hideWorkDock`
    /// or `showWorkDock` to `gx-chat-core` in the background.
    pub(in crate::app::native_chat) fn set_optimistic_dock_hidden(
        &mut self,
        target_hidden: bool,
        cx: &mut Context<Self>,
    ) {
        let dock = &self.snapshot["workDock"];
        let core_hidden = dock["hidden"] == true;
        let has_stop = dock["rows"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(stops_agent));
        if target_hidden && has_stop {
            self.invoke(json!({ "type": "hideWorkDock" }), cx);
            return;
        }
        let row_keys: Vec<String> = if target_hidden {
            dock["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|row| text(row, "key"))
                .collect()
        } else {
            Vec::new()
        };
        match self.board.dock_hidden_override.as_mut() {
            Some(ov) => {
                if ov.toggle.target != target_hidden {
                    ov.toggle.flip(target_hidden);
                }
                ov.row_keys = row_keys;
            }
            None if target_hidden != core_hidden => {
                self.board.dock_hidden_override = Some(OptimisticDockHidden {
                    toggle: OptimisticToggle::new(target_hidden, core_hidden),
                    row_keys,
                });
            }
            None => {}
        }
        self.invoke(
            json!({ "type": if target_hidden { "hideWorkDock" } else { "showWorkDock" } }),
            cx,
        );
        cx.notify();
    }

    /// Effective open state of an Inbox section (`pings`, `statuses`, `beingBuilt`).
    pub(in crate::app::native_chat) fn effective_dock_section_open(
        &self,
        section: &'static str,
        core_open: bool,
    ) -> bool {
        self.board
            .dock_section_overrides
            .get(section)
            .map_or(core_open, |ov| ov.target)
    }

    /// Flips an Inbox section (`pings`, `statuses`, `beingBuilt`) immediately on the UI thread
    /// and returns the new open state so the caller dispatches the matching core action.
    pub(in crate::app::native_chat) fn toggle_optimistic_dock_section(
        &mut self,
        section: &'static str,
        core_open: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        self.free_inbox_height();
        let next_open = !self.effective_dock_section_open(section, core_open);
        match self.board.dock_section_overrides.get_mut(section) {
            Some(ov) => ov.flip(next_open),
            None => {
                self.board
                    .dock_section_overrides
                    .insert(section, OptimisticToggle::new(next_open, core_open));
            }
        }
        cx.notify();
        next_open
    }

    /// Effective open state of a Work Items group, honoring an in-flight optimistic toggle.
    pub(super) fn effective_board_group_open(&self, id: &str, group: &Value) -> bool {
        self.board
            .board_group_open_overrides
            .get(id)
            .map_or(group["open"] == true, |ov| ov.target)
    }

    /// Effective rows, "N more" / "Show fewer" label, and `notShown` count of a Work Items group,
    /// using `columnRows` (already present in the snapshot) whenever a toggle is optimistically
    /// ahead of `gx-chat-core`. The rows come with the name of the list in the group they are from.
    pub(super) fn effective_board_group_rows<'a>(
        &self,
        id: &str,
        group: &'a Value,
    ) -> (&'a [Value], &'static str, String, u64) {
        let open = self.effective_board_group_open(id, group);
        if !open {
            return (&[], "rows", String::new(), 0);
        }
        let core_open = group["open"] == true;
        let core_expanded = text(group, "moreLabel") == "Show fewer";
        let expanded = self
            .board
            .board_group_expanded_overrides
            .get(id)
            .map_or(core_expanded, |ov| ov.target);
        if open == core_open && expanded == core_expanded {
            return (
                board_rows(group, "rows"),
                "rows",
                text(group, "moreLabel"),
                group["notShown"].as_u64().unwrap_or(0),
            );
        }
        let limit = ghostex_gx_chat_core::extras::coordinator_board::GROUP_ROWS;
        let all_rows = board_rows(group, "columnRows");
        let total = group["count"].as_u64().unwrap_or(all_rows.len() as u64) as usize;
        let not_shown = if expanded {
            total.saturating_sub(all_rows.len()) as u64
        } else {
            0
        };
        let more_label = if all_rows.len() <= limit {
            String::new()
        } else if expanded {
            "Show fewer".to_string()
        } else {
            format!("{} more", all_rows.len() - limit)
        };
        let rows = if expanded {
            all_rows
        } else {
            &all_rows[..all_rows.len().min(limit)]
        };
        (rows, "columnRows", more_label, not_shown)
    }

    /// Repaints the docked board column without notifying `NativeChatView` (and thus without
    /// re-rendering `TranscriptHost`) when the board is docked; falls back to `cx.notify()` for
    /// floating/columns views that observe `NativeChatView`.
    pub(super) fn notify_board_dock(&mut self, cx: &mut Context<Self>) {
        if self.board.docked {
            gpui::App::notify(cx, self.board_dock_host.entity_id());
        } else {
            cx.notify();
        }
    }

    /// Folds or unfolds a Work Items section immediately on the UI thread and dispatches
    /// `toggleCoordinatorBoardGroup` to `gx-chat-core` in the background.
    pub(super) fn toggle_optimistic_board_group(
        &mut self,
        id: &str,
        core_open: bool,
        cx: &mut Context<Self>,
    ) {
        let current = self
            .board
            .board_group_open_overrides
            .get(id)
            .map_or(core_open, |ov| ov.target);
        let next_open = !current;
        match self.board.board_group_open_overrides.get_mut(id) {
            Some(ov) => ov.flip(next_open),
            None => {
                self.board
                    .board_group_open_overrides
                    .insert(id.to_string(), OptimisticToggle::new(next_open, core_open));
            }
        }
        self.invoke(
            json!({"type": "toggleCoordinatorBoardGroup", "group": id}),
            cx,
        );
        self.notify_board_dock(cx);
    }

    /// Expands or collapses a Work Items section's "N more" / "Show fewer" immediately on the UI
    /// thread and dispatches `coordinatorBoardMore` to `gx-chat-core` in the background.
    pub(super) fn toggle_optimistic_board_group_more(
        &mut self,
        id: &str,
        core_expanded: bool,
        cx: &mut Context<Self>,
    ) {
        let current = self
            .board
            .board_group_expanded_overrides
            .get(id)
            .map_or(core_expanded, |ov| ov.target);
        let next_expanded = !current;
        match self.board.board_group_expanded_overrides.get_mut(id) {
            Some(ov) => ov.flip(next_expanded),
            None => {
                self.board.board_group_expanded_overrides.insert(
                    id.to_string(),
                    OptimisticToggle::new(next_expanded, core_expanded),
                );
            }
        }
        self.invoke(json!({"type": "coordinatorBoardMore", "group": id}), cx);
        self.notify_board_dock(cx);
    }
}

/// An approval, a secret request or what only the user may allow: the Inbox never stays collapsed
/// over one (gx-chat-core `work_cards::dock`).
fn stops_agent(row: &Value) -> bool {
    matches!(
        row["kind"].as_str(),
        Some("approval" | "secret" | ghostex_gx_chat_core::extras::owner_asks::KIND)
    )
}
