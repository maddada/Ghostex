//! The one-line updates Ghostex writes into a coordinator's own chat: a result when a work item
//! finishes, an answer the coordinator put in the Inbox, and now and then where a running item
//! stands. Ghostex takes them from the work items, so no agent is woken and no tokens are used.
//!
//! CDXC:Coordinators 2026-12-30 DECISION:
//! User, on the page about how much a coordinator should say, picked "It keeps you posted" (Q4005: a line for each step on the way, day and night) over a line only for what the user asked for: "i think i love the 1 line updates because user will be able to see what's going on sort of unlike now". Before, a coordinator said that work had started and only the Inbox heard how it ended. The agent itself still answers a thread's report with `ok` (Q1125, 2026-12-18), so the chatter about reports, merges and checks stays out; what replaces the silence is this one line. It supersedes "chat should just reply confirming that something was started" (2026-12-18) for these lines.
//! A chat gets one progress line in half an hour, and an item one in an hour. A step in an agent's own shorthand (a commit, a file, a session) is left out, never shown, and so is one that only says what the thread waits for.
//!
//! CDXC:Coordinators 2027-01-01 DECISION:
//! User, of the Inbox and the chat saying the same thing twice, picked "One place at a time" (Q4070): small news is a line in the chat and goes straight into the Inbox's Recent; what they should look at or answer stands only in the Inbox, and comes into the chat once they dealt with it. Then, of the chat's rows in many looks, picked "Bubbles with pictures" (Q4118) with "the name of the chat should only show on hover of the agent icon": every piece of news is a bubble of its own beside its thread's agent icon, so results no longer share a "Done: A · B · C" line. An item that finishes again says so in the newer line alone.
//! SEE-ALSO: server/src/session_needs_you/news.rs (what goes into Recent by itself), packages/gx-chat-core/src/transcript/step_lines.rs (draws them, placed by time), panel.rs (rides as `work.stepLines`), control_direct.rs (the switch that turns them off).

use std::collections::HashMap;
use std::sync::OnceLock;

use chrono::DateTime;
use regex::Regex;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::playbook::{in_write_transaction, read_metadata, write_metadata};
use super::records::{read_coordinator, sql_error, SessionKey};
use super::work::WorkItem;
use crate::domain::DomainStateError;
pub(crate) use crate::inbox_deliveries::Sender;
use crate::session_needs_you::{Stands, AUTO_CLOSED};

const PENDING_PREFIX: &str = "coordinatorStepLines/pending/v1/";
/// The first key after every [`PENDING_PREFIX`] one.
const PENDING_END: &str = "coordinatorStepLines/pending/v10";
const SHOWN_PREFIX: &str = "coordinatorStepLines/shown/v1/";
/// How many lines a chat keeps: a few days of the busiest one.
const SHOWN_KEEP: usize = 300;
/// How long something waits before it is said: until then its card in the Inbox, its Live page or a
/// newer step can take its place.
const SETTLE_MS: i64 = 60_000;
/// How long a result waits for its pull request to be read, which says whether it needs the user.
const UNREAD_PULL_REQUEST_MS: i64 = 60 * 60_000;
/// A card's time and its finish's are written by two clocks' readings of the same moment.
const CARD_SLACK_MS: i64 = 2_000;
/// An item that finishes again this soon after its last result takes that line's place.
const FINISHED_AGAIN_MS: i64 = 24 * 60 * 60_000;
/// How long after a line the next progress line comes at the earliest.
const STEP_EVERY_MS: i64 = 30 * 60_000;
/// How often one item says where it stands.
const STEP_PER_ITEM_MS: i64 = 60 * 60_000;
/// A step older than this says nothing about now.
const STEP_FRESH_MS: i64 = 60 * 60_000;
/// An item saved again keeps its old history; only an event this new is a step.
const EVENT_FRESH_MS: i64 = 2 * 60_000;
const TEXT_MAX_CHARS: usize = 160;
const TITLE_MAX_CHARS: usize = 70;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Kind {
    /// A finished item, or an answer posted to the Inbox.
    Result,
    /// Where a running item stands.
    Step,
}

/// Something that happened and has no line yet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pending {
    kind: Kind,
    /// The item's `W<n>`, or an answer card's id.
    of: String,
    title: String,
    /// In plain words, or empty.
    text: String,
    at: i64,
    #[serde(default, flatten)]
    from: Sender,
}

