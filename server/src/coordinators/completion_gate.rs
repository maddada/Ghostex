//! Server completion gate for Inbox > Finished on multi-step and multi-thread tasks.
//!
//! CDXC:Coordinators 2026-12-12 DECISION:
//! User, after receiving a mid-step "Seen" status card during round 2 of a 3-step job:
//! "whenever he asks for something and it has a bunch of steps, the middle steps are also sending
//! messages to him, which shouldn't appear in the inbox. We should only show a message in the
//! inbox when the whole task is done... In general, we shouldn't show messages in the inbox in
//! the middle of the steps while not all of the task is done yet."
//! On "Inbox Finished: only when the whole task is done" (Q1105-Q1107) they picked:
//! - Q1105 `server-completion-gate`: `gxserver` checks open parent items, undone steps, and
//!   other still-open items sharing the same user request (`R#`); middle steps stay quietly in
//!   In progress (0 Finished cards) and the final piece posts one consolidated Finished item.
//! - Q1106 `explicit-milestone-only`: silent on middle steps by default unless the caller passes
//!   `--checkpoint` because the user explicitly asked for a mid-way check-in.
//! - Q1107 `block-fallback-midstep`, `hold-subitem-done`, `bundle-final-screenshots`,
//!   `drop-nothing-needs-you-pill`: block fallback status pages on mid-step replies, hold
//!   sub-item and shared-request Done cards until all parts finish, save screenshots for final
//!   completion, and remove the "Nothing needs you" pill and bare label stubs.

use std::collections::HashSet;

use super::work::WorkItem;
use super::work_requests::normalized_links;

/// Summary of one finished sibling/child piece folded into a final consolidated Finished card.
#[derive(Clone, Debug)]
pub struct ConsolidatedPiece {
    pub reference: String,
    pub title: String,
    pub summary: String,
    pub landed: String,
    pub release: String,
    pub links: Vec<String>,
}

/// Decision made by the server completion gate when a work item is marked `done`.
#[derive(Clone, Debug)]
pub enum CompletionGateOutcome {
    /// Standalone single-step item (or explicit `--checkpoint`): post its normal Done card.
    PostSingle,
    /// Part of a still-open multi-step task: hold out of Inbox > Finished (0 unread cards).
    HoldMidstep {
        /// Human-readable labels of the remaining open work holding this card back.
        held_for: Vec<String>,
        /// When every child of an open parent item is now finished, names that parent (`W<n>`)
        /// so the coordinator knows it can now close the parent and post the final summary.
        parent_ready_to_close: Option<String>,
    },
    /// Last piece of a multi-step task finished: post ONE consolidated Finished card.
    PostConsolidated {
        pieces: Vec<ConsolidatedPiece>,
        best_landed: String,
        best_release: String,
        extra_links: Vec<String>,
    },
}

/// The steps of `item` the user can see that are not ticked. A chore is kept out of sight, so it
/// holds nothing back.
pub fn open_step_names(item: &WorkItem) -> Vec<String> {
    item.steps
        .iter()
        .filter(|step| !step.done && !step.chore)
        .map(|step| step.text.clone())
        .collect()
}

pub(super) fn is_open_item(item: &WorkItem) -> bool {
    item.dropped_at.is_none() && item.finished_at.is_none() && item.status != "finished"
}

pub(super) fn is_finished_item(item: &WorkItem) -> bool {
    item.dropped_at.is_none() && (item.finished_at.is_some() || item.status == "finished")
}

/// Whether an open sibling sharing an `R#` represents active unfinished work for that request
/// (as opposed to an intentional parked follow-up or user reminder).
fn is_active_request_sibling(item: &WorkItem) -> bool {
    if !is_open_item(item) || item.for_thread {
        return false;
    }
    if item.status == "later" {
        return !item.threads.is_empty() || item.reason == "next";
    }
    true
}

