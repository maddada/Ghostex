//! Work that waits on a question (`item wait --on Q12`) for a day or more: the question is shown to
//! the user again, or the wait ends when there is no question any more.
//!
//! CDXC:Coordinators 2026-12-25 DECISION:
//! User, of a card "Automatic compaction: stop saying 'when full'. Waiting on your pick on question
//! Q2511 for over 24 hours." with only a Done button ("wtf is this card also"): the reminder after
//! 24 hours shows the question itself again with its real choices, or its page. When that question
//! is answered or no longer exists there is no card, and the coordinator is told. This supersedes
//! the 2026-12-06 one (work-items review Card 5), which moved the waiting line of work itself into
//! Needs you; it now stays in Waiting.
//!
//! CDXC:Coordinators 2026-12-25 WHY:
//! A tag nothing knows counts as open in `WorkContext::wait`, because the chat's tags are not read
//! yet right after a start. So whether a question is gone is decided here, after reading the chat
//! up to date, and stored on the wait (`WorkWait::over`). The question behind that card had been
//! answered on a worker's page the coordinator's chat never held.
//! SEE-ALSO: session_chat_open_questions/for_later.rs (`REMINDED_KEY`: the reminder of a form or page).

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use rusqlite::Connection;

use super::left_over_points::{keep_left_over_points, LeftOverPoint};
use super::playbook::in_write_transaction;
use super::records::{now_iso, SessionKey};
use super::work::{list_work_items, parse_time, question_tag, write_work_item, WorkItem, WorkWait};
use crate::domain::DomainStateError;

/// How long work waits on a question before the question comes back as a reminder.
const REMIND_AFTER_HOURS: i64 = 24;

/// The question `wait` has waited a day or more on.
fn long_wait_on(wait: &WorkWait, now: DateTime<Utc>) -> Option<String> {
    if !wait.over.is_empty() {
        return None;
    }
    let tag = question_tag(&wait.on)?;
    let since = parse_time(&wait.since)?;
    (now.signed_duration_since(since) >= chrono::Duration::hours(REMIND_AFTER_HOURS)).then_some(tag)
}

fn long_waits(item: &WorkItem, now: DateTime<Utc>) -> impl Iterator<Item = String> + '_ {
    let waiting =
        item.status == "waiting" && item.dropped_at.is_none() && item.finished_at.is_none();
    item.waits
        .iter()
        .filter(move |_| waiting)
        .filter_map(move |wait| long_wait_on(wait, now))
}

pub(super) fn waited_a_day_on(item: &WorkItem, tag: &str, now: DateTime<Utc>) -> bool {
    !tag.is_empty() && long_waits(item, now).any(|on| on.eq_ignore_ascii_case(tag))
}

/// Every question the coordinator's work has waited a day or more on.
pub(crate) fn questions_waited_a_day_on(
    db: &Connection,
    coordinator: &SessionKey,
) -> HashSet<String> {
    let now = Utc::now();
    list_work_items(db, coordinator)
        .unwrap_or_default()
        .iter()
        .flat_map(|item| long_waits(item, now).collect::<Vec<_>>())
        .collect()
}

