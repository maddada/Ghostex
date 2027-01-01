//! Previous and next session (`focusPreviousSession`, `focusNextSession`): the walk over the
//! rendered sidebar rows, done in Rust so a held key moves one row per key repeat without a
//! round trip through the sidebar runtime.

use std::time::Instant;

use serde_json::json;

use crate::GhostexGpuiApp;
use crate::app::helpers::gpui_combined_presentation_session_key;
use crate::app::native_sidebar::model::{
    NativeSidebarRevealRequest, NativeSidebarSession, NativeSidebarSnapshot,
};
use crate::app::native_sidebar::threads::coordinator_holds_active;
use crate::app::sidebar_direct_focus::NativeSidebarClickReaction;
use crate::support_logs;

/// One rendered row, reduced to what the walk needs.
struct WalkRow<'a> {
    session: &'a NativeSidebarSession,
    is_sleeping: bool,
}

/// CDXC:Hotkeys 2026-09-19 DECISION:
/// User: holding the previous or next session hotkey must fly through sessions.
/// The rendered row order, ported from the deleted sidebar page's `renderedNativeSidebarSessionIds`: the snapshot's top-level `order`, where a project item is its group and any other item is a collection that contributes its groups unless it is collapsed; a group that is missing or collapsed contributes nothing; an open group contributes the session ids of its sections that are not collapsed, in section order. An id without a row in the group is left out, as the runtime left out ids missing from its store.
/// SEE-ALSO: packages/core-ui/sidebar-visible-session-slots.ts (deleted 2026-10-01) (`resolveAdjacentRenderedSidebarSessionSlotId`).
fn rendered_rows(snapshot: &NativeSidebarSnapshot) -> Vec<WalkRow<'_>> {
    let mut rows = Vec::new();
    for item in &snapshot.order {
        let collection_group_ids;
        let group_ids: &[String] = if item.kind == "project" {
            std::slice::from_ref(&item.id)
        } else {
            collection_group_ids = snapshot
                .collections
                .iter()
                .find(|collection| collection.collection_id == item.id && !collection.collapsed)
                .map(|collection| collection.group_ids.as_slice())
                .unwrap_or_default();
            collection_group_ids
        };
        for group_id in group_ids {
            let Some(group) = snapshot
                .groups
                .iter()
                .find(|group| group.group_id == *group_id)
                .filter(|group| !group.collapsed)
            else {
                continue;
            };
            for section in group.sections.iter().filter(|section| !section.collapsed) {
                for session_id in &section.session_ids {
                    if let Some(session) = group
                        .sessions
                        .iter()
                        .find(|session| session.session_id == *session_id)
                    {
                        rows.push(WalkRow {
                            session,
                            is_sleeping: session.lifecycle_state.as_deref() == Some("sleeping"),
                        });
                    }
                }
            }
        }
    }
    rows
}

