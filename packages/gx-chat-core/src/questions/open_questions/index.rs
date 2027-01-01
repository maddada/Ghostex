//! Questions known only from gxserver's index, outside the loaded messages.

use super::*;

/// The session's resource index as records, read once per index rather than once per use.
///
/// CDXC:SessionChat 2026-11-04 WHY:
/// The ? pill and the Resources list are projected again on every chat event (each streamed token), and each projection read the whole index from JSON two or three times: on a coordinator chat with hundreds of pages and questions that was most of the chat worker's CPU while a visible chat streamed (issues-1027/macos-perf). The records are read when the index changes (`ResourceIndex`) and shared until it changes again, so what the list shows is exactly what reading it again would give.
pub(super) fn indexed_entries(state: &ChatState) -> std::sync::Arc<Vec<ResourceEntry>> {
    std::sync::Arc::clone(state.session.resource_index.view().records())
}

/// The index records the loaded rows do not hold: older than what the chat has loaded, or from a
/// thread. A loaded row is always the fresher reading of its id.
pub(super) fn index_only<'a>(
    state: &ChatState,
    entries: &'a [ResourceEntry],
) -> Vec<&'a ResourceEntry> {
    let mut known: std::collections::HashSet<&str> = state
        .transcript_view
        .askers
        .iter()
        .map(|asker| asker.id.as_str())
        .collect();
    known.extend(
        state
            .questions
            .content
            .items
            .iter()
            .map(|item| item.id.as_str()),
    );
    entries
        .iter()
        .filter(|entry| !known.contains(entry.id.as_str()))
        .collect()
}

/// The status a record reads as here: the reader's For later and Remove marks are this session's
/// (`laterQuestionIds`, `removedQuestionIds`) and apply to the records too.
///
/// CDXC:SessionChat 2026-11-02 WHY:
/// A waiting record with no `offset` reads withdrawn. gxserver records the offset of everything its transcript read holds, so a record without one is from a transcript it no longer reads: nothing there can answer it, "Go to chat" and the Resources modal cannot read it back, and the ? pill counted it while its click only said "Ghostex has not recorded where that sits in the chat yet".
///
/// CDXC:SessionChat 2026-11-13 WHY:
/// The coordinator's ? pill counted Q2783, a one-click question older than the loaded rows whose tag a work item ask (W358) also asked and the user answered there, and its click opened the popup with only the title: the form is that ask (`extras::work_cards::card_tags`, the 2026-11-10 decision there), so its card draws nothing. A loaded form like it was already left out (`waiting`); a record is too, and reads answered as the loaded one does in the list (`status_of`).
pub(super) fn indexed_status(
    entry: &ResourceEntry,
    later: &std::collections::BTreeSet<String>,
    removed: &std::collections::BTreeSet<String>,
    cards: &std::collections::BTreeSet<String>,
    answered_pages: &std::collections::BTreeSet<String>,
) -> String {
    // A page that only waited to be seen (`asker_from_entry`): cleared or seen, it reads Seen.
    let seen_only = entry.seen_only();
    let server_answered =
        entry.kind == "page" && answered_pages.contains(&entry.id.to_ascii_lowercase());
    match entry.status.as_str() {
        "waiting" | "answered" if seen_only && removed.contains(&entry.id) => SEEN_STATUS,
        "waiting" if server_answered && seen_only => SEEN_STATUS,
        "waiting" if server_answered => "answered",
        "answered" if seen_only => SEEN_STATUS,
        "withdrawn" if seen_only => "withdrawn",
        // Its question is over: the reader canceled nothing.
        "waiting" if removed.contains(&entry.id) && entry.over_because.is_some() => "withdrawn",
        "waiting" if removed.contains(&entry.id) => "canceled",
        "waiting" if crate::extras::work_cards::covered_by_cards(&entry.tags, cards) => "answered",
        "waiting" if entry.offset.is_none() && entry.thread.is_none() => "withdrawn",
        "waiting" if later.contains(&entry.id) => "later",
        "withdrawn" if removed.contains(&entry.id) => "canceled",
        "" => "other",
        other => other,
    }
    .to_string()
}

/// An older waiting form or page from the session's resource index as an [`Asker`], so the dock,
/// Work panel and question actions handle it the same way as a loaded row.
pub(super) fn asker_from_entry(entry: &ResourceEntry) -> Asker {
    let kind = match entry.kind.as_str() {
        "form" => AskerKind::Form,
        _ => AskerKind::Page,
    };
    let seen_only = kind == AskerKind::Page && entry.seen_only();
    Asker {
        id: entry.id.clone(),
        kind,
        message_id: String::new(),
        tags: entry.tags.clone(),
        answered: false,
        obsolete: false,
        withdrawn: Vec::new(),
        keys: Vec::new(),
        skipped: Vec::new(),
        superseded: Vec::new(),
        inherited: false,
        said: Vec::new(),
        title: entry.title.clone(),
        at: entry.at_ms,
        seen_only,
        source: entry.source.clone(),
        replaced: false,
        prints: Vec::new(),
        rounds: Vec::new(),
        outside_answerers: Vec::new(),
        outside_answered_at: None,
    }
}

/// How many forms and question pages the index says wait on the reader that the loaded rows do not
/// hold, not counting the ones put off For later or removed.
pub(super) fn indexed_waiting_at<'a>(
    state: &ChatState,
    entries: &'a [ResourceEntry],
    now_ms: i64,
) -> Vec<&'a ResourceEntry> {
    if super::waiting::asks_nobody(state) {
        return Vec::new();
    }
    let later = crate::questions::later::later_ids_at(state, now_ms);
    let removed = crate::questions::later::removed_ids(state);
    let cards = crate::extras::work_cards::card_tags(state);
    let answered_pages = &state.extras.panels.answered_page_ids;
    let on_the_way: Vec<String> = answers_on_the_way(state)
        .into_iter()
        .map(|answers| answers.page_id)
        .collect();
    index_only(state, entries)
        .into_iter()
        .filter(|entry| entry.thread.is_none())
        .filter(|entry| {
            let lower = entry.id.to_ascii_lowercase();
            indexed_status(entry, &later, &removed, &cards, answered_pages) == "waiting"
                && (entry.kind != "page"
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
        .collect()
}

pub(super) fn indexed_row(
    entry: &ResourceEntry,
    status: String,
    context: &ChatContext,
    labels: bool,
) -> QuestionListRow {
    let (time, age, time_title) = time_fields(entry.at_ms, context, labels);
    let fallback = match entry.kind.as_str() {
        "form" => "Ghostex form",
        "chart" => "Ghostex visual",
        _ => "Live page",
    };
    QuestionListRow {
        id: entry.id.clone(),
        kind: entry.kind.clone(),
        title: if entry.title.is_empty() {
            fallback.to_string()
        } else {
            plain_words(&entry.title)
        },
        status,
        tags: entry.tags.clone(),
        time,
        age,
        at_ms: entry.at_ms,
        time_title,
        thread: entry
            .from_thread
            .as_ref()
            .or(entry.thread.as_ref())
            .map(|thread| thread.title.clone())
            .unwrap_or_default(),
        starred: false,
    }
}
