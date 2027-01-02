//! What the user still writes in a new chat while its first message makes the worktree: it goes on
//! with the chat.
//!
//! CDXC:Worktrees 2026-12-28 DECISION:
//! User (the lost text found with "new chats don't pull you over"): everything typed, attached or
//! queued while a chat gets its worktree moves over to the new chat, in order, is sent once and
//! never twice, and half-typed text is not sent by itself.
//!
//! How it works:
//! - The draft stays open while the worktree is made (draft_worktree.rs) and is closed after it. The
//!   first message and those sent to it meanwhile are rows of its queue, paused, so nothing hands
//!   them to the draft's own agent. A finished move takes the rows along, with their ids. A failed
//!   one, or one that a gxserver restart ended, leaves them, and the chat box takes them back, also
//!   a chat box that was opened later.
//! - One that was queued on purpose (Tab) waits for the turn to end there, as it would have here
//!   (CDXC:SessionChat 2026-11-13 in session_chat_queue_runtime/scheduler.rs); the move remembers
//!   which ones were.
//! - A message that arrives after the move goes into the new chat's queue, unless the draft became
//!   a chat of its own meanwhile (someone prompted it in its terminal).
//! - The send ledger (session_chat_send_requests.rs) stands in front of both, by the draft's own
//!   reference, so a repeated call never makes a second row.
//! - The text in the chat box is a saved draft, and moves when the draft closes.
//!
//! SEE-ALSO: packages/gx-chat-core/src/menus/draft_worktree.rs (the chat box's side).

use rusqlite::{params, Connection};

use super::draft_worktree::{
    first_row, is_its_own_chat, note_queued_row, open_repository, queued_rows, worktree_move,
    DraftMoveRequest, DraftMoveStatus,
};
use super::*;
use crate::session_chat_queue::sql_error;
use crate::session_chat_send::sender_mark;

/// Held from reading how a move stands to the rows written for it, so a message never lands in the
/// draft's queue after that queue has moved.
fn order() -> std::sync::MutexGuard<'static, ()> {
    static ORDER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ORDER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether [`pass_on`] takes a message for this chat: its worktree is being made, or it is the chat
/// in that worktree by now.
pub(crate) fn takes_message(state: &AppState, project_id: &str, session_id: &str) -> bool {
    match worktree_move(project_id, session_id) {
        Some(DraftMoveStatus::Creating { .. }) => true,
        Some(DraftMoveStatus::Done { .. }) => !is_its_own_chat(state, project_id, session_id),
        _ => false,
    }
}

/// Takes a message for a draft whose worktree is being made, or was made. `None` for every other
/// session: the message goes its usual way. `on_purpose`: queued to wait for the turn to end.
pub(crate) async fn pass_on(
    state: &AppState,
    params: &Map<String, Value>,
    on_purpose: bool,
) -> Option<std::result::Result<Value, DomainStateError>> {
    let project_id = params.get("projectId").and_then(Value::as_str)?.to_string();
    let session_id = params.get("sessionId").and_then(Value::as_str)?.to_string();
    // A key press for the terminal is no message.
    if params.get("key").is_some_and(|key| !key.is_null()) {
        return None;
    }
    // The chat box sent it into the move: one that failed, or that a restart of gxserver ended,
    // keeps it for the box to take back. The draft's own agent never gets it.
    let with_move = params.get("withMove").and_then(Value::as_bool) == Some(true);
    if !with_move {
        worktree_move(&project_id, &session_id)?;
    }
    let (state, params) = (state.clone(), params.clone());
    crate::server::blocking_section(move || {
        let _order = order();
        let draft = (project_id.as_str(), session_id.as_str());
        match worktree_move(draft.0, draft.1) {
            Some(DraftMoveStatus::Done {
                project_id,
                session_id,
                ..
            }) => {
                if !with_move && is_its_own_chat(&state, draft.0, draft.1) {
                    return None;
                }
                let to = (project_id.as_str(), session_id.as_str());
                Some(queue_after_move(&state, draft, to, &params, on_purpose))
            }
            Some(DraftMoveStatus::Creating { .. }) => {
                let held = queue_behind_first(&state, draft, &params, true, false);
                if let (true, Ok(held)) = (on_purpose, &held) {
                    note_queued_row(draft.0, draft.1, &held["queuedPromptId"]);
                }
                Some(held)
            }
            _ if with_move => Some(queue_behind_first(&state, draft, &params, true, false)),
            _ => None,
        }
    })
    .await
}

