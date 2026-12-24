//! A coordinator's thread's to-dos: they become its coordinator's Needs you asks, and the user's
//! answer there reaches the thread's agent too.
//!
//! CDXC:Coordinators 2026-11-16 DECISION:
//! User (Q62 "thread to coordinator"): `ghostex needs-you add` run inside a coordinator's thread
//! becomes that coordinator's Needs you ask, so the user sees one list per coordinator, and Done
//! must still reach the thread's agent. A session the user started themselves keeps its own, even
//! in a project with a coordinator. The ask goes on the line of work the thread is attached to (or
//! a new one named after the thread) and under the coordinator's own key: a thread's
//! `coordinator item add` was once stored under the thread's session, where no list showed it
//! (W32), which must not happen here.

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::store::NewItem;
use crate::coordinators::{
    handle_work_request, list_work_items, mark_answer_list, SessionKey, ThreadRecord, WorkThread,
};
use crate::domain::{DomainRepository, DomainStateError};

/// The coordinator a running thread of `key` reports to, or `None` for any other session.
pub(crate) fn coordinator_of(db: &Connection, key: &SessionKey) -> Option<ThreadRecord> {
    crate::coordinators::read_thread(db, &key.0, &key.1)
        .ok()
        .flatten()
        .filter(|thread| !thread.is_resolved())
}

fn is_this_thread(thread: &WorkThread, key: &SessionKey) -> bool {
    thread.server_id.is_empty() && thread.project_id == key.0 && thread.session_id == key.1
}

/// How an ask Ghostex files for a thread differs from the thread's own `needs-you add`.
#[derive(Default)]
pub(crate) struct ThreadAskOptions {
    /// A pick-several question: the ask takes more than one of its answers.
    pub(crate) multiple: bool,
    /// The line the coordinator's digest gets instead of "Thread … added Q…", with `{tag}`,
    /// `{item}` and `{thread}` filled in. Set when Ghostex files the ask, not the thread, which also
    /// keeps it out of what the thread's next report says the thread did.
    pub(crate) digest: Option<String>,
}

/// Adds the thread's to-do as an ask of its coordinator's. Returns what `needs-you add` prints:
/// `{ tag, coordinator: true, item }`.
pub(crate) fn add_for_thread(
    db: &Connection,
    repository: &DomainRepository<'_>,
    thread: &ThreadRecord,
    new: NewItem,
) -> Result<Value, DomainStateError> {
    add_for_thread_with(db, repository, thread, new, ThreadAskOptions::default())
}

