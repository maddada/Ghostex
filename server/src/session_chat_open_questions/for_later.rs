//! Questions put off For later, and when each comes back.

use super::*;

/// Where the forms and pages the user put off "For later" are kept (form or page ids). They stay
/// answerable but leave the count, so no pink dot, no `answer requested (n)` and no notification
/// (the SessionStatus 2026-10-27 DECISION in gx-chat-core's questions/later.rs).
pub(super) const LATER_KEY: &str = "sessionChatQuestionsForLater";

/// Lets `change` edit the For later list and the snoozes' ends as they are now, and tells the
/// chat's clients. `false` when it left both as they were.
///
/// CDXC:SessionChat 2026-12-29 WHY:
/// Both are read inside the write transaction that writes them back, so a refresh or an import never writes a click away, nor a click them. No lock of its own beside it: an import, which holds the database for its whole move, would wait for a click that holds the lock, and the click for the database.
fn change_later(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    change: impl FnOnce(&mut Vec<String>, &mut Map<String, Value>),
) -> anyhow::Result<bool> {
    let own = db.is_autocommit();
    let changed = crate::coordinators::in_write_transaction(db, |db| {
        let before = read_id_list(db, project_id, session_id, LATER_KEY);
        let ends_before = read_until(db, project_id, session_id);
        let mut ids = before.clone();
        let mut ends = ends_before.as_object().cloned().unwrap_or_default();
        change(&mut ids, &mut ends);
        let ends = Value::Object(ends);
        let failed = |error: anyhow::Error| DomainStateError::corrupt_state(error.to_string());
        if ends != ends_before {
            write_until(db, project_id, session_id, &ends).map_err(failed)?;
        }
        if ids != before {
            write_later(state, db, project_id, session_id, &ids).map_err(failed)?;
        }
        Ok(ids != before || ends != ends_before)
    })?;
    if own && changed {
        emit_id_list_changed(state, db, project_id, session_id);
    }
    Ok(changed)
}

/// When each snoozed form or page comes back (epoch ms), by id; one put off For later with no end
/// is not in it, and reads as an Indefinite snooze (`ends_of`).
///
/// CDXC:SessionChat 2026-11-10 DECISION:
/// User: "for any ask i should be able to click 'Snooze' and snooze it for 1h 6h 24h or cancel it".
/// Snooze is For later with an end: the form or page leaves the counts until then and comes back by
/// itself, also after a restart (the lists below leave out an end that has passed). The lengths,
/// and the end of a snooze that has none, are in gx-protocol snooze.rs.
pub(crate) const LATER_UNTIL_KEY: &str = "sessionChatQuestionsForLaterUntil";
/// The forms and pages back from a snooze that ended and still waiting (ids): the chat's frames
/// carry them (`remindedQuestionIds`) and every Inbox draws their rows with a clock, as a
/// reminder (CDXC:Coordinators 2026-12-07 at `session_needs_you::REMINDER_KIND`).
pub(super) const REMINDED_KEY: &str = "sessionChatQuestionsReminded";

/// [`REMINDED_KEY`] read straight from the database, for the chat's frames.
pub(crate) fn read_reminded_ids(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    read_id_list(db, project_id, session_id, REMINDED_KEY)
}

/// The ids whose snooze has run out, from a `LATER_UNTIL_KEY` object.
pub(super) fn expired(until: Option<&Value>) -> HashSet<String> {
    let now = now_ms();
    until
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .filter(|(_, at)| at.as_i64().is_some_and(|at| at <= now))
                .map(|(id, _)| id.clone())
                .collect()
        })
        .unwrap_or_default()
}
/// How many For later marks a session keeps at most; answered ones are dropped as they settle.
const LATER_LIMIT: usize = 500;

