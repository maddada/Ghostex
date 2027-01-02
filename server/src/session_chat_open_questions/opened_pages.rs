//! Pages the user opened, and pings they have read.

use super::*;

/// Where the pages that wait only to be looked at (`awaitsSeen`) which the reader opened are kept
/// (page ids). They keep their dock row and Work panel card until dismissed or marked seen, but
/// leave the count, so no pink dot, bell or notification for them (gx-chat-core
/// questions/later.rs `seen_on_open`, where the decision lives).
pub(super) const OPENED_KEY: &str = "sessionChatPagesOpened";
/// Epoch-ms map `{ "<lower-id>": <ms> }` for when each status page in `OPENED_KEY` was opened, so
/// Inbox `Recent` orders by Open time instead of publish time (W172).
pub(super) const OPENED_AT_KEY: &str = "sessionChatPagesOpenedAt";
/// How many opened pages a session keeps at most; the oldest are dropped first.
pub(super) const OPENED_LIMIT: usize = 500;
/// Where the Inbox's pings the reader marked read are kept (dock row keys, `work-ask:W7:Q12`,
/// `needs-you:T3`, `dock-questions:<id>`): they keep their row and answers but leave the count
/// (the pink dot and the Inbox's pink number) and lose their unread look (gx-chat-core
/// extras/inbox_pings.rs, where the decision lives).
pub(super) const READ_PINGS_KEY: &str = "sessionChatPingsRead";
/// How many read pings a session keeps at most; the oldest are dropped first.
const READ_PINGS_LIMIT: usize = 500;

/// The pages that wait only to be seen which the reader opened (`OPENED_KEY`), for the chat's
/// frames (`openedPageIds`).
pub(crate) fn read_opened_page_ids(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    read_id_list(db, project_id, session_id, OPENED_KEY)
}

/// The Inbox's pings marked read (`READ_PINGS_KEY`), for the chat's frames (`readPingKeys`).
pub(crate) fn read_read_ping_keys(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    read_id_list(db, project_id, session_id, READ_PINGS_KEY)
}

