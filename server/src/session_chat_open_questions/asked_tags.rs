//! The question tags a chat has asked, and the next free one.

use super::*;

/// Every question tag the session's chat has asked, uppercased, and whether its latest question is
/// settled, as its ledger last read it.
pub(crate) fn asked_question_tags(project_id: &str, session_id: &str) -> HashMap<String, bool> {
    let ledger_key = crate::server::session_observer_key(project_id, session_id);
    let Some(entry) = ledgers()
        .lock()
        .ok()
        .and_then(|ledgers| ledgers.get(&ledger_key).cloned())
    else {
        return HashMap::new();
    };
    let Ok(mut ledger) = entry.lock() else {
        return HashMap::new();
    };
    if let Some(cached) = &ledger.cached_tag_states {
        return cached.clone();
    }
    let states = ledger.tag_states(&[], |_| false);
    ledger.cached_tag_states = Some(states.clone());
    states
}

/// The highest `Q` tag (`Q2101` is 2101) among `tags`.
fn highest_q_tag<'a>(tags: impl IntoIterator<Item = &'a String>) -> u64 {
    tags.into_iter()
        .filter_map(|tag| tag.strip_prefix('Q')?.parse::<u64>().ok())
        .max()
        .unwrap_or(0)
}

/// The highest question tag (`Q2101` is 2101) the session's chat has asked, as its ledger last
/// read it, so a work item's ask takes the next one (coordinators/work.rs).
pub(crate) fn highest_question_tag(project_id: &str, session_id: &str) -> u64 {
    highest_q_tag(asked_question_tags(project_id, session_id).keys())
}

/// `/api/readSessionChatQuestionTags`: the question tags the session's chat asked (read up to
/// date first), each with whether it is settled, and the next free tag: one past the highest the
/// chat or a coordinator's work items used. `ghostex visual check` warns about a tag a new form
/// reuses, and `ghostex coordinator next-tag` prints the next one.
///
/// CDXC:SessionChat 2026-11-12 WHY:
/// Issue #579: after a context compaction a coordinator lost count and reused tags it had already asked and the user had answered, and nothing told it. The chat now treats such a tag as a new question (gx-chat-core's `asks_alike`), and the agent can learn the tags already used and the next free one before it asks.
///
/// With `reserve` (`next-tag`), the tag it answers is taken for the caller (the session's to-do
/// counter, session_needs_you `reserve_tag`), so the next caller gets the one after.
///
/// CDXC:Coordinators 2026-11-25 WHY:
/// A thread took Q4846 from `next-tag` for a Live page while its coordinator's `item ask` took
/// Q4846 too: `next-tag` only read the tags in use, and the page was not in the chat yet. Its
/// answer then settled the unrelated ask. A tag `next-tag` gives out is now taken at once.
pub(crate) fn read_question_tags(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    reserve: bool,
) -> Result<Value, DomainStateError> {
    let session = repository
        .get_session(project_id, session_id)?
        .ok_or_else(|| DomainStateError::bad_request("No such session."))?;
    let _ = read_open(state, db, &session, false, None);
    let key = (project_id.to_string(), session_id.to_string());
    let queued = queued_answers(db, project_id, session_id);
    let ledger_key = crate::server::session_observer_key(project_id, session_id);
    let entry = ledgers()
        .lock()
        .ok()
        .and_then(|ledgers| ledgers.get(&ledger_key).cloned());
    let cli_withdrawn = read_withdrawn_tags(db, project_id, session_id);
    let mut states: HashMap<String, bool> = entry
        .and_then(|entry| {
            entry.lock().ok().map(|ledger| {
                ledger
                    .tag_outcomes_with(
                        &queued,
                        |id| crate::visual_pages::page_answered(&state.paths.root_dir, id),
                        &cli_withdrawn,
                    )
                    .into_iter()
                    .map(|(tag, state)| (tag, state != TagState::Open))
                    .collect()
            })
        })
        .unwrap_or_default();
    for (tag, (settled, _, _)) in published_page_tags(&state.paths.root_dir, db, &key) {
        states.entry(tag).or_insert(settled);
    }
    let items = crate::coordinators::list_work_items(db, &key).unwrap_or_default();
    let item_tags: Vec<String> = items
        .iter()
        .flat_map(|item| item.asks.iter().map(|ask| ask.tag.to_ascii_uppercase()))
        .filter(|tag| !tag.is_empty())
        .collect();
    // A Needs you to-do's tag is never given again either (session_needs_you/), nor one given out
    // before (`next-tag`, a published page's questions).
    let todo_tags = crate::session_needs_you::todo_tags(db, &key);
    let highest = highest_q_tag(states.keys())
        .max(highest_q_tag(item_tags.iter()))
        .max(crate::session_needs_you::highest_tag(db, &key));
    // An ask with its own card holds its tag even when a form or page in the chat used it too (a
    // collision from before tags were checked): it reads as the board's.
    let own_card_tags: Vec<String> = items
        .iter()
        .flat_map(|item| item.asks.iter())
        .filter(|ask| ask.chat_question == Some(false))
        .map(|ask| ask.tag.to_ascii_uppercase())
        .collect();
    let mut tags: Vec<Value> = states
        .iter()
        .filter(|(tag, _)| !own_card_tags.contains(tag))
        .map(|(tag, settled)| json!({ "tag": tag, "settled": settled, "where": "chat" }))
        .chain(
            item_tags
                .iter()
                .filter(|tag| !states.contains_key(*tag) || own_card_tags.contains(tag))
                .map(|tag| json!({ "tag": tag, "where": "board" })),
        )
        .chain(
            todo_tags
                .iter()
                .filter(|tag| !states.contains_key(*tag) && !item_tags.contains(tag))
                .map(|tag| json!({ "tag": tag, "where": "todo" })),
        )
        .collect();
    tags.sort_by(|a, b| a["tag"].as_str().cmp(&b["tag"].as_str()));
    tags.dedup_by(|a, b| a["tag"] == b["tag"]);
    let next = if reserve {
        crate::session_needs_you::reserve_tag(db, &key, highest)?
    } else {
        highest + 1
    };
    Ok(json!({ "tags": tags, "highest": highest, "next": format!("Q{next}") }))
}
