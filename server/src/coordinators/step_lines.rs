//! The one-line updates Ghostex writes into a coordinator's own chat: a result when a work item
//! finishes, an answer the coordinator put in the Inbox, and now and then where a running item
//! stands. Ghostex takes them from the work items, so no agent is woken and no tokens are used.
//!
//! CDXC:Coordinators 2026-12-30 DECISION:
//! User, on the page about how much a coordinator should say, picked "It keeps you posted" (Q4005: a line for each step on the way, day and night) over a line only for what the user asked for: "i think i love the 1 line updates because user will be able to see what's going on sort of unlike now". Before, a coordinator said that work had started and only the Inbox heard how it ended. The agent itself still answers a thread's report with `ok` (Q1125, 2026-12-18), so the chatter about reports, merges and checks stays out; what replaces the silence is this one line. It supersedes "chat should just reply confirming that something was started" (2026-12-18) for these lines.
//! The page promised about 60 lines a day in the busiest chat and 20 to 56 in the others, so results of ten minutes share a line, a chat gets one progress line in half an hour, and an item one in an hour. A step in an agent's own shorthand (a commit, a file, a session) is left out, never shown. A result with a Live page gets no line, and neither does one whose row in the chat says what came out of it, because its worker gave it a headline (`inbox_deliveries.rs`).
//! SEE-ALSO: packages/gx-chat-core/src/transcript/step_lines.rs (draws them, placed by time), panel.rs (rides as `work.stepLines`), control_direct.rs (the switch that turns them off).

use std::collections::HashMap;
use std::sync::OnceLock;

use chrono::DateTime;
use ghostex_gx_protocol::InboxDelivery;
use regex::Regex;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::playbook::{in_write_transaction, read_metadata, write_metadata};
use super::records::{read_coordinator, sql_error, SessionKey};
use super::work::WorkItem;
use crate::domain::DomainStateError;

const PENDING_PREFIX: &str = "coordinatorStepLines/pending/v1/";
/// The first key after every [`PENDING_PREFIX`] one.
const PENDING_END: &str = "coordinatorStepLines/pending/v10";
const SHOWN_PREFIX: &str = "coordinatorStepLines/shown/v1/";
/// How many lines a chat keeps: a few days of the busiest one.
const SHOWN_KEEP: usize = 150;
/// How long the first of several results waits for others.
const GATHER_MS: i64 = 60_000;
/// How long after a line the next result comes at the earliest.
const RESULT_EVERY_MS: i64 = 10 * 60_000;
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
const TITLES_IN_A_LINE: usize = 4;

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
    /// The sessions of the item's threads.
    #[serde(default)]
    threads: Vec<String>,
}

/// A line in the chat.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Shown {
    at: i64,
    text: String,
    /// What it tells of, each with when that happened.
    of: Vec<(String, i64)>,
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
        "done" => {
            let page = item.link.contains("/visual/")
                || item.links.iter().any(|link| link.contains("/visual/"));
            (!page).then(|| (Kind::Result, plain_words(&event.text)))
        }
        "now" => Some((Kind::Step, plain_words(&event.text))).filter(|(_, text)| !text.is_empty()),
        "drop" | "restore" => None,
        _ => return,
    };
    let row = row.map(|(kind, text)| Pending {
        kind,
        of: of.clone(),
        title: clip(&clean(&item.title), TITLE_MAX_CHARS),
        text,
        at,
        threads: item
            .threads
            .iter()
            .map(|it| it.session_id.clone())
            .collect(),
    });
    note(db, key, &of, row);
}

/// Keeps an answer the coordinator posted to the Inbox ("<subject>: <short answer>").
pub(crate) fn note_answer(db: &Connection, key: &SessionKey, id: &str, title: &str) {
    let title = clean(title);
    let (subject, answer) = title.split_once(": ").unwrap_or((title.as_str(), ""));
    let row = Pending {
        kind: Kind::Result,
        of: id.to_string(),
        title: clip(subject, TITLE_MAX_CHARS),
        text: clip(answer, TEXT_MAX_CHARS),
        at: now_ms(),
        threads: Vec::new(),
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
        threads: vec![link.session_id.clone()],
    };
    note(db, &key, &of, Some(row));
}

