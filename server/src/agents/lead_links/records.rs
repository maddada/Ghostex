//! The `lead_links` rows (migration 0084): which session reports to which lead, and the watcher's
//! bookkeeping for each link.

use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::coordinators::{now_iso, sql_error, SessionKey};
use crate::domain::DomainStateError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeadLink {
    pub project_id: String,
    pub session_id: String,
    pub lead_project_id: String,
    pub lead_session_id: String,
    /// When the lead last sent it a message whose turn is not reported yet.
    pub owed_since: Option<String>,
    pub observed_working: bool,
    pub reported_at: Option<String>,
    pub reported_prompt_key: Option<String>,
    pub reported_quiet_since: Option<i64>,
    pub created_at: String,
    /// The `owed_since` of the turn last reported, so a later turn the agent's own background
    /// work started can be reported as that turn's continuation (`mark_lead_continuation`).
    pub reported_owed_since: Option<String>,
    /// When the transcript says the reply last reported was written (ms), when it said.
    pub reported_reply_at: Option<i64>,
    /// The word a finished turn's final message must start with to be forwarded (migration 0105,
    /// `--report-marker`); `None` forwards every finished turn the lead started.
    pub report_marker: Option<String>,
}

impl LeadLink {
    pub fn key(&self) -> SessionKey {
        (self.project_id.clone(), self.session_id.clone())
    }

    pub fn lead_key(&self) -> SessionKey {
        (self.lead_project_id.clone(), self.lead_session_id.clone())
    }
}

const COLUMNS: &str = "projectId, sessionId, leadProjectId, leadSessionId, owedSince, observedWorking, reportedAt, reportedPromptKey, reportedQuietSince, createdAt, reportedOwedSince, reportedReplyAt, reportMarker";

fn from_row(row: &Row<'_>) -> rusqlite::Result<LeadLink> {
    Ok(LeadLink {
        project_id: row.get(0)?,
        session_id: row.get(1)?,
        lead_project_id: row.get(2)?,
        lead_session_id: row.get(3)?,
        owed_since: row.get(4)?,
        observed_working: row.get::<_, i64>(5)? != 0,
        reported_at: row.get(6)?,
        reported_prompt_key: row.get(7)?,
        reported_quiet_since: row.get(8)?,
        created_at: row.get(9)?,
        reported_owed_since: row.get(10)?,
        reported_reply_at: row.get(11)?,
        report_marker: row.get(12)?,
    })
}