/// The Inbox's pings marked read, as last recorded on the session (dock row keys).
pub(crate) fn read_ping_keys(session: &Value) -> Vec<String> {
    session
        .pointer(&format!("/runtimeSettings/{READ_PINGS_KEY}"))
        .and_then(Value::as_array)
        .map(|keys| {
            keys.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The forms and pages whose Inbox ping was marked read (`dock-questions:<id>` keys): they leave
/// the pink dot's count ([`open_question_count`]).
pub(super) fn read_ping_question_ids(session: &Value) -> Vec<String> {
    read_ping_keys(session)
        .iter()
        .filter_map(|key| key.strip_prefix("dock-questions:"))
        .map(str::to_string)
        .collect()
}

/// `answerSessionChatPrompt` with `kind: "pingsRead"`: the Inbox's Mark all read on its Pings.
/// The pings stay listed but leave the count (the pink dot and the Inbox's pink number), as an
/// opened page does; nothing reaches the agent (gx-chat-core extras/inbox_pings.rs, where the
/// decision lives). With `unread`, `kind: "pingsUnread"`: the Undo of that Mark all read takes the
/// keys off the list again, so they count and stand out once more. Once no card waits, the alert
/// of a thread's question is read too, as when it is snoozed; Undo leaves the alerts alone. Blocking.
pub(crate) fn set_pings_read(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    keys: &[String],
    unread: bool,
) -> anyhow::Result<()> {
    let db = open_gxserver_database(&state.paths)?;
    let mut read = read_read_ping_keys(&db, project_id, session_id);
    let before = read.clone();
    if unread {
        read.retain(|known| !keys.contains(known));
    } else {
        for key in keys {
            if !read.iter().any(|known| known == key) {
                read.push(key.clone());
            }
        }
    }
    if read == before {
        return Ok(());
    }
    if read.len() > READ_PINGS_LIMIT {
        read.drain(..read.len() - READ_PINGS_LIMIT);
    }
    // The write's own frame carries the list to the chats; the sidebar's pink dot
    // (`pendingQuestionCount`) is counted again from the session.
    write_id_list(state, &db, project_id, session_id, READ_PINGS_KEY, &read)?;
    if !unread {
        let key = (project_id.to_string(), session_id.to_string());
        crate::notification_feed::clear_coordinator_worker_ask_if_none_open(state, &db, &key);
    }
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    crate::server::schedule_presentation_session_delta(
        state,
        &db,
        &repository,
        project_id,
        session_id,
    )?;
    Ok(())
}

/// The opened pages as last recorded on the session.
pub(super) fn opened_ids(session: &Value) -> Vec<String> {
    session
        .pointer(&format!("/runtimeSettings/{OPENED_KEY}"))
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// `answerSessionChatPrompt` with `kind: "pageOpened"`: the reader opened a page that waits only
/// to be looked at. It stays listed but leaves the count. Nothing reaches the agent. Blocking.
pub(crate) fn set_opened(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    page_id: &str,
) -> anyhow::Result<()> {
    let db = open_gxserver_database(&state.paths)?;
    let mut ids = read_opened_page_ids(&db, project_id, session_id);
    if ids.iter().any(|known| known.eq_ignore_ascii_case(page_id)) {
        return Ok(());
    }
    ids.push(page_id.to_string());
    if ids.len() > OPENED_LIMIT {
        ids.drain(..ids.len() - OPENED_LIMIT);
    }
    record_timestamp_entry(
        &db,
        project_id,
        session_id,
        OPENED_AT_KEY,
        page_id,
        chrono::Utc::now().timestamp_millis(),
        &ids,
    );
    crate::session_chat_resources::invalidate_session(project_id, session_id);
    write_id_list(state, &db, project_id, session_id, OPENED_KEY, &ids)?;
    let repository = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    let _ = crate::session_needs_you::settle_done_statuses_for_page(
        state,
        &db,
        &repository,
        project_id,
        session_id,
        page_id,
    );
    crate::session_needs_you::note_review_opened(
        state,
        &db,
        &repository,
        project_id,
        session_id,
        page_id,
        true,
    );
    crate::achievements::note(state, "first-look");
    crate::coordinators::forget_unlinked_coordinator_pages(
        &db,
        &(project_id.to_string(), session_id.to_string()),
        &[page_id.to_string()],
    );
    refresh(state, project_id, session_id, None);
    Ok(())
}

/// `answerSessionChatPrompt` with `kind: "pageUnopened"`: the Inbox's Recent Mark as unread on a
/// page that waits only to be seen, which the reader had opened: it counts as unseen again and is
/// back under Statuses on every client (gx-chat-core extras/recent_answers.rs, CDXC:Coordinators
/// 2026-12-08). Nothing reaches the agent. Blocking.
pub(crate) fn unset_opened(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    page_id: &str,
) -> anyhow::Result<()> {
    let db = open_gxserver_database(&state.paths)?;
    let mut ids = read_opened_page_ids(&db, project_id, session_id);
    let before = ids.len();
    ids.retain(|known| !known.eq_ignore_ascii_case(page_id));
    if ids.len() == before {
        return Ok(());
    }
    remove_timestamp_entry(&db, project_id, session_id, OPENED_AT_KEY, page_id);
    crate::session_chat_resources::invalidate_session(project_id, session_id);
    write_id_list(state, &db, project_id, session_id, OPENED_KEY, &ids)?;
    let repository = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    crate::session_needs_you::note_review_opened(
        state,
        &db,
        &repository,
        project_id,
        session_id,
        page_id,
        false,
    );
    refresh(state, project_id, session_id, None);
    Ok(())
}

/// The opened pages whose page still waits to be seen (`refresh` forgets the others; a page that
/// asks stays counted however often it is opened): one of the session's own (`open`) or, for a coordinator, one of its threads' pages its Inbox lists (`thread_waiting`,
/// lower case; session_chat_resources.rs `waiting_thread_page_ids`).
pub(super) fn opened_still_open(
    opened: &[String],
    open: &[OpenAsker],
    thread_waiting: &HashSet<String>,
) -> Vec<String> {
    opened
        .iter()
        .filter(|id| {
            open.iter()
                .any(|asker| asker.seen_only && asker.id.eq_ignore_ascii_case(id))
                || thread_waiting.contains(&id.to_ascii_lowercase())
        })
        .cloned()
        .collect()
}

/// Set once the opens an earlier version forgot were put back.
const LOST_OPENS_DONE_KEY: &str = "openedPagesPutBack";

/// Of a session's waiting pages that ask nothing, those the reader opened though no list says so:
/// they left the session's published pages, and the page kept where the reader scrolled to.
fn lost_opens(
    waiting: &HashSet<String>,
    known: &[Vec<String>],
    was_scrolled: impl Fn(&str) -> bool,
) -> Vec<String> {
    let mut lost: Vec<String> = waiting
        .iter()
        .filter(|id| {
            !known
                .iter()
                .flatten()
                .any(|known| known.eq_ignore_ascii_case(id))
                && was_scrolled(id)
        })
        .cloned()
        .collect();
    lost.sort();
    lost
}

/// Puts back, once per computer, that the reader opened pages whose open was forgotten when they
/// left the list of published pages (session_chat_resources.rs `waiting_status_page_ids`). They
/// stay in Review as opened, dimmed and uncounted: one kept for Later in the phone's Catch up saved
/// its place too, so nothing here takes a page away. Blocking.
pub(crate) fn put_back_lost_opens_once(state: &AppState) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let done = db.query_row(
        "SELECT 1 FROM metadata WHERE key = ?1",
        [LOST_OPENS_DONE_KEY],
        |_| Ok(()),
    );
    if done.is_ok() {
        return;
    }
    // Only a session whose list is full can have lost one.
    let sessions: rusqlite::Result<Vec<(String, String)>> = db
        .prepare(&format!(
            "SELECT projectId, sessionId FROM sessions
            WHERE json_array_length(runtimeSettingsJson, '$.{PUBLISHED_KEY}') >= ?1"
        ))
        .and_then(|mut statement| {
            statement
                .query_map([PUBLISHED_LIMIT as i64], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?
                .collect()
        });
    let Ok(sessions) = sessions else {
        return;
    };
    let repository = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    for (project_id, session_id) in sessions {
        let (project_id, session_id) = (project_id.as_str(), session_id.as_str());
        let mut opened = read_opened_page_ids(&db, project_id, session_id);
        let known = [
            opened.clone(),
            read_published_page_ids(&db, project_id, session_id),
            read_removed_ids(&db, project_id, session_id),
            crate::visual_pages::read_retired_page_ids(&db, project_id, session_id),
        ];
        let lost = lost_opens(
            &crate::session_chat_resources::waiting_status_page_ids(&db, project_id, session_id),
            &known,
            |id| crate::visual_pages::was_scrolled(&state.paths.root_dir, id),
        );
        if lost.is_empty() {
            continue;
        }
        // In front: the list drops its oldest first.
        opened.splice(0..0, lost.iter().cloned());
        crate::session_chat_resources::invalidate_session(project_id, session_id);
        if write_id_list(state, &db, project_id, session_id, OPENED_KEY, &opened).is_err() {
            return;
        }
        for id in &lost {
            crate::session_needs_you::note_review_opened(
                state,
                &db,
                &repository,
                project_id,
                session_id,
                id,
                true,
            );
        }
        refresh(state, project_id, session_id, None);
    }
    let _ = db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, 'true', ?2) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        rusqlite::params![LOST_OPENS_DONE_KEY, chrono::Utc::now().to_rfc3339()],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_opened_before_it_left_the_published_list_is_put_back() {
        let waiting: HashSet<String> = ["opened", "never", "listed", "cleared"]
            .map(str::to_string)
            .into();
        let known = [vec!["Listed".to_string()], vec!["cleared".to_string()]];
        assert_eq!(
            lost_opens(&waiting, &known, |id| id != "never"),
            vec!["opened".to_string()]
        );
    }
}
