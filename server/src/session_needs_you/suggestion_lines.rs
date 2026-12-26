//! What an agent suggests only in its report ("Suggestions" at the end of an answer): kept on the
//! project's list without a card, so the next agent that comes across the same thing is told it
//! was there before, and its card then says it came up twice.
//!
//! CDXC:Coordinators 2026-12-26 WHY:
//! Half of the repeats were first said in a report nobody turned into a card. They stay out of the
//! Inbox (the user reads the report itself), and count once somebody comes across the same again.

use ghostex_gx_protocol::suggestion_types;
use rusqlite::{params, Connection};
use serde_json::Value;

use super::suggestion_cards::{clipped, Report};
use super::suggestion_likeness::{closeness, same_words, words_key};
use crate::coordinators::{suggestion_bullets, SessionKey};
use crate::domain::DomainRepository;
use crate::server::AppState;

const MOST_PER_REPORT: usize = 8;
const KEPT_DAYS: i64 = 60;
const KEPT_PER_PROJECT: i64 = 3_000;
const MAX_TITLE_CHARS: usize = 140;
const MAX_DETAIL_CHARS: usize = 700;
/// The same agent's card and report line are the same thing in other words from here on.
const SAME_AGENT_CLOSE: f64 = 0.45;

pub(super) struct Line {
    pub(super) id: i64,
    pub(super) session: SessionKey,
    pub(super) name: String,
    pub(super) title: String,
    pub(super) detail: String,
    pub(super) at: String,
    pub(super) kind: String,
    /// The card or the work it became part of.
    pub(super) card: String,
}

impl Line {
    pub(super) fn into_report(self) -> Report {
        Report {
            session: format!("{}:{}", self.session.0, self.session.1),
            name: self.name,
            at: self.at,
            title: self.title,
            detail: self.detail,
            kind: self.kind,
            ..Report::default()
        }
    }
}

pub(super) fn of_project(db: &Connection, main_project: &str) -> Vec<Line> {
    let Ok(mut statement) = db.prepare(
        "SELECT id, sessionProjectId, sessionId, name, title, detail, at, kind, card FROM suggestion_lines WHERE projectId = ?1 ORDER BY at",
    ) else {
        return Vec::new();
    };
    let rows = statement.query_map([main_project], |row| {
        Ok(Line {
            id: row.get(0)?,
            session: (row.get(1)?, row.get(2)?),
            name: row.get(3)?,
            title: row.get(4)?,
            detail: row.get(5)?,
            at: row.get(6)?,
            kind: row.get(7)?,
            card: row.get(8)?,
        })
    });
    rows.into_iter().flatten().flatten().collect()
}

/// Line `id` is on `card` now, so it is no earlier one of its own any more.
pub(super) fn joined(db: &Connection, id: i64, card: &str) {
    let _ = db.execute(
        "UPDATE suggestion_lines SET card = ?2 WHERE id = ?1",
        params![id, card],
    );
}

/// Keeps what `report` says as one line, already part of `card` when that names one. The same
/// session saying it again keeps the first.
pub(super) fn keep(
    db: &Connection,
    main_project: &str,
    session: &SessionKey,
    report: &Report,
    card: &str,
) {
    let _ = db.execute(
        "INSERT INTO suggestion_lines (projectId, sessionProjectId, sessionId, name, wordsKey, title, detail, at, kind, card) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) ON CONFLICT (sessionProjectId, sessionId, wordsKey) DO UPDATE SET card = CASE WHEN excluded.card = '' THEN card ELSE excluded.card END",
        params![
            main_project,
            session.0,
            session.1,
            report.name,
            words_key(&report.title),
            clipped(&report.title, MAX_TITLE_CHARS),
            clipped(&report.detail, MAX_DETAIL_CHARS),
            report.at,
            report.kind,
            card
        ],
    );
}

fn prune(db: &Connection, main_project: &str) {
    let oldest = (chrono::Utc::now() - chrono::Duration::days(KEPT_DAYS))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let _ = db.execute(
        "DELETE FROM suggestion_lines WHERE projectId = ?1 AND at < ?2",
        params![main_project, oldest],
    );
    let _ = db.execute(
        "DELETE FROM suggestion_lines WHERE projectId = ?1 AND id NOT IN (SELECT id FROM suggestion_lines WHERE projectId = ?1 ORDER BY id DESC LIMIT ?2)",
        params![main_project, KEPT_PER_PROJECT],
    );
}

/// Whether this session's own card says it already.
fn is_on_own_card(holders: &[super::suggestion_pool::Holder], session: &str, text: &str) -> bool {
    let mut own: Vec<(String, String)> = Vec::new();
    for note in holders.iter().flat_map(|holder| &holder.record.statuses) {
        for (index, report) in note.reported_by.iter().enumerate() {
            if report.session == session {
                own.push(if index == 0 {
                    (note.plain_title().to_string(), note.detail.clone())
                } else {
                    (report.title.clone(), report.detail.clone())
                });
            }
        }
    }
    if own.iter().any(|(title, _)| same_words(title, text)) {
        return true;
    }
    let texts: Vec<String> = (own.iter())
        .map(|(title, detail)| format!("{title}\n{detail}"))
        .collect();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    closeness(text, &texts)
        .iter()
        .any(|score| *score >= SAME_AGENT_CLOSE)
}

/// A turn ended: what its report suggests goes on the project's list. A coordinator's own reply
/// makes cards instead (coordinators/stop_guard.rs). Blocking.
pub(crate) fn note_report(state: &AppState, project_id: &str, session_id: &str) {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let key: SessionKey = (project_id.to_string(), session_id.to_string());
    if crate::coordinators::read_coordinator(&db, project_id, session_id)
        .is_ok_and(|one| one.is_some())
    {
        return;
    }
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
        return;
    };
    let Some(reply) = crate::notification_feed::body::newest_reply_markdown(&session) else {
        return;
    };
    let bullets = suggestion_bullets(&reply);
    if bullets.is_empty() {
        return;
    }
    let name = session
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let holders = super::suggestion_pool::holders_of(&db, project_id);
    let main = super::suggestion_pool::main_project(&db, project_id);
    let own = format!("{project_id}:{session_id}");
    let at = crate::coordinators::now_iso();
    let mut kept = false;
    for (title, detail) in bullets.into_iter().take(MOST_PER_REPORT) {
        let kind = suggestion_types::of_title(&title).map_or("", |kind| kind.id);
        let title = suggestion_types::plain_title(&title, kind).to_string();
        // "None" and the like say nothing to compare.
        if words_key(&title).split(' ').count() < 2
            || is_on_own_card(&holders, &own, &format!("{title}\n{detail}"))
        {
            continue;
        }
        let report = Report {
            name: name.to_string(),
            at: at.clone(),
            title,
            detail,
            kind: kind.to_string(),
            ..Report::default()
        };
        keep(&db, &main, &key, &report, "");
        kept = true;
    }
    if kept {
        prune(&db, &main);
    }
}
