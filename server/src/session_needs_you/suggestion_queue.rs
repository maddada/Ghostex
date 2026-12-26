//! Queue it on a suggestion: it leaves the Inbox at once and waits with the others the user queued,
//! and all of them go to the agent as one message.
//!
//! CDXC:Coordinators 2026-12-26 DECISION:
//! User, of a suggestion's Do it: "please for these ones let's please say 'Queue it' instead of Do
//! it so it doesn't go to agent right away instead it's queued so i can click queue it on a bunch
//! of these fine". So a click never wakes or interrupts the agent. The queued ones are one line in
//! the Inbox, where each can be taken back and Send now sends them all, and they go by themselves
//! once the user has queued none for a minute and the agent is not in the middle of a turn.
//! Supersedes the 2026-12-07 Do it, which sent each one at once.
//!
//! CDXC:Coordinators 2026-12-26 WHY:
//! The chat box's own queue (session_chat_queue.rs) can't hold these: it sends every row as a
//! message of its own as soon as the agent is idle. Here they wait on their own cards (`queuedAt`),
//! so a restart keeps them, and they leave the queue in the same write that saves the one message,
//! so none can go twice. That message then travels as any answer does (suggestion_answers.rs).

use std::{
    collections::HashSet,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use serde_json::{json, Map, Value};
use tokio::sync::Notify;

use super::api::{bad, changed, session_of};
use super::store::{self, AnswerDelivery, NeedsYouRecord, StatusNote, RUNTIME_KEY};
use super::suggestion_answers::{self, about, found_by};
use crate::coordinators::SessionKey;
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;

pub(super) const REQUEST_PREFIX: &str = "suggestion-queue-";
/// They go this long after the last one the user queued.
const QUIET_SECONDS: i64 = 60;
/// How often a busy agent is looked at again, should the end of its turn go unnoticed.
const BUSY_CHECK: Duration = Duration::from_secs(30);
/// What a queued card's answer reads, and once it went.
pub(super) const QUEUED: &str = "Queued";
const SENT: &str = "Sent";
/// How much one message says about its suggestions, all together and at most for one.
const MAX_MESSAGE_CHARS: usize = 30_000;
const MAX_ONE_CHARS: usize = 4_000;
/// How the message starts, with one and with several.
const ONE_QUEUED: &str = "The user queued a suggestion for you to do.";
const SEVERAL_QUEUED: &str = " suggestions for you to do. ";
/// The longest list of titles a coordinator keeps as the user's request.
const MAX_REQUEST_CHARS: usize = 4_000;

/// The queued ones of `record`, the first one queued first.
fn queued(record: &NeedsYouRecord) -> Vec<&StatusNote> {
    let mut notes: Vec<&StatusNote> = (record.statuses.iter())
        .filter(|note| note.is_queued())
        .collect();
    notes.sort_by(|left, right| left.queued_at.cmp(&right.queued_at));
    notes
}

/// The message with all of `notes`, for the agent of chat `owner`.
fn message(notes: &[&StatusNote], owner: &str, coordinator: bool) -> String {
    let most = (MAX_MESSAGE_CHARS / notes.len().max(1)).min(MAX_ONE_CHARS);
    let one = |note: &StatusNote| {
        let detail: String = note.whole_detail().chars().take(most).collect();
        let mut words = about(note);
        if !detail.is_empty() {
            words.push_str(&format!("\n\n{detail}"));
        }
        words + &found_by(note, owner)
    };
    if let [note] = notes {
        let item = if coordinator {
            " It gets its own work item."
        } else {
            ""
        };
        return format!("{ONE_QUEUED}{item}\n\n{}", one(note));
    }
    let how = if coordinator {
        "Each one gets its own work item. Group what belongs together, use one thread for things in the same place, and start them in a sensible order."
    } else {
        "Do together what belongs together, in a sensible order."
    };
    let list: Vec<String> = (notes.iter().enumerate())
        .map(|(index, note)| format!("## {}. {}", index + 1, one(note)))
        .collect();
    format!(
        "The user queued {}{SEVERAL_QUEUED}{how}\n\n{}",
        notes.len(),
        list.join("\n\n")
    )
}

/// The queue's message as the request a coordinator keeps: what the user queued, every title in its
/// quotes, by which a suggestion knows the work it became (`came_from` in suggestion_pool.rs).
/// Kept as the message starts, only the first of many would be named. `None` for another message.
pub(crate) fn queued_request(message: &str) -> Option<String> {
    let mut lines = message.lines();
    let first = lines.next()?;
    let titles: Vec<&str> = if first.starts_with(ONE_QUEUED) {
        lines
            .find(|line| line.starts_with('"'))
            .into_iter()
            .collect()
    } else if first.starts_with("The user queued ") && first.contains(SEVERAL_QUEUED) {
        // A suggestion's own words can have headings too, so only the next number counts.
        lines.fold(Vec::new(), |mut titles, line| {
            let next = format!("## {}. ", titles.len() + 1);
            titles.extend(
                line.strip_prefix(&next)
                    .filter(|title| title.starts_with('"')),
            );
            titles
        })
    } else {
        return None;
    };
    let mut words = String::from("Queued suggestions: ");
    for (index, title) in titles.iter().enumerate() {
        if words.chars().count() + title.chars().count() > MAX_REQUEST_CHARS {
            words.push_str(&format!(" and {} more", titles.len() - index));
            break;
        }
        words.push_str(if index > 0 { ", " } else { "" });
        words.push_str(title);
    }
    (!titles.is_empty()).then_some(words)
}

/// Takes everything out of the queue into one message, saved with the first of them. Returns that
/// one's id, or `None` when nothing waits.
fn take_all(record: &mut NeedsYouRecord, owner: &str, coordinator: bool) -> Option<String> {
    let notes = queued(record);
    let ids: Vec<String> = notes.iter().map(|note| note.id.clone()).collect();
    let (first, others) = ids.split_first()?;
    let delivery = AnswerDelivery {
        message: message(&notes, owner, coordinator),
        // One taken back and queued again is a new message.
        request_id: format!(
            "{REQUEST_PREFIX}{}-{first}-{}",
            owner.replace(':', "-"),
            chrono::Utc::now().timestamp_millis()
        ),
        others: others.to_vec(),
        ..AnswerDelivery::default()
    };
    for note in (record.statuses.iter_mut()).filter(|note| note.is_queued()) {
        note.queued_at.clear();
        note.answer = SENT.to_string();
        if note.id == *first {
            note.answer_delivery = Some(delivery.clone());
        }
    }
    Some(first.clone())
}

enum Next {
    /// Nothing is queued.
    Done,
    Wait(Duration),
    Busy,
}

/// Whether the agent is in the middle of a turn, also while an approval or a question of its own
/// holds it up (a session then reads as waiting on the user, not as working).
fn mid_turn(session: &Value, key: &SessionKey) -> bool {
    crate::session_chat_follower::session_chat_hook_working(session)
        || crate::connectors::waiting_connector_card(session).is_some()
        || crate::media::waiting_media_card(session).is_some()
        || crate::session_chat_send::transcript_pending_question_prompt(session).is_some()
        || crate::acp::channel::channel_state(&key.0, &key.1)
            .is_some_and(|state| state["pendingPermissionCount"].as_u64().unwrap_or(0) > 0)
}

/// The seconds left of the quiet minute after `last` was queued. A clock that was set back never
/// makes it longer.
fn quiet_left(last: &str) -> i64 {
    let since = chrono::DateTime::parse_from_rfc3339(last).map_or(QUIET_SECONDS, |last| {
        chrono::Utc::now().signed_duration_since(last).num_seconds()
    });
    (QUIET_SECONDS - since).clamp(0, QUIET_SECONDS)
}

/// Sends what `key` has queued if it is time (`now`: the user's Send now, whatever the agent does).
fn send_if_due(state: &AppState, key: &SessionKey, now: bool) -> Next {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return Next::Wait(BUSY_CHECK);
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    if !now {
        let Ok(session) = session_of(&repository, &key.0, &key.1) else {
            return Next::Done;
        };
        let record = NeedsYouRecord::of(&session);
        let Some(last) = queued(&record).last().map(|note| note.queued_at.clone()) else {
            return Next::Done;
        };
        let left = quiet_left(&last);
        if left > 0 {
            return Next::Wait(Duration::from_secs(left as u64));
        }
        // Asks the agent's own channel, so it stands before the lock.
        if mid_turn(&session, key) {
            return Next::Busy;
        }
    }
    let _lock = store::write_lock();
    let Ok(session) = session_of(&repository, &key.0, &key.1) else {
        return Next::Done;
    };
    let mut record = NeedsYouRecord::of(&session);
    let Some(last) = queued(&record).last().map(|note| note.queued_at.clone()) else {
        return Next::Done;
    };
    // The user queued another meanwhile.
    let left = if now { 0 } else { quiet_left(&last) };
    if left > 0 {
        return Next::Wait(Duration::from_secs(left as u64));
    }
    let coordinator = crate::coordinators::read_coordinator(&db, &key.0, &key.1)
        .is_ok_and(|coordinator| coordinator.is_some());
    let Some(first) = take_all(&mut record, &format!("{}:{}", key.0, key.1), coordinator) else {
        return Next::Done;
    };
    if store::write(&db, &key.0, &key.1, &record).is_err() {
        return Next::Wait(BUSY_CHECK);
    }
    changed(state, &db, &repository, &key.0, &key.1, &record);
    suggestion_answers::start(key.0.clone(), key.1.clone(), first);
    Next::Done
}

fn turn_end() -> &'static Notify {
    static TURN_END: OnceLock<Notify> = OnceLock::new();
    TURN_END.get_or_init(Notify::new)
}

