//! Queue it on a suggestion: it leaves the Inbox at once and waits in the chat's own queue, at the
//! chat box, in one entry with the others the user queued. The entry goes to the agent as one
//! message.
//!
//! CDXC:Coordinators 2026-12-27 DECISION:
//! User, who found what they had queued as a "Queued" section at the top of the Inbox: "when i
//! click queue on a suggestino it's putting it here in top of inbox? that's weird why not put it in
//! the chatbox?" So queued suggestions wait where every queued message of the chat waits, with the
//! same look and buttons, and never as text typed into the chat box. The user's own queued messages
//! are never held up by them or mixed with them. A click still never wakes or interrupts the agent
//! (user, 2026-12-26: "it doesn't go to agent right away instead it's queued so i can click queue
//! it on a bunch of these fine"): the entry goes a minute after the last one the user queued, once
//! the agent is not in the middle of a turn. Supersedes the 2026-12-26 line in the Inbox.
//!
//! CDXC:Coordinators 2026-12-27 WHY:
//! What is queued is kept on the suggestions (`queuedAt`, `queuedIn`), and an entry
//! (session_chat_queue_suggestions.rs) is only what the chat's queue shows and sends of it. Every
//! write of the record brings the entries in line ([`with_entries`]), in one transaction, so there
//! is one place to change and the two never disagree. A suggestion whose entry is gone was not
//! sent (sending marks it in the same transaction), so it is open again and never goes twice.

use ghostex_gx_protocol::suggestion_types;
use rusqlite::Connection;
use serde_json::{Map, Value};

use super::api::{changed, session_of};
use super::store::{self, NeedsYouRecord, StatusNote, RUNTIME_KEY};
use super::suggestion_answers::{self, about, found_by};
use crate::domain::{DomainRepository, DomainStateError};
use crate::paths::GxserverPaths;
use crate::session_chat_queue::{read_prompt, with_write_tx, SessionChatQueuedPrompt};
use crate::session_chat_queue_suggestions::{
    add_entry, read_entries, set_entry, Entry, EntryRow, QueuedSuggestion,
};

/// The request id of the message an older gxserver sent the queued ones with (suggestion_answers.rs
/// brings them back should it never arrive).
pub(super) const REQUEST_PREFIX: &str = "suggestion-queue-";
/// What a queued card's answer reads, and once it left the queue for the agent or the chat box.
pub(super) const QUEUED: &str = suggestion_types::QUEUED;
const SENT: &str = "Sent";
const IN_CHAT_BOX: &str = "In the chat box";
/// How much one message says about its suggestions, all together and at most for one.
const MAX_MESSAGE_CHARS: usize = 30_000;
const MAX_ONE_CHARS: usize = 4_000;
const MIN_ONE_CHARS: usize = 500;
/// How the message starts, with one and with several.
const ONE_QUEUED: &str = "The user queued a suggestion for you to do.";
const SEVERAL_QUEUED: &str = " suggestions for you to do. ";
/// The longest list of titles a coordinator keeps as the user's request.
const MAX_REQUEST_CHARS: usize = 4_000;

type Chat<'a> = (&'a str, &'a str);

