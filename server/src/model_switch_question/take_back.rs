//! Taking back what a safety check stopped, in a Native chat: out of Claude's conversation, and the message into the chat box.
//!
//! CDXC:SessionChat 2026-12-24 DECISION:
//! User (Q2708, words with the card's drawing): "in all these cases fam we need to unsend the last message that caused this to happen and put it in the chat box". Q2713 "At once, by itself": the message is back in the chat box as soon as the card shows, above anything typed there, with its pictures and files. Q2714 "Only the last step": in a long job only the last step goes, and Claude keeps what it learned before it. This supersedes the card's Edit and try again and Stop buttons (Q2708): the message already waits in the box, and nothing runs.
//!
//! CDXC:SessionChat 2026-12-24 WHY:
//! Claude's own question stays open while the card shows, so Use another model goes on exactly where it stopped. Until then the chat only hides the stopped part (the rewind record the chat readers and a restarted Claude share, session_chat_rewind_state.rs). Claude itself forgets it when the user sends a message or presses Stop: `go_back` cancels the question and restarts Claude at the row before.
//! The text goes into the synced draft, not into the chat's `returnedPrompt`: that one lives two minutes in memory and each device adds it once, while this card can wait for days and be answered on another device.
//! SEE-ALSO: server/src/session_chat_rewind_step.rs (what goes back), server/src/session_chat_queue_runtime/send.rs and server/src/session_chat_send/send_http.rs (the user's message and Stop).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use ghostex_gx_chat_core::composer::references::{
    native_path_reference, renumber_image_references,
};
use serde_json::{json, Map, Value};

use super::{handover, Choice};
use crate::domain::DomainStateError;
use crate::logging::{GxserverLogInput, LogLevel};
use crate::server::{read_runtime_text, AppState};
use crate::session_chat::SessionChatTranscriptAgent;
use crate::session_chat_draft_versions::{self as drafts, DraftVersion};
use crate::session_chat_rewind::{stopped_at, went_on_since, StoppedPart};
use crate::session_chat_rewind_state::{
    clear_session_chat_pending_rewind, session_chat_pending_rewind,
    set_session_chat_pending_rewind, SessionChatPendingRewind,
};
use crate::session_chat_send::SessionChatSendTarget;

/// What the chat box offers after only the last step was taken back.
const SKIP_LAST_STEP: &str = "Carry on, but skip that last step.";

/// Claude writes the rows before its question in the background.
const TRANSCRIPT_SETTLE: Duration = Duration::from_millis(400);

/// What was taken back while a chat's card shows.
struct Held {
    card: String,
    path: PathBuf,
    leaf_id: Option<String>,
    boxed: Option<Boxed>,
}

/// The text put into the chat box, and what was typed there before.
struct Boxed {
    version: DraftVersion,
    content: String,
    before: Option<String>,
}

/// By chat. Lost when gxserver restarts, which only means that Use another model leaves the text
/// in the box: `went_back_to` finds the place again.
static HELD: LazyLock<Mutex<HashMap<String, Held>>> = LazyLock::new(Default::default);

pub(super) fn key(project_id: &str, session_id: &str) -> String {
    format!("{project_id}|{session_id}")
}

fn held() -> std::sync::MutexGuard<'static, HashMap<String, Held>> {
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn failed(message: &str) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: message.to_string(),
    }
}

fn transcript_path(session: &Value) -> Option<PathBuf> {
    crate::session_chat::resolve_session_chat_transcript_path(
        SessionChatTranscriptAgent::Claude,
        read_runtime_text(session, "agentSessionId").as_deref(),
        read_runtime_text(session, "agentSessionPath").as_deref(),
    )
}

pub(super) fn target(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Result<SessionChatSendTarget, DomainStateError> {
    let mut params = Map::new();
    params.insert("projectId".to_string(), json!(project_id));
    params.insert("sessionId".to_string(), json!(session_id));
    crate::session_chat_send::resolve_session_chat_send_target(state, &params, "safetyCheckStop")
}

/// What going back takes out of the Claude conversation `claude_id`, for the card's words; the
/// chat's host asks. BLOCKING.
pub(crate) fn part_to_take_back(claude_id: &str) -> Option<StoppedPart> {
    std::thread::sleep(TRANSCRIPT_SETTLE);
    let path = crate::acp::spec::transcript_path_for_session("claude", claude_id)?;
    Some(stopped_at(&path)?.part)
}

/// A chat's stored card changed: takes the stopped part back when it is this card.
pub(crate) fn card_stored(state: &AppState, project_id: &str, session_id: &str) {
    let (state, project_id, session_id) = (
        state.clone(),
        project_id.to_string(),
        session_id.to_string(),
    );
    tokio::spawn(async move {
        let is_ours = |state: &AppState| {
            target(state, &project_id, &session_id)
                .ok()
                .filter(|target| crate::acp::session_is_acp(&target.session))
                .and_then(|target| Some((super::open_card(&target.session)?, target)))
        };
        if is_ours(&state).is_none() {
            return;
        }
        tokio::time::sleep(TRANSCRIPT_SETTLE).await;
        let Some((card, target)) = is_ours(&state) else {
            return;
        };
        let taking = state.clone();
        let taken = tokio::task::spawn_blocking(move || take(&taking, &target, card))
            .await
            .unwrap_or_else(|_| Err(failed("Taking back the stopped message was cut short.")));
        if let Err(error) = taken {
            log_failure(
                &state,
                "safetyCheckTakeBackFailed",
                &project_id,
                &session_id,
                &error,
            );
        }
        refresh(&state, &project_id, &session_id);
    });
}

pub(super) fn log_failure(
    state: &AppState,
    event: &str,
    project_id: &str,
    session_id: &str,
    error: &DomainStateError,
) {
    let _ = state.logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: event.to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(json!({
            "projectId": project_id,
            "sessionId": session_id,
            "message": error.message,
        })),
    });
}