/// The forms and pages this session's user put off For later, as last recorded.
pub(crate) fn later_ids(session: &Value) -> Vec<String> {
    let expired = expired(session.pointer(&format!("/runtimeSettings/{LATER_UNTIL_KEY}")));
    session
        .pointer(&format!("/runtimeSettings/{LATER_KEY}"))
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .filter(|id| !expired.contains(*id))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Earliest future snooze expiry (`LATER_UNTIL_KEY`, epoch ms) among `LATER_KEY` ids that can
/// still change [`later_ids`] (and thus [`open_question_count`]) without a database write.
pub(crate) fn next_question_snooze_deadline_ms(session: &Value, now_ms: i64) -> Option<i64> {
    let later = session
        .pointer(&format!("/runtimeSettings/{LATER_KEY}"))
        .and_then(Value::as_array)?;
    let until = session
        .pointer(&format!("/runtimeSettings/{LATER_UNTIL_KEY}"))
        .and_then(Value::as_object)?;
    later
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|id| until.get(id).and_then(Value::as_i64))
        .filter(|&at| at > now_ms)
        .min()
}

/// [`later_ids`] read straight from the database, for the chat's frames (`laterQuestionIds`).
pub(crate) fn read_later_ids(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    let expired = expired(Some(&read_until(db, project_id, session_id)));
    read_id_list(db, project_id, session_id, LATER_KEY)
        .into_iter()
        .filter(|id| !expired.contains(id))
        .collect()
}

/// The snoozes still running, by id: when each comes back (epoch ms), for the chat's frames
/// (`laterQuestionUntil`, the dock's Snoozed row). An id no longer put off is left out.
pub(crate) fn read_later_until(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Value {
    let later = read_later_ids(db, project_id, session_id);
    ends_of(&later, &read_until(db, project_id, session_id))
}

/// The ends the clients get for the forms and pages in `later`, none of them past: one put off with
/// no end (For later until 2027, or from an older app) is snoozed indefinitely.
pub(super) fn ends_of(later: &[String], until: &Value) -> Value {
    Value::Object(
        later
            .iter()
            .map(|id| {
                let at = until[id].as_i64().unwrap_or(snooze::INDEFINITE_MS);
                (id.clone(), json!(at))
            })
            .collect(),
    )
}

/// The snoozes' ends (`LATER_UNTIL_KEY`), an object.
pub(super) fn read_until(db: &rusqlite::Connection, project_id: &str, session_id: &str) -> Value {
    read_setting(db, project_id, session_id, LATER_UNTIL_KEY)
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn write_until(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    until: &Value,
) -> anyhow::Result<()> {
    db.execute(
        &format!(
            r#"UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.{LATER_UNTIL_KEY}', json(?3))
            WHERE projectId = ?1 AND sessionId = ?2"#
        ),
        rusqlite::params![project_id, session_id, serde_json::to_string(until)?],
    )?;
    Ok(())
}

/// Writes the session's For later list (`None` or empty clears it) and tells every client: the
/// chat's frame carries the list, the sidebar's presentation the count.
fn write_later(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    ids: &[String],
) -> anyhow::Result<()> {
    write_id_list(state, db, project_id, session_id, LATER_KEY, ids)
}

/// `answerSessionChatPrompt` with `kind: "questionForLater"`: puts a form or page off For later
/// (`later`), or back to unanswered, then brings the session's count up to date. Blocking.
pub(crate) fn set_later(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    id: &str,
    later: bool,
    snooze_end: Option<i64>,
) -> anyhow::Result<()> {
    let db = open_gxserver_database(&state.paths)?;
    if later {
        // A mark on one that is over would be forgotten by the next refresh: say why instead.
        if let Some(why) = over_already(state, &db, project_id, session_id, id) {
            anyhow::bail!(why);
        }
    }
    // A snooze's end, or none for For later with no end; back to unanswered forgets it.
    let ends_at = snooze_end.filter(|_| later);
    let changed = change_later(state, &db, project_id, session_id, |ids, ends| {
        // An end of another one that has passed stays until `refresh` brings that one back: without
        // it, it would be put off For later with no end.
        match ends_at {
            Some(at) => {
                ends.insert(id.to_string(), json!(at));
            }
            None => {
                ends.remove(id);
            }
        }
        if !later {
            ids.retain(|known| known != id);
        } else if !ids.iter().any(|known| known == id) {
            ids.push(id.to_string());
            if ids.len() > LATER_LIMIT {
                ids.drain(..ids.len() - LATER_LIMIT);
            }
        }
    })?;
    crate::session_chat_queue::bump_inbox_version(project_id, session_id);
    if let Some(at) = ends_at.filter(|at| !snooze::is_indefinite(*at)) {
        // Also after a restart, or when the computer slept through this timer.
        crate::session_snoozed_waits::wake_at(project_id, session_id, at);
        // It comes back by itself: the count and every client's list are brought up to date at
        // its end (after a restart, the lists leave out an end that has passed).
        let (state, project_id, session_id) = (
            state.clone(),
            project_id.to_string(),
            session_id.to_string(),
        );
        let mut shutdown = state.shutdown_tx.subscribe();
        let wait_ms = (at - now_ms()).max(0) as u64 + 500;
        let run_wake = move || {
            crate::session_chat_queue::bump_inbox_version(&project_id, &session_id);
            if let Ok(db) = open_gxserver_database(&state.paths) {
                let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
                if let Ok(Some(session)) = repository.get_session(&project_id, &session_id) {
                    crate::session_chat_interactive::emit_session_chat_prompt_state_frame(
                        &state, &session,
                    );
                }
                let _ = crate::server::schedule_presentation_session_delta(
                    &state,
                    &db,
                    &repository,
                    &project_id,
                    &session_id,
                );
            }
            refresh(&state, &project_id, &session_id, None);
        };
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                tokio::select! {
                    _ = shutdown.recv() => return,
                    _ = tokio::time::sleep(Duration::from_millis(wait_ms)) => {}
                }
                let _ = tokio::task::spawn_blocking(run_wake).await;
            });
        } else {
            drop(shutdown);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(wait_ms));
                run_wake();
            });
        }
    }
    // The bell and the app icon count without what is snoozed.
    crate::notification_feed::broadcast_notification_feed_changed(state);
    if !changed {
        return Ok(());
    }
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let _ = crate::server::schedule_presentation_session_delta(
        state,
        &db,
        &repository,
        project_id,
        session_id,
    );
    refresh(state, project_id, session_id, None);
    Ok(())
}

