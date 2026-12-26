//! What a session waits for the user on (a permission, a secret, a usage limit, a thread's screen)
//! while its Inbox item is snoozed: the item's dots go quiet everywhere until the time ends.
//!
//! CDXC:SessionStatus 2026-12-27 DECISION:
//! User: "please sir snooze has to be a button (just icon button) on the header of the ping and
//! review and the urgent/blocker ... so i can quickly stop having a sidebar filled with ping dots
//! when i dont care". A snoozed permission or secret answers nothing: it waits and its agent stays
//! paused, but its red dot goes until the snooze ends. `waitSnoozed` on the presentation session
//! says so, beside an unchanged `awaitingApproval`.
//!
//! CDXC:SessionStatus 2026-12-27 WHY:
//! `awaitingApproval` also keeps a session from being put to sleep, compacted or closed without a
//! question, so a snooze never clears it: a client that misses `waitSnoozed` shows a dot too many,
//! never treats a paused agent as free. What was snoozed is kept by name (the stored card's hash,
//! the screen's reading, the secret's id), so the next request shows at once.
//! SEE-ALSO: session_approval.rs, packages/gx-core/src/sidebar_view/rows.rs (the rows),
//! ghostex_cli/sessions/mobile_summary.rs (the phone, the tray and the Live Activity),
//! packages/gx-chat-core/src/extras/row_snooze.rs (`snoozeWait`, which sends it).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rusqlite::Connection;
use serde_json::{json, Value};

use crate::domain::DomainRepository;
use crate::server::AppState;
use crate::storage::open_gxserver_database;

/// `{ "<wait>": <when it is back, epoch ms> }` in the session's runtime settings.
const RUNTIME_KEY: &str = "sessionChatSnoozedWaits";
/// The `answerSessionChatPrompt` kind that sets and clears it.
pub(crate) const SNOOZE_WAIT_KIND: &str = "snoozeWait";
const WAKE_PASS: Duration = Duration::from_secs(5);

/// Which of a session's waits a press is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Which {
    /// The card its own chat shows: an approval or a question that holds the agent.
    Card,
    /// All of them: a coordinator's thread is one row there, whatever it waits on.
    All,
    Secret(String),
}

impl Which {
    fn takes(&self, wait: &str) -> bool {
        match self {
            Self::Card => wait.starts_with("card:") || wait.starts_with("screen:"),
            Self::All => true,
            Self::Secret(id) => wait.strip_prefix("secret:") == Some(id),
        }
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Everything the session waits for the user on now, each by a name the next one does not share.
fn waits(session: &Value, generated_at: &str) -> Vec<String> {
    let text = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    let mut waits: Vec<String> =
        crate::secret_requests::pending_for_session(text("projectId"), text("sessionId"))
            .into_iter()
            .map(|request| format!("secret:{}", request.id))
            .collect();
    if let Some(card) = crate::session_approval::stored_card_wait(session, generated_at) {
        waits.push(format!("card:{card}"));
    } else {
        // An approval that is only on the screen: both readings of it, when there are two.
        waits.extend(
            crate::session_approval::screen_approval_detected_at(session)
                .map(|at| format!("screen:{at}")),
        );
        if crate::coordinators::waits_on_screen(session) {
            waits.extend(
                crate::coordinators::waiting_prompt(session)
                    .map(|prompt| format!("screen:{}", prompt.key)),
            );
        }
    }
    waits.extend(
        crate::presentation::blocked_state(session).map(|(since, _)| format!("blocked:{since}")),
    );
    waits
}

fn stored(session: &Value) -> BTreeMap<String, i64> {
    session
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}"))
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(wait, until)| Some((wait.clone(), until.as_i64()?)))
        .collect()
}

/// Whether everything the session waits for the user on is snoozed.
pub(crate) fn all_snoozed(session: &Value, generated_at: &str) -> bool {
    let snoozed = stored(session);
    if snoozed.is_empty() {
        return false;
    }
    let now = now_ms();
    let waits = waits(session, generated_at);
    !waits.is_empty()
        && waits
            .iter()
            .all(|wait| snoozed.get(wait).is_some_and(|until| *until > now))
}

/// Whether the user snoozed something this session asked (a question, a page, a to-do or a line of
/// work's ask) and the snooze still runs.
pub(crate) fn has_snoozed_asks(db: &Connection, session: &Value) -> bool {
    let now = now_ms();
    if crate::session_chat_open_questions::next_question_snooze_deadline_ms(session, now).is_some()
    {
        return true;
    }
    let todos = session.pointer(&format!(
        "/runtimeSettings/{}/open",
        crate::session_needs_you::RUNTIME_KEY
    ));
    if (todos.and_then(Value::as_array).into_iter().flatten())
        .any(|todo| crate::session_needs_you::is_snooze_active(todo["snoozedUntil"].as_str()))
    {
        return true;
    }
    let text = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM coordinator_work_items w, json_each(w.asksJson) \
         WHERE w.coordinatorProjectId = ?1 AND w.coordinatorSessionId = ?2 AND w.droppedAt IS NULL \
         AND w.asksJson LIKE '%snoozedUntil%' \
         AND julianday(json_extract(json_each.value, '$.snoozedUntil')) > julianday('now'))",
        [text("projectId"), text("sessionId")],
        |row| row.get(0),
    )
    .unwrap_or(false)
}