/// The message with all of `notes`, for the agent of chat `owner`.
fn message(notes: &[&StatusNote], owner: &str, coordinator: bool) -> String {
    // The user's own comments always go whole; the suggestions share what is left.
    let comments: usize = notes.iter().map(|note| note.comment.chars().count()).sum();
    let most = (MAX_MESSAGE_CHARS.saturating_sub(comments) / notes.len().max(1))
        .clamp(MIN_ONE_CHARS, MAX_ONE_CHARS);
    let one = |note: &StatusNote| {
        let detail: String = note.whole_detail().chars().take(most).collect();
        let mut words = about(note);
        if !detail.is_empty() {
            words.push_str(&format!("\n\n{detail}"));
        }
        words.push_str(&found_by(note, owner));
        if !note.comment.is_empty() {
            words.push_str(&format!(
                "\n\n{}\n{}",
                suggestion_types::COMMENT_LINE,
                note.comment
            ));
        }
        words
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

/// `record` with every queued suggestion in an entry of the chat's queue, and the entries as they
/// read with it. `None` when nothing is queued in this chat. Runs inside the record's own write.
pub(super) fn with_entries(
    db: &Connection,
    chat: Chat<'_>,
    record: &NeedsYouRecord,
) -> Result<Option<NeedsYouRecord>, DomainStateError> {
    let (project_id, session_id) = chat;
    let rows = read_entries(db, project_id, session_id)?;
    if rows.is_empty() && !record.statuses.iter().any(StatusNote::is_queued) {
        return Ok(None);
    }
    let mut record = record.clone();
    let gone: Vec<String> = (record.statuses.iter())
        .filter(|note| note.is_queued() && !note.queued_in.is_empty())
        .filter(|note| !rows.iter().any(|row| row.id == note.queued_in))
        .map(|note| note.id.clone())
        .collect();
    for id in gone {
        record.set_status_seen(&id, None, "");
    }
    let coordinator = crate::coordinators::read_coordinator(db, project_id, session_id)
        .is_ok_and(|coordinator| coordinator.is_some());
    let owner = format!("{project_id}:{session_id}");
    let written = |record: &NeedsYouRecord, id: &str| {
        let notes = in_entry(record, id);
        let text = (!notes.is_empty()).then(|| message(&notes, &owner, coordinator));
        (text.unwrap_or_default(), entry_of(&notes))
    };
    if in_entry(&record, "").is_empty() {
        for row in &rows {
            let (text, entry) = written(&record, &row.id);
            set_entry(db, project_id, session_id, row, &text, &entry)?;
        }
        return Ok(Some(record));
    }
    let open = rows.iter().find(|row| row.takes_more());
    let id = match open {
        Some(row) => row.id.clone(),
        None => {
            let (text, entry) = written(&record, "");
            add_entry(db, project_id, session_id, &text, &entry)?
        }
    };
    for note in record.statuses.iter_mut() {
        if note.is_queued() && note.queued_in.is_empty() {
            note.queued_in = id.clone();
        }
    }
    for row in &rows {
        let (text, entry) = written(&record, &row.id);
        set_entry(db, project_id, session_id, row, &text, &entry)?;
    }
    Ok(Some(record))
}

/// The queued suggestions of entry `id` (`""`: those not in one yet), the first one queued first.
fn in_entry<'a>(record: &'a NeedsYouRecord, id: &str) -> Vec<&'a StatusNote> {
    let mut notes: Vec<&StatusNote> = (record.statuses.iter())
        .filter(|note| note.is_queued() && note.queued_in == id)
        .collect();
    notes.sort_by(|left, right| left.queued_at.cmp(&right.queued_at));
    notes
}

fn entry_of(notes: &[&StatusNote]) -> Entry {
    Entry {
        last_queued_at: notes
            .last()
            .map(|note| note.queued_at.clone())
            .unwrap_or_default(),
        items: (notes.iter())
            .map(|note| QueuedSuggestion {
                id: note.id.clone(),
                title: note.plain_title().to_string(),
                suggestion_type: note.suggestion_type.clone(),
                comment: note.comment.clone(),
            })
            .collect(),
    }
}

/// Whether the entry `note` waits in is on its way to the agent right now.
pub(super) fn is_going(db: &Connection, chat: Chat<'_>, note: &StatusNote) -> bool {
    read_entries(db, chat.0, chat.1).is_ok_and(|rows| {
        (rows.iter()).any(|row: &EntryRow| row.id == note.queued_in && row.is_going())
    })
}

/// How an entry leaves the queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EntryLeaves {
    /// The user took it back: its suggestions are in the Inbox again.
    TakenBack,
    /// Edit: its words are in the chat box now.
    Edited,
    /// The agent has it.
    Sent,
}

impl EntryLeaves {
    /// What `/api/removeSessionChatQueuedPrompt` asks for. An older client's Edit says nothing of
    /// it: its words are in the chat box and its suggestions back in the Inbox, so none is lost.
    pub(crate) fn of(params: &Map<String, Value>) -> Self {
        let says = |key: &str| params.get(key).and_then(Value::as_bool) == Some(true);
        if says("delivered") {
            Self::Sent
        } else if says("edit") {
            Self::Edited
        } else {
            Self::TakenBack
        }
    }
}

/// Settles the suggestions of entry `prompt_id` and takes it out of the queue. The caller holds
/// [`store::write_lock`], taken before the transaction it may be in.
pub(crate) fn settle_entry(
    db: &Connection,
    chat: Chat<'_>,
    prompt_id: &str,
    how: EntryLeaves,
) -> Result<(), DomainStateError> {
    let session = session_of(&DomainRepository::new(db, ""), chat.0, chat.1)?;
    let mut record = NeedsYouRecord::of(&session);
    let ids: Vec<String> = (in_entry(&record, prompt_id).iter())
        .map(|note| note.id.clone())
        .collect();
    if how == EntryLeaves::TakenBack {
        bring_back(&mut record, &ids);
    } else {
        for note in (record.statuses.iter_mut()).filter(|note| ids.contains(&note.id)) {
            note.queued_at.clear();
            note.queued_in.clear();
            note.answer = match how {
                EntryLeaves::Edited => IN_CHAT_BOX.to_string(),
                _ => SENT.to_string(),
            };
        }
    }
    store::write(db, chat.0, chat.1, &record).map(|_| ())
}