/// A message for a draft that is the chat `to` by now, behind everything the draft still held.
fn queue_after_move(
    state: &AppState,
    draft: (&str, &str),
    to: (&str, &str),
    params: &Map<String, Value>,
    on_purpose: bool,
) -> std::result::Result<Value, DomainStateError> {
    let db = open_repository(state)?;
    move_held_rows(&db, draft, to, &queued_rows(draft.0, draft.1))?;
    // The route recorded the user's own words for the draft, before it handed them over.
    let text = params
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let from_user = params.get(sender_mark::USER_SEND_MARK) == Some(&Value::Bool(true));
    if from_user {
        sender_mark::note_user_send(&state.paths, to.0, to.1, text);
    }
    let queued = queue_behind_first(state, to, params, false, on_purpose);
    if from_user && queued.is_err() {
        sender_mark::take_user_send(&state.paths, to.0, to.1, text);
    }
    queued
}

/// The first message as a row of the draft's own queue; answers its id.
pub(super) fn hold_first(
    state: &AppState,
    request: &DraftMoveRequest,
) -> std::result::Result<String, DomainStateError> {
    let draft = (request.project_id.as_str(), request.session_id.as_str());
    let params = Map::from_iter([
        ("projectId".into(), json!(draft.0)),
        ("sessionId".into(), json!(draft.1)),
        ("text".into(), json!(request.text)),
        ("imagePaths".into(), json!(request.image_paths)),
        ("draftVersion".into(), json!(request.draft_version)),
    ]);
    let held = queue_behind_first(state, draft, &params, true, false)?;
    // The words have left the chat box, so the draft's row takes its name from here.
    let db = open_repository(state)?;
    crate::agents::note_first_message_words(
        &DomainRepository::new(&db, state.metadata.server_id.as_str()),
        draft.0,
        draft.1,
        &request.text,
    )?;
    Ok(held["queuedPromptId"]
        .as_str()
        .unwrap_or_default()
        .to_string())
}

/// A row that waits for the agent like a new chat's first message, `held` until the move is over,
/// or one that also waits for the turn to end (`on_purpose`). The answer names it, as a send held
/// for a starting agent does (session_chat_send_wake.rs).
fn queue_behind_first(
    state: &AppState,
    to: (&str, &str),
    params: &Map<String, Value>,
    held: bool,
    on_purpose: bool,
) -> std::result::Result<Value, DomainStateError> {
    let text = params
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let images = crate::session_chat_queue_attachments::requested(params);
    if text.trim().is_empty() && images.is_empty() {
        return Err(DomainStateError::bad_request("There is nothing to send."));
    }
    let version = crate::session_chat_draft_versions::parse(params)?;
    let db = open_repository(state)?;
    let prompt_id = crate::session_chat_queue::with_write_tx(&db, |db| {
        let prompt = crate::session_chat_queue::append_prompt(
            Some(&state.paths),
            db,
            to.0,
            to.1,
            text,
            !on_purpose,
            &images,
            None,
            None,
        )?;
        if held {
            hold_row(db, to, &prompt.id)?;
        }
        Ok(prompt.id)
    })?;
    // The words have left the chat box: its saved draft must not come back as unsent text.
    let project = params.get("projectId").and_then(Value::as_str);
    let session = params.get("sessionId").and_then(Value::as_str);
    if let (Some(project), Some(session), Some(version)) = (project, session, version) {
        crate::session_chat_draft_versions::consume(&db, project, session, &version)?;
    }
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(state, to.0, to.1);
    crate::session_chat_queue_runtime::kick_session_chat_queue();
    Ok(json!({
        "queued": true,
        "textBytes": text.len(),
        "queuedPromptId": prompt_id,
    }))
}