fn landed_rank(landed: &str) -> u8 {
    match landed.trim().to_ascii_lowercase().as_str() {
        "release" => 5,
        "app" => 4,
        "phone" => 3,
        "main" => 2,
        "posted" => 1,
        "" | "none" => 0,
        _ => 1,
    }
}

fn piece_of(item: &WorkItem) -> ConsolidatedPiece {
    ConsolidatedPiece {
        reference: item.reference(),
        title: item.title.clone(),
        summary: item.now.clone(),
        landed: item.landed.clone(),
        release: item.release.clone(),
        links: normalized_links(item),
    }
}

fn consolidate(pieces: Vec<ConsolidatedPiece>) -> CompletionGateOutcome {
    let mut best_landed = String::new();
    let mut best_release = String::new();
    let mut extra_links = Vec::new();
    for piece in &pieces {
        if landed_rank(&piece.landed) > landed_rank(&best_landed) {
            best_landed = piece.landed.clone();
        }
        if best_release.is_empty() && !piece.release.trim().is_empty() {
            best_release = piece.release.clone();
        }
        for url in &piece.links {
            if !extra_links.iter().any(|existing| existing == url) {
                extra_links.push(url.clone());
            }
        }
    }
    CompletionGateOutcome::PostConsolidated {
        pieces,
        best_landed,
        best_release,
        extra_links,
    }
}

/// Evaluates whether finishing `done_item_number` completes the whole task or should be held out
/// of Inbox > Finished until remaining steps/siblings finish.
pub fn assess_item_done_gate(
    all_items: &[WorkItem],
    done_item_number: i64,
    checkpoint: bool,
) -> CompletionGateOutcome {
    if checkpoint {
        return CompletionGateOutcome::PostSingle;
    }
    let Some(done_item) = all_items.iter().find(|it| it.number == done_item_number) else {
        return CompletionGateOutcome::PostSingle;
    };

    // 1. Undone checklist steps still on this item itself (`item done --force` past them).
    let undone_steps = open_step_names(done_item).len();
    if undone_steps > 0 {
        return CompletionGateOutcome::HoldMidstep {
            held_for: vec![format!(
                "{} ({undone_steps} open step{})",
                done_item.reference(),
                if undone_steps == 1 { "" } else { "s" }
            )],
            parent_ready_to_close: None,
        };
    }

    // 2. Child item under a parent (`parentNumber`).
    if let Some(parent_num) = done_item.parent_number {
        let parent = all_items.iter().find(|it| it.number == parent_num);
        let open_siblings: Vec<&WorkItem> = all_items
            .iter()
            .filter(|it| {
                it.number != done_item.number
                    && it.parent_number == Some(parent_num)
                    && is_open_item(it)
            })
            .collect();
        if let Some(parent) = parent.filter(|p| is_open_item(p)) {
            let mut held_for = vec![format!("{} ({})", parent.reference(), parent.title)];
            for sib in &open_siblings {
                held_for.push(format!("{} ({})", sib.reference(), sib.title));
            }
            let parent_ready_to_close = open_siblings.is_empty().then(|| parent.reference());
            return CompletionGateOutcome::HoldMidstep {
                held_for,
                parent_ready_to_close,
            };
        }
        if !open_siblings.is_empty() {
            return CompletionGateOutcome::HoldMidstep {
                held_for: open_siblings
                    .iter()
                    .map(|sib| format!("{} ({})", sib.reference(), sib.title))
                    .collect(),
                parent_ready_to_close: None,
            };
        }
        // Parent is already closed and this was the last open sibling: roll up all finished
        // siblings under that parent into one consolidated Finished card.
        let mut pieces: Vec<ConsolidatedPiece> = all_items
            .iter()
            .filter(|it| it.parent_number == Some(parent_num) && is_finished_item(it))
            .map(piece_of)
            .collect();
        if pieces.len() >= 2 {
            pieces.sort_by_key(|p| p.reference.clone());
            return consolidate(pieces);
        }
    }

    // 3. Parent item with children (`other.parent_number == Some(done_item.number)`).
    let children: Vec<&WorkItem> = all_items
        .iter()
        .filter(|it| it.parent_number == Some(done_item.number) && it.dropped_at.is_none())
        .collect();
    if !children.is_empty() {
        let open_children: Vec<&WorkItem> = children
            .iter()
            .copied()
            .filter(|it| is_open_item(it))
            .collect();
        if !open_children.is_empty() {
            return CompletionGateOutcome::HoldMidstep {
                held_for: open_children
                    .iter()
                    .map(|ch| format!("{} ({})", ch.reference(), ch.title))
                    .collect(),
                parent_ready_to_close: None,
            };
        }
        let mut pieces = vec![piece_of(done_item)];
        for ch in children {
            if is_finished_item(ch) {
                pieces.push(piece_of(ch));
            }
        }
        if pieces.len() >= 2 {
            return consolidate(pieces);
        }
    }

    // 4. Shared user request (`R#`) across multiple items.
    let req_ids: HashSet<String> = done_item
        .requests
        .iter()
        .map(|r| r.id.trim().to_ascii_uppercase())
        .filter(|id| !id.is_empty())
        .collect();
    if !req_ids.is_empty() {
        let shares_request = |other: &WorkItem| {
            other.requests.iter().any(|r| {
                let id = r.id.trim().to_ascii_uppercase();
                !id.is_empty() && req_ids.contains(&id)
            })
        };
        let open_req_siblings: Vec<&WorkItem> = all_items
            .iter()
            .filter(|other| {
                other.number != done_item.number
                    && is_active_request_sibling(other)
                    && shares_request(other)
            })
            .collect();
        if !open_req_siblings.is_empty() {
            return CompletionGateOutcome::HoldMidstep {
                held_for: open_req_siblings
                    .iter()
                    .map(|sib| format!("{} ({})", sib.reference(), sib.title))
                    .collect(),
                parent_ready_to_close: None,
            };
        }
        let finished_req_siblings: Vec<&WorkItem> = all_items
            .iter()
            .filter(|other| {
                other.number != done_item.number
                    && !other.for_thread
                    && is_finished_item(other)
                    && shares_request(other)
            })
            .collect();
        if !finished_req_siblings.is_empty() {
            let mut pieces: Vec<ConsolidatedPiece> =
                finished_req_siblings.into_iter().map(piece_of).collect();
            pieces.push(piece_of(done_item));
            return consolidate(pieces);
        }
    }

    CompletionGateOutcome::PostSingle
}