/// The Unified sidebar's drawn order, while it is the sidebar shown: Drafts while open, then each
/// project group that is not folded (Group by Project) or the list, each card followed by the
/// threads drawn under it, then the open shelves. A folded coordinator's threads, a folded shelf
/// and a folded group contribute nothing, as on screen.
///
/// CDXC:Sidebar 2026-11-09 WHY:
/// The walk read only the Project sidebar's snapshot, so with the Unified sidebar shown the hotkeys followed the Project order, and a thread nested under an unfolded Unified card could be skipped or reached out of place (a worktree thread sits in another project there).
fn unified_rendered_rows<'a>(
    unified: &'a crate::app::native_sidebar::unified::model::UnifiedSidebarSnapshot,
    saved: &ghostex_gx_core::unified_sidebar::UnifiedSavedState,
) -> Vec<WalkRow<'a>> {
    use crate::app::native_sidebar::unified::model::{UnifiedCard, UnifiedCardLine};
    use ghostex_gx_core::unified_sidebar::{UnifiedShelf, unified_shelf_key, unified_shelf_open};
    let mut rows = Vec::new();
    let push = |card: &'a UnifiedCard, rows: &mut Vec<WalkRow<'a>>| {
        let row = |session: &'a NativeSidebarSession| WalkRow {
            session,
            is_sleeping: session.lifecycle_state.as_deref() == Some("sleeping"),
        };
        rows.push(row(&card.session));
        for line in &card.lines {
            if let UnifiedCardLine::Thread { card, .. } = line {
                rows.push(row(&card.session));
            }
        }
    };
    let shelf_open = |shelf: UnifiedShelf, repo: Option<&str>| {
        unified_shelf_open(saved, shelf, &unified_shelf_key(shelf, repo))
    };
    if shelf_open(UnifiedShelf::Drafts, None) {
        for card in unified.drafts.iter() {
            push(card, &mut rows);
        }
    }
    for group in &unified.groups {
        if saved.folded_groups.contains(&group.repo_key) {
            continue;
        }
        for card in group.cards.iter() {
            push(card, &mut rows);
        }
        for shelf in &group.shelves {
            if shelf_open(shelf.shelf, Some(&group.repo_key)) {
                for card in shelf.cards.iter() {
                    push(card, &mut rows);
                }
            }
        }
    }
    // Group sessions by tags: Pinned's shelf, the groups (whose headings never fold), the unheaded
    // cards.
    if shelf_open(UnifiedShelf::Pinned, None) {
        for card in unified.pinned.iter() {
            push(card, &mut rows);
        }
    }
    for card in unified
        .status_groups
        .iter()
        .flat_map(|group| group.all_cards())
        .chain(unified.ungrouped.iter())
    {
        push(card, &mut rows);
    }
    for card in unified.list.iter() {
        push(card, &mut rows);
    }
    for shelf in &unified.shelves {
        if shelf_open(shelf.shelf, None) {
            for card in shelf.cards.iter() {
                push(card, &mut rows);
            }
        }
    }
    rows
}

/// The row next to `current`, ported from `resolveAdjacentRenderedSidebarSessionSlotId`: sleeping
/// rows are candidates unless the setting skips them; with no current row among the rendered
/// ones, next is the first candidate and previous the last; otherwise the walk steps from the
/// current row in the direction, wraps at the ends, passes rows that are no candidates, and may
/// come back to the current row when it is the only candidate.
///
/// CDXC:Hotkeys 2026-12-18 WHY:
/// A focused thread under a folded coordinator (or behind its "N older threads" row) has no drawn row, so the walk took it for "no current row" and jumped to the first row of the sidebar, which for the user was that very coordinator: Next Session seemed to stop on it. The coordinator that carries the thread's highlight (`coordinator_holds_active`) is now where the walk steps from, in both directions, as the highlight shows.
fn adjacent_row<'a>(
    rows: &'a [WalkRow<'a>],
    current: Option<&str>,
    reverse: bool,
    skip_sleeping: bool,
) -> Option<&'a NativeSidebarSession> {
    let is_candidate = |row: &WalkRow<'_>| !skip_sleeping || !row.is_sleeping;
    let current_index = current
        .and_then(|id| rows.iter().position(|row| row.session.session_id == id))
        .or_else(|| {
            rows.iter()
                .position(|row| coordinator_holds_active(row.session))
        });
    let Some(current_index) = current_index else {
        let mut candidates = rows.iter().filter(|row| is_candidate(row));
        return if reverse {
            candidates.next_back()
        } else {
            candidates.next()
        }
        .map(|row| row.session);
    };
    let count = rows.len();
    (1..=count)
        .map(|step| {
            if reverse {
                (current_index + count - step % count) % count
            } else {
                (current_index + step) % count
            }
        })
        .map(|index| &rows[index])
        .find(|row| is_candidate(row))
        .map(|row| row.session)
}

