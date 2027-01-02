//! The Summary view: the list Normal draws, with every older reply of the agent shut behind one
//! "Agent reply" line that opens on a click.
//!
//! CDXC:SessionChat 2026-12-28 DECISION:
//! User, after switching to Summary while the agent worked: "It kind of like made the UI shift a bunch for the last running stuff in the turn [...] Let's make summary not change the UI, like placement of the elements and things like that in the chat transcript. It should just apply this collapsing for all of the agent replies, you know, that we did before." Summary used to be a list of its own (one row per prompt, its replies, pages and running work in another order, with other gaps and without the Quiet View lines). Now it is Normal's list, row for row: the same rows, order, gaps and Quiet View lines, and the only difference is which replies are shut. The newest reply and everything after it, the running turn included, draws exactly as in Normal, so switching moves nothing there. Supersedes, of the older Summary decisions: the "Active work" fold and its open start (2026-10-13; Q2765 and Q2767, 2026-11-12), "N earlier replies · N reports" as one line, and "everything else hides" (Q2766), since a turn's work now keeps the line Normal gives it.
//!
//! What still holds, now in the reply's own place:
//! CDXC:SessionChat 2026-09-26 DECISION: User: when summary mode is enabled, don't collapse the last agent reply. The newest reply stays open, also while the next prompt is working.
//! CDXC:SessionChat 2026-10-27 DECISION: User: "in summary mode view please make the inline htmls appear shown not hidden under folds so i can scroll to older inline htmls", then "when i pick "Summary" please always show these: "Html" "Q&A" "Charts", messages that contain them shouoldn't be hidden under toggles". A reply that holds a page or a chart stays in full.
//! CDXC:SessionChat 2026-11-12 DECISION: User, on the Summary view page (Q2766): "questions and forms still waiting on the user (fold once answered)". A reply that asks something stays in full until it is answered.
//! CDXC:SessionChat 2026-10-27 DECISION: User: "when i use summary we should hide messages to and from agents under the "Agent reply" collapsed areas there". Quiet View's lines hold them; a chat with Quiet View off gets those lines for its older turns only (`quiet_view.rs` `Inputs::agents_until`).
//!
//! CDXC:SessionChat 2026-12-28 SEE-ALSO:
//! apps/desktop/src/app/native_chat/reply_folds.rs (desktop and web), apps/mobile/app/src/chat/native/transcript/replyFolds.tsx (phone).

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::document::TranscriptItem;
use crate::state::{ChatContext, ChatState};
use crate::transcript::items::TranscriptItems;
use crate::transcript::open_questions::Asker;

/// The document's `replyFolds`, absent outside the Summary view.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyFolds {
    /// The row that draws the newest reply (the list's length while there is none): it and the
    /// rows after it draw as in Normal, page cards included.
    pub until: usize,
    /// The message ids of the replies drawn shut, oldest first.
    #[serde(default, skip_serializing_if = "shared_is_empty")]
    pub replies: Arc<Vec<String>>,
}

fn shared_is_empty(list: &Arc<Vec<String>>) -> bool {
    list.is_empty()
}

/// The disclosure key of a shut reply's line.
pub fn key(id: &str) -> String {
    format!("reply:{id}")
}

/// The folds as last built, with what they were built from (`quiet_view::KeptQuiet` does the same).
#[derive(Clone, Debug)]
pub struct KeptFolds {
    items: Arc<TranscriptItems>,
    final_ids: Vec<String>,
    askers_stamp: u64,
    approvals: BTreeSet<String>,
    folds: ReplyFolds,
}

/// The document's `replyFolds`, reusing `kept` while nothing they read moved. `approvals` is the
/// document's `relayedApprovals`.
pub fn document(
    state: &ChatState,
    context: &ChatContext,
    approvals: &Value,
    kept: &mut Option<KeptFolds>,
) -> Option<ReplyFolds> {
    let view = &state.transcript_view;
    if !crate::transcript::view_level::is_summary(view) {
        *kept = None;
        return None;
    }
    let items = crate::transcript::rows::rows_shared(state, context);
    let (final_ids, askers_stamp) = (&view.final_ids, view.askers.stamp());
    let approvals = crate::transcript::quiet_view::open_approval_anchors(approvals);
    if let Some(kept) = kept.as_ref().filter(|kept| {
        Arc::ptr_eq(&kept.items, &items)
            && kept.askers_stamp == askers_stamp
            && kept.approvals == approvals
            && kept.final_ids == *final_ids
    }) {
        return Some(kept.folds.clone());
    }
    let folds = reply_folds(items.iter(), final_ids, &view.askers, &approvals);
    *kept = Some(KeptFolds {
        items,
        final_ids: final_ids.clone(),
        askers_stamp,
        approvals,
        folds: folds.clone(),
    });
    Some(folds)
}