/// Returns `Some(reason)` when a worker thread's attached work item is still in progress or part
/// of an unfinished multi-step task, so `needs-you status` (without `--checkpoint`) and fallback
/// status pages (`stop_guard.rs`) do not drop mid-step `Seen` cards into Inbox > Finished.
pub fn thread_midstep_hold_reason(
    all_items: &[WorkItem],
    thread_project_id: &str,
    thread_session_id: &str,
) -> Option<String> {
    let attached = all_items.iter().find(|item| {
        item.dropped_at.is_none()
            && !item.for_thread
            && item.has_thread(thread_project_id, thread_session_id)
    })?;
    if is_open_item(attached) {
        return Some(format!(
            "{} ({}) is still in progress",
            attached.reference(),
            attached.title
        ));
    }
    match assess_item_done_gate(all_items, attached.number, false) {
        CompletionGateOutcome::HoldMidstep { held_for, .. } => {
            Some(format!("waiting on {}", held_for.join(", ")))
        }
        _ => None,
    }
}

/// The work item a thread is on (`W12`): its open one, else the one it worked on last.
pub fn item_of_thread(
    all_items: &[WorkItem],
    project_id: &str,
    session_id: &str,
) -> Option<String> {
    let mut own: Vec<&WorkItem> = all_items
        .iter()
        .filter(|item| {
            item.dropped_at.is_none() && !item.for_thread && item.has_thread(project_id, session_id)
        })
        .collect();
    own.sort_by_key(|item| (is_open_item(item), item.number));
    own.last().map(|item| item.reference())
}