/// A turn ended somewhere: what waited for it can go.
pub(super) fn turn_ended() {
    turn_end().notify_waiters();
}

fn waiting() -> std::sync::MutexGuard<'static, HashSet<SessionKey>> {
    static WAITING: OnceLock<Mutex<HashSet<SessionKey>>> = OnceLock::new();
    WAITING
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Sends what `key` has queued once it is time. One task per chat does the waiting.
pub(super) fn send_later(key: SessionKey) {
    if !waiting().insert(key.clone()) {
        return;
    }
    suggestion_answers::spawn(move |state| async move {
        loop {
            let (looking, of) = (state.clone(), key.clone());
            let next = tokio::task::spawn_blocking(move || {
                let next = send_if_due(&looking, &of, false);
                if matches!(next, Next::Done) {
                    waiting().remove(&of);
                    // One queued just before that line saw a task still waiting.
                    if matches!(
                        send_if_due(&looking, &of, false),
                        Next::Wait(_) | Next::Busy
                    ) && waiting().insert(of)
                    {
                        return Next::Wait(Duration::from_secs(1));
                    }
                }
                next
            })
            .await
            .unwrap_or(Next::Wait(BUSY_CHECK));
            match next {
                Next::Done => return,
                Next::Wait(time) => tokio::time::sleep(time).await,
                Next::Busy => {
                    let _ = tokio::time::timeout(BUSY_CHECK, turn_end().notified()).await;
                }
            }
        }
    });
}

/// `op: "sendQueued"`: the user's Send now.
pub(super) fn send_now(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let of = |key: &str| {
        (params.get(key).and_then(Value::as_str))
            .unwrap_or_default()
            .to_string()
    };
    let key = (of("projectId"), of("sessionId"));
    match send_if_due(state, &key, true) {
        Next::Wait(_) => Err(bad("The queued suggestions could not be sent. Try again.")),
        // Nothing queued any more: they went by themselves meanwhile.
        _ => Ok(json!({ "sent": true })),
    }
}

/// The message with `ids` never reached the agent: they are open suggestions again.
pub(super) fn bring_back(record: &mut NeedsYouRecord, ids: &[String]) {
    for id in ids {
        record.set_status_seen(id, None, "");
    }
}

/// At gxserver start: the chats with something queued.
pub(super) fn resume(state: &Arc<AppState>) {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let Ok(mut statement) = db.prepare(&format!(
        "SELECT projectId, sessionId FROM sessions WHERE instr(json_extract(runtimeSettingsJson, '$.{RUNTIME_KEY}'), '\"queuedAt\":') > 0"
    )) else {
        return;
    };
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    });
    for key in rows.into_iter().flatten().flatten() {
        send_later(key);
    }
}