/// A line in the chat.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Shown {
    at: i64,
    /// With the title before it, for an app that draws no bubbles.
    text: String,
    /// What it tells of, each with when that happened.
    of: Vec<(String, i64)>,
    /// The words of its bubble. Empty in lines written before there were bubbles.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    say: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    result: bool,
    #[serde(default, flatten)]
    from: Sender,
}

fn pending_key(key: &SessionKey) -> String {
    format!("{PENDING_PREFIX}{}/{}", key.0, key.1)
}

fn shown_key(key: &SessionKey) -> String {
    format!("{SHOWN_PREFIX}{}/{}", key.0, key.1)
}

fn list<T: serde::de::DeserializeOwned>(value: &Value, field: &str) -> Vec<T> {
    value
        .get(field)
        .cloned()
        .and_then(|rows| serde_json::from_value(rows).ok())
        .unwrap_or_default()
}

fn read_shown(db: &Connection, key: &SessionKey) -> Vec<Shown> {
    read_metadata(db, &shown_key(key))
        .map(|value| list(&value, "lines"))
        .unwrap_or_default()
}

fn write_pending(
    db: &Connection,
    key: &SessionKey,
    rows: &[Pending],
) -> Result<(), DomainStateError> {
    if rows.is_empty() {
        db.execute("DELETE FROM metadata WHERE key = ?1", [pending_key(key)])
            .map_err(sql_error)?;
        return Ok(());
    }
    write_metadata(db, &pending_key(key), &json!({ "rows": rows }))
}

fn at_ms(at: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(at)
        .ok()
        .map(|at| at.timestamp_millis())
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max).collect();
    let end = cut.rfind(' ').filter(|end| *end > max / 2);
    let kept = end.map_or(cut.as_str(), |end| &cut[..end]);
    format!(
        "{}\u{2026}",
        kept.trim_end_matches([',', ';', ':', '.', ' '])
    )
}

/// One line of words with nothing Markdown would read as its own.
fn clean(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(['*', '[', ']', '<', '>'], "")
}

/// Whether `text` holds an agent's shorthand: a commit, a session, a path or file, a flag, a work
/// item's or question's number, a name out of code, or a word of the version control or the build.
fn is_shorthand(text: &str) -> bool {
    static SHORTHAND: OnceLock<Option<Regex>> = OnceLock::new();
    let commit = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| {
            (7..=40).contains(&word.len())
                && word
                    .chars()
                    .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
                && word.chars().any(|c| c.is_ascii_digit())
                && word.chars().any(|c| c.is_ascii_alphabetic())
        });
    commit
        || SHORTHAND
            .get_or_init(|| {
                Regex::new(concat!(
                    r"`|::|(?:^|\s)--\w|\b[Ss]\w+:[Pp]\w+|\b[Gg]\d\w{3}\b|\b[Gg][a-z]\d\w{2}\b",
                    r"|(?:^|[\s(])[~/][\w.-]+/|\b\w+\.(?:rs|py|sh|ts|tsx|js|md|json|service)\b",
                    r"|\b[WQR]\d+\b|#\d{2,}|[a-z]_[a-z]|\bPR\b|\bCI\b",
                    r"|(?i:\brebas|\bcommit|\bworktree|\bclippy\b|\bcargo\b|\brepro\b)",
                ))
                .ok()
            })
            .as_ref()
            .is_none_or(|shorthand| shorthand.is_match(text))
}

/// The first sentence of `text` in plain words, or empty when it holds an agent's shorthand.
fn plain_words(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let end = line
        .match_indices(['.', '!', '?'])
        .find(|(at, mark)| *at >= 12 && line[at + mark.len()..].starts_with(' '))
        .map_or(line.len(), |(at, mark)| at + mark.len());
    let first = &line[..end];
    if first.chars().count() < 12 || is_shorthand(first) {
        return String::new();
    }
    clip(&clean(first), TEXT_MAX_CHARS)
}

