//! Queue it on a suggestion: it leaves the Inbox at once and waits in the chat's own queue, at the
//! chat box, as a queued message of its own.
//!
//! CDXC:Coordinators 2026-12-29 DECISION:
//! User, who had queued one: "when i click queue on a suggestion it gets added here but i can't do any of these actions here ... also keep in mind we should just queue these regularly not send 5 together it's best to send each one separate". So each suggestion is one row of the queue, with the queue's own buttons from the first moment, and they go out one after the other as any queued message does: one for each time the agent stops, in the queue's order. Queue all makes one row for each. Supersedes 2026-12-27, where all of them waited in one entry that went a minute after the last one, behind the user's own queued messages. What stays of 2026-12-26 and 2026-12-27: they wait at the chat box ("why not put it in the chatbox?"), never as text typed into it and never mixed into the user's own message, and a click never interrupts a running turn.
//!
//! CDXC:Coordinators 2026-12-27 WHY:
//! What is queued is kept on the suggestions (`queuedAt`, `queuedIn`), and a row
//! (session_chat_queue_suggestions.rs) is only what the chat's queue shows and sends of it. Every
//! write of the record brings the rows in line ([`with_entries`]), in one transaction, so there
//! is one place to change and the two never disagree. A suggestion whose row is gone was not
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
    add_entry, chats_with_shared_rows, put_behind, read_entries, set_entry, Entry, EntryRow,
    QueuedSuggestion, MAX_UNDO_MS,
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
/// How the message starts, with one and with the several of a row an older gxserver already tried
/// to send.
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

/// `record` with every queued suggestion in a row of its own in the chat's queue, and the rows as
/// they read with it. `None` when nothing is queued in this chat. Runs inside the record's own write.
///
/// CDXC:Coordinators 2026-12-29 WHY:
/// A gxserver from before put several suggestions in one row. The first keeps that row and the others get theirs right behind it, so their place, their order and a Pause stay. A row that was ever on its way stays whole: the agent may have it, and only its own delivery can tell (`can_be_split`).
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
    let own_row = |note: &StatusNote| {
        let text = message(&[note], &owner, coordinator);
        let entry = entry_of(&[note]);
        add_entry(db, project_id, session_id, &text, &entry, note.queue_paused)
    };
    for row in &rows {
        let more: Vec<String> = (in_entry(&record, &row.id).iter().skip(1))
            .map(|note| note.id.clone())
            .collect();
        if more.is_empty() || !row.can_be_split(db, project_id, session_id)? {
            continue;
        }
        let mut last = row.id.clone();
        for id in &more {
            let Some(note) = note_mut(&mut record, id) else {
                continue;
            };
            note.queued_in = own_row(note)?;
            put_behind(db, project_id, session_id, &note.queued_in, &last)?;
            last = note.queued_in.clone();
        }
    }
    let new: Vec<String> = (in_entry(&record, "").iter())
        .map(|note| note.id.clone())
        .collect();
    for id in &new {
        if let Some(note) = note_mut(&mut record, id) {
            note.queued_in = own_row(note)?;
        }
    }
    for row in &rows {
        let notes = in_entry(&record, &row.id);
        let text = (!notes.is_empty()).then(|| message(&notes, &owner, coordinator));
        let text = text.unwrap_or_default();
        set_entry(db, project_id, session_id, row, &text, &entry_of(&notes))?;
    }
    Ok(Some(record))
}

fn note_mut<'a>(record: &'a mut NeedsYouRecord, id: &str) -> Option<&'a mut StatusNote> {
    record.statuses.iter_mut().find(|note| note.id == id)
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
        hold_until: (notes.first())
            .map(|note| note.hold_until.clone())
            .unwrap_or_default(),
        edited: false,
    }
}

/// Until when a row whose Undo is offered for `ms` waits; empty for one without.
pub(super) fn held_for(ms: i64) -> String {
    if ms <= 0 {
        return String::new();
    }
    let until = chrono::Utc::now() + chrono::Duration::milliseconds(ms.min(MAX_UNDO_MS));
    until.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Adds the chat's queue as it is now to `answer`, as every other call on the queue answers.
///
/// CDXC:Coordinators 2026-12-29 WHY:
/// The app drew a queued suggestion from the chat's next frame alone. That frame can come late or not at all (a chat on another computer), and until then the row stood there with a spinner and dead buttons.
pub(super) fn with_queue(answer: &mut Value, db: &Connection, chat: Chat<'_>) {
    let queue = crate::session_chat_queue::queue_answer(db, chat.0, chat.1);
    if let (Some(answer), Ok(queue)) = (answer.as_object_mut(), queue) {
        answer.extend(queue);
    }
}

/// Whether `text` can be a suggestion's own message, so that a send looks for one.
pub(crate) fn names_queued_suggestion(text: &str) -> bool {
    title_lines(text).any(|line| line.starts_with('"') && line.ends_with(')'))
}

/// The lines of `text` as a message has a suggestion's title: alone, or numbered among several.
fn title_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(|line| {
        let line = line.trim();
        let numbered = line.strip_prefix("## ").and_then(|rest| {
            let (number, title) = rest.split_once(". ")?;
            number
                .bytes()
                .all(|byte| byte.is_ascii_digit())
                .then_some(title)
        });
        numbered.unwrap_or(line)
    })
}

