//! Closes Needs you items and to-dos whose question the chat has settled.

use super::*;

/// Marks done the coordinator's Needs you items whose questions its chat has settled, from the
/// ledger `read_open` just brought up to date (coordinators/work.rs `settle_answered_items`). The
/// supervisor's next tick shows the change on the board.
pub(super) fn settle_board_items(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) {
    let key = (project_id.to_string(), session_id.to_string());
    let has_chat_items = crate::coordinators::has_question_items(db, &key);
    let cli_withdrawn = read_withdrawn_tags(db, project_id, session_id);
    let ledger_key = crate::server::session_observer_key(project_id, session_id);
    let entry = ledgers()
        .lock()
        .ok()
        .and_then(|ledgers| ledgers.get(&ledger_key).cloned());
    let queued = if has_chat_items && entry.is_some() {
        queued_answers(db, project_id, session_id)
    } else {
        Vec::new()
    };
    let (states, transcript_withdrawn) = match entry.and_then(|e| {
        e.lock().ok().map(|ledger| {
            let outcomes = if has_chat_items {
                ledger.tag_outcomes_with(
                    &queued,
                    |id| crate::visual_pages::page_answered(&state.paths.root_dir, id),
                    &cli_withdrawn,
                )
            } else {
                HashMap::new()
            };
            (outcomes, ledger.tag_times.withdrawn.clone())
        })
    }) {
        Some(pair) => pair,
        None => (HashMap::new(), HashMap::new()),
    };
    let mut board_changed = false;
    if has_chat_items && !states.is_empty() {
        if let Ok(true) = crate::coordinators::settle_answered_items_with(db, &key, |tag| {
            states.get(tag).copied()
        }) {
            board_changed = true;
        }
    }
    let mut withdrawn: HashMap<String, Option<i64>> = transcript_withdrawn;
    for (tag, ts) in cli_withdrawn {
        record_tag_time(&mut withdrawn, &tag, Some(ts));
    }
    if !withdrawn.is_empty() {
        if let Ok(removed) = crate::coordinators::withdraw_asks_with(db, &key, |tag, asked_ms| {
            withdrawn
                .get(&tag.to_ascii_uppercase())
                .is_some_and(|&w| strict_time_at_or_after(w, asked_ms))
        }) {
            if !removed.is_empty() {
                board_changed = true;
            }
        }
        let _ = crate::session_needs_you::withdraw_todos_with(
            state,
            db,
            project_id,
            session_id,
            |tag, asked_ms| {
                withdrawn
                    .get(&tag.to_ascii_uppercase())
                    .is_some_and(|&w| strict_time_at_or_after(w, asked_ms))
            },
        );
    }
    if board_changed {
        let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
        for (pid, sid) in crate::coordinators::refresh_coordinator_panels(db, &repository) {
            crate::server::republish_session_chat(state, &pid, &sid);
        }
    }
}

/// Settles any open `NeedsYouItem` to-dos on a non-coordinator session whose tag was withdrawn via
/// a transcript ` ```questions {"withdraw": ...} ` block or CLI withdrawal after the to-do opened.
pub(super) fn settle_withdrawn_session_todos(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) {
    let withdrawn = effective_withdrawn_tags(db, project_id, session_id);
    if withdrawn.is_empty() {
        return;
    }
    let _ = crate::session_needs_you::withdraw_todos_with(
        state,
        db,
        project_id,
        session_id,
        |tag, asked_ms| {
            withdrawn
                .get(&tag.to_ascii_uppercase())
                .is_some_and(|&w| strict_time_at_or_after(w, asked_ms))
        },
    );
}