/// Ends the waits of a day or more whose question is over, and tells the coordinator. `settled`
/// says of a tag no work item holds whether it is settled (`None` when nothing knows it), read up
/// to date. Whether any wait ended.
pub(crate) fn end_waits_on_past_questions(
    db: &Connection,
    coordinator: &SessionKey,
    settled: impl Fn(&WorkItem, &str) -> Option<bool>,
) -> Result<bool, DomainStateError> {
    let now = Utc::now();
    in_write_transaction(db, |db| {
        let mut any = false;
        let items = list_work_items(db, coordinator)?;
        let asks: HashMap<String, bool> = items
            .iter()
            .flat_map(|item| {
                let dropped = item.dropped_at.is_some();
                item.asks
                    .iter()
                    .map(move |ask| (ask.tag.to_ascii_uppercase(), dropped || !ask.is_open()))
            })
            .collect();
        for mut item in items {
            let ended: Vec<(String, &'static str)> = long_waits(&item, now)
                .filter_map(|tag| {
                    let state = asks
                        .get(&tag.to_ascii_uppercase())
                        .copied()
                        .or_else(|| settled(&item, &tag));
                    match state {
                        Some(false) => None,
                        Some(true) => Some((tag, "answered")),
                        None => Some((tag, "gone")),
                    }
                })
                .collect();
            if ended.is_empty() {
                continue;
            }
            let mut told = Vec::new();
            for (tag, how) in &ended {
                for wait in &mut item.waits {
                    if question_tag(&wait.on).is_some_and(|on| on.eq_ignore_ascii_case(tag)) {
                        wait.over = (*how).to_string();
                    }
                }
                let why = match *how {
                    "answered" => "was settled",
                    _ => "no longer exists",
                };
                item.record("wait", format!("Stopped waiting: {tag} {why}"), &now_iso());
                told.push(LeftOverPoint::of_ghostex(&format!(
                    "{} \"{}\" waited over a day on {tag}, which {why}. It no longer waits. Go on with it, finish it, or ask what is still open anew.",
                    item.reference(),
                    item.title
                )));
            }
            // A full list keeps the wait for the next look.
            if keep_left_over_points(db, coordinator, &told)? {
                write_work_item(db, coordinator, &item)?;
                any = true;
            }
        }
        Ok(any)
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::super::work::{item_value, WorkAsk, WorkContext};
    use super::*;

    fn db() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        crate::storage::run_gxserver_migrations(&mut db).unwrap();
        db
    }

    fn key() -> SessionKey {
        ("P1".to_string(), "Gcoord".to_string())
    }

    /// "Automatic compaction: stop saying 'when full'", waiting on Q2511 for `hours`.
    fn waiting(db: &Connection, hours: i64, asks: Vec<WorkAsk>) {
        let since = (Utc::now() - chrono::Duration::hours(hours)).to_rfc3339();
        let item = WorkItem {
            number: 1,
            title: "Automatic compaction: stop saying 'when full'".into(),
            status: "waiting".into(),
            created_at: since.clone(),
            updated_at: since.clone(),
            asks,
            waits: vec![WorkWait {
                on: "Q2511".into(),
                since,
                ..WorkWait::default()
            }],
            ..WorkItem::default()
        };
        write_work_item(db, &key(), &item).unwrap();
    }

    fn shown(db: &Connection) -> Value {
        let items = list_work_items(db, &key()).unwrap();
        item_value(&items[0], &WorkContext::new(&[], &items), 0)
    }

    fn question() -> WorkAsk {
        WorkAsk {
            tag: "Q2511".into(),
            text: "Automatic compaction: which words should its card say?".into(),
            answers: "After 40% of the window*,When it is large".into(),
            asked_at: now_iso(),
            ..WorkAsk::default()
        }
    }

    #[test]
    fn an_open_question_comes_back_itself_with_its_choices() {
        let db = db();
        waiting(&db, 25, vec![question()]);
        let item = shown(&db);
        assert_eq!(item["asks"][0]["reminder"], true);
        assert_eq!(item["asks"][0]["answers"].as_array().unwrap().len(), 2);
        assert_eq!(item["escalatedAsk"], Value::Null);
        assert!(questions_waited_a_day_on(&db, &key()).contains("Q2511"));
        assert!(!end_waits_on_past_questions(&db, &key(), |_, _| None).unwrap());
    }

    #[test]
    fn a_question_asked_today_is_no_reminder() {
        let db = db();
        waiting(&db, 23, vec![question()]);
        assert_eq!(shown(&db)["asks"][0]["reminder"], Value::Null);
        assert!(questions_waited_a_day_on(&db, &key()).is_empty());
    }

    #[test]
    fn a_question_that_is_over_makes_no_card_and_the_coordinator_is_told() {
        for (state, words) in [(None, "no longer exists"), (Some(true), "was settled")] {
            let db = db();
            waiting(&db, 25, Vec::new());
            // Before anyone looked, the line of work stays under Waiting: no card of its own.
            assert_eq!(shown(&db)["status"], "waiting");
            assert!(end_waits_on_past_questions(&db, &key(), |_, _| state).unwrap());
            let item = shown(&db);
            assert_ne!(item["status"], "needs");
            assert_eq!(item["waits"][0]["open"], json!(false));
            let (told, note) = super::super::untold_left_over_points(&db, &key()).unwrap();
            assert_eq!(told.len(), 1);
            assert!(note.contains(words) && note.contains("Q2511"), "{note}");
            assert!(!end_waits_on_past_questions(&db, &key(), |_, _| state).unwrap());
        }
    }

    #[test]
    fn a_question_still_on_a_page_keeps_the_wait() {
        let db = db();
        waiting(&db, 25, Vec::new());
        assert!(!end_waits_on_past_questions(&db, &key(), |_, _| Some(false)).unwrap());
        assert_eq!(shown(&db)["waits"][0]["open"], json!(true));
    }
}