/// The suggestions whose message the user has in the chat box and that `text` is. An older client's
/// Edit put them back in the Inbox ([`EntryLeaves::of`]): those count while the message still
/// starts as Ghostex wrote it.
///
/// CDXC:Coordinators 2026-12-29 WHY:
/// Only the whole line Ghostex wrote ([`about`]) says so. A suggestion's own words can name another one, "(see S7)", and by the id alone that open one left the Inbox though the user never queued it.
fn from_chat_box(record: &NeedsYouRecord, text: &str) -> Vec<String> {
    let as_written = text.trim_start().starts_with("The user queued ");
    (record.statuses.iter())
        .filter(|note| note.is_suggestion() && !note.is_queued())
        .filter(|note| note.answer == IN_CHAT_BOX || (note.seen_at.is_empty() && as_written))
        .filter(|note| {
            let own = about(note);
            title_lines(text).any(|line| line == own)
        })
        .map(|note| note.id.clone())
        .collect()
}

/// The user queued `text`, which is row `prompt_id` now, from the chat box. A suggestion's message
/// they edited there is that suggestion's row again, with their words. The caller holds
/// [`store::write_lock`], taken before the transaction it is in.
pub(crate) fn queue_edited_suggestion(
    db: &Connection,
    chat: Chat<'_>,
    prompt_id: &str,
    text: &str,
) -> Result<bool, DomainStateError> {
    settle_from_chat_box(db, chat, text, |record, ids| {
        let now = crate::coordinators::now_iso();
        for note in (record.statuses.iter_mut()).filter(|note| ids.contains(&note.id)) {
            note.seen_at.clone_from(&now);
            note.queued_at.clone_from(&now);
            note.queued_in = prompt_id.to_string();
            note.answer = QUEUED.to_string();
        }
        let entry = Entry {
            edited: true,
            ..entry_of(&in_entry(record, prompt_id))
        };
        db.execute(
            "UPDATE session_chat_queued_prompts SET suggestions = ?2 WHERE promptId = ?1",
            rusqlite::params![prompt_id, entry.encode()],
        )
        .map(|_| ())
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))
    })
}

/// The user sent `text` from the chat box: a suggestion's message they edited there has gone.
pub(crate) fn sent_from_chat_box(
    db: &Connection,
    server_id: &str,
    chat: Chat<'_>,
    text: &str,
) -> Result<(), DomainStateError> {
    let sent = {
        let _lock = store::write_lock();
        with_write_tx(db, |db| {
            settle_from_chat_box(db, chat, text, |record, ids| {
                let now = crate::coordinators::now_iso();
                for note in (record.statuses.iter_mut()).filter(|note| ids.contains(&note.id)) {
                    if note.seen_at.is_empty() {
                        note.seen_at.clone_from(&now);
                    }
                    note.answer = SENT.to_string();
                }
                Ok(())
            })
        })?
    };
    if sent {
        entry_left(db, server_id, chat);
    }
    Ok(())
}

fn settle_from_chat_box(
    db: &Connection,
    chat: Chat<'_>,
    text: &str,
    settle: impl FnOnce(&mut NeedsYouRecord, &[String]) -> Result<(), DomainStateError>,
) -> Result<bool, DomainStateError> {
    let session = session_of(&DomainRepository::new(db, ""), chat.0, chat.1)?;
    let mut record = NeedsYouRecord::of(&session);
    let ids = from_chat_box(&record, text);
    if ids.is_empty() {
        return Ok(false);
    }
    settle(&mut record, &ids)?;
    store::write(db, chat.0, chat.1, &record)?;
    Ok(true)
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

/// At gxserver start, before the queue sends anything: a row an older gxserver put several
/// suggestions in becomes one row for each.
pub(crate) fn split_shared_rows(paths: &GxserverPaths) -> Result<(), DomainStateError> {
    let db = crate::storage::open_gxserver_database(paths)
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
    let repository = DomainRepository::new(&db, "");
    let _lock = store::write_lock();
    for (project_id, session_id) in chats_with_shared_rows(&db)? {
        if let Ok(session) = session_of(&repository, &project_id, &session_id) {
            store::write(&db, &project_id, &session_id, &NeedsYouRecord::of(&session))?;
        }
    }
    Ok(())
}

/// At gxserver start: what an older gxserver queued on the suggestions alone gets its row.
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