/// The replies `item` draws in full, in order.
fn replies<'a>(item: &'a TranscriptItem, finals: &BTreeSet<&str>) -> Vec<&'a Value> {
    match item {
        TranscriptItem::Message { message } => message["id"]
            .as_str()
            .filter(|id| message["role"] == "assistant" && finals.contains(id))
            .map(|_| &**message)
            .into_iter()
            .collect(),
        // A reply that asked something and was followed by more work is drawn beside the fold.
        TranscriptItem::CompletedWork {
            artifacts,
            final_message,
            ..
        } => artifacts
            .iter()
            .filter(|row| asks(row))
            .chain(final_message)
            .map(|row| &**row)
            .filter(|row| row.is_object())
            .collect(),
        TranscriptItem::GroupedWork { turns, .. } => turns
            .iter()
            .flat_map(|turn| {
                turn.artifacts
                    .iter()
                    .filter(|row| asks(row))
                    .chain(&turn.final_message)
            })
            .map(|row| &**row)
            .filter(|row| row.is_object())
            .collect(),
        TranscriptItem::Unknown(_) => Vec::new(),
    }
}

fn holds(row: &Value, mark: &str) -> bool {
    row["text"].as_str().is_some_and(|text| text.contains(mark))
}

/// Whether the agent's row holds a form or one-click answers.
fn asks(row: &Value) -> bool {
    row["role"] == "assistant"
        && (holds(
            row,
            crate::transcript::native_markdown::NATIVE_QUESTIONS_OPEN,
        ) || holds(row, crate::transcript::inline_answers::ANSWERS_OPEN))
}

/// Whether an older reply stays in full: it holds a page or a chart, or something in it still
/// waits on the reader.
fn stays(row: &Value, waiting: &BTreeSet<&str>, approvals: &BTreeSet<String>) -> bool {
    let id = row["id"].as_str().unwrap_or_default();
    holds(row, crate::transcript::native_markdown::NATIVE_VISUAL_OPEN)
        || waiting.contains(id)
        || approvals.contains(id)
        || crate::transcript::chat_look::waits_on_approval(row)
        || ["apiError", "systemCard", "suppressed"]
            .iter()
            .any(|key| row[*key].is_object())
        || row["plans"]
            .as_array()
            .is_some_and(|plans| !plans.is_empty())
}

fn reply_folds<'a>(
    items: impl Iterator<Item = &'a TranscriptItem>,
    final_ids: &[String],
    askers: &[Asker],
    approvals: &BTreeSet<String>,
) -> ReplyFolds {
    let finals: BTreeSet<&str> = final_ids.iter().map(String::as_str).collect();
    let waiting: BTreeSet<&str> = askers
        .iter()
        .filter(|asker| {
            !asker.answered
                && !asker.obsolete
                && !asker.inherited
                && !asker.answered_in_words()
                && !asker.waiting_tags().is_empty()
        })
        .map(|asker| asker.message_id.as_str())
        .collect();
    let mut length = 0;
    // Every reply with the row that draws it; the last one is the newest.
    let mut found: Vec<(String, usize, bool)> = Vec::new();
    for (row, item) in items.enumerate() {
        length = row + 1;
        for reply in replies(item, &finals) {
            let id = reply["id"].as_str().unwrap_or_default();
            if !id.is_empty() {
                let stays = stays(reply, &waiting, approvals);
                found.push((id.to_string(), row, stays));
            }
        }
    }
    let until = found.pop().map_or(length, |(_, row, _)| row);
    ReplyFolds {
        until,
        replies: Arc::new(
            found
                .into_iter()
                .filter(|(_, _, stays)| !stays)
                .map(|(id, _, _)| id)
                .collect(),
        ),
    }
}