/// Why form or page `id` can no longer be put off, or `None` while it can.
fn over_already(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    id: &str,
) -> Option<&'static str> {
    let root = &state.paths.root_dir;
    if crate::visual_pages::page_id_of(id).is_some() {
        if crate::visual_pages::is_page_retired(root, id) {
            return Some("The agent replaced or withdrew this page.");
        }
        if crate::visual_pages::page_answered(root, id) {
            return Some("This page is already done.");
        }
    }
    read_removed_ids(db, project_id, session_id)
        .iter()
        .any(|known| known == id)
        .then_some("This was already dismissed.")
}

/// Takes `dropped` off the session's For later list as it is now, not as the caller read it,
/// including snoozed ones (for a question the user dismissed or removed).
pub(super) fn forget_later(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    dropped: &HashSet<String>,
) -> anyhow::Result<()> {
    change_later(state, db, project_id, session_id, |ids, _| {
        ids.retain(|id| !dropped.contains(id));
    })?;
    Ok(())
}

/// Prunes expired snooze ends (`ended`) and drops settled or expired ids (`dropped`) in one write
/// transaction, so a failed write never leaves a snoozed question put off with no end. An id whose
/// snooze runs now stays in both: the user snoozed it again after the caller read the session.
pub(super) fn prune_later(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    ended: &HashSet<String>,
    dropped: &HashSet<String>,
) -> anyhow::Result<bool> {
    change_later(state, db, project_id, session_id, |ids, ends| {
        let now = now_ms();
        if !ended.is_empty() {
            ends.retain(|id, at| !ended.contains(id) || at.as_i64().is_some_and(|at| at > now));
        }
        if !dropped.is_empty() {
            ids.retain(|id| {
                !dropped.contains(id)
                    || ends
                        .get(id)
                        .and_then(Value::as_i64)
                        .is_some_and(|at| at > now)
            });
        }
    })
}