/// Keeps what just happened to `item`, for the coordinator's next line. Runs on every save of an
/// item; only its newest event counts, and only while it is new.
pub(super) fn note_item(db: &Connection, key: &SessionKey, item: &WorkItem) {
    let Some(event) = item.history.last() else {
        return;
    };
    let Some(at) = at_ms(&event.at).filter(|at| (now_ms() - at).abs() <= EVENT_FRESH_MS) else {
        return;
    };
    let of = item.reference();
    let row = match event.kind.as_str() {
        // Also with a Live page among its links, which may be one the user read long ago: where a
        // page really says it, `forget` takes this back.
        "done" => Some((Kind::Result, plain_words(&event.text))),
        "now" => Some((Kind::Step, plain_words(&event.text)))
            .filter(|(_, text)| !text.is_empty() && !only_waits(text)),
        "drop" | "restore" => None,
        _ => return,
    };
    let row = row.map(|(kind, text)| Pending {
        kind,
        of: of.clone(),
        title: clip(&clean(&item.title), TITLE_MAX_CHARS),
        text,
        at,
        from: sender_of(db, item),
    });
    note(db, key, &of, row);
}

/// Whether a step only says what the thread waits for, which is no news.
fn only_waits(text: &str) -> bool {
    let first = text.split(|c: char| !c.is_alphabetic()).next();
    first.is_some_and(|word| word.eq_ignore_ascii_case("waiting"))
}

/// The newest of the item's threads.
fn sender_of(db: &Connection, item: &WorkItem) -> Sender {
    let Some(thread) = item.threads.last() else {
        return Sender::default();
    };
    crate::inbox_deliveries::sender(db, thread).unwrap_or_default()
}

/// Keeps an answer posted to the Inbox ("<subject>: <short answer>"), by the coordinator or by the
/// thread `from`.
pub(crate) fn note_answer(db: &Connection, key: &SessionKey, id: &str, title: &str, from: Sender) {
    let title = clean(title);
    // Without a subject its words are the whole title ("The build server is down").
    let (subject, answer) = title.split_once(": ").unwrap_or(("", title.as_str()));
    let row = Pending {
        kind: Kind::Result,
        of: id.to_string(),
        title: clip(subject, TITLE_MAX_CHARS),
        text: clip(answer, TEXT_MAX_CHARS),
        at: now_ms(),
        from,
    };
    note(db, key, id, Some(row));
}

/// Keeps that `thread` went on with another model of its list (accounts/next_model.rs).
pub(crate) fn note_next_model(db: &Connection, thread: &Value, text: &str) {
    let id = |key: &str| thread[key].as_str().unwrap_or_default();
    let Ok(Some(link)) = super::records::read_thread(db, id("projectId"), id("sessionId")) else {
        return;
    };
    let key = (
        link.coordinator_project_id.clone(),
        link.coordinator_session_id.clone(),
    );
    let of = format!("model:{}", link.session_id);
    let row = Pending {
        kind: Kind::Step,
        of: of.clone(),
        title: clip(&clean(&super::thread_title_of(thread)), TITLE_MAX_CHARS),
        text: clip(text, TEXT_MAX_CHARS),
        at: now_ms(),
        from: Sender {
            thread: super::thread_title_of(thread),
            agent: crate::presentation::session_agent_icon(None, thread).unwrap_or_default(),
            thread_ref: format!("{}:{}", id("projectId"), id("sessionId")),
        },
    };
    note(db, &key, &of, Some(row));
}

/// Takes back what waits to be said about `of`: a Live page about it says it already.
pub(crate) fn forget(db: &Connection, key: &SessionKey, of: &str) {
    note(db, key, of, None);
}

/// Puts `row` in the place of what waits for the same item, or takes that away.
fn note(db: &Connection, key: &SessionKey, of: &str, row: Option<Pending>) {
    if !updates_on(db, key) {
        return;
    }
    let _ = in_write_transaction(db, |db| {
        let before: Vec<Pending> = list(&read_metadata(db, &pending_key(key))?, "rows");
        let told = row.as_ref().is_some_and(|row| {
            read_shown(db, key)
                .iter()
                .any(|line| line.of.iter().any(|(id, at)| id == of && *at >= row.at))
        });
        let mut rows = before.clone();
        rows.retain(|pending| pending.of != of);
        rows.extend(row.filter(|_| !told));
        if rows != before {
            write_pending(db, key, &rows)?;
        }
        Ok(())
    });
}