/// Puts `row` in the place of what waits for the same item, or takes that away.
fn note(db: &Connection, key: &SessionKey, of: &str, row: Option<Pending>) {
    if !matches!(read_coordinator(db, &key.0, &key.1), Ok(Some(_))) || !is_on(db, key) {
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

fn is_on(db: &Connection, key: &SessionKey) -> bool {
    super::control::config(db, key)
        .ok()
        .and_then(|config| config.step_lines)
        .unwrap_or(true)
}

/// The next line of a chat, when one is due, and what it leaves waiting.
fn next_line(rows: &[Pending], shown: &[Shown], now: i64) -> Option<(Shown, Vec<Pending>)> {
    let last = shown.last().map_or(i64::MIN, |line| line.at);
    let since_last = now.saturating_sub(last);
    let results: Vec<&Pending> = rows.iter().filter(|row| row.kind == Kind::Result).collect();
    let gathered = results
        .iter()
        .map(|row| row.at)
        .min()
        .is_some_and(|first| now - first >= GATHER_MS);
    let told: Vec<&Pending> = if gathered && since_last >= RESULT_EVERY_MS {
        results
    } else if results.is_empty() && since_last >= STEP_EVERY_MS {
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
                (GATHER_MS..=STEP_FRESH_MS).contains(&(now - row.at))
                    && now.saturating_sub(last_told(row)) >= STEP_PER_ITEM_MS
            })
            .min_by_key(|row| (last_told(row), -row.at))
            .into_iter()
            .collect()
    } else {
        Vec::new()
    };
    let first = told.first()?;
    let text = if told.len() == 1 {
        match first.text.as_str() {
            "" => format!("**{}:** done.", first.title),
            text => format!("**{}:** {text}", first.title),
        }
    } else {
        let titles: Vec<&str> = told
            .iter()
            .take(TITLES_IN_A_LINE)
            .map(|row| row.title.as_str())
            .collect();
        let more = told.len().saturating_sub(TITLES_IN_A_LINE);
        let more = if more > 0 {
            format!(" and {more} more")
        } else {
            String::new()
        };
        format!("**Done:** {}{more}", titles.join(" \u{b7} "))
    };
    let of: Vec<(String, i64)> = told.iter().map(|row| (row.of.clone(), row.at)).collect();
    let left = rows
        .iter()
        .filter(|row| !of.iter().any(|(id, _)| *id == row.of))
        .filter(|row| row.kind == Kind::Result || now - row.at <= STEP_FRESH_MS)
        .cloned()
        .collect();
    Some((Shown { at: now, text, of }, left))
}

/// Writes every line that is due. Runs on the coordinators' tick; with nothing waiting it is one
/// look at an empty stretch of an index.
pub(crate) fn write_due_lines(db: &Connection) {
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
        if next_line(&rows, &read_shown(db, &key), now).is_none() {
            continue;
        }
        let written = in_write_transaction(db, |db| {
            // Read again under the lock: an item may have moved on since.
            let rows: Vec<Pending> = list(&read_metadata(db, &pending_key(&key))?, "rows");
            if !is_on(db, &key) || !matches!(read_coordinator(db, &key.0, &key.1), Ok(Some(_))) {
                write_pending(db, &key, &[])?;
                return Ok(false);
            }
            let rows = without_delivered(db, &key, rows);
            let mut shown = read_shown(db, &key);
            let Some((line, left)) = next_line(&rows, &shown, now) else {
                write_pending(db, &key, &rows)?;
                return Ok(false);
            };
            shown.push(line);
            let extra = shown.len().saturating_sub(SHOWN_KEEP);
            shown.drain(..extra);
            write_metadata(db, &shown_key(&key), &json!({ "lines": shown }))?;
            write_pending(db, &key, &left)?;
            Ok(true)
        });
        if let Ok(true) = written {
            super::work::note_work_items_written();
        }
    }
}