pub(super) fn refresh(state: &AppState, project_id: &str, session_id: &str) {
    crate::session_chat_follower::request_session_chat_resnapshot(state, project_id, session_id);
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
        state, project_id, session_id,
    );
}

/// The transcript and the row the chat goes back to, also after gxserver restarted under an open
/// card: from the rewind record on disk, or read from the transcript again.
#[crate::one_copy]
async fn went_back_to(target: &SessionChatSendTarget) -> Option<(PathBuf, Option<String>)> {
    if let Some(held) = held().get(&key(&target.project_id, &target.session_id)) {
        return Some((held.path.clone(), held.leaf_id.clone()));
    }
    let path = transcript_path(&target.session)?;
    tokio::task::spawn_blocking(move || {
        let leaf_id = match recorded(&path) {
            Some(pending) => pending.leaf_id,
            None => stopped_at(&path)?.leaf_id,
        };
        Some((path, leaf_id))
    })
    .await
    .ok()
    .flatten()
}

/// The part taken back already. A record from an earlier stop stays until the chat is read again,
/// which nobody may have done.
fn recorded(path: &std::path::Path) -> Option<SessionChatPendingRewind> {
    session_chat_pending_rewind(path).filter(|pending| !went_on_since(path, pending.cutoff_offset))
}

/// BLOCKING.
fn take(
    state: &AppState,
    target: &SessionChatSendTarget,
    card: String,
) -> Result<(), DomainStateError> {
    let key = key(&target.project_id, &target.session_id);
    if held().get(&key).is_some_and(|held| held.card == card) {
        return Ok(());
    }
    let Some(path) = transcript_path(&target.session) else {
        return Ok(());
    };
    // Taken back already, before gxserver restarted.
    if let Some(pending) = recorded(&path) {
        held().insert(
            key,
            Held {
                card,
                path,
                leaf_id: pending.leaf_id,
                boxed: None,
            },
        );
        return Ok(());
    }
    let Some(stopped) = stopped_at(&path) else {
        return Ok(());
    };
    let cutoff_offset = std::fs::metadata(&path)
        .map_err(|error| failed(&error.to_string()))?
        .len();
    set_session_chat_pending_rewind(
        &path,
        SessionChatPendingRewind {
            leaf_id: stopped.leaf_id.clone(),
            cutoff_offset,
            set_at_ms: chrono::Utc::now().timestamp_millis(),
        },
    );
    held().insert(
        key.clone(),
        Held {
            card,
            path,
            leaf_id: stopped.leaf_id,
            boxed: None,
        },
    );
    let text = match stopped.part {
        // What Ghostex added under it for Claude is not the user's.
        StoppedPart::Message { text } => with_sent_pictures(
            &target.project_id,
            &target.session_id,
            ghostex_gx_chat_core::session::appended_notes::without_added_notes(&text),
        ),
        StoppedPart::LastStep => SKIP_LAST_STEP.to_string(),
    };
    let boxed = put_in_box(state, target, &text)?;
    if let Some(held) = held().get_mut(&key) {
        held.boxed = boxed;
    }
    Ok(())
}

/// `text` with a reference for every picture that was sent beside it instead of inside it.
fn with_sent_pictures(project_id: &str, session_id: &str, text: String) -> String {
    let mut text = text;
    for path in crate::session_chat_send::sent_pictures(project_id, session_id, &text) {
        if !text.contains(&path) {
            let reference = native_path_reference(&path, &text);
            if !text.is_empty() && !text.ends_with(char::is_whitespace) {
                text.push('\n');
            }
            text.push_str(&reference);
        }
    }
    text
}

pub(super) fn open_db(
    state: &AppState,
) -> Result<crate::storage::GxserverDatabase, DomainStateError> {
    crate::storage::open_gxserver_database(&state.paths).map_err(|error| failed(&error.to_string()))
}

pub(super) fn fresh_version() -> DraftVersion {
    DraftVersion {
        draft_id: uuid::Uuid::new_v4().to_string(),
        revision: 1,
    }
}