/// [`add_for_thread`] with `options`.
pub(crate) fn add_for_thread_with(
    db: &Connection,
    repository: &DomainRepository<'_>,
    thread: &ThreadRecord,
    new: NewItem,
    options: ThreadAskOptions,
) -> Result<Value, DomainStateError> {
    let thread_key = thread.key();
    let coordinator = thread.coordinator_key();
    let threads = crate::coordinators::cached_thread_rows(&coordinator);
    let items = list_work_items(db, &coordinator)?;
    let attached = items
        .iter()
        .filter(|item| item.dropped_at.is_none() && item.status != "finished")
        .filter(|item| item.threads.iter().any(|t| is_this_thread(t, &thread_key)))
        .max_by(|left, right| left.updated_at.cmp(&right.updated_at))
        .map(|item| item.number);
    let number = match attached {
        Some(number) => number,
        None => {
            let title = repository
                .get_session(&thread_key.0, &thread_key.1)?
                .and_then(|session| {
                    session
                        .get("title")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .filter(|title| !title.trim().is_empty())
                .unwrap_or_else(|| new.title.clone());
            let mut params = Map::new();
            params.insert("op".into(), json!("add"));
            params.insert("title".into(), json!(title));
            params.insert("threadProjectId".into(), json!(thread_key.0));
            params.insert("threadSessionId".into(), json!(thread_key.1));
            let (added, _) =
                handle_work_request(db, &coordinator, &threads, &params, 0, &Default::default())?;
            added["number"].as_i64().unwrap_or_default()
        }
    };
    let ask_floor =
        crate::session_chat_open_questions::highest_question_tag(&coordinator.0, &coordinator.1)
            .max(super::api::highest_tag(db, &coordinator));
    let chat_tags =
        crate::session_chat_open_questions::asked_question_tags(&coordinator.0, &coordinator.1);
    let mut params = Map::new();
    params.insert("op".into(), json!("ask"));
    params.insert("item".into(), json!(format!("W{number}")));
    params.insert("text".into(), json!(new.title));
    if !new.detail.is_empty() {
        params.insert("detail".into(), json!(new.detail));
    }
    if !new.command.is_empty() {
        params.insert("command".into(), json!(new.command));
    }
    if new.holds {
        params.insert("holds".into(), json!(true));
    }
    if options.multiple && new.answers.len() > 1 {
        params.insert("multiple".into(), json!(true));
    }
    if !new.answers.is_empty() {
        params.insert(
            "answers".into(),
            json!(mark_answer_list(&new.answers, &new.recommended)),
        );
    }
    // Already checked against these answers by `NewItem::checked`, as `item ask` takes them.
    if !new.answer_details.is_empty() {
        params.insert("answerDetails".into(), json!(new.answer_details));
    }
    params.insert(
        "fromThread".into(),
        json!(WorkThread {
            server_id: String::new(),
            project_id: thread_key.0.clone(),
            session_id: thread_key.1.clone(),
        }),
    );
    // Internal server-only mark: `NewItem::checked()` already validated this to-do under
    // `needs-you add` rules, whereas a worker thread calling `coordinator item ask` directly sets
    // `fromThread` without `fromNeedsYou` and must still run every `item ask` guard (work.rs).
    params.insert("fromNeedsYou".into(), json!(true));
    if let Some(target) = &new.screen_target {
        if let Ok(value) = serde_json::to_value(target) {
            params.insert("screenTarget".into(), value);
        }
    }
    let (item, _) =
        handle_work_request(db, &coordinator, &threads, &params, ask_floor, &chat_tags)?;
    let tag = item["asks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|ask| ask["open"] == true)
        .filter_map(|ask| ask["tag"].as_str())
        .max_by_key(|tag| tag.trim_start_matches('Q').parse::<u64>().unwrap_or(0))
        .unwrap_or_default()
        .to_string();
    let item_ref = item["ref"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| format!("W{number}"));
    let ask_title = params["text"].as_str().unwrap_or_default();
    if options.digest.is_none() {
        crate::coordinators::note_thread_ask_opened(
            &thread_key,
            &item_ref,
            &tag,
            ask_title,
            new.holds,
        );
    }
    let thread_title = repository
        .get_session(&thread_key.0, &thread_key.1)
        .ok()
        .flatten()
        .and_then(|s| s.get("title").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| thread_key.1.clone());
    let bucket = if new.holds { "Blocked" } else { "Pings" };
    let digest = match options.digest {
        Some(line) => line
            .replace("{tag}", &tag)
            .replace("{item}", &item_ref)
            .replace("{thread}", &thread_title),
        None => format!(
            "Thread \"{thread_title}\" added {tag} on {item_ref} ({bucket}): \"{ask_title}\""
        ),
    };
    crate::coordinators::record_coordinator_digest(db, &coordinator, &digest);
    Ok(json!({
        "tag": tag,
        "title": params["text"],
        "holds": new.holds,
        "coordinator": true,
        "coordinatorProjectId": coordinator.0,
        "coordinatorSessionId": coordinator.1,
        "item": item["ref"],
    }))
}

/// Files what a finished worker still needs from the user, before the worker closes by itself
/// (server/finished_worker_runtime.rs). It goes on the worker's latest line of work, even a finished
/// one, which is finished again once it is answered; else on a line of its own, named after the
/// worker. An answer goes to the worker and opens it again; for one on another computer it goes to
/// the coordinator. Returns the ask's tag.
pub(crate) fn add_left_over_ask(
    db: &Connection,
    coordinator: &SessionKey,
    worker: &WorkThread,
    worker_title: &str,
    title: &str,
    detail: &str,
) -> Result<String, DomainStateError> {
    let threads = crate::coordinators::cached_thread_rows(coordinator);
    let latest = list_work_items(db, coordinator)?
        .iter()
        .filter(|item| item.dropped_at.is_none() && item.threads.contains(worker))
        .max_by(|left, right| left.updated_at.cmp(&right.updated_at))
        .map(|item| item.number);
    let number = match latest {
        Some(number) => number,
        None => {
            let mut params = Map::new();
            params.insert("op".into(), json!("add"));
            let name = if worker_title.trim().is_empty() {
                title
            } else {
                worker_title.trim()
            };
            // An item's title may be 180 long, a session's longer.
            params.insert(
                "title".into(),
                json!(name.chars().take(120).collect::<String>()),
            );
            // Its next point finds the same line of work.
            params.insert("threadServerId".into(), json!(worker.server_id));
            params.insert("threadProjectId".into(), json!(worker.project_id));
            params.insert("threadSessionId".into(), json!(worker.session_id));
            let (added, _) =
                handle_work_request(db, coordinator, &threads, &params, 0, &Default::default())?;
            added["number"].as_i64().unwrap_or_default()
        }
    };
    let ask_floor =
        crate::session_chat_open_questions::highest_question_tag(&coordinator.0, &coordinator.1)
            .max(super::api::highest_tag(db, coordinator));
    let mut params = Map::new();
    params.insert("op".into(), json!("ask"));
    params.insert("item".into(), json!(format!("W{number}")));
    params.insert("text".into(), json!(title));
    params.insert("detail".into(), json!(detail));
    params.insert("fromNeedsYou".into(), json!(true));
    if worker.server_id.is_empty() {
        params.insert("fromThread".into(), json!(worker));
    }
    let chat_tags =
        crate::session_chat_open_questions::asked_question_tags(&coordinator.0, &coordinator.1);
    let (item, _) = handle_work_request(db, coordinator, &threads, &params, ask_floor, &chat_tags)?;
    Ok(item["asks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|ask| ask["open"] == true)
        .filter_map(|ask| ask["tag"].as_str())
        .max_by_key(|tag| tag.trim_start_matches('Q').parse::<u64>().unwrap_or(0))
        .unwrap_or_default()
        .to_string())
}

/// The thread's to-dos still open on its coordinator, as `needs-you list` prints them.
pub(crate) fn list_for_thread(
    db: &Connection,
    thread: &ThreadRecord,
) -> Result<Vec<Value>, DomainStateError> {
    let thread_key = thread.key();
    let items = list_work_items(db, &thread.coordinator_key())?;
    Ok(items
        .iter()
        .filter(|item| item.dropped_at.is_none())
        .flat_map(|item| {
            item.asks
                .iter()
                .filter(|ask| ask.is_open())
                .filter(|ask| {
                    ask.from_thread
                        .as_ref()
                        .is_some_and(|from| is_this_thread(from, &thread_key))
                })
                .map(|ask| {
                    json!({
                        "tag": ask.tag,
                        "title": ask.text,
                        "detail": ask.detail,
                        "command": ask.command,
                        "askedAt": ask.asked_at,
                        "item": item.reference(),
                    })
                })
                .collect::<Vec<_>>()
        })
        .collect())
}

/// The thread's own `needs-you done` / `drop`: settles its ask on the coordinator (done, or
/// withdrawn for a drop). Returns the item's reference.
pub(crate) fn settle_for_thread(
    db: &Connection,
    thread: &ThreadRecord,
    tag: &str,
    withdraw: bool,
) -> Result<Option<String>, DomainStateError> {
    let open = list_for_thread(db, thread)?;
    let Some(row) = open.iter().find(|row| {
        row["tag"]
            .as_str()
            .is_some_and(|own| own.eq_ignore_ascii_case(tag))
    }) else {
        return Ok(None);
    };
    let reference = row["item"].as_str().unwrap_or_default().to_string();
    let coordinator = thread.coordinator_key();
    let mut params = Map::new();
    params.insert("op".into(), json!("settle"));
    params.insert("item".into(), json!(reference));
    params.insert("ask".into(), row["tag"].clone());
    params.insert("withdraw".into(), json!(withdraw));
    handle_work_request(
        db,
        &coordinator,
        &crate::coordinators::cached_thread_rows(&coordinator),
        &params,
        0,
        &Default::default(),
    )?;
    Ok(Some(reference))
}

/// An open ask of the coordinator `coordinator` that came from a thread, before the user's answer
/// (`answer`, `reply` or `cancel` on `/api/coordinatorBoard` or `/api/coordinatorWork`) settles it.
pub(crate) struct ThreadAsk {
    coordinator: SessionKey,
    item_ref: String,
    thread: SessionKey,
    tag: String,
    title: String,
}

impl ThreadAsk {
    pub(crate) fn coordinator(&self) -> &SessionKey {
        &self.coordinator
    }

    pub(crate) fn thread(&self) -> &SessionKey {
        &self.thread
    }

    pub(crate) fn tag(&self) -> &str {
        &self.tag
    }

    pub(crate) fn item_ref(&self) -> &str {
        &self.item_ref
    }
}

/// The thread ask an answer request names, if it is one and still open.
pub(crate) fn thread_ask_of(
    db: &Connection,
    endpoint_path: &str,
    params: &Map<String, Value>,
) -> Option<ThreadAsk> {
    if !matches!(
        endpoint_path,
        "/api/coordinatorBoard" | "/api/coordinatorWork"
    ) {
        return None;
    }
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    if !matches!(text("op"), "answer" | "reply" | "cancel") || text("ask").is_empty() {
        return None;
    }
    let coordinator = (text("projectId").to_string(), text("sessionId").to_string());
    let number = crate::coordinators::item_number_of(text("item"))?;
    let items = list_work_items(db, &coordinator).ok()?;
    let item = items.iter().find(|item| item.number == number)?;
    let ask = item
        .asks
        .iter()
        .find(|ask| ask.is_open() && ask.tag.eq_ignore_ascii_case(text("ask")))?;
    let from = ask.from_thread.as_ref()?;
    Some(ThreadAsk {
        coordinator,
        item_ref: item.reference(),
        thread: (from.project_id.clone(), from.session_id.clone()),
        tag: ask.tag.clone(),
        title: ask.text.clone(),
    })
}

/// After the answer request went through: routes the user's answer directly to the worker thread
/// that asked (`"Q61: Done"`) without waking its coordinator, reopening the thread when it was
/// already resolved (matching Live page answers in `visual_pages/delivery.rs`), and recording a
/// passive digest note and echo-suppression token on the coordinator. A dismiss (`cancel`) stays
/// silent for both coordinator and worker thread (`session_chat_dismissed::record`) without
/// reopening it. Returns `Some((thread_key, reopened))` when the answer was forwarded to a
/// deliverable worker thread (GitHub #1499, Q1064 `reopen-and-keep-open`).
pub(crate) fn forward_answer(
    db: &Connection,
    repository: &crate::domain::DomainRepository<'_>,
    ask: &ThreadAsk,
    params: &Map<String, Value>,
) -> Option<(SessionKey, bool)> {
    let record = crate::coordinators::read_thread(db, &ask.thread.0, &ask.thread.1)
        .ok()
        .flatten()?;
    // A deleted session or cleaned-up worktree cannot take messages; fall back to the coordinator
    // the same way Live page answers do (`visual_pages/thread_answers.rs`).
    let session = repository
        .get_session(&ask.thread.0, &ask.thread.1)
        .ok()
        .flatten()?;
    if crate::work_mode::cleaned_thread_wake_refusal(&session).is_some() {
        return None;
    }
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    if text("op") == "cancel" {
        // Silent dismiss for the worker thread too: delivered on its next message instead of waking
        // or reopening it.
        crate::session_chat_dismissed::record(
            db,
            &ask.thread.0,
            &ask.thread.1,
            &format!("{} \"{}\"", ask.tag, ask.title),
        );
        return None;
    }
    let answer = text("answer").trim();
    if answer.is_empty() {
        return None;
    }
    let now_ms = chrono::Utc::now().timestamp_millis();
    let reopen_plan = if record.is_resolved() {
        crate::coordinators::prepare_reopen(db, repository, &ask.thread, now_ms, |_| true)
            .ok()
            .flatten()
    } else {
        None
    };
    let message = format!("{}: {answer}", ask.tag);
    // CDXC:Coordinators 2026-12-24 WHY: a closed session's queued rows wait until someone opens it
    // (scheduler.rs `not_running_head`), so the answer to a worker that closed would never arrive.
    // Held as a startup send, it wakes the session.
    let wakes = crate::presentation::effective_lifecycle_state(&session) != "running";
    crate::session_chat_queue::enqueue_session_chat_prompt(
        db,
        &ask.thread.0,
        &ask.thread.1,
        &message,
        wakes,
    )
    .ok()?;
    let reopened = reopen_plan.is_some_and(|plan| {
        crate::coordinators::apply_reopen(db, repository, &plan, Some((&message, None, now_ms)))
            .unwrap_or(false)
    });
    crate::coordinators::record_forwarded_ask_echo(
        &ask.coordinator,
        &ask.item_ref,
        &ask.tag,
        answer,
    );
    let reopened_note = if reopened { ", which it reopened" } else { "" };
    crate::coordinators::record_coordinator_digest(
        db,
        &ask.coordinator,
        &format!(
            "User answered {} {} (\"{answer}\"), routed directly to thread {}{reopened_note}",
            ask.item_ref, ask.tag, ask.thread.1
        ),
    );
    Some((ask.thread.clone(), reopened))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answering_what_a_closed_worker_left_opens_and_wakes_it() {
        let mut db = Connection::open_in_memory().unwrap();
        crate::storage::run_gxserver_migrations(&mut db).unwrap();
        let repository = DomainRepository::new(&db, "S1t");
        let project = repository
            .create_project(
                json!({ "name": "Shop", "path": std::env::temp_dir() })
                    .as_object()
                    .unwrap(),
            )
            .unwrap()["projectId"]
            .as_str()
            .unwrap()
            .to_string();
        let session = || {
            repository
                .create_session(
                    json!({ "agentId": "claude", "kind": "agent", "projectId": project, "title": "Coat photos" })
                        .as_object()
                        .unwrap(),
                    false,
                )
                .unwrap()["sessionId"]
                .as_str()
                .unwrap()
                .to_string()
        };
        let (coordinator, worker) = (session(), session());
        db.execute(
            "INSERT INTO coordinators (projectId, sessionId, createdAt, updatedAt) VALUES (?1, ?2, 'x', 'x')",
            [&project, &coordinator],
        )
        .unwrap();
        crate::coordinators::link_thread(&db, &project, &worker, &project, &coordinator, "task")
            .unwrap();
        crate::coordinators::set_thread_resolved(&db, &project, &worker, true).unwrap();
        let coordinator = (project.clone(), coordinator);
        let thread = WorkThread {
            server_id: String::new(),
            project_id: project.clone(),
            session_id: worker.clone(),
        };
        let tag = add_left_over_ask(
            &db,
            &coordinator,
            &thread,
            "Coat photos",
            "Are the three coat photos sharp enough?",
            "The blue one was taken in low light.",
        )
        .unwrap();
        db.execute(
            "UPDATE sessions SET lifecycleState = 'stopped' WHERE sessionId = ?1",
            [&worker],
        )
        .unwrap();

        let item = list_work_items(&db, &coordinator)
            .unwrap()
            .into_iter()
            .find(|item| item.asks.iter().any(|ask| ask.tag == tag && ask.is_open()))
            .expect("the question is open on a line of work");
        let params = json!({
            "op": "answer", "projectId": coordinator.0, "sessionId": coordinator.1,
            "item": item.reference(), "ask": tag, "answer": "Yes, keep them",
        });
        let params = params.as_object().unwrap();
        let ask = thread_ask_of(&db, "/api/coordinatorWork", params).expect("the worker's own");
        let forwarded = forward_answer(&db, &repository, &ask, params);

        assert_eq!(forwarded, Some(((project.clone(), worker.clone()), true)));
        let queue = crate::session_chat_queue::read_session_chat_queue_snapshot_with(
            &db, &project, &worker,
        );
        let head = queue.deliverable_head().expect("the answer waits for it");
        assert_eq!(head.text, format!("{tag}: Yes, keep them"));
        assert!(head.startup_send, "it wakes a closed session");
    }
}
