//! The first message of a new chat waits until it is known where the chat runs, and a choice the
//! user made is never quietly dropped.
//!
//! CDXC:Worktrees 2026-12-26 WHY: a draft sent to another project is a new chat core there, and its
//! message used to arrive before that core had read the project's worktree choices. The pick had no
//! tray to land on and was dropped, the send found no tray either, and the agent started in the
//! project's own folder although the user had picked New worktree. So the choice travels in the
//! message itself (`worktree` on the send: a repeat of the send carries it too), the message waits
//! for the read, and a choice the project cannot give brings the message back with the reason.
//! The wait always ends: a read that failed lets a message go that picked nothing, and one that
//! picked a place comes back after [`READ_TRIES`] or [`WAIT_MS`]. A read can keep failing where
//! sends work (a huge repository on a slow drive, a proxy in between).
//! SEE-ALSO: `draft_worktree.rs` (the tray and the move), `composer/unsend.rs` (where the message
//! waits), apps/desktop/src/app/native_chat/draft_project_picker.rs (what a host sends).

use serde_json::Value;

use crate::action::UserAction;
use crate::menus::draft_worktree::DraftWorktreeState;
use crate::menus::draft_worktree::{
    box_picked, has_sent, is_draft, moving, worktrees, MODE_CLOUD_BOX, MODE_EXISTING, MODE_FOLDER,
    MODE_NEW,
};
use crate::state::ChatState;
use crate::ChatContext;

const WAIT_TIMER: &str = "menus.draftWorktreeWait";
/// The longest the first message waits for the choices.
const WAIT_MS: f64 = 30_000.0;
/// How many failed reads in a row a picked place waits through.
const READ_TRIES: u32 = 4;

/// Takes the choice a send carries: `worktree: {mode?, baseBranch?, worktreeKey?}`, empty when the
/// draft moved here and nothing was picked for this project.
pub fn take(state: &mut ChatState, action: &UserAction) {
    let tray = &mut state.menus.draft_worktree;
    if let Some(choice) = action.param("worktree").and_then(Value::as_object) {
        let text = |key: &str| {
            choice
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        tray.moved_here = true;
        if let Some(mode) = text("mode") {
            tray.mode = Some(mode);
        }
        if let Some(branch) = text("baseBranch") {
            tray.base_branch = Some(branch);
        }
        if let Some(key) = text("worktreeKey") {
            tray.worktree_key = Some(key);
        }
    }
    // The last read failed and the choice still stands on it: read again.
    if tray.answer.is_none()
        && tray.read_done
        && asks_for_more_than_the_folder(tray.mode.as_deref())
    {
        tray.read_done = false;
        tray.failed_reads = 0;
    }
}

/// Whether a read nobody answered is made again: only for a place that was picked.
pub(super) fn reads_again(tray: &mut DraftWorktreeState) -> bool {
    tray.failed_reads += 1;
    asks_for_more_than_the_folder(tray.mode.as_deref()) && tray.failed_reads < READ_TRIES
}

/// A message starts to wait here: from now it has [`WAIT_MS`].
pub fn begin_wait(state: &mut ChatState, context: &ChatContext) {
    state
        .core
        .timers
        .arm_once(WAIT_TIMER, context.now_ms, WAIT_MS);
}

/// Ends the wait: what picked nothing goes, and what picked a place comes back ([`refusal`]). An
/// answer that still arrives is taken.
pub fn end_wait(state: &mut ChatState) {
    state.menus.draft_worktree.read_done = true;
}

pub(super) fn settle(state: &mut ChatState) {
    if state.core.timer_fired(WAIT_TIMER) && waits(state) {
        end_wait(state);
    }
    if !waits(state) {
        state.core.timers.cancel(WAIT_TIMER);
    }
}

fn asks_for_more_than_the_folder(mode: Option<&str>) -> bool {
    mode.is_some_and(|mode| mode != MODE_FOLDER)
}

/// Whether the first message waits for the project's worktree choices.
pub fn waits(state: &ChatState) -> bool {
    let tray = &state.menus.draft_worktree;
    if !state.core.controller_started
        || tray.answer.is_some()
        || tray.read_done
        || tray.mode.as_deref() == Some(MODE_FOLDER)
        || has_sent(state)
        || moving(state)
        || box_picked(state)
    {
        return false;
    }
    is_draft(state) || (tray.moved_here && !state.session.agent_fields_known)
}

/// CDXC:Worktrees 2026-12-26 DECISION: From the coordinator's brief: a project "that remembers Cloud
/// Box must not start a box, which costs money, while the bar only says 'Where it runs'. Rule: what
/// is sent is what the bar names." So a draft that came here with nothing picked gives its message
/// back once, with the box named in this chat's own bar; the next Send starts it.
fn names_the_box_first(state: &mut ChatState) -> Option<String> {
    if !is_draft(state) || has_sent(state) || moving(state) {
        return None;
    }
    let tray = &mut state.menus.draft_worktree;
    if !std::mem::take(&mut tray.moved_here) || tray.mode.is_some() {
        return None;
    }
    let now_named = crate::menus::draft_worktree::tray(state)?;
    (now_named.get("mode").and_then(Value::as_str) == Some(MODE_CLOUD_BOX))
        .then(|| "This project last used a Cloud Box. Send again to start one.".to_string())
}

/// Why this chat cannot start where the user asked, or `None` when it can or nothing was asked. A
/// choice this project will never give is let go, so the next Send starts in the folder.
pub fn refusal(state: &mut ChatState) -> Option<String> {
    if let Some(reason) = names_the_box_first(state) {
        return Some(reason);
    }
    let asked = state.menus.draft_worktree.mode.clone()?;
    if asked == MODE_FOLDER || has_sent(state) || moving(state) || box_picked(state) {
        return None;
    }
    let draft = is_draft(state);
    let maybe_draft = draft || !state.session.agent_fields_known;
    let tray = &mut state.menus.draft_worktree;
    let Some(answer) = tray.answer.as_ref().filter(|_| draft) else {
        if maybe_draft && !tray.unsupported {
            return Some("Couldn't read this project's branches. Send again to retry.".to_string());
        }
        tray.mode = None;
        return Some("No worktree for this chat. Send again to start in the folder.".to_string());
    };
    let available = answer.get("available").and_then(Value::as_bool) == Some(true);
    let reason = match asked.as_str() {
        MODE_NEW if !available => "No Git here, so no worktree. Send again to start in the folder.",
        MODE_EXISTING => {
            let listed = worktrees(answer);
            let gone = tray.worktree_key.as_deref().is_some_and(|key| {
                !listed
                    .iter()
                    .any(|row| row.get("worktreeKey").and_then(Value::as_str) == Some(key))
            });
            if !gone && !listed.is_empty() {
                return None;
            }
            "That worktree is gone. Pick where the chat runs, then send again."
        }
        MODE_CLOUD_BOX if !crate::menus::cloud_box::offered(answer) => {
            "No Cloud Box here. Pick where the chat runs, then send again."
        }
        _ => return None,
    };
    tray.mode = None;
    tray.worktree_key = None;
    Some(reason.to_string())
}

#[cfg(test)]
#[path = "draft_worktree_ask_tests.rs"]
mod tests;
