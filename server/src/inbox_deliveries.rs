//! What a chat's threads sent to its Inbox, kept with the chat: a status, a question or an answered
//! approval stays findable where it arrived after the Inbox itself let it go (a day in Recent, 20
//! statuses). Live pages are in the session's resource index already.
//!
//! CDXC:Coordinators 2026-12-30 DECISION:
//! User, of a coordinator's chat that showed only "Compacted" cards: "somehow we need to say something about work being delivered to the inbox because that's basically the thing that's separating the different turns". So what a thread sends to the Inbox gets a card in the coordinator's chat, saved with the chat. The look and the user's picks are in gx-chat-core `transcript/inbox_deliveries.rs`.
//! SEE-ALSO: packages/gx-protocol/src/chat.rs (`InboxDelivery`), session_needs_you/store.rs
//! (`write`) and coordinators/work.rs (`write_work_item_row`), which say what is new.

use std::hash::{Hash, Hasher};

use ghostex_gx_protocol::InboxDelivery;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::coordinators::{WorkAsk, WorkItem, WorkThread};
use crate::session_needs_you::{News, StatusNote};

/// The newest a chat keeps and shows.
const KEPT: i64 = 300;
/// A picked answer or a Reply is the check mark's tooltip, not a text to read.
const MAX_ANSWER_CHARS: usize = 160;

fn ms(at: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(at)
        .ok()
        .map(|at| at.timestamp_millis())
}

fn clipped(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= MAX_ANSWER_CHARS {
        return text;
    }
    let cut: String = text.chars().take(MAX_ANSWER_CHARS - 1).collect();
    format!("{}\u{2026}", cut.trim_end())
}