/// Pauses a row that was just added, behind the ones already held: the queue puts a new row ahead
/// of paused ones, which would turn the messages around.
fn hold_row(
    db: &Connection,
    of: (&str, &str),
    prompt_id: &str,
) -> std::result::Result<(), DomainStateError> {
    db.execute(
        "UPDATE session_chat_queued_prompts SET paused = 1, position = (
             SELECT MAX(position) + 1 FROM session_chat_queued_prompts
             WHERE projectId = ?2 AND sessionId = ?3)
         WHERE promptId = ?1",
        params![prompt_id, of.0, of.1],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// Ends the move of `from` with `write`, its waiting messages behind what `to` has. Rows that could
/// not move stay in the draft, and closing it tries again first (`finish_draft_move`).
pub(super) fn take_along(
    state: &AppState,
    from: (&str, &str),
    to: (&str, &str),
    write: impl FnOnce(),
) -> std::result::Result<(), DomainStateError> {
    let _order = order();
    let moved = open_repository(state)
        .and_then(|db| move_held_rows(&db, from, to, &queued_rows(from.0, from.1)));
    write();
    if moved? > 0 {
        crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(state, to.0, to.1);
        crate::session_chat_queue_runtime::kick_session_chat_queue();
    }
    Ok(())
}

/// `queued`: the rows that wait for the turn to end.
fn move_held_rows(
    db: &Connection,
    from: (&str, &str),
    to: (&str, &str),
    queued: &[String],
) -> std::result::Result<usize, DomainStateError> {
    crate::session_chat_queue::with_write_tx(db, |db| {
        let behind: i64 = db
            .query_row(
                "SELECT COALESCE(MAX(position), -1) + 1 FROM session_chat_queued_prompts
                 WHERE projectId = ?1 AND sessionId = ?2",
                params![to.0, to.1],
                |row| row.get(0),
            )
            .map_err(sql_error)?;
        // Someone who closed the draft while the worktree was made still finds the chat with their
        // messages: closing marked them Not sent, which ends here.
        let closed = crate::session_chat_send_wake::CLOSED_SESSION_RETIRE_REASON;
        let held: Vec<(String, String)> = db
            .prepare(
                "SELECT promptId, text FROM session_chat_queued_prompts
                 WHERE projectId = ?1 AND sessionId = ?2 AND startupSend = 1 AND paused = 1
                   AND (state = 'queued' OR (state = 'failed' AND errorMessage = ?3))",
            )
            .and_then(|mut rows| {
                rows.query_map(params![from.0, from.1, closed], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?
                .collect()
            })
            .map_err(sql_error)?;
        for (prompt_id, text) in &held {
            db.execute(
                "UPDATE session_chat_queued_prompts
                 SET projectId = ?2, sessionId = ?3, paused = 0, position = position + ?4,
                     state = 'queued', errorMessage = NULL, startupSend = ?5
                 WHERE promptId = ?1",
                params![prompt_id, to.0, to.1, behind, !queued.contains(prompt_id)],
            )
            .map_err(sql_error)?;
            // Its pills, Boosts and quotes only count while the chat knows the user wrote it.
            sender_mark::move_user_send(db, from, to, text).map_err(sql_error)?;
        }
        if !held.is_empty() {
            crate::session_chat_queue::bump_queue_version(db, from.0, from.1)?;
            let version = crate::session_chat_queue::bump_queue_version(db, to.0, to.1)?;
            db.execute(
                "UPDATE session_chat_queued_prompts SET version = ?3
                 WHERE projectId = ?1 AND sessionId = ?2",
                params![to.0, to.1, version as i64],
            )
            .map_err(sql_error)?;
        }
        Ok(held.len())
    })
}

/// The half-typed text goes along as the draft closes: `typed` is what the chat box holds now
/// (`{content, draftVersion}`), otherwise what was saved last. It keeps its identity, so the device
/// it was typed on knows it as its own, and words that were sent since stay sent.
pub(super) fn carry_typed_text(
    state: &AppState,
    from: (&str, &str),
    to: (&str, &str),
    typed: Option<&Map<String, Value>>,
) -> std::result::Result<(), DomainStateError> {
    let db = open_repository(state)?;
    let first_is_a_row = first_row(from.0, from.1).is_some();
    if move_typed_text(&db, from, to, typed, first_is_a_row)? {
        crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(state, to.0, to.1);
        // A draft that stays open empties its box.
        crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
            state, from.0, from.1,
        );
    }
    Ok(())
}

fn move_typed_text(
    db: &Connection,
    from: (&str, &str),
    to: (&str, &str),
    typed: Option<&Map<String, Value>>,
    saved_text_is_typed: bool,
) -> std::result::Result<bool, DomainStateError> {
    use crate::session_chat_draft_versions as versions;
    let now = match typed {
        Some(typed) => typed
            .get("content")
            .and_then(Value::as_str)
            .map(str::to_string)
            .zip(versions::parse(typed)?),
        None => None,
    };
    // An older chat box leaves its first message in the saved draft, which is no half-typed text.
    let Some((content, version)) = now.or_else(|| {
        if !saved_text_is_typed {
            return None;
        }
        let saved = versions::read(db, from.0, from.1).ok().flatten()?;
        let version = saved.version.filter(|version| {
            !saved
                .consumed_drafts
                .iter()
                .any(|sent| sent.draft_id == version.draft_id && sent.revision >= version.revision)
        })?;
        Some((saved.content, version))
    }) else {
        return Ok(false);
    };
    if content.trim().is_empty() {
        return Ok(false);
    }
    versions::save(
        db,
        to.0,
        to.1,
        versions::MOVED_DRAFT_CLIENT_ID,
        &content,
        &version,
    )?;
    // Moved once: a second close of the draft finds nothing here.
    versions::consume(db, from.0, from.1, &version)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_chat_draft_versions::{self as versions, DraftVersion};

    const DRAFT: (&str, &str) = ("P1", "draft");
    const NEW_CHAT: (&str, &str) = ("P2", "chat");

    fn database() -> (tempfile::TempDir, crate::storage::GxserverDatabase) {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        crate::storage::initialize_gxserver_storage(&paths).expect("storage");
        let db = crate::storage::open_gxserver_database(&paths).expect("db");
        (temp, db)
    }

    fn send(db: &Connection, to: (&str, &str), text: &str, held: bool) -> String {
        let row = crate::session_chat_queue::append_prompt(
            None,
            db,
            to.0,
            to.1,
            text,
            true,
            &[],
            None,
            None,
        )
        .expect("a row");
        if held {
            hold_row(db, to, &row.id).expect("held");
        }
        row.id
    }

    fn queue(db: &Connection, of: (&str, &str)) -> Vec<(String, String, bool)> {
        crate::session_chat_queue::read_snapshot(db, of.0, of.1)
            .expect("queue")
            .queue
            .into_iter()
            .map(|row| (row.id, row.text, row.paused))
            .collect()
    }

    fn version(revision: i64) -> DraftVersion {
        DraftVersion {
            draft_id: "typed-here".into(),
            revision,
        }
    }

    #[test]
    fn messages_sent_meanwhile_follow_the_first_one_in_order_and_once() {
        let (_temp, db) = database();
        let second = send(&db, DRAFT, "second", true);
        let third = send(&db, DRAFT, "third", true);
        // A failed move gives them back in this order.
        let held: Vec<String> = queue(&db, DRAFT).into_iter().map(|row| row.1).collect();
        assert_eq!(held, ["second", "third"]);
        let first = send(&db, NEW_CHAT, "first", false);

        assert_eq!(move_held_rows(&db, DRAFT, NEW_CHAT, &[]).expect("moved"), 2);
        assert_eq!(move_held_rows(&db, DRAFT, NEW_CHAT, &[]).expect("again"), 0);

        assert!(queue(&db, DRAFT).is_empty());
        assert_eq!(
            queue(&db, NEW_CHAT),
            vec![
                (first, "first".to_string(), false),
                (second, "second".to_string(), false),
                (third, "third".to_string(), false),
            ]
        );
    }

    #[test]
    fn a_draft_closed_meanwhile_still_hands_its_messages_over() {
        let (_temp, db) = database();
        let first = send(&db, DRAFT, "first", true);
        let other = send(&db, DRAFT, "failed before", true);
        // One for the draft's own agent, after someone prompted it in its terminal.
        let own = send(&db, DRAFT, "its own", false);
        let fail = |id: &str, reason: &str| {
            db.execute(
                "UPDATE session_chat_queued_prompts SET state = 'failed', errorMessage = ?2
                 WHERE promptId = ?1",
                params![id, reason],
            )
            .expect("failed");
        };
        fail(
            &first,
            crate::session_chat_send_wake::CLOSED_SESSION_RETIRE_REASON,
        );
        fail(&other, "The agent did not take it.");

        assert_eq!(move_held_rows(&db, DRAFT, NEW_CHAT, &[]).expect("moved"), 1);
        assert_eq!(
            queue(&db, NEW_CHAT),
            vec![(first, "first".to_string(), false)]
        );
        let left: Vec<String> = queue(&db, DRAFT).into_iter().map(|row| row.0).collect();
        assert!(left.contains(&own) && left.contains(&other));
    }

    #[test]
    fn the_users_own_words_stay_theirs_and_a_queued_one_still_waits_for_the_turn() {
        let (temp, db) = database();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        let is_theirs =
            |of: (&str, &str), text: &str| sender_mark::is_user_send(&paths, of.0, of.1, text);
        send(&db, DRAFT, "from the user", true);
        let queued = send(&db, DRAFT, "for the next turn", true);
        send(&db, DRAFT, "from an agent", true);
        for text in ["from the user", "for the next turn", "not a held row"] {
            sender_mark::note_user_send(&paths, DRAFT.0, DRAFT.1, text);
        }

        move_held_rows(&db, DRAFT, NEW_CHAT, &[queued]).expect("moved");

        assert!(is_theirs(NEW_CHAT, "from the user") && is_theirs(NEW_CHAT, "for the next turn"));
        assert!(!is_theirs(NEW_CHAT, "from an agent") && !is_theirs(NEW_CHAT, "not a held row"));
        assert!(is_theirs(DRAFT, "not a held row") && !is_theirs(DRAFT, "from the user"));
        let startup: Vec<bool> = crate::session_chat_queue::read_snapshot(&db, "P2", "chat")
            .expect("queue")
            .queue
            .into_iter()
            .map(|row| row.startup_send)
            .collect();
        assert_eq!(startup, [true, false, true]);
    }

    #[test]
    fn half_typed_text_moves_as_a_draft_and_is_never_queued() {
        let (_temp, db) = database();
        versions::save(&db, DRAFT.0, DRAFT.1, "desktop", "half a", &version(3)).expect("saved");
        let typed = json!({
            "content": "half a thought",
            "draftVersion": { "draftId": "typed-here", "revision": 4 },
        });

        assert!(move_typed_text(&db, DRAFT, NEW_CHAT, typed.as_object(), true).expect("moved"));

        let draft = versions::read(&db, NEW_CHAT.0, NEW_CHAT.1)
            .expect("read")
            .expect("a draft");
        assert_eq!(draft.content, "half a thought");
        assert_eq!(draft.version, Some(version(4)));
        assert!(queue(&db, NEW_CHAT).is_empty());
        // The later close without a client finds nothing, so an old copy never comes back.
        assert!(!move_typed_text(&db, DRAFT, NEW_CHAT, None, true).expect("nothing"));
    }

    #[test]
    fn the_saved_text_moves_when_no_client_is_there_but_sent_words_do_not() {
        let (_temp, db) = database();
        versions::save(&db, DRAFT.0, DRAFT.1, "desktop", "sent", &version(1)).expect("saved");
        versions::consume(&db, DRAFT.0, DRAFT.1, &version(1)).expect("sent");
        assert!(!move_typed_text(&db, DRAFT, NEW_CHAT, None, true).expect("nothing"));

        versions::save(&db, DRAFT.0, DRAFT.1, "desktop", "not sent", &version(2)).expect("saved");
        assert!(move_typed_text(&db, DRAFT, NEW_CHAT, None, true).expect("moved"));
        let draft = versions::read(&db, NEW_CHAT.0, NEW_CHAT.1)
            .expect("read")
            .expect("a draft");
        assert_eq!(draft.content, "not sent");
    }
}