/// Whether `key` is a coordinator whose chat gets these lines.
pub(crate) fn updates_on(db: &Connection, key: &SessionKey) -> bool {
    matches!(read_coordinator(db, &key.0, &key.1), Ok(Some(_)))
        && super::control::config(db, key)
            .ok()
            .and_then(|config| config.step_lines)
            .unwrap_or(true)
}

/// The words of `row`'s bubble, which names the work only when nothing else is known.
fn said(row: &Pending) -> String {
    if row.text.is_empty() {
        format!("{} is done.", row.title)
    } else {
        row.text.clone()
    }
}

/// The lines that are due, one for each thing that happened, and what they leave waiting.
fn due_lines(rows: &[Pending], shown: &[Shown], now: i64) -> Option<(Vec<Shown>, Vec<Pending>)> {
    let last = shown.last().map_or(i64::MIN, |line| line.at);
    let results = || rows.iter().filter(|row| row.kind == Kind::Result);
    let settled: Vec<&Pending> = results().filter(|row| now - row.at >= SETTLE_MS).collect();
    let told = if !settled.is_empty() {
        settled
    } else if results().next().is_none() && now.saturating_sub(last) >= STEP_EVERY_MS {
        // The item nobody heard of for the longest time, then the newest step.
        let last_told = |row: &Pending| {
            shown
                .iter()
                .rev()
                .find(|line| line.of.iter().any(|(id, _)| *id == row.of))
                .map_or(i64::MIN, |line| line.at)
        };
        rows.iter()
            .filter(|row| {
                (SETTLE_MS..=STEP_FRESH_MS).contains(&(now - row.at))
                    && now.saturating_sub(last_told(row)) >= STEP_PER_ITEM_MS
            })
            .min_by_key(|row| (last_told(row), -row.at))
            .into_iter()
            .collect()
    } else {
        Vec::new()
    };
    if told.is_empty() {
        return None;
    }
    // A line's time is also its name, so no two have the same.
    let first_at = now.max(last.saturating_add(1));
    let lines = (first_at..)
        .zip(&told)
        .map(|(at, row)| Shown {
            at,
            text: match (row.title.as_str(), row.text.as_str()) {
                ("", text) => text.to_string(),
                (title, "") => format!("**{title}:** done."),
                (title, text) => format!("**{title}:** {text}"),
            },
            of: vec![(row.of.clone(), row.at)],
            say: said(row),
            result: row.kind == Kind::Result,
            from: row.from.clone(),
        })
        .collect();
    let left = rows
        .iter()
        .filter(|row| !told.iter().any(|told| told.of == row.of))
        .filter(|row| row.kind == Kind::Result || now - row.at <= STEP_FRESH_MS)
        .cloned()
        .collect();
    Some((lines, left))
}

/// Puts `lines` after what a chat shows. An item that finished again within a day has only its
/// newest result there.
fn show(shown: &mut Vec<Shown>, lines: Vec<Shown>) {
    for line in lines.iter().filter(|line| line.result) {
        shown.retain(|old| {
            !(old.result
                && old
                    .of
                    .iter()
                    .any(|(id, _)| line.of.iter().any(|(new, _)| new == id)))
                || line.at - old.at > FINISHED_AGAIN_MS
        });
    }
    shown.extend(lines);
    let extra = shown.len().saturating_sub(SHOWN_KEEP);
    shown.drain(..extra);
}

/// Writes every line that is due. Runs on the coordinators' tick; with nothing waiting it is one
/// look at an empty stretch of an index.
pub(crate) fn write_due_lines(db: &Connection, viewed: impl Fn(&SessionKey) -> bool) {
    let Ok(waiting) = waiting(db) else {
        return;
    };
    // The old computer lets a coordinator go only while it is as it was packed (coordinator_move/),
    // so its lines wait and are written where it goes.
    let Ok(on_their_way) = crate::coordinator_move::on_their_way(db) else {
        return;
    };
    let now = now_ms();
    for (key, rows) in waiting {
        if on_their_way.contains(&key) {
            continue;
        }
        if due_lines(&rows, &read_shown(db, &key), now).is_none() {
            continue;
        }
        let written = in_write_transaction(db, |db| {
            // Read again under the lock: an item may have moved on since.
            let rows: Vec<Pending> = list(&read_metadata(db, &pending_key(&key))?, "rows");
            if !updates_on(db, &key) {
                write_pending(db, &key, &[])?;
                return Ok(false);
            }
            let (rows, wait) = without_the_inbox(db, &key, rows, now);
            let mut shown = read_shown(db, &key);
            let Some((lines, mut left)) = due_lines(&rows, &shown, now) else {
                write_pending(db, &key, &[rows, wait].concat())?;
                return Ok(false);
            };
            let news = lines.iter().any(|line| line.result);
            show(&mut shown, lines);
            left.extend(wait);
            write_metadata(db, &shown_key(&key), &json!({ "lines": shown }))?;
            write_pending(db, &key, &left)?;
            if news && !viewed(&key) {
                super::unseen_news::note(db, &key);
            }
            Ok(true)
        });
        if let Ok(true) = written {
            super::work::note_work_items_written();
        }
    }
}