/// The session's deliveries, oldest first.
pub(crate) fn read_stored(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> rusqlite::Result<Vec<InboxDelivery>> {
    let mut statement = db.prepare_cached(
        "SELECT deliveryId, place, kind, title, thread, threadRef, pageId, outcome, answer, atMs, settledAtMs, agent, link \
         FROM session_inbox_deliveries WHERE projectId = ?1 AND sessionId = ?2 \
         ORDER BY atMs DESC, deliveryId DESC LIMIT ?3",
    )?;
    let mut deliveries = statement
        .query_map(params![project_id, session_id, KEPT], |row| {
            Ok(InboxDelivery {
                id: row.get(0)?,
                place: row.get(1)?,
                kind: row.get(2)?,
                title: row.get(3)?,
                thread: row.get(4)?,
                thread_ref: row.get(5)?,
                page_id: row.get(6)?,
                outcome: row.get(7)?,
                answer: row.get(8)?,
                at_ms: row.get(9)?,
                settled_at_ms: row.get(10)?,
                agent: row.get(11)?,
                link: row.get(12)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    deliveries.reverse();
    Ok(deliveries)
}

/// A number that moves when any of them does.
pub(crate) fn digest(deliveries: &[InboxDelivery]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for it in deliveries {
        (&it.id, &it.place, &it.kind, &it.title, &it.thread).hash(&mut hasher);
        (&it.thread_ref, &it.page_id, &it.outcome, &it.answer).hash(&mut hasher);
        (it.at_ms, it.settled_at_ms, &it.agent, &it.link).hash(&mut hasher);
    }
    hasher.finish()
}

/// Stores `delivery`, touching its row only when something about it changed. Who sent it is written
/// once: after a coordinator moved to another computer only the stored reference still names the
/// thread's own (coordinator_move/records.rs `name_computers`).
fn put(db: &Connection, key: (&str, &str), delivery: &InboxDelivery) -> rusqlite::Result<bool> {
    let changed = db
        .prepare_cached(
            "INSERT INTO session_inbox_deliveries (projectId, sessionId, deliveryId, place, kind, title, thread, threadRef, pageId, outcome, answer, atMs, settledAtMs, agent, link) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15) \
             ON CONFLICT (projectId, sessionId, deliveryId) DO UPDATE SET \
               place = excluded.place, kind = excluded.kind, title = excluded.title, \
               pageId = excluded.pageId, \
               outcome = excluded.outcome, answer = excluded.answer, atMs = excluded.atMs, \
               settledAtMs = excluded.settledAtMs, link = excluded.link, \
               agent = CASE WHEN agent = '' THEN excluded.agent ELSE agent END \
             WHERE (place, kind, title, pageId, outcome, answer, atMs, settledAtMs, link) \
               IS NOT (excluded.place, excluded.kind, excluded.title, excluded.pageId, \
                       excluded.outcome, excluded.answer, excluded.atMs, excluded.settledAtMs, \
                       excluded.link) \
               OR (agent = '' AND excluded.agent != '')",
        )?
        .execute(params![
            key.0,
            key.1,
            delivery.id,
            delivery.place,
            delivery.kind,
            delivery.title,
            delivery.thread,
            delivery.thread_ref,
            delivery.page_id,
            delivery.outcome,
            delivery.answer,
            delivery.at_ms,
            delivery.settled_at_ms,
            delivery.agent,
            delivery.link,
        ])?;
    Ok(changed > 0)
}

fn prune(db: &Connection, key: (&str, &str)) -> rusqlite::Result<()> {
    db.prepare_cached(
        "DELETE FROM session_inbox_deliveries WHERE projectId = ?1 AND sessionId = ?2 AND atMs < \
         COALESCE((SELECT atMs FROM session_inbox_deliveries WHERE projectId = ?1 AND sessionId = ?2 \
                   ORDER BY atMs DESC LIMIT 1 OFFSET ?3), -1)",
    )?
    .execute(params![key.0, key.1, KEPT - 1])?;
    Ok(())
}

/// How a status a thread sent reads now. `None` for the chat's own, and for one Ghostex put
/// straight into Recent, which never arrived anywhere (session_needs_you/news.rs).
fn of_status(note: &StatusNote, stored: Option<&InboxDelivery>) -> Option<InboxDelivery> {
    if (note.thread.is_empty() && note.thread_ref.is_empty())
        || note.is_held()
        || note.news == News::Quiet
        || (stored.is_none() && note.seen_at == note.sent_at)
    {
        return None;
    }
    let suggestion = note.is_suggestion();
    // What went to Review stays a Review card after it was merged or cleared.
    let was_review = stored.is_some_and(|stored| stored.place == "review");
    let reviews = !note.review_why.is_empty();
    let (place, kind) = if suggestion {
        ("suggestions", "suggestion")
    } else if reviews {
        let kind = match note.review_why.as_str() {
            "notMerged" => "pullRequest",
            "page" => "page",
            _ => "check",
        };
        ("review", kind)
    } else if was_review {
        ("review", stored.map_or("check", |stored| &stored.kind))
    } else {
        ("finished", "result")
    };
    let seen = ms(&note.seen_at);
    let (outcome, settled) = if place == "review" && !reviews && note.review_cleared {
        ("cleared", seen)
    } else if place == "review" && !reviews && kind == "pullRequest" {
        ("merged", seen)
    } else if seen.is_some() && place == "review" && note.answer.eq_ignore_ascii_case("approved") {
        ("approved", seen)
    } else if seen.is_some() && !note.answer.is_empty() {
        ("answered", seen)
    } else if seen.is_some() {
        ("seen", seen)
    } else {
        ("", None)
    };
    let ended_before = stored.filter(|stored| stored.outcome == outcome && !outcome.is_empty());
    Some(InboxDelivery {
        id: note.id.clone(),
        place: place.to_string(),
        kind: kind.to_string(),
        title: note.title.clone(),
        thread: note.thread.clone(),
        // A suggestion names its thread in the first report on its card.
        thread_ref: if note.thread_ref.is_empty() {
            note.reported_by
                .first()
                .map(|report| report.session.clone())
                .unwrap_or_default()
        } else {
            note.thread_ref.clone()
        },
        page_id: note
            .action
            .as_ref()
            .and_then(|action| crate::visual_pages::page_id_of(&action.url))
            .unwrap_or_default(),
        outcome: outcome.to_string(),
        answer: clipped(&note.answer),
        at_ms: ms(&note.sent_at)?,
        settled_at_ms: (!outcome.is_empty()).then(|| {
            settled
                .or(ended_before.and_then(|stored| stored.settled_at_ms))
                .unwrap_or_else(|| chrono::Utc::now().timestamp_millis())
        }),
        agent: stored
            .map(|stored| stored.agent.clone())
            .unwrap_or_default(),
        link: if kind == "pullRequest" {
            (note.pull_requests.first().cloned())
                .or_else(|| stored.map(|stored| stored.link.clone()))
                .unwrap_or_default()
        } else {
            String::new()
        },
    })
}

/// Keeps what threads sent as statuses, as the session's record is saved.
pub(crate) fn note_statuses(
    db: &Connection,
    (project_id, session_id): (&str, &str),
    statuses: &[StatusNote],
) -> rusqlite::Result<()> {
    let key = (project_id, session_id);
    let stored = read_stored(db, project_id, session_id)?;
    let mut added = false;
    for note in statuses {
        let before = stored.iter().find(|stored| stored.id == note.id);
        if let Some(mut delivery) = of_status(note, before) {
            if delivery.agent.is_empty() {
                delivery.agent = agent_of(db, &delivery.thread_ref)?;
            }
            if before != Some(&delivery) {
                added |= put(db, key, &delivery)? && before.is_none();
            }
        }
    }
    // A seen status leaves the record for room; one that still waited was taken back.
    for gone in stored.iter().filter(|stored| {
        stored.outcome.is_empty()
            && crate::session_needs_you::is_status_reference(&stored.id)
            && !statuses.iter().any(|note| note.id == stored.id)
    }) {
        db.prepare_cached(
            "DELETE FROM session_inbox_deliveries WHERE projectId = ?1 AND sessionId = ?2 AND deliveryId = ?3",
        )?
        .execute(params![project_id, session_id, gone.id])?;
    }
    if added {
        prune(db, key)?;
    }
    Ok(())
}

/// Whether the user's answer is one of the ask's own choices rather than words they wrote.
fn picked(ask: &WorkAsk) -> bool {
    ask.answers
        .split(',')
        .map(|choice| choice.trim().trim_end_matches('*').trim())
        .any(|choice| !choice.is_empty() && choice == ask.answered.trim())
}

fn of_ask(ask: &WorkAsk, from: Sender) -> Option<InboxDelivery> {
    let settled_at_ms = ask.settled_at.as_deref().and_then(ms);
    let outcome = match settled_at_ms {
        None => "",
        Some(_) if ask.withdrawn => "withdrawn",
        Some(_) if picked(ask) => "picked",
        Some(_) => "answered",
    };
    let does = ask.answers.is_empty() && !ask.text.trim_end().ends_with('?');
    Some(InboxDelivery {
        id: ask.tag.clone(),
        place: if ask.holds { "blocked" } else { "pings" }.to_string(),
        kind: if does { "task" } else { "question" }.to_string(),
        title: ask.text.clone(),
        thread: from.thread,
        thread_ref: from.thread_ref,
        page_id: String::new(),
        outcome: outcome.to_string(),
        answer: clipped(&ask.answered),
        at_ms: ms(&ask.asked_at)?,
        settled_at_ms,
        agent: from.agent,
        link: String::new(),
    })
}

/// The thread something came from; empty for what the coordinator said itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Sender {
    /// Its title as this computer knows it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) thread: String,
    /// `<project>:<session>`, with its computer before it when it runs on another one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) thread_ref: String,
    /// The agent it runs on ([`agent_of`]).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) agent: String,
}

/// The agent the thread `reference` runs on, whose logo its rows show: the icon it was started
/// with, which an agent of the user's own has from the one it is made of, else the agent's id.
/// Empty for a thread nothing is known of.
///
/// CDXC:Coordinators 2027-01-01 DECISION:
/// User, of the robot beside a closed thread's line: "why do we show robot icon in any case at all. we always have a provider icon associated with each chat so i should literally never see the robot icon". The apps list only open chats, so the agent is kept with what the thread sent.
pub(crate) fn agent_of(db: &Connection, reference: &str) -> rusqlite::Result<String> {
    let parts: Vec<&str> = reference.split(':').collect();
    let (sql, keys) = match parts.as_slice() {
        [_, _] => (
            "SELECT COALESCE(NULLIF(TRIM(CASE WHEN json_valid(launchSettingsJson) \
                                              THEN json_extract(launchSettingsJson, '$.icon') END), ''), \
                             agentId) \
             FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
            parts,
        ),
        [_, _, _] => (
            "SELECT agent FROM coordinator_remote_threads \
             WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3",
            parts,
        ),
        _ => return Ok(String::new()),
    };
    let agent: Option<Option<String>> = db
        .prepare_cached(sql)?
        .query_row(rusqlite::params_from_iter(keys), |row| row.get(0))
        .optional()?;
    Ok(agent.flatten().unwrap_or_default())
}

/// [`agent_of`] for a thread whose computer is not said, as on a Live page.
pub(crate) fn agent_of_thread(
    db: &Connection,
    project: &str,
    session: &str,
) -> rusqlite::Result<String> {
    let here = agent_of(db, &format!("{project}:{session}"))?;
    if !here.is_empty() {
        return Ok(here);
    }
    let elsewhere: Option<String> = db
        .prepare_cached(
            "SELECT agent FROM coordinator_remote_threads \
             WHERE projectId = ?1 AND sessionId = ?2 AND agent != ''",
        )?
        .query_row([project, session], |row| row.get(0))
        .optional()?;
    Ok(elsewhere.unwrap_or_default())
}

/// Who `thread` is, for a row about what it sent.
pub(crate) fn sender(db: &Connection, thread: &WorkThread) -> rusqlite::Result<Sender> {
    let (server, project, session) = (&thread.server_id, &thread.project_id, &thread.session_id);
    let title = |sql: &str, keys: &[&String]| {
        db.prepare_cached(sql)?
            .query_row(rusqlite::params_from_iter(keys), |row| {
                row.get::<_, String>(0)
            })
            .optional()
    };
    let (title, reference) = if server.is_empty() {
        (
            title(
                "SELECT title FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
                &[project, session],
            )?,
            format!("{project}:{session}"),
        )
    } else {
        (
            title(
                "SELECT title FROM coordinator_remote_threads \
                 WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3",
                &[server, project, session],
            )?,
            crate::ids::create_global_session_ref(server, project, session),
        )
    };
    Ok(Sender {
        thread: title.unwrap_or_default(),
        agent: agent_of(db, &reference)?,
        thread_ref: reference,
    })
}

/// Keeps what threads asked through a coordinator's work item, as the item is saved.
pub(crate) fn note_asks(
    db: &Connection,
    (project_id, session_id): (&str, &str),
    item: &WorkItem,
) -> rusqlite::Result<()> {
    let mut added = false;
    for ask in &item.asks {
        let Some(from) = ask.from_thread.as_ref().filter(|_| !ask.tag.is_empty()) else {
            continue;
        };
        if let Some(delivery) = of_ask(ask, sender(db, from)?) {
            added |= put(db, (project_id, session_id), &delivery)?;
        }
    }
    if added {
        prune(db, (project_id, session_id))?;
    }
    Ok(())
}

/// Keeps an approval the user answered in a coordinator's chat. An open one has its own card there,
/// and one that ended elsewhere leaves nothing. The same command asked again has the same `card`
/// key, so when it was answered is part of its id.
pub(crate) fn note_approval(
    db: &Connection,
    (project_id, session_id): (&str, &str),
    thread: &WorkThread,
    card: &str,
    question: &str,
    label: &str,
    at_ms: i64,
) -> rusqlite::Result<()> {
    let Sender {
        thread,
        thread_ref,
        agent,
    } = sender(db, thread)?;
    let delivery = InboxDelivery {
        id: format!("approval:{thread_ref}:{card}:{at_ms}"),
        place: "pings".to_string(),
        kind: "approval".to_string(),
        title: clipped(question),
        thread,
        thread_ref,
        page_id: String::new(),
        outcome: "answered".to_string(),
        answer: clipped(label),
        at_ms,
        settled_at_ms: Some(at_ms),
        agent,
        link: String::new(),
    };
    put(db, (project_id, session_id), &delivery)?;
    prune(db, (project_id, session_id))
}

/// Moves a closed session's deliveries onto the session that restored it. One the new chat has
/// already is the same delivery, so the old copy goes.
pub(crate) fn carry_to_restored_session(
    db: &Connection,
    from: &(String, String),
    to: &(String, String),
) -> rusqlite::Result<()> {
    if from == to {
        return Ok(());
    }
    db.execute(
        "UPDATE OR IGNORE session_inbox_deliveries SET projectId = ?3, sessionId = ?4 \
         WHERE projectId = ?1 AND sessionId = ?2",
        params![from.0, from.1, to.0, to.1],
    )?;
    db.execute(
        "DELETE FROM session_inbox_deliveries WHERE projectId = ?1 AND sessionId = ?2",
        params![from.0, from.1],
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "inbox_deliveries_tests.rs"]
mod tests;