impl GhostexGpuiApp {
    /// One step of the previous or next session hotkey.
    ///
    /// The target is selected the way a click on its row is. A local session of the active
    /// project whose tab has a live terminal is selected in process and nothing else runs for the
    /// step (the selection's follow-up runs when the burst ends). One without a live terminal gets
    /// its staged tab at once and is focused (woken or attached) when the key is released, so a
    /// hold does not wake every session it passes (a single press focuses at once, as a click
    /// does). A session of another project and a remote session take the click's route, which
    /// switches the project or opens the remote tab.
    pub(crate) fn walk_native_sidebar_sessions(
        &mut self,
        reverse: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let started = Instant::now();
        let Some(snapshot) = self.native_sidebar.snapshot.clone() else {
            return;
        };
        let skip_sleeping =
            snapshot.hud["settings"]["sidebarSessionCycleSkipsSleeping"].as_bool() == Some(true);
        if self.islands_on() {
            self.gx_store_walk_flow_chats(reverse, skip_sleeping, cx);
            return;
        }
        let unified = self.native_sidebar.unified.clone();
        let rows = match unified.as_deref() {
            Some(unified) => unified_rendered_rows(unified, &self.gx_store.unified_sidebar.saved),
            None => rendered_rows(&snapshot),
        };
        // From the row that opens in a moment, or a second press would only pick it again.
        let current = match self.row_waiting_for_its_computer() {
            Some(row_id) => Some(row_id.to_string()),
            None => self.gx_store_focused_sidebar_row_id(&snapshot),
        };
        let Some(target) = adjacent_row(&rows, current.as_deref(), reverse, skip_sleeping) else {
            return;
        };
        let target_id = target.session_id.clone();
        let held = self.gx_store_key_is_held();
        let local_key = gpui_combined_presentation_session_key(&target_id).filter(|key| {
            !target.is_browser()
                && self.agents_workspace_project_id.as_deref() == Some(key.project_id.as_str())
        });
        let select = json!({"type": "selectSession", "sessionId": target_id, "mode": "focus"});
        let route = match &local_key {
            None => {
                self.dispatch_native_sidebar_ui(select, cx);
                "click"
            }
            Some(key) => match self.react_to_native_sidebar_session_click(&target_id, cx) {
                // A row click closes an open app modal (Settings) through the runtime's
                // `selectSession`. The hotkeys are not limited to owners that exclude a modal, so
                // a press while a modal window exists takes the click's route; a modal cannot
                // open during a hold, so repeats never need it.
                NativeSidebarClickReaction::InProcess
                    if !held && self.app_modal_window.is_some() =>
                {
                    self.dispatch_native_sidebar_ui(select, cx);
                    "inProcessClosesModal"
                }
                NativeSidebarClickReaction::InProcess => {
                    if let Some(shell_session_id) =
                        self.local_workspace_session_mappings.get(key).copied()
                    {
                        self.dispatch_gpui_workspace_session_attention_acknowledge(
                            shell_session_id,
                            cx,
                        );
                    }
                    if !held && rows.iter().any(|row| row_is_multi_selected(row.session)) {
                        // A row click clears the multi-selection in the runtime; so does a press.
                        self.dispatch_native_sidebar_ui(
                            json!({"type": "selectSession", "sessionId": target_id, "mode": "clear"}),
                            cx,
                        );
                    }
                    "inProcess"
                }
                NativeSidebarClickReaction::Staged if held => {
                    self.gx_store_focus_landing_row_at_settle(&target_id);
                    "stagedFocusAtSettle"
                }
                NativeSidebarClickReaction::Staged => {
                    self.dispatch_native_sidebar_ui(select, cx);
                    "staged"
                }
                NativeSidebarClickReaction::NotApplied => {
                    self.dispatch_native_sidebar_ui(select, cx);
                    "click"
                }
            },
        };
        self.gx_store_reveal_walk_row(&target_id);
        cx.notify();
        support_logs::append(
            support_logs::GpuiSupportLog::TerminalFocus,
            "gpui.terminalFocus.sessionStep",
            json!({
                "elapsedUs": started.elapsed().as_micros() as u64,
                "route": route,
                "held": held,
                "reverse": reverse,
                "rows": rows.len(),
                "heavyWorkDeferred": self.gx_store_selection_is_settling(),
            }),
        );
    }

    /// Scrolls the row into view. While the selection is still moving the scroll is instant (see
    /// `reveal_native_session_bounds`) and the landing row is revealed again at the settle, which
    /// flashes it as a reveal of a visible row always did; a single press animates at once.
    pub(super) fn gx_store_reveal_walk_row(&mut self, row_id: &str) {
        self.native_sidebar.scroll_animation = None;
        self.native_sidebar.pending_reveal = Some(NativeSidebarRevealRequest {
            session_id: row_id.to_string(),
            // Only reveal requests of the sidebar snapshot are numbered.
            request_id: 0,
            follows: false,
        });
        self.gx_store_note_walk_reveal(row_id);
    }
}

fn row_is_multi_selected(session: &NativeSidebarSession) -> bool {
    session
        .details
        .get("isMultiSelected")
        .and_then(serde_json::Value::as_bool)
        == Some(true)
}