/// Snoozes what the session waits on until `until`, or brings it back with `None`. Blocking.
pub(crate) fn set(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    which: &Which,
    until: Option<i64>,
) -> anyhow::Result<()> {
    static WRITE: Mutex<()> = Mutex::new(());
    let db = open_gxserver_database(&state.paths)?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    {
        let _guard = WRITE.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(session) = repository
            .get_session(project_id, session_id)
            .map_err(|error| anyhow::anyhow!(error.message))?
        else {
            return Ok(());
        };
        let now = now_ms();
        let mut snoozed = stored(&session);
        snoozed.retain(|wait, back| *back > now && !which.takes(wait));
        if let Some(until) = until {
            snoozed.extend(
                waits(&session, &crate::presentation::now_iso())
                    .into_iter()
                    .filter(|wait| which.takes(wait))
                    .map(|wait| (wait, until)),
            );
        }
        db.execute(
            &format!(
                "UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.{RUNTIME_KEY}', json(?3)) \
                 WHERE projectId = ?1 AND sessionId = ?2"
            ),
            rusqlite::params![project_id, session_id, json!(snoozed).to_string()],
        )?;
    }
    if let Some(until) = until {
        wake_at(project_id, session_id, until);
    }
    show(state, &db, project_id, session_id);
    Ok(())
}

fn show(state: &AppState, db: &Connection, project_id: &str, session_id: &str) {
    crate::notification_feed::broadcast_notification_feed_changed(state);
    let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
    let _ = crate::server::schedule_presentation_session_delta(
        state,
        db,
        &repository,
        project_id,
        session_id,
    );
}

type Wakes = std::collections::BTreeSet<(i64, String, String)>;
static WAKES: Mutex<Wakes> = Mutex::new(Wakes::new());

/// A snooze in this session ends at `until`: its dots are sent again then, whatever was snoozed (a
/// question, a to-do, a line of work's ask, a wait).
pub(crate) fn wake_at(project_id: &str, session_id: &str, until: i64) {
    if ghostex_gx_protocol::snooze::is_indefinite(until) {
        return;
    }
    WAKES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert((until, project_id.to_string(), session_id.to_string()));
}

fn take_due() -> Vec<(String, String)> {
    let now = now_ms();
    let mut wakes = WAKES.lock().unwrap_or_else(PoisonError::into_inner);
    let mut due = Vec::new();
    while let Some(first) = wakes.first().filter(|(at, _, _)| *at <= now).cloned() {
        wakes.remove(&first);
        due.push((first.1, first.2));
    }
    due.sort();
    due.dedup();
    due
}

/// The ends of the snoozes that were running when gxserver last stopped.
fn load_wakes(db: &Connection) -> rusqlite::Result<()> {
    let ends = [
        format!(
            "SELECT s.projectId, s.sessionId, json_each.value FROM sessions s, \
             json_each(s.runtimeSettingsJson, '$.{RUNTIME_KEY}')"
        ),
        format!(
            "SELECT s.projectId, s.sessionId, json_each.value FROM sessions s, \
             json_each(s.runtimeSettingsJson, '$.{}')",
            crate::session_chat_open_questions::LATER_UNTIL_KEY
        ),
        format!(
            "SELECT s.projectId, s.sessionId, json_extract(json_each.value, '$.snoozedUntil') \
             FROM sessions s, json_each(s.runtimeSettingsJson, '$.{}.open')",
            crate::session_needs_you::RUNTIME_KEY
        ),
        "SELECT w.coordinatorProjectId, w.coordinatorSessionId, \
         json_extract(json_each.value, '$.snoozedUntil') \
         FROM coordinator_work_items w, json_each(w.asksJson) \
         WHERE w.droppedAt IS NULL AND w.asksJson LIKE '%snoozedUntil%'"
            .to_string(),
    ];
    let now = now_ms();
    for sql in ends {
        let mut statement = db.prepare(&sql)?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let until = match row.get_ref(2)? {
                rusqlite::types::ValueRef::Integer(at) => Some(at),
                rusqlite::types::ValueRef::Text(at) => std::str::from_utf8(at)
                    .ok()
                    .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                    .map(|at| at.timestamp_millis()),
                _ => None,
            };
            if let Some(until) = until.filter(|until| *until > now) {
                wake_at(&row.get::<_, String>(0)?, &row.get::<_, String>(1)?, until);
            }
        }
    }
    Ok(())
}

/// Brings the dots back when a snooze ends, also one set before a restart or that ended while the
/// computer slept (which a plain timer counts late).
pub(crate) fn start_wakes(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let reader = state.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(db) = open_gxserver_database(&reader.paths) {
                if let Err(error) = load_wakes(&db) {
                    eprintln!("could not read when snoozes end: {error}");
                }
            }
        })
        .await;
        loop {
            tokio::select! {
                _ = shutdown.recv() => return,
                _ = tokio::time::sleep(WAKE_PASS) => {}
            }
            let due = take_due();
            if due.is_empty() {
                continue;
            }
            let state = state.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let Ok(db) = open_gxserver_database(&state.paths) else {
                    return;
                };
                for (project_id, session_id) in due {
                    crate::session_chat_open_questions::emit_id_list_changed(
                        &state,
                        &db,
                        &project_id,
                        &session_id,
                    );
                    show(&state, &db, &project_id, &session_id);
                }
            })
            .await;
        }
    });
}