/// Puts `text` above what the chat box holds. A device whose box holds something newer, not saved
/// here yet, keeps it and offers this text above the box instead (`adopt_gxserver_draft` in
/// packages/gx-chat-core/src/composer/draft_sync.rs).
fn put_in_box(
    state: &AppState,
    target: &SessionChatSendTarget,
    text: &str,
) -> Result<Option<Boxed>, DomainStateError> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let db = open_db(state)?;
    let typed = drafts::read(&db, &target.project_id, &target.session_id)?
        .filter(|draft| !draft.parked && !draft.content.trim().is_empty());
    let (content, version, before) = match typed {
        None => (text.to_string(), fresh_version(), None),
        Some(draft) if draft.content.contains(text) => return Ok(None),
        // The same draft one edit on, so sending it retires what the user typed too.
        Some(draft) => (
            format!(
                "{text}\n{}",
                renumber_image_references(text, &draft.content)
            ),
            draft
                .version
                .map_or_else(fresh_version, |version| DraftVersion {
                    revision: version.revision + 1,
                    ..version
                }),
            Some(draft.content),
        ),
    };
    drafts::save(
        &db,
        &target.project_id,
        &target.session_id,
        drafts::RESTORED_DRAFT_CLIENT_ID,
        &content,
        &version,
    )?;
    Ok(Some(Boxed {
        version,
        content,
        before,
    }))
}

/// Takes the text out of the chat box again, unless the user changed it since. BLOCKING.
fn take_out_of_box(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    boxed: Boxed,
) -> Result<(), DomainStateError> {
    let db = open_db(state)?;
    let unchanged = drafts::read(&db, project_id, session_id)?.is_some_and(|draft| {
        !draft.parked
            && draft.version.as_ref() == Some(&boxed.version)
            && draft.content == boxed.content
    });
    if !unchanged {
        return Ok(());
    }
    drafts::consume(&db, project_id, session_id, &boxed.version)?;
    if let Some(before) = boxed.before {
        drafts::save(
            &db,
            project_id,
            session_id,
            drafts::RESTORED_DRAFT_CLIENT_ID,
            &before,
            &fresh_version(),
        )?;
    }
    Ok(())
}

/// The user's answer to the card `card`.
#[crate::one_copy]
pub(crate) async fn answer(
    state: &AppState,
    target: &SessionChatSendTarget,
    selections: &[Value],
    card: &str,
) -> Result<Value, DomainStateError> {
    match super::picked_choice(&target.session, selections) {
        Some(Choice::UseOther) => {
            let answered = crate::acp::channel::answer_question(
                &target.project_id,
                &target.session_id,
                selections,
                Some(card),
            )
            .await?;
            carry_on(state, target).await;
            Ok(answered)
        }
        Some(Choice::NewChat | Choice::TryAgain) => {
            match went_back_to(target).await {
                // The chat's first message was stopped, so there is nothing to sum up.
                Some((_, None)) => handover::open_empty(state, target, card).await,
                Some((path, Some(leaf_id))) => {
                    handover::start(state, target, card, Some((path, leaf_id))).await
                }
                None => handover::start(state, target, card, None).await,
            }
        }
        Some(Choice::EmptyChat) => handover::open_empty(state, target, card).await,
        None => {
            go_back(state, target).await?;
            Ok(json!({ "dismissed": true }))
        }
    }
}

/// Another model goes on with what was stopped: it shows in the chat again and leaves the box.
async fn carry_on(state: &AppState, target: &SessionChatSendTarget) {
    handover::cancel(&target.project_id, &target.session_id);
    let Some(held) = held().remove(&key(&target.project_id, &target.session_id)) else {
        return;
    };
    clear_session_chat_pending_rewind(&held.path);
    if let Some(boxed) = held.boxed {
        let (state, project_id, session_id) = (
            state.clone(),
            target.project_id.clone(),
            target.session_id.clone(),
        );
        let _ = tokio::task::spawn_blocking(move || {
            take_out_of_box(&state, &project_id, &session_id, boxed)
        })
        .await;
    }
    refresh(state, &target.project_id, &target.session_id);
}

/// Makes Claude forget what was stopped, so it can't stop the next message. The card goes.
#[crate::one_copy]
pub(crate) async fn go_back(
    state: &AppState,
    target: &SessionChatSendTarget,
) -> Result<(), DomainStateError> {
    let Some(card) = super::open_card(&target.session) else {
        return Ok(());
    };
    handover::cancel(&target.project_id, &target.session_id);
    let cancel = async {
        crate::acp::channel::answer_question(
            &target.project_id,
            &target.session_id,
            &[],
            Some(&card),
        )
        .await
        .map(|_| ())
    };
    let key = key(&target.project_id, &target.session_id);
    match went_back_to(target).await {
        Some((_, leaf_id)) => {
            crate::session_chat_rewind::go_back_to(state, target, leaf_id, cancel).await?;
        }
        // Nothing to go back to was found: Claude's own cancel is all there is.
        None => cancel.await?,
    }
    held().remove(&key);
    Ok(())
}
