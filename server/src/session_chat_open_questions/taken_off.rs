//! Questions and pages the user removed without answering.

use super::*;

/// Where the forms and pages the user removed without answering are kept (form or page ids). They
/// no longer wait, count or notify (the SessionChat 2026-10-30 DECISION in gx-chat-core's
/// questions/later.rs).
pub(super) const REMOVED_KEY: &str = "sessionChatQuestionsRemoved";
/// Epoch-ms map `{ "<lower-id>": <ms> }` for when each entry in `REMOVED_KEY` was marked seen or
/// dismissed by the reader, so Inbox `Recent` orders by Seen time instead of publish time (W172).
pub(super) const REMOVED_AT_KEY: &str = "sessionChatQuestionsRemovedAt";
/// How many removals a session keeps at most; the oldest are dropped first.
const REMOVED_LIMIT: usize = 500;

/// The forms and pages this session's user removed without answering, as last recorded.
pub(crate) fn removed_ids(session: &Value) -> Vec<String> {
    session
        .pointer(&format!("/runtimeSettings/{REMOVED_KEY}"))
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// [`removed_ids`] read straight from the database, for the chat's frames (`removedQuestionIds`).
pub(crate) fn read_removed_ids(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    read_id_list(db, project_id, session_id, REMOVED_KEY)
}

/// `answerSessionChatPrompt` with `kind: "questionRemove"`: removes a form or page without
/// answering it (it leaves the For later list too), then brings the session's count up to date.
/// Nothing reaches the agent. Blocking.
/// Serializes concurrent `set_removed` / `unset_removed` calls (e.g. Mark all read / Undo / bundle
/// Read all firing multiple page requests at once) so read-modify-write of `REMOVED_KEY` never drops
/// sibling page IDs.
static REMOVED_WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn set_removed(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    id: &str,
) -> anyhow::Result<()> {
    set_removed_when(state, project_id, session_id, id, || true)
}

/// [`set_removed`], unless `still` says no once the page is on the list: then it is taken off again
/// before anyone reads it. `still` runs under the list's lock.
pub(crate) fn set_removed_when(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    id: &str,
    still: impl FnOnce() -> bool,
) -> anyhow::Result<()> {
    // Acquire the DB checkout BEFORE `REMOVED_WRITE_LOCK` so this matches callers that already
    // hold a checkout (such as `visual_pages/retire.rs`) and cannot invert lock order against the
    // pool's active-checkout gate.
    let changed = {
        let db = open_gxserver_database(&state.paths)?;
        let changed = {
            let _guard = REMOVED_WRITE_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let changed = remove_without_refresh(state, &db, project_id, session_id, id)?;
            if changed && !still() {
                take_off_removed(state, &db, project_id, session_id, id)?;
                false
            } else {
                changed
            }
        };
        if changed {
            let repository =
                crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
            let _ = crate::session_needs_you::settle_done_statuses_for_page(
                state,
                &db,
                &repository,
                project_id,
                session_id,
                id,
            );
            crate::coordinators::forget_unlinked_coordinator_pages(
                &db,
                &(project_id.to_string(), session_id.to_string()),
                &[id.to_string()],
            );
        }
        changed
    };
    if changed {
        refresh(state, project_id, session_id, None);
    }
    Ok(())
}

/// `answerSessionChatPrompt` with `kind: "questionRestore"`: undoes a removal (`set_removed`) so
/// Mark all read Undo (Q4685 A) brings the page back cleanly across clients and restarts. Blocking.
pub(crate) fn unset_removed(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    id: &str,
) -> anyhow::Result<()> {
    let changed = {
        let db = open_gxserver_database(&state.paths)?;
        let _guard = REMOVED_WRITE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Its reason goes with it: dismissed later by the reader, it says Dismissed.
        crate::visual_pages::forget_over_reason(&state.paths.root_dir, id);
        take_off_removed(state, &db, project_id, session_id, id)?
    };
    if changed {
        refresh(state, project_id, session_id, None);
    }
    Ok(())
}

/// Takes `id` off the removed list, without a refresh. `false` when it was not on it.
fn take_off_removed(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    id: &str,
) -> anyhow::Result<bool> {
    let mut removed = read_removed_ids(db, project_id, session_id);
    let before = removed.len();
    removed.retain(|known| known != id);
    if removed.len() == before {
        return Ok(false);
    }
    remove_timestamp_entry(db, project_id, session_id, REMOVED_AT_KEY, id);
    crate::session_chat_resources::forget_page_answered_immediately(id);
    crate::session_chat_resources::invalidate_session(project_id, session_id);
    write_id_list(state, db, project_id, session_id, REMOVED_KEY, &removed)?;
    Ok(true)
}

/// [`set_removed`]'s lists alone, for a caller that brings the count up to date itself (`refresh`
/// taking back a page its agent retired elsewhere). `false` when it was already removed.
pub(crate) fn remove_without_refresh(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    id: &str,
) -> anyhow::Result<bool> {
    let mut removed = read_removed_ids(db, project_id, session_id);
    if removed.iter().any(|known| known == id) {
        return Ok(false);
    }
    removed.push(id.to_string());
    if removed.len() > REMOVED_LIMIT {
        // Pages that are over stay settled without this list, so they go first: one the user only
        // dismissed would wait again once dropped.
        let mut excess = removed.len() - REMOVED_LIMIT;
        removed.retain(|known| {
            if excess == 0 || known == id || !page_is_over(&state.paths.root_dir, known) {
                return true;
            }
            excess -= 1;
            false
        });
        removed.drain(..excess);
    }
    if read_later_ids(db, project_id, session_id)
        .iter()
        .any(|known| known == id)
    {
        let dropped = HashSet::from([id.to_string()]);
        forget_later(state, db, project_id, session_id, &dropped, true)?;
    }
    // A removed page is no longer opened either (`set_opened`).
    let mut opened = read_opened_page_ids(db, project_id, session_id);
    if opened.iter().any(|known| known.eq_ignore_ascii_case(id)) {
        opened.retain(|known| !known.eq_ignore_ascii_case(id));
        remove_timestamp_entry(db, project_id, session_id, OPENED_AT_KEY, id);
        write_id_list(state, db, project_id, session_id, OPENED_KEY, &opened)?;
    }
    if !crate::visual_pages::is_page_retired(&state.paths.root_dir, id) {
        record_timestamp_entry(
            db,
            project_id,
            session_id,
            REMOVED_AT_KEY,
            id,
            chrono::Utc::now().timestamp_millis(),
            &removed,
        );
    }
    crate::session_chat_resources::invalidate_session(project_id, session_id);
    write_id_list(state, db, project_id, session_id, REMOVED_KEY, &removed)?;
    Ok(true)
}

/// Page/form ids removed (marked seen/dismissed/moved) on `(project_id, session_id)`.
pub(crate) fn read_removed_page_ids(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    read_id_list(db, project_id, session_id, REMOVED_KEY)
}

/// Drops the questions the user removed without answering: they are not counted and never notify.
pub(super) fn leave_out_removed(
    open: Vec<OpenAsker>,
    newly: Vec<OpenAsker>,
    removed: &[String],
) -> (Vec<OpenAsker>, Vec<OpenAsker>) {
    let kept = |asker: &OpenAsker| !removed.contains(&asker.id);
    (
        open.into_iter().filter(kept).collect(),
        newly.into_iter().filter(kept).collect(),
    )
}