fn query(
    db: &Connection,
    filter: &str,
    args: impl rusqlite::Params,
) -> Result<Vec<LeadLink>, DomainStateError> {
    let mut statement = db
        .prepare_cached(&format!(
            "SELECT {COLUMNS} FROM lead_links {filter} ORDER BY createdAt"
        ))
        .map_err(sql_error)?;
    let rows = statement
        .query_map(args, from_row)
        .map_err(sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    Ok(rows)
}

pub fn list_lead_links(db: &Connection) -> Result<Vec<LeadLink>, DomainStateError> {
    query(db, "", [])
}

pub fn links_of_lead(
    db: &Connection,
    lead_project_id: &str,
    lead_session_id: &str,
) -> Result<Vec<LeadLink>, DomainStateError> {
    query(
        db,
        "WHERE leadProjectId = ?1 AND leadSessionId = ?2",
        params![lead_project_id, lead_session_id],
    )
}

pub fn read_lead_link(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<Option<LeadLink>, DomainStateError> {
    db.query_row(
        &format!("SELECT {COLUMNS} FROM lead_links WHERE projectId = ?1 AND sessionId = ?2"),
        params![project_id, session_id],
        from_row,
    )
    .optional()
    .map_err(sql_error)
}

/// Whether the session leads at least one linked session.
pub fn is_lead(db: &Connection, project_id: &str, session_id: &str) -> bool {
    db.query_row(
        "SELECT 1 FROM lead_links WHERE leadProjectId = ?1 AND leadSessionId = ?2 LIMIT 1",
        params![project_id, session_id],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

pub fn has_links_of_lead(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<bool, DomainStateError> {
    Ok(db
        .query_row(
            "SELECT 1 FROM lead_links WHERE leadProjectId = ?1 AND leadSessionId = ?2 LIMIT 1",
            params![project_id, session_id],
            |_| Ok(()),
        )
        .optional()
        .map_err(sql_error)?
        .is_some())
}

/// Whether a local linked worker currently owes a turn report to its lead (used by idle
/// compaction so a worker owing a report is not compacted mid-turn).
pub fn session_owes_lead_work(db: &Connection, project_id: &str, session_id: &str) -> bool {
    read_lead_link(db, project_id, session_id)
        .ok()
        .flatten()
        .is_some_and(|link| link.owed_since.is_some())
}

/// Distinct `(projectId, sessionId)` keys of every session currently leading at least one local
/// or remote worker.
pub fn list_active_lead_keys(db: &Connection) -> Vec<SessionKey> {
    let mut keys: Vec<SessionKey> = Vec::new();
    let mut push = |key: SessionKey| {
        if !keys.contains(&key) {
            keys.push(key);
        }
    };
    if let Ok(local) = list_lead_links(db) {
        for link in local {
            push(link.lead_key());
        }
    }
    for link in super::list_remote_lead_links(db) {
        push(link.lead_key());
    }
    keys
}

/// Links a session to a lead (moving it when it had another). `owed` says the lead handed it a
/// task with the link, so the turn that task starts is reported. Linking it again to the same lead
/// keeps what is owed and reported; a new lead starts afresh, so nothing owed to the old lead (a
/// turn it started, a question or quiet stretch it was told about) carries over to the new one.
pub fn write_lead_link(
    db: &Connection,
    linked: &SessionKey,
    lead: &SessionKey,
    owed: bool,
) -> Result<(), DomainStateError> {
    let now = now_iso();
    let owed_since = owed.then(|| now.clone());
    db.execute(
        r#"
        INSERT INTO lead_links (
          projectId, sessionId, leadProjectId, leadSessionId, owedSince, observedWorking,
          reportedAt, reportedPromptKey, reportedQuietSince, createdAt, updatedAt
        )
        VALUES (?1, ?2, ?3, ?4, ?5, 0, NULL, NULL, NULL, ?6, ?6)
        ON CONFLICT(projectId, sessionId) DO UPDATE SET
          owedSince = CASE WHEN lead_links.leadProjectId = excluded.leadProjectId
                             AND lead_links.leadSessionId = excluded.leadSessionId
            THEN COALESCE(excluded.owedSince, lead_links.owedSince) ELSE excluded.owedSince END,
          observedWorking = CASE WHEN lead_links.leadProjectId = excluded.leadProjectId
                                   AND lead_links.leadSessionId = excluded.leadSessionId
            THEN lead_links.observedWorking ELSE 0 END,
          reportedAt = CASE WHEN lead_links.leadProjectId = excluded.leadProjectId
                              AND lead_links.leadSessionId = excluded.leadSessionId
            THEN lead_links.reportedAt ELSE NULL END,
          reportedPromptKey = CASE WHEN lead_links.leadProjectId = excluded.leadProjectId
                                     AND lead_links.leadSessionId = excluded.leadSessionId
            THEN lead_links.reportedPromptKey ELSE NULL END,
          reportedQuietSince = CASE WHEN lead_links.leadProjectId = excluded.leadProjectId
                                      AND lead_links.leadSessionId = excluded.leadSessionId
            THEN lead_links.reportedQuietSince ELSE NULL END,
          reportedOwedSince = CASE WHEN lead_links.leadProjectId = excluded.leadProjectId
                                     AND lead_links.leadSessionId = excluded.leadSessionId
            THEN lead_links.reportedOwedSince ELSE NULL END,
          reportedReplyAt = CASE WHEN lead_links.leadProjectId = excluded.leadProjectId
                                   AND lead_links.leadSessionId = excluded.leadSessionId
            THEN lead_links.reportedReplyAt ELSE NULL END,
          leadProjectId = excluded.leadProjectId,
          leadSessionId = excluded.leadSessionId,
          updatedAt = excluded.updatedAt
        "#,
        params![linked.0, linked.1, lead.0, lead.1, owed_since, now],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// A session `agents create --lead` started for its lead is a lean Codex worker
/// (`agents::codex_lean::LEAD_WORKER_KEY`), written once its link holds.
pub fn mark_lead_worker(db: &Connection, linked: &SessionKey) -> Result<(), DomainStateError> {
    db.execute(
        &format!(
            "UPDATE sessions SET runtimeSettingsJson = json_set(CASE WHEN json_valid(runtimeSettingsJson) THEN runtimeSettingsJson ELSE '{{}}' END, '$.{}', json('true')) WHERE projectId = ?1 AND sessionId = ?2",
            crate::agents::codex_lean::LEAD_WORKER_KEY
        ),
        params![linked.0, linked.1],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// An unlinked session is the user's own again: it loses the Lean Codex workers marker
/// (`agents::codex_lean::LEAD_WORKER_KEY`) and starts with all of Codex's features next time.
fn forget_lead_worker(db: &Connection, project_id: &str, session_id: &str) {
    let _ = db.execute(
        &format!(
            "UPDATE sessions SET runtimeSettingsJson = json_remove(runtimeSettingsJson, '$.{}') WHERE projectId = ?1 AND sessionId = ?2 AND json_valid(runtimeSettingsJson)",
            crate::agents::codex_lean::LEAD_WORKER_KEY
        ),
        params![project_id, session_id],
    );
}

/// Removes one link. Returns the lead it had, if any.
pub fn remove_lead_link(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<Option<SessionKey>, DomainStateError> {
    let link = read_lead_link(db, project_id, session_id)?;
    if link.is_some() {
        db.execute(
            "DELETE FROM lead_links WHERE projectId = ?1 AND sessionId = ?2",
            params![project_id, session_id],
        )
        .map_err(sql_error)?;
        forget_lead_worker(db, project_id, session_id);
    }
    Ok(link.map(|link| link.lead_key()))
}

/// Removes every link to a lead. Returns the sessions that were linked.
pub fn remove_links_of_lead(
    db: &Connection,
    lead_project_id: &str,
    lead_session_id: &str,
) -> Result<Vec<SessionKey>, DomainStateError> {
    let linked = links_of_lead(db, lead_project_id, lead_session_id)?
        .iter()
        .map(LeadLink::key)
        .collect::<Vec<_>>();
    db.execute(
        "DELETE FROM lead_links WHERE leadProjectId = ?1 AND leadSessionId = ?2",
        params![lead_project_id, lead_session_id],
    )
    .map_err(sql_error)?;
    for (project_id, session_id) in &linked {
        forget_lead_worker(db, project_id, session_id);
    }
    Ok(linked)
}

/// The lead sent the linked session a message: the turn it starts is owed a report. A send while
/// one is already owed keeps the older stamp, so that turn's reply still counts.
pub fn mark_lead_send(db: &Connection, linked: &SessionKey) -> Result<bool, DomainStateError> {
    let changed = db
        .execute(
            "UPDATE lead_links SET owedSince = COALESCE(owedSince, ?3), updatedAt = ?3 WHERE projectId = ?1 AND sessionId = ?2",
            params![linked.0, linked.1, now_iso()],
        )
        .map_err(sql_error)?;
    Ok(changed > 0)
}

/// The agent's own background work started a new turn of the task the lead's last reported turn
/// was on: that turn is owed again, from the same lead message, unless the lead sent since.
pub fn mark_lead_continuation(
    db: &Connection,
    linked: &SessionKey,
    reported_owed_since: &str,
) -> Result<(), DomainStateError> {
    db.execute(
        "UPDATE lead_links SET owedSince = ?3, updatedAt = ?4 WHERE projectId = ?1 AND sessionId = ?2 AND owedSince IS NULL AND reportedOwedSince = ?3",
        params![linked.0, linked.1, reported_owed_since, now_iso()],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// The lead sent again after the reply its last report quoted (`lead_message_after_report`): the
/// turn that message started is owed, from `owed_since`, unless something is owed already or
/// another report went out since.
pub fn mark_lead_message_owed(
    db: &Connection,
    linked: &SessionKey,
    reported_owed_since: &str,
    owed_since: &str,
) -> Result<(), DomainStateError> {
    db.execute(
        "UPDATE lead_links SET owedSince = ?4, updatedAt = ?5 WHERE projectId = ?1 AND sessionId = ?2 AND owedSince IS NULL AND reportedOwedSince = ?3",
        params![linked.0, linked.1, reported_owed_since, owed_since, now_iso()],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// Sets the link's report marker (`None` or an empty one: every finished turn is forwarded).
pub fn set_report_marker(
    db: &Connection,
    linked: &SessionKey,
    marker: Option<&str>,
) -> Result<(), DomainStateError> {
    db.execute(
        "UPDATE lead_links SET reportMarker = ?3, updatedAt = ?4 WHERE projectId = ?1 AND sessionId = ?2",
        params![
            linked.0,
            linked.1,
            marker.map(str::trim).filter(|marker| !marker.is_empty()),
            now_iso()
        ],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// Whether a finished turn's final message starts with the link's marker: the first word, after
/// any Markdown emphasis or heading marks, matched without regard to case.
pub fn starts_with_marker(message: &str, marker: &str) -> bool {
    let marker = marker.trim();
    if marker.is_empty() {
        return true;
    }
    let text = message.trim_start_matches(|c: char| {
        c.is_whitespace() || matches!(c, '*' | '_' | '#' | '`' | '>' | '[')
    });
    let Some(head) = text.get(..marker.len()) else {
        return false;
    };
    head.eq_ignore_ascii_case(marker)
        && text[marker.len()..]
            .chars()
            .next()
            .is_none_or(|next| !next.is_alphanumeric())
}

pub fn set_link_observed_working(
    db: &Connection,
    linked: &SessionKey,
    working: bool,
) -> Result<(), DomainStateError> {
    db.execute(
        "UPDATE lead_links SET observedWorking = ?3 WHERE projectId = ?1 AND sessionId = ?2",
        params![linked.0, linked.1, i64::from(working)],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// A turn was reported: nothing is owed until the lead sends again. `finished` is the reply's
/// time (`Some(None)` when the transcript gave none) when the turn finished, so a later turn its
/// own background work starts can still be reported (`mark_lead_continuation`); `None` for a turn
/// the lead was told was closed or ended, which nothing continues.
pub fn settle_finished(
    db: &Connection,
    linked: &SessionKey,
    finished: Option<Option<i64>>,
) -> Result<(), DomainStateError> {
    let now = now_iso();
    db.execute(
        "UPDATE lead_links SET reportedOwedSince = CASE WHEN ?4 THEN owedSince ELSE NULL END, reportedReplyAt = ?5, owedSince = NULL, observedWorking = 0, reportedAt = ?3, reportedPromptKey = NULL, reportedQuietSince = NULL, updatedAt = ?3 WHERE projectId = ?1 AND sessionId = ?2",
        params![linked.0, linked.1, now, finished.is_some(), finished.flatten()],
    )
    .map_err(sql_error)?;
    Ok(())
}

pub fn settle_waiting(
    db: &Connection,
    linked: &SessionKey,
    prompt_key: &str,
) -> Result<(), DomainStateError> {
    db.execute(
        "UPDATE lead_links SET reportedPromptKey = ?3, updatedAt = ?4 WHERE projectId = ?1 AND sessionId = ?2",
        params![linked.0, linked.1, prompt_key, now_iso()],
    )
    .map_err(sql_error)?;
    Ok(())
}

pub fn settle_quiet(
    db: &Connection,
    linked: &SessionKey,
    quiet_since: i64,
) -> Result<(), DomainStateError> {
    db.execute(
        "UPDATE lead_links SET reportedQuietSince = ?3, updatedAt = ?4 WHERE projectId = ?1 AND sessionId = ?2",
        params![linked.0, linked.1, quiet_since, now_iso()],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// Reads an optional JSON blob from SQLite `metadata` for lead-link side tables.
pub(super) fn read_json_metadata(
    db: &Connection,
    key: &str,
) -> Result<Option<serde_json::Value>, DomainStateError> {
    let raw: Option<String> = db
        .query_row("SELECT value FROM metadata WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()
        .map_err(sql_error)?;
    Ok(raw.and_then(|text| serde_json::from_str(&text).ok()))
}

/// Writes a JSON blob into SQLite `metadata` for lead-link side tables.
pub(super) fn write_json_metadata(
    db: &Connection,
    key: &str,
    value: &serde_json::Value,
) -> Result<(), DomainStateError> {
    let serialized = serde_json::to_string(value).unwrap_or_else(|_| "{}".to_string());
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        params![key, serialized, now_iso()],
    )
    .map_err(sql_error)?;
    Ok(())
}
