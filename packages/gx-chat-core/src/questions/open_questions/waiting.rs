//! Which questions still wait for an answer, and which are put off.

use super::*;

/// The forms and question pages still waiting on the reader, oldest first, less those put off For
/// later (`questions/later.rs`).
pub fn unanswered(state: &ChatState) -> Vec<&Asker> {
    unanswered_at(state, 0)
}

/// [`unanswered`] read at `now_ms` (0 when the caller has no clock), excluding timed snoozes whose
/// end has passed from `later_ids_at`.
pub(crate) fn unanswered_at(state: &ChatState, now_ms: i64) -> Vec<&Asker> {
    let later = crate::questions::later::later_ids_at(state, now_ms);
    waiting(state)
        .into_iter()
        .filter(|asker| !later.contains(&asker.id))
        .collect()
}

/// Whether this is Autopilot's own chat (gxserver's `autopilot.ownChat`, server/src/autopilot/mod.rs):
/// nobody reads it, so nothing written there waits for an answer.
pub(super) fn asks_nobody(state: &ChatState) -> bool {
    crate::extras::autopilot::flag(state, "ownChat") == Some(true)
}

/// The forms and question pages no answer, withdrawal or later question has settled yet, For later
/// ones included and removed ones left out, oldest first.
pub fn waiting(state: &ChatState) -> Vec<&Asker> {
    if asks_nobody(state) {
        return Vec::new();
    }
    let removed = crate::questions::later::removed_ids(state);
    // A question a work item asks waits on its card, not here (`extras::work_cards::card_tags`).
    let cards = crate::extras::work_cards::card_tags(state);
    let (settled_forms, settled_pages) = settled_by_index(state);
    state
        .transcript_view
        .askers
        .iter()
        .filter(|asker| !asker.answered && !asker.obsolete && !asker.inherited)
        .filter(|asker| !crate::extras::work_cards::covered_by_cards(&asker.tags, &cards))
        .filter(|asker| match asker.kind {
            AskerKind::Form => !settled_forms.contains_key(asker.id.as_str()),
            AskerKind::Page => {
                let lower = asker.id.to_ascii_lowercase();
                !settled_pages.contains_key(asker.id.as_str())
                    && !state.extras.panels.answered_page_ids.contains(&lower)
                    && !state
                        .extras
                        .panels
                        .pending_page_withdrawals
                        .contains_key(&lower)
                    && !state
                        .extras
                        .panels
                        .pending_page_updates
                        .contains_key(&lower)
                    && state
                        .session
                        .resource_index
                        .view()
                        .updating_page(&asker.id)
                        .is_none()
            }
        })
        .filter(|asker| !removed.contains(&asker.id))
        .filter(|asker| {
            asker.kind != AskerKind::Form
                || state
                    .questions
                    .forms
                    .get(&asker.id)
                    .is_none_or(|form| form.send.is_none() && form.sent.is_none())
        })
        .collect()
}

/// The forms and question pages the session's resource index records as answered or withdrawn
/// (`resource_index::settled_by_index`), each kind by id.
///
/// CDXC:SessionChat 2026-11-02 WHY:
/// The ? pill counted questions answered hours ago (8, then 2, with every question answered) and its click went nowhere. The loaded rows can hold a question without its answer: a jump read's window ends at the question's turn, and a reload forgets the form's own send state. A question the loaded rows show unanswered is settled when the index, which reads the whole conversation, records it answered or withdrawn, so the pill's count, the Resources row and the form card agree; the loaded rows still win when they say answered.
pub(super) fn settled_by_index(
    state: &ChatState,
) -> (
    &std::collections::HashMap<String, &'static str>,
    &std::collections::HashMap<String, &'static str>,
) {
    let view = state.session.resource_index.view();
    (view.settled_forms(), view.settled_pages())
}

/// The forms and pages put off For later that still wait: their cards say For later
/// (the document's `laterQuestions`).
pub fn later_waiting(state: &ChatState) -> Vec<String> {
    later_waiting_at(state, 0)
}

/// [`later_waiting`] evaluated at `now_ms` so timed snoozes whose end has passed leave
/// `laterQuestions` immediately.
pub fn later_waiting_at(state: &ChatState, now_ms: i64) -> Vec<String> {
    let later = crate::questions::later::later_ids_at(state, now_ms);
    waiting(state)
        .into_iter()
        .filter(|asker| later.contains(&asker.id))
        .map(|asker| asker.id.clone())
        .collect()
}

/// How many open questions each Live page still asks, by page id: every waiting question page
/// that asks questions (not `seen_only`, not retired, not answered on the way). Used by the
/// compact Live page row in Summary view (desktop `page_card.rs`, phone `PageCard.tsx`).
pub fn page_open_question_counts(state: &ChatState) -> std::collections::BTreeMap<String, usize> {
    let on_the_way: Vec<String> = answers_on_the_way(state)
        .into_iter()
        .map(|answers| answers.page_id)
        .collect();
    waiting(state)
        .into_iter()
        .filter(|asker| {
            asker.kind == AskerKind::Page
                && !asker.seen_only
                && !state
                    .session
                    .retired_page_ids
                    .iter()
                    .any(|id| id == &asker.id)
                && !on_the_way.iter().any(|id| id == &asker.id)
        })
        .map(|asker| (asker.id.clone(), asker.waiting(None)))
        .collect()
}

/// Every form and question page waiting on the reader across the whole conversation (older index
/// entries plus loaded transcript rows), excluding those put off For later at `now_ms`, oldest
/// first; timed snoozes whose end has passed return automatically.
pub(crate) fn all_unanswered_at(state: &ChatState, now_ms: i64) -> Vec<Asker> {
    let entries = indexed_entries(state);
    let mut out: Vec<Asker> = indexed_waiting_at(state, &entries, now_ms)
        .into_iter()
        .filter(|entry| matches!(entry.kind.as_str(), "form" | "page"))
        .map(asker_from_entry)
        .collect();
    out.extend(unanswered_at(state, now_ms).into_iter().cloned());
    out
}

/// Every waiting form or question page across the whole conversation, including those put off For
/// later or snoozed (older index entries plus loaded transcript rows), oldest first.
pub(crate) fn all_waiting(state: &ChatState) -> Vec<Asker> {
    if asks_nobody(state) {
        return Vec::new();
    }
    let later = crate::questions::later::later_ids(state);
    let removed = crate::questions::later::removed_ids(state);
    let cards = crate::extras::work_cards::card_tags(state);
    let answered_pages = &state.extras.panels.answered_page_ids;
    let on_the_way: Vec<String> = answers_on_the_way(state)
        .into_iter()
        .map(|answers| answers.page_id)
        .collect();
    let entries = indexed_entries(state);
    let mut out: Vec<Asker> = index_only(state, &entries)
        .into_iter()
        .filter(|entry| entry.thread.is_none())
        .filter(|entry| matches!(entry.kind.as_str(), "form" | "page"))
        .filter(|entry| {
            let lower = entry.id.to_ascii_lowercase();
            matches!(
                indexed_status(entry, &later, &removed, &cards, answered_pages).as_str(),
                "waiting" | "later"
            ) && (entry.kind != "page"
                || (!state
                    .extras
                    .panels
                    .pending_page_withdrawals
                    .contains_key(&lower)
                    && !state
                        .extras
                        .panels
                        .pending_page_updates
                        .contains_key(&lower)
                    && entry.updating.is_none()))
        })
        .filter(|entry| !on_the_way.contains(&entry.id))
        .map(asker_from_entry)
        .collect();
    out.extend(waiting(state).into_iter().cloned());
    out
}
