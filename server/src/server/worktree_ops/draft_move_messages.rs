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
//! - A message that arrives after the move goes into the new chat's queue.
//! - The send ledger (session_chat_send_requests.rs) stands in front of both, by the draft's own
//!   reference, so a repeated call never makes a second row.
//! - The text in the chat box is a saved draft, and moves when the draft closes.
//!
//! SEE-ALSO: packages/gx-chat-core/src/menus/draft_worktree.rs (the chat box's side).

use rusqlite::{params, Connection};

use super::draft_worktree::{
    first_row, open_repository, worktree_move, DraftMoveRequest, DraftMoveStatus,
};
use super::*;
use crate::session_chat_queue::sql_error;

/// Held from reading how a move stands to the rows written for it, so a message never lands in the
/// draft's queue after that queue has moved.
fn order() -> std::sync::MutexGuard<'static, ()> {
    static ORDER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ORDER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Takes a message for a draft whose worktree is being made, or was made. `None` for every other
/// session: the message goes its usual way.
pub(crate) async fn pass_on(
    state: &AppState,
    params: &Map<String, Value>,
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
        let (to, held) = match worktree_move(&project_id, &session_id) {
            Some(DraftMoveStatus::Done {
                project_id,
                session_id,
                ..
            }) => ((project_id, session_id), false),
            Some(DraftMoveStatus::Creating { .. }) => ((project_id, session_id), true),
            _ if with_move => ((project_id, session_id), true),
            _ => return None,
        };
        Some(queue_behind_first(&state, (&to.0, &to.1), &params, held))
    })
    .await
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
    let held = queue_behind_first(state, draft, &params, true)?;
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

/// A row that waits for the agent like a new chat's first message, `held` until the move is over.
/// The answer names it, as a send held for a starting agent does (session_chat_send_wake.rs).
fn queue_behind_first(
    state: &AppState,
    to: (&str, &str),
    params: &Map<String, Value>,
    held: bool,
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
            true,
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

/// Ends the move of `from` with `write`, its waiting messages behind the first one of `to`.
pub(super) fn take_along(
    state: &AppState,
    from: (&str, &str),
    to: (&str, &str),
    write: impl FnOnce(),
) -> std::result::Result<(), DomainStateError> {
    let _order = order();
    let moved = open_repository(state).and_then(|db| move_held_rows(&db, from, to));
    write();
    if moved? > 0 {
        crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(state, to.0, to.1);
        crate::session_chat_queue_runtime::kick_session_chat_queue();
    }
    Ok(())
}

fn move_held_rows(
    db: &Connection,
    from: (&str, &str),
    to: (&str, &str),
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
        let rows = db
            .execute(
                "UPDATE session_chat_queued_prompts
                 SET projectId = ?3, sessionId = ?4, paused = 0, position = position + ?5,
                     state = 'queued', errorMessage = NULL
                 WHERE projectId = ?1 AND sessionId = ?2 AND startupSend = 1
                   AND (state = 'queued' OR (state = 'failed' AND errorMessage = ?6))",
                params![from.0, from.1, to.0, to.1, behind, closed],
            )
            .map_err(sql_error)?;
        if rows > 0 {
            crate::session_chat_queue::bump_queue_version(db, from.0, from.1)?;
            let version = crate::session_chat_queue::bump_queue_version(db, to.0, to.1)?;
            db.execute(
                "UPDATE session_chat_queued_prompts SET version = ?3
                 WHERE projectId = ?1 AND sessionId = ?2",
                params![to.0, to.1, version as i64],
            )
            .map_err(sql_error)?;
        }
        Ok(rows)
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

        assert_eq!(move_held_rows(&db, DRAFT, NEW_CHAT).expect("moved"), 2);
        assert_eq!(move_held_rows(&db, DRAFT, NEW_CHAT).expect("again"), 0);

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
        let other = send(&db, DRAFT, "failed before", false);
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

        assert_eq!(move_held_rows(&db, DRAFT, NEW_CHAT).expect("moved"), 1);
        assert_eq!(
            queue(&db, NEW_CHAT),
            vec![(first, "first".to_string(), false)]
        );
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