/// `rows` without the results that stand in the Inbox for the user to look at or answer, and apart
/// from them those nobody knows that of yet.
fn without_the_inbox(
    db: &Connection,
    key: &SessionKey,
    rows: Vec<Pending>,
    now: i64,
) -> (Vec<Pending>, Vec<Pending>) {
    if rows.iter().all(|row| row.kind == Kind::Step) {
        return (rows, Vec::new());
    }
    let record = crate::domain::DomainRepository::new(db, "")
        .get_session(&key.0, &key.1)
        .ok()
        .flatten()
        .map(|session| crate::session_needs_you::NeedsYouRecord::of(&session))
        .unwrap_or_default();
    let (mut say, mut wait) = (Vec::new(), Vec::new());
    for mut row in rows {
        if row.kind == Kind::Step {
            say.push(row);
            continue;
        }
        let card = card_of(&record, &row);
        match card.map(|note| note.stands(&record)) {
            Some(Stands::WithUser) => {}
            Some(Stands::Unknown) if now - row.at < UNREAD_PULL_REQUEST_MS => wait.push(row),
            _ => {
                // Its card's headline, when the work's own summary was an agent's shorthand.
                if let Some(note) = card.filter(|_| row.text.is_empty()) {
                    let headline = clean(&super::done_guard::clean_done_headline(&note.title));
                    if !headline.eq_ignore_ascii_case(&row.title) && !is_shorthand(&headline) {
                        row.text = clip(&headline, TEXT_MAX_CHARS);
                    }
                }
                say.push(row);
            }
        }
    }
    (say, wait)
}

/// The Inbox card sent for what `row` tells: an answer's own, or the newest one of the item since it
/// finished. An earlier finish's card says nothing of this one.
fn card_of<'a>(
    record: &'a crate::session_needs_you::NeedsYouRecord,
    row: &Pending,
) -> Option<&'a crate::session_needs_you::StatusNote> {
    (record.statuses.iter().rev()).find(|note| {
        note.id == row.of
            || (note.item.eq_ignore_ascii_case(&row.of)
                && !note.title.starts_with(AUTO_CLOSED)
                && at_ms(&note.sent_at).is_some_and(|sent| sent >= row.at - CARD_SLACK_MS))
    })
}