/// `rows` without the finished work whose row in the chat already says what came out of it
/// (inbox_deliveries.rs).
fn without_delivered(db: &Connection, key: &SessionKey, mut rows: Vec<Pending>) -> Vec<Pending> {
    let sent = crate::inbox_deliveries::read_stored(db, &key.0, &key.1).unwrap_or_default();
    if sent.is_empty() {
        return rows;
    }
    // A card of `item done` names its work item and no thread; one a thread sent itself names the
    // thread.
    let items: HashMap<String, String> = crate::domain::DomainRepository::new(db, "")
        .get_session(&key.0, &key.1)
        .ok()
        .flatten()
        .map(|session| {
            crate::session_needs_you::NeedsYouRecord::of(&session)
                .statuses
                .into_iter()
                .map(|note| (note.id, note.item))
                .collect()
        })
        .unwrap_or_default();
    rows.retain(|row| {
        row.kind != Kind::Result
            || !sent
                .iter()
                .any(|it| is_told_by(row, it, items.get(&it.id).map_or("", String::as_str)))
    });
    rows
}

/// Whether the chat's row of `sent`, a card about work item `item`, says what came out of `row`. A
/// worker that finishes without a headline leaves a row with only the item's title, so the line
/// is the one place in the chat that says more.
fn is_told_by(row: &Pending, sent: &InboxDelivery, item: &str) -> bool {
    let from_its_thread = sent
        .thread_ref
        .rsplit(':')
        .next()
        .is_some_and(|session| row.threads.iter().any(|it| it == session));
    let title = clip(
        &clean(&super::done_guard::clean_done_headline(&sent.title)),
        TITLE_MAX_CHARS,
    );
    matches!(sent.place.as_str(), "finished" | "review")
        && (sent.at_ms - row.at).abs() <= GATHER_MS
        && (from_its_thread || item.eq_ignore_ascii_case(&row.of))
        && (row.text.is_empty() || !title.eq_ignore_ascii_case(&row.title))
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

/// The lines of a coordinator's chat, oldest first: `[{ at, text }]`.
pub(super) fn lines_value(db: &Connection, key: &SessionKey) -> Value {
    read_shown(db, key)
        .iter()
        .map(|line| json!({ "at": line.at, "text": line.text }))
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
            threads: Vec::new(),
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
            if let Some((line, left)) = next_line(&waiting, &shown, now) {
                shown.push(line);
                waiting = left;
            }
        }
        shown
            .into_iter()
            .map(|line| (line.at / MINUTE, line.text))
            .collect()
    }

    #[test]
    fn results_come_soon_and_share_a_line_when_there_are_many() {
        let mut events = vec![row(Kind::Result, "W1", "The map loads again.", 0)];
        events.extend((2..9).map(|n| row(Kind::Result, &format!("W{n}"), "", n * MINUTE)));
        assert_eq!(
            hears(&events, 40),
            vec![
                (1, "**Item W1:** The map loads again.".to_string()),
                (
                    11,
                    "**Done:** Item W2 \u{b7} Item W3 \u{b7} Item W4 \u{b7} Item W5 and 3 more"
                        .to_string()
                ),
            ]
        );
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
    fn a_result_is_said_once_and_never_left_at_its_title() {
        let result = row(Kind::Result, "W1", "The water is in.", 9 * MINUTE);
        let card = |title: &str| InboxDelivery {
            id: "S1".to_string(),
            place: "finished".to_string(),
            title: title.to_string(),
            at_ms: result.at,
            ..Default::default()
        };
        assert!(is_told_by(&result, &card("The lake has water"), "W1"));
        assert!(!is_told_by(&result, &card("The lake has water"), "W2"));
        // Only the item's title: the line still says what came out of it.
        assert!(!is_told_by(&result, &card("Item W1"), "W1"));
        let wordless = row(Kind::Result, "W1", "", result.at);
        assert!(is_told_by(&wordless, &card("Item W1"), "W1"));
        // A card its thread sent itself names the thread instead.
        let mut by_hand = card("The lake has water");
        by_hand.thread_ref = "P1:G2".to_string();
        assert!(!is_told_by(&result, &by_hand, ""));
        let mut with_thread = result.clone();
        with_thread.threads = vec!["G2".to_string()];
        assert!(is_told_by(&with_thread, &by_hand, ""));
        by_hand.at_ms += 5 * MINUTE;
        assert!(!is_told_by(&with_thread, &by_hand, ""));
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