/// Every session that put page `id` off For later (page ids are 32 random hex characters).
pub(crate) fn sessions_putting_off(db: &rusqlite::Connection, id: &str) -> Vec<(String, String)> {
    db.prepare(&format!(
        "SELECT projectId, sessionId FROM sessions
        WHERE instr(COALESCE(json_extract(runtimeSettingsJson, '$.{LATER_KEY}'), ''), ?1) > 0"
    ))
    .and_then(|mut statement| {
        statement
            .query_map(rusqlite::params![id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    })
    .unwrap_or_default()
}

/// Before page `old` is retired because `newest` replaces it: a session that put `old` off For
/// later keeps `newest` put off too, with the same end when it was snoozed.
///
/// CDXC:SessionChat 2026-12-27 DECISION:
/// User, of a Live page whose For later went away by itself: "i clickd for later here it switched
/// to this then switched right back pleas fix". For later stays until the reader takes it back or
/// answers, also when the agent publishes a new version of the page.
pub(crate) fn carry_later(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    old: &str,
    newest: &str,
) -> anyhow::Result<()> {
    change_later(state, db, project_id, session_id, |ids, ends| {
        let over = (ends.get(old).and_then(Value::as_i64)).is_some_and(|at| at <= now_ms());
        if over || !ids.iter().any(|id| id == old) || ids.iter().any(|id| id == newest) {
            return;
        }
        if let Some(end) = ends.remove(old) {
            ends.insert(newest.to_string(), end);
        }
        ids.retain(|id| id != old);
        ids.push(newest.to_string());
    })?;
    Ok(())
}

/// A form or page the user put off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PutOff {
    pub(crate) id: String,
    /// When it comes back (epoch ms); `None` for For later, which has no end.
    pub(crate) until: Option<i64>,
}

/// What the user put off in this chat. One whose end has passed is in it until the next
/// [`refresh`] brings it back as a reminder.
pub(crate) fn put_offs(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<PutOff> {
    let until = read_until(db, project_id, session_id);
    read_id_list(db, project_id, session_id, LATER_KEY)
        .into_iter()
        .map(|id| PutOff {
            until: until[&id].as_i64(),
            id,
        })
        .collect()
}

/// Puts forms and pages that came from another chat off here as they were there. The caller tells
/// the clients once its transaction is through ([`emit_id_list_changed`]).
pub(crate) fn put_off_here(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    put_offs: &[PutOff],
) -> anyhow::Result<()> {
    if put_offs.is_empty() {
        return Ok(());
    }
    change_later(state, db, project_id, session_id, |ids, ends| {
        for put_off in put_offs {
            if !ids.contains(&put_off.id) {
                ids.push(put_off.id.clone());
            }
            if let Some(at) = put_off.until {
                ends.insert(put_off.id.clone(), json!(at));
            }
        }
    })?;
    Ok(())
}

/// The ids whose snooze has not ended yet, from a `LATER_UNTIL_KEY` object.
pub(super) fn snoozes_running(until: Option<&Value>) -> HashSet<String> {
    let now = now_ms();
    until
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .filter(|(_, at)| at.as_i64().is_some_and(|at| at > now))
                .map(|(id, _)| id.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// Splits the For later questions off: what is counted, what may notify, and the marks still worth
/// keeping: those whose question is in `open`, and those `kept` names (it still waits though it is
/// not counted, or its snooze still runs), so a snooze holds until its end even for a form or page this reading does not hold (a reply a
/// saved ledger read past, one it never kept); the clients drop an answered one themselves.
///
/// CDXC:Coordinators 2026-11-14 DECISION:
/// User: "when i do snooze 1h on this guy it keeps coming back omg pls fix!!!". A snoozed row of
/// any kind stays hidden until its time, on the computer and the phone.
pub(super) fn leave_out_later(
    open: Vec<OpenAsker>,
    newly: Vec<OpenAsker>,
    later: &[String],
    kept: &HashSet<String>,
) -> (Vec<OpenAsker>, Vec<OpenAsker>, Vec<String>) {
    let still: Vec<String> = later
        .iter()
        .filter(|id| kept.contains(*id) || open.iter().any(|asker| asker.id == **id))
        .cloned()
        .collect();
    let counted = |asker: &OpenAsker| !later.contains(&asker.id);
    (
        open.into_iter().filter(counted).collect(),
        newly.into_iter().filter(counted).collect(),
        still,
    )
}