fn waiting(db: &Connection) -> Result<Vec<(SessionKey, Vec<Pending>)>, DomainStateError> {
    let mut statement = db
        .prepare_cached("SELECT key, value FROM metadata WHERE key >= ?1 AND key < ?2")
        .map_err(sql_error)?;
    let rows = statement
        .query_map(params![PENDING_PREFIX, PENDING_END], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(sql_error)?;
    Ok(rows
        .flatten()
        .filter_map(|(key, text)| {
            // Whose they are says the key alone: the row can come from another computer, where the
            // coordinator had another chat (coordinator_move/records.rs).
            let (project, session) = key.strip_prefix(PENDING_PREFIX)?.split_once('/')?;
            let value: Value = serde_json::from_str(&text).ok()?;
            Some((
                (project.to_string(), session.to_string()),
                list(&value, "rows"),
            ))
        })
        .collect())
}

/// When a coordinator's chat got its newest line, for its panel to know that it changed without
/// reading them all.
pub(super) fn written_at(db: &Connection, key: &SessionKey) -> Option<String> {
    db.prepare_cached("SELECT updatedAt FROM metadata WHERE key = ?1")
        .ok()?
        .query_row([shown_key(key)], |row| row.get(0))
        .ok()
}

/// The lines of a coordinator's chat, oldest first:
/// `[{ at, text, since?, say?, thread?, threadRef?, agent? }]`.
pub(super) fn lines_value(db: &Connection, key: &SessionKey) -> Value {
    // Lines from before they kept their thread's agent; many are of the same few threads.
    let mut agents: HashMap<String, String> = HashMap::new();
    read_shown(db, key)
        .iter()
        .map(|line| {
            let mut value = json!({ "at": line.at, "text": line.text });
            // When it happened: a reply of the coordinator since then may say it already.
            if let Some((_, since)) = line.of.first() {
                value["since"] = json!(since);
            }
            if !line.from.thread_ref.is_empty() && !line.say.is_empty() {
                value["say"] = json!(line.say);
                value["thread"] = json!(line.from.thread);
                value["threadRef"] = json!(line.from.thread_ref);
                value["agent"] = if line.from.agent.is_empty() {
                    let known = agents
                        .entry(line.from.thread_ref.clone())
                        .or_insert_with(|| {
                            crate::inbox_deliveries::agent_of(db, &line.from.thread_ref)
                                .unwrap_or_default()
                        });
                    json!(known)
                } else {
                    json!(line.from.agent)
                };
            }
            value
        })
        .collect()
}

/// Takes the lines along when a coordinator goes on in another session, those that wait too. What
/// that session has already stays.
pub(super) fn move_lines(
    db: &Connection,
    from: &SessionKey,
    to: &SessionKey,
) -> Result<(), DomainStateError> {
    in_write_transaction(db, |db| {
        for key_of in [shown_key, pending_key] {
            db.execute(
                "UPDATE OR IGNORE metadata SET key = ?2 WHERE key = ?1",
                [key_of(from), key_of(to)],
            )
            .map_err(sql_error)?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: i64 = 60_000;

    fn row(kind: Kind, of: &str, text: &str, at: i64) -> Pending {
        Pending {
            kind,
            of: of.to_string(),
            title: format!("Item {of}"),
            text: text.to_string(),
            at,
            from: Sender::default(),
        }
    }

    /// What a chat hears from `events`, minute by minute.
    fn hears(events: &[Pending], minutes: i64) -> Vec<(i64, String)> {
        let mut waiting: Vec<Pending> = Vec::new();
        let mut shown: Vec<Shown> = Vec::new();
        for minute in 0..minutes {
            let now = minute * MINUTE;
            for event in events.iter().filter(|event| event.at == now) {
                waiting.retain(|row| row.of != event.of);
                waiting.push(event.clone());
            }
            if let Some((lines, left)) = due_lines(&waiting, &shown, now) {
                show(&mut shown, lines);
                waiting = left;
            }
        }
        shown
            .into_iter()
            .map(|line| (line.at / MINUTE, line.text))
            .collect()
    }

    #[test]
    fn every_result_has_a_line_of_its_own_and_a_time_of_its_own() {
        let rows = [
            row(Kind::Result, "W1", "The map loads again.", 0),
            row(Kind::Result, "W2", "", 0),
        ];
        assert!(due_lines(&rows, &[], MINUTE - 1).is_none());
        let (lines, left) = due_lines(&rows, &[], MINUTE).expect("lines");
        assert!(left.is_empty());
        let said: Vec<(i64, &str)> = lines.iter().map(|it| (it.at, it.say.as_str())).collect();
        assert_eq!(
            said,
            [
                (MINUTE, "The map loads again."),
                (MINUTE + 1, "Item W2 is done.")
            ]
        );
        // Never the time of a line that is there already.
        let (more, _) = due_lines(&rows[..1], &lines, MINUTE).expect("line");
        assert_eq!(more[0].at, MINUTE + 2);
    }

    #[test]
    fn an_item_that_finishes_again_says_so_once() {
        let events = [
            row(Kind::Result, "W1", "The map loads again.", 0),
            row(Kind::Result, "W2", "The lake is blue.", MINUTE),
            row(
                Kind::Result,
                "W1",
                "The map loads twice as fast.",
                5 * MINUTE,
            ),
        ];
        assert_eq!(
            hears(&events, 40),
            [
                (2, "**Item W2:** The lake is blue.".to_string()),
                (6, "**Item W1:** The map loads twice as fast.".to_string()),
            ]
        );
    }

    #[test]
    fn only_the_card_of_this_finish_says_where_it_stands() {
        use crate::session_needs_you::{NeedsYouRecord, StatusNote};
        let card = |id: &str, title: &str, sent_at: &str| StatusNote {
            id: id.to_string(),
            title: title.to_string(),
            item: "W1".to_string(),
            sent_at: sent_at.to_string(),
            ..Default::default()
        };
        let mut record = NeedsYouRecord {
            statuses: vec![card("S1", "The map loads", "2027-01-01T10:00:00.000Z")],
            ..Default::default()
        };
        let again = at_ms("2027-01-01T12:00:00.000Z").unwrap();
        let finish = row(Kind::Result, "W1", "The map loads fast.", again);
        assert!(card_of(&record, &finish).is_none());
        record.statuses.extend([
            card("S2", "The map loads fast", "2027-01-01T12:00:00.100Z"),
            card(
                "S3",
                "Auto-closed from Later: Faster map",
                "2027-01-01T12:00:00.200Z",
            ),
        ]);
        assert_eq!(card_of(&record, &finish).unwrap().id, "S2");
        let answer = row(Kind::Result, "S1", "Yes.", again);
        assert_eq!(card_of(&record, &answer).unwrap().id, "S1");
    }

    #[test]
    fn a_status_without_a_subject_keeps_its_own_words() {
        let down = Pending {
            title: String::new(),
            ..row(Kind::Result, "S1", "The build server is down", 0)
        };
        let (lines, _) = due_lines(&[down], &[], MINUTE).expect("line");
        assert_eq!(lines[0].say, "The build server is down");
        assert_eq!(lines[0].text, "The build server is down");
    }

    #[test]
    fn a_step_that_only_waits_is_no_news() {
        assert!(only_waits("Waiting: the answer to Merge it?"));
        assert!(only_waits("Waiting for the browser version."));
        assert!(!only_waits("The waiting list is written."));
    }

    #[test]
    fn a_busy_day_of_steps_stays_a_line_in_half_an_hour_and_every_item_gets_its_turn() {
        // Three items that say something new every minute, for four hours.
        let events: Vec<Pending> = (0..240)
            .flat_map(|minute| {
                ["W1", "W2", "W3"].map(|of| {
                    row(
                        Kind::Step,
                        of,
                        &format!("Step {minute}"),
                        (minute - minute % 5) * MINUTE,
                    )
                })
            })
            .collect();
        let lines = hears(&events, 240);
        assert!((6..=8).contains(&lines.len()), "{lines:?}");
        assert!(lines.windows(2).all(|pair| pair[1].0 - pair[0].0 >= 30));
        for of in ["W1", "W2", "W3"] {
            assert!(lines.iter().any(|(_, text)| text.contains(of)), "{lines:?}");
        }
    }

    #[test]
    fn only_plain_words_reach_the_chat() {
        assert_eq!(
            plain_words("Drawing the pictures and writing the page. Then tests."),
            "Drawing the pictures and writing the page."
        );
        for shorthand in [
            "Pushed 66e7bd8450 to the draft",
            "Waiting on S1x:P2abc:G5xyz to finish the round",
            "Editing server/src/main.rs now",
            "The build of W12 is in the line",
            "Rebased onto main and running clippy",
            "Waiting for PR checks to pass",
        ] {
            assert_eq!(plain_words(shorthand), "", "{shorthand}");
        }
    }

    #[test]
    fn a_line_that_waits_goes_along_into_another_session() {
        let mut db = Connection::open_in_memory().expect("db");
        crate::storage::run_gxserver_migrations(&mut db).expect("migrations");
        let key = |id: &str| -> SessionKey { ("P1".to_string(), id.to_string()) };
        let (from, to) = (key("G1"), key("G2"));
        let waits = vec![row(Kind::Result, "W1", "It is green.", 9)];
        write_pending(&db, &from, &waits).expect("waits");

        move_lines(&db, &from, &to).expect("moved");
        assert_eq!(
            waiting(&db).expect("waiting"),
            [(to.clone(), waits.clone())]
        );

        // What the other session has already stays.
        write_pending(&db, &from, &[]).expect("none");
        let other = vec![row(Kind::Result, "W2", "It is blue.", 10)];
        write_pending(&db, &from, &other).expect("waits");
        move_lines(&db, &from, &to).expect("moved");
        assert!(waiting(&db).expect("waiting").contains(&(to, waits)));
    }
}