/// `/api/removeSessionChatQueuedPrompt` on an entry. Answers with the row it was.
pub(crate) fn remove_queued_entry(
    db: &Connection,
    server_id: &str,
    chat: Chat<'_>,
    prompt_id: &str,
    how: EntryLeaves,
) -> Result<SessionChatQueuedPrompt, DomainStateError> {
    let row = {
        let _lock = store::write_lock();
        with_write_tx(db, |db| {
            let row = read_prompt(db, chat.0, chat.1, prompt_id)?;
            if row.state == crate::session_chat_queue::SESSION_CHAT_QUEUE_STATE_SENDING {
                return Err(super::api::bad(
                    "This message is going to the agent now, so it can't be changed.",
                ));
            }
            settle_entry(db, chat, prompt_id, how)?;
            Ok(row)
        })?
    };
    entry_left(db, server_id, chat);
    Ok(row)
}

/// Tells every client that the chat's Inbox changed with its queue.
pub(crate) fn entry_left(db: &Connection, server_id: &str, chat: Chat<'_>) {
    let Some(state) = suggestion_answers::app_state() else {
        return;
    };
    let repository = DomainRepository::new(db, server_id);
    if let Ok(session) = session_of(&repository, chat.0, chat.1) {
        let record = NeedsYouRecord::of(&session);
        changed(&state, db, &repository, chat.0, chat.1, &record);
    }
}

/// Entry `prompt_id` moved from chat `from` to chat `to` with its queue (a coordinator's handoff):
/// its suggestions follow it, as `to`'s own. Inside the handoff's transaction, whose caller holds
/// [`store::write_lock`].
pub(crate) fn follow_entry(
    db: &Connection,
    from: Chat<'_>,
    to: Chat<'_>,
    prompt_id: &str,
) -> Result<(), DomainStateError> {
    let repository = DomainRepository::new(db, "");
    let mut left = NeedsYouRecord::of(&session_of(&repository, from.0, from.1)?);
    let mut joined = NeedsYouRecord::of(&session_of(&repository, to.0, to.1)?);
    let (moved, stays): (Vec<StatusNote>, Vec<StatusNote>) = std::mem::take(&mut left.statuses)
        .into_iter()
        .partition(|note| note.is_queued() && note.queued_in == prompt_id);
    left.statuses = stays;
    for mut note in moved {
        joined.status_last += 1;
        note.id = format!("S{}", joined.status_last);
        joined.statuses.push(note);
    }
    store::write(db, from.0, from.1, &left)?;
    store::write(db, to.0, to.1, &joined).map(|_| ())
}

/// `ids` are open suggestions again, in their old place.
pub(super) fn bring_back(record: &mut NeedsYouRecord, ids: &[String]) {
    for id in ids {
        record.set_status_seen(id, None, "");
    }
}

/// At gxserver start: what an older gxserver queued on the suggestions alone gets its entry.
pub(super) fn resume(paths: &GxserverPaths, server_id: &str) {
    let Ok(db) = crate::storage::open_gxserver_database(paths) else {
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
    let repository = DomainRepository::new(&db, server_id);
    for (project_id, session_id) in rows.into_iter().flatten().flatten() {
        let _lock = store::write_lock();
        if let Ok(session) = session_of(&repository, &project_id, &session_id) {
            let _ = store::write(&db, &project_id, &session_id, &NeedsYouRecord::of(&session));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ghostex_gx_chat_core::transcript::card_reply;

    fn queued(id: &str, title: &str, detail: &str, comment: &str) -> StatusNote {
        StatusNote {
            id: id.into(),
            title: title.into(),
            detail: detail.into(),
            comment: comment.into(),
            ..StatusNote::default()
        }
    }

    /// Words the user wrote to go with a suggestion reach the agent whole and beside their own
    /// suggestion, also next to very long ones, and the chat shows them back as the user's words.
    #[test]
    fn a_comment_goes_whole_with_its_suggestion() {
        let long = "Only on the timetable page. ".repeat(900);
        let long = long.trim();
        let detail = "The table is wide. ".repeat(500);
        let first = queued("S1", "Shorten the table", &detail, long);
        let second = queued("S2", "Say when a ferry is late", &detail, "");
        let third = queued(
            "S3",
            "Fix the clock",
            "",
            "Use the harbor's time.\n\nNot mine.",
        );

        let one = message(&[&first], "", false);
        assert!(one.ends_with(&format!("{}\n{long}", suggestion_types::COMMENT_LINE)));
        assert_eq!(card_reply::read(&one).expect("one suggestion").note, long);

        let all = message(&[&first, &second, &third], "", false);
        assert!(all.contains(long));
        let shown = card_reply::read(&all).expect("three suggestions").note;
        assert_eq!(
            shown,
            format!(
                "Shorten the table: {long}\n\nFix the clock: Use the harbor's time.\n\nNot mine."
            )
        );
    }
}
