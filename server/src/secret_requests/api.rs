//! The secret request routes: the CLI creates a request and waits for it (`createSecretRequest`,
//! `waitSecretRequest`, `cancelSecretRequest`), a chat client answers it (`answerSecretRequest`),
//! and every chat frame of the session carries its open requests (`secretRequests`).

use std::{
    hash::{Hash, Hasher},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use axum::http::StatusCode;
use serde_json::{json, Map, Value};

use super::lines;
use super::saved::{self, About};
use super::store::{
    self, ForwardedSecretTarget, NewSecretRequest, SecretAnswer, SecretKeep, SecretRequestError,
    SecretRequestStatus, SecretReuse,
};
use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::protocol::{rpc_error, rpc_success};
use crate::security::{Capability, Principal};
use crate::server::{
    domain_error_response, publish_presentation_snapshot, routed_json, AppState, RoutedResponse,
};
use crate::storage::open_gxserver_database;

pub(crate) const SECRET_REQUEST_ENDPOINTS: &[&str] = &[
    "/api/createSecretRequest",
    "/api/waitSecretRequest",
    "/api/cancelSecretRequest",
    "/api/answerSecretRequest",
    saved::LIST_ENDPOINT,
    saved::DESCRIBE_ENDPOINT,
];

/// One `waitSecretRequest` holds the HTTP call at most this long; the CLI asks again until the
/// user answers, which is also how gxserver knows the agent is still waiting.
const MAX_WAIT: Duration = Duration::from_secs(25);
/// How often a request's watcher looks for a timeout or a CLI that went away.
const WATCH_EVERY: Duration = Duration::from_secs(10);

fn text(params: &Map<String, Value>, key: &str) -> Option<String> {
    params.get(key).and_then(Value::as_str).map(str::to_string)
}

fn required(params: &Map<String, Value>, key: &str) -> Result<String, DomainStateError> {
    text(params, key)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| DomainStateError::bad_request(format!("{key} is required.")))
}

fn request_error(error: SecretRequestError) -> DomainStateError {
    match error {
        SecretRequestError::NotFound => DomainStateError::not_found(error.message()),
        SecretRequestError::StoreFailed => DomainStateError::corrupt_state(error.message()),
        other => DomainStateError::bad_request(other.message()),
    }
}

fn forbidden(message: &str) -> DomainStateError {
    DomainStateError {
        code: "forbidden",
        message: message.to_string(),
    }
}

/*
CDXC:Secrets 2026-11-08 DECISION:
Only the session that asks for a secret makes its card and waits for the answer: the caller must be that session's own `gxs_` token (`Principal::Session` with the same project and session). Anyone else (another session, the token file, the owner's devices, connected computers) is refused, so no one can put a card in another session's chat or collect the file its answer was saved to.

CDXC:Secrets 2026-11-18 DECISION:
User (GitHub #669, 18 Nov): a Codex whose environment policy hides Ghostex's variables (`inherit = "core"`) must be able to ask too. Its `ghostex` CLI now reads the session's `gxs_` token from the `codex` process it runs under, in the pane that owns that exact process tree (also when only the token is hidden and a session variable names that same pane), never from the token file or another session's pane (agent_hooks/ancestor_session.rs `adopt_agent_session_token`). This rule is unchanged: the request still needs that session's own token.
*/
/// Refuses a caller that is not session `project_id`/`session_id` itself.
fn require_own_session(
    caller: &Principal,
    project_id: &str,
    session_id: &str,
) -> Result<(), DomainStateError> {
    match caller {
        Principal::Session {
            project_id: own_project,
            session_id: own_session,
            ..
        } if own_project == project_id && own_session == session_id => Ok(()),
        _ => Err(forbidden(
            "Only the agent that asked for a secret can make, wait for or cancel its request, from inside its own session.",
        )),
    }
}

fn status_text(status: SecretRequestStatus) -> Value {
    serde_json::to_value(status).unwrap_or(Value::Null)
}

/// Adds `secretRequests` (the session's open and just-answered requests, never a value) to a chat
/// frame or read result. Always present, so an empty list clears a card on every client.
///
/// `owner_view` is false for a reader who cannot answer (a Collab guest): their rows never say
/// `dismissible`, so no client draws a "Got it" that would be refused, and never carry what the
/// owner wrote back, which is between them and the agent.
pub(crate) fn insert_secret_requests(
    frame: &mut Map<String, Value>,
    project_id: &str,
    session_id: &str,
    owner_view: bool,
) {
    frame.insert("canAttachSecret".into(), json!(owner_view));
    let mut views = store::list_for_session(project_id, session_id);
    if crate::autopilot::is_supervisor_project_id(project_id) {
        views.clear();
    }
    if !owner_view {
        for view in &mut views {
            view.dismissible = false;
            view.can_reply = false;
            view.last_reply = None;
            view.can_dismiss = false;
        }
    }
    frame.insert(
        "secretRequests".to_string(),
        serde_json::to_value(views).unwrap_or_else(|_| json!([])),
    );
}

/// A live chat frame as a guest of the chat may see it. The hub sends every socket the owner's
/// frame, so a guest's socket takes out what [`insert_secret_requests`] leaves out of their reads.
pub(crate) fn frame_for_guest(event: crate::events::EventPayload) -> crate::events::EventPayload {
    if !event
        .get("secretRequests")
        .and_then(Value::as_array)
        .is_some_and(|rows| !rows.is_empty())
    {
        return event;
    }
    let mut value = (*event).clone();
    let rows = value
        .get_mut("secretRequests")
        .and_then(Value::as_array_mut);
    for row in rows.into_iter().flatten().filter_map(Value::as_object_mut) {
        for field in ["dismissible", "canReply", "lastReply", "canDismiss"] {
            row.remove(field);
        }
    }
    value.into()
}

/// Ids, states and words only, in memory: wakes an SSH-only long-poller when a card opens or closes.
pub(crate) fn secret_requests_identity(project_id: &str, session_id: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for view in store::list_for_session(project_id, session_id) {
        view.id.hash(&mut hasher);
        status_text(view.status).to_string().hash(&mut hasher);
        (
            view.reason,
            view.placeholder,
            view.last_reply,
            view.dismissed_at_ms,
        )
            .hash(&mut hasher);
    }
    hasher.finish()
}

/// Run the first sweep at startup, then wake at the next deadline even if nobody asks again.
pub(crate) fn start_expiry_sweep(state: &Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    let dir = store::files_dir(&state.paths);
    tokio::spawn(async move {
        loop {
            let folder = dir.clone();
            let Ok(deadline) = tokio::task::spawn_blocking(move || {
                if folder.is_dir() {
                    crate::platform::owner_only::restrict_dir(&folder);
                }
                store::next_sweep(&folder)
            })
            .await
            else {
                return;
            };
            // Sleep timers can pause across system suspend. Recheck wall time without rescanning files.
            while let Ok(wait) = deadline.duration_since(std::time::SystemTime::now()) {
                tokio::select! {
                    _ = shutdown.recv() => return,
                    _ = tokio::time::sleep(wait.min(Duration::from_secs(60))) => {}
                }
            }
        }
    });
}

/// Deletes saved files whose time is up (CDXC:Secrets 2026-12-05 in store.rs). On Windows it also makes
/// the folder (and the files an older gxserver left in it) this account's only.
pub(crate) fn sweep_saved_files(paths: &crate::paths::GxserverPaths) -> usize {
    let dir = store::files_dir(paths);
    if dir.is_dir() {
        crate::platform::owner_only::restrict_dir(&dir);
    }
    store::sweep_expired_files(&dir)
}

/// Stores the lines of requests that ended, then sends both chats their frames, which read those
/// lines back: the card goes and its line comes in the same frame.
async fn republish(
    state: &Arc<AppState>,
    project_id: &str,
    session_id: &str,
    forwarded: Option<&(String, String)>,
) {
    let paths = state.paths.clone();
    let _ = tokio::task::spawn_blocking(move || lines::record_finished(&paths)).await;
    crate::server::republish_session_chat(state, project_id, session_id);
    if let Some((coord_project, coord_session)) = forwarded {
        if coord_project != project_id || coord_session != session_id {
            crate::server::republish_session_chat(state, coord_project, coord_session);
        }
    }
    crate::coordinators::mark_coordinator_panels_dirty();
    let publish_state = state.clone();
    tokio::task::spawn_blocking(move || {
        let _ = publish_presentation_snapshot(&publish_state);
    });
}

/// Resolves the live coordinator chat that owns `(project_id, session_id)`, when it is an open
/// worker thread, or else the local Lead chat it is linked under (`ghostex lead link`), so a
/// linked worker's card reaches its Lead the same way a thread's reaches its coordinator. Runs in `spawn_blocking` on request creation so frame emission stays pure in-memory.
pub(super) fn resolve_forwarded_target(
    paths: &crate::paths::GxserverPaths,
    server_id: &str,
    project_id: &str,
    session_id: &str,
) -> Option<ForwardedSecretTarget> {
    let db = open_gxserver_database(paths).ok()?;
    let open_thread = crate::coordinators::read_thread(&db, project_id, session_id)
        .ok()
        .flatten()
        .filter(|thread| !thread.is_resolved());
    let (coord_project, coord_session) = match open_thread {
        Some(thread) => thread.coordinator_key(),
        None => crate::agents::lead_links::read_lead_link(&db, project_id, session_id)
            .ok()
            .flatten()?
            .lead_key(),
    };
    if coord_project == project_id && coord_session == session_id {
        return None;
    }
    let repository = DomainRepository::new(&db, server_id);
    // Only forward when the coordinator session itself still exists.
    repository
        .get_session(&coord_project, &coord_session)
        .ok()
        .flatten()?;
    let thread_title = repository
        .get_session(project_id, session_id)
        .ok()
        .flatten()
        .map(|session| crate::coordinators::session_title_of(&session))
        .filter(|title| !title.trim().is_empty())
        .unwrap_or_else(|| session_id.to_string());
    let global_ref = crate::ids::create_global_session_ref(server_id, project_id, session_id);
    Some(ForwardedSecretTarget {
        coordinator_project_id: coord_project,
        coordinator_session_id: coord_session,
        thread_title,
        global_ref,
        dismissed_at_ms: None,
    })
}

/// Tells every client when the request's card changes (it times out, its CLI stops asking, it is
/// answered) and once more when gxserver drops it, without waiting for some other frame.
///
/// CDXC:Secrets 2026-11-30 WHY:
/// The review of #913 found a saved card nobody collected stayed on every screen after gxserver dropped it at the request's deadline: this watch stopped 35 seconds after the card closed, so no frame said it was gone, and Got it answered "no longer exists". It now follows the request until it leaves the session's list.
fn watch(
    state: Arc<AppState>,
    id: String,
    project_id: String,
    session_id: String,
    mut forwarded: Option<(String, String)>,
) {
    tokio::spawn(async move {
        let mut last = Some(SecretRequestStatus::Pending);
        loop {
            tokio::time::sleep(WATCH_EVERY).await;
            if let Some((_, current_forwarded)) = store::sessions_of(&id) {
                if current_forwarded.is_some() {
                    forwarded = current_forwarded;
                }
            }
            let now = store::list_for_session(&project_id, &session_id)
                .into_iter()
                .find(|view| view.id == id)
                .map(|view| view.status);
            if now != last {
                republish(&state, &project_id, &session_id, forwarded.as_ref()).await;
            }
            if now.is_none() {
                return;
            }
            last = now;
        }
    });
}

async fn create(
    state: &Arc<AppState>,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let project_id = required(params, "projectId")?;
    let session_id = required(params, "sessionId")?;
    require_own_session(caller, &project_id, &session_id)?;
    if crate::autopilot::is_supervisor_project_id(&project_id) {
        return Err(DomainStateError::bad_request(
            crate::autopilot::NOBODY_READS_THIS_CHAT,
        ));
    }
    let timeout = params
        .get("timeoutMs")
        .and_then(Value::as_u64)
        .map(Duration::from_millis)
        .unwrap_or(store::DEFAULT_TIMEOUT);
    let paths = state.paths.clone();
    let server_id = state.metadata.server_id.clone();
    let (lookup_project, lookup_session) = (project_id.clone(), session_id.clone());
    let (forwarded_to, accepts_reference) = tokio::task::spawn_blocking(move || {
        (
            resolve_forwarded_target(&paths, &server_id, &lookup_project, &lookup_session),
            crate::secret_providers::has_one_password(&paths),
        )
    })
    .await
    .map_err(|_| DomainStateError::corrupt_state("The secret request stopped unexpectedly."))?;
    let forwarded_key = forwarded_to.as_ref().map(|target| {
        (
            target.coordinator_project_id.clone(),
            target.coordinator_session_id.clone(),
        )
    });
    let created = store::create(NewSecretRequest {
        project_id: project_id.clone(),
        session_id: session_id.clone(),
        forwarded_to,
        label: text(params, "label").unwrap_or_default(),
        reason: text(params, "reason").unwrap_or_default(),
        placeholder: text(params, "placeholder"),
        accepts_reference,
        timeout,
        ask_again: params
            .get("askAgain")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
    .map_err(request_error)?;
    let id = created.id;
    // `id` too: the `ghostex` CLI's reply carries the RPC call's own `requestId` in place of ours.
    let mut reply = json!({ "requestId": id, "id": id, "status": "pending" });
    match created.reused {
        // The card that is already open keeps its watcher; its words changed when the agent is back
        // after the user's reply.
        Some(reuse @ SecretReuse::Pending) => {
            reply["reused"] = json!(reuse.as_str());
            republish(state, &project_id, &session_id, forwarded_key.as_ref()).await;
        }
        // Already saved and showing no card: the CLI's first wait collects the file.
        Some(reuse @ SecretReuse::Saved { saved_at_ms }) => {
            reply["reused"] = json!(reuse.as_str());
            reply["savedAtMs"] = json!(saved_at_ms);
            republish(state, &project_id, &session_id, None).await;
        }
        None => {
            sweep_saved_files(&state.paths);
            republish(state, &project_id, &session_id, forwarded_key.as_ref()).await;
            watch(
                state.clone(),
                id.clone(),
                project_id,
                session_id,
                forwarded_key,
            );
        }
    }
    Ok(reply)
}

async fn wait(
    state: &Arc<AppState>,
    caller: &Principal,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let id = required(&params, "requestId")?;
    let Some(((project_id, session_id), forwarded)) = store::sessions_of(&id) else {
        return Err(request_error(SecretRequestError::NotFound));
    };
    require_own_session(caller, &project_id, &session_id)?;
    let wait_for = params
        .get("waitMs")
        .and_then(Value::as_u64)
        .map(Duration::from_millis)
        .unwrap_or(MAX_WAIT)
        .min(MAX_WAIT);
    // A CLI from before replies would read one as an answer it does not know.
    let takes_reply = params.get("takesReply") == Some(&Value::Bool(true));
    let waiting_id = id.clone();
    // Dropped with this call, also when the HTTP connection goes away mid-wait.
    struct CallerWaiting(Arc<AtomicBool>);
    impl Drop for CallerWaiting {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
            store::wake_waiters();
        }
    }
    let still_waiting = CallerWaiting(Arc::new(AtomicBool::new(true)));
    let waiting = still_waiting.0.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        store::wait(&waiting_id, wait_for, takes_reply, &waiting)
    })
    .await
    .map_err(|_| DomainStateError::corrupt_state("The secret request stopped unexpectedly."))?
    .map_err(request_error)?;
    if outcome.status != SecretRequestStatus::Pending {
        let forwarded = store::sessions_of(&id)
            .and_then(|(_, target)| target)
            .or(forwarded);
        republish(state, &project_id, &session_id, forwarded.as_ref()).await;
    }
    let mut result = json!({ "requestId": id, "status": status_text(outcome.status) });
    if let Some(reply) = outcome.reply {
        result["reply"] = json!(reply);
    }
    if let Some(file) = outcome.file {
        result["file"] = json!(file.to_string_lossy());
    }
    // How long the file is kept, for the CLI's "saved" line; an older CLI ignores it.
    if let Some(kept) = outcome.kept {
        result["keep"] = json!(kept.keep.as_str());
        result["fileExpiresAtMs"] = json!(kept.expires_at_ms);
    }
    Ok(result)
}

/// CDXC:Secrets 2026-11-18 WHY:
/// Cancelling is the asking session's own step too, like waiting: the security review of #669 found
/// any caller holding a request's id could close another session's card. Only the CLI cancels, with
/// the session's token; the app and phone decline through `answerSecretRequest`.
async fn cancel(
    state: &Arc<AppState>,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let id = required(params, "requestId")?;
    let Some(((project_id, session_id), forwarded)) = store::sessions_of(&id) else {
        return Ok(json!({ "requestId": id, "cancelled": false }));
    };
    require_own_session(caller, &project_id, &session_id)?;
    let cancelled = store::cancel(&id);
    if cancelled {
        republish(state, &project_id, &session_id, forwarded.as_ref()).await;
    }
    Ok(json!({ "requestId": id, "cancelled": cancelled }))
}

/// How long a waiting CLI has to take the user's reply before it goes into the agent's chat.
const REPLY_PICKUP: Duration = Duration::from_secs(5);
/// How long an agent that is off reading a reply has to come back for the answer that followed it.
const ANSWER_PICKUP: Duration = Duration::from_secs(30);

/// How often words for the agent's chat are tried when its chat does not take them.
const TELL_TRIES: usize = 5;

/// Sends `text` to the agent that asked, as the user's own message in its chat. Whether the chat
/// took it.
async fn tell_agent(state: &Arc<AppState>, project_id: &str, session_id: &str, text: &str) -> bool {
    let body = json!({
        "params": {
            "projectId": project_id,
            "sessionId": session_id,
            "text": text,
            "sendRequestId": uuid::Uuid::new_v4().to_string(),
        }
    });
    crate::session_chat_send::handle_send_session_chat_message_http(
        state,
        "/api/sendSessionChatMessage".to_string(),
        uuid::Uuid::new_v4().to_string(),
        &body,
    )
    .await
    .response
    .status()
    .is_success()
}

/// The user's words back to the agent that asked, with the request still open.
///
/// CDXC:Secrets 2026-12-25 DECISION:
/// User, of the secret card: "please add a button to reply to this". The card takes the Inbox's own
/// Reply, for "where do I find this key?" or "use the old one": it answers and closes nothing, and the
/// agent is told so.
///
/// CDXC:Secrets 2026-12-25 WHY:
/// The agent is blocked inside `ghostex secret request`, so a chat message would reach it only after
/// the request ended. The waiting command returns the words instead, and the agent asks again to
/// go on waiting on the same card. Without a command to take them they go into the agent's chat.
async fn reply(
    state: &Arc<AppState>,
    params: &Map<String, Value>,
    words: &str,
) -> Result<Value, DomainStateError> {
    use ghostex_gx_chat_core::composer::secret_like;
    if secret_like::private_paste(words) || secret_like::looks_like_secret(words) {
        return Err(DomainStateError::bad_request(
            "This looks like the key itself. Put it in the private field, not in a reply.",
        ));
    }
    let answering = (
        required(params, "projectId")?,
        required(params, "sessionId")?,
    );
    let id = required(params, "requestId")?;
    let (paths, asked, words) = (state.paths.clone(), id.clone(), words.to_string());
    let ((project_id, session_id), forwarded) = tokio::task::spawn_blocking(move || {
        let sessions = answerable_sessions(&paths, &answering, &asked, false)?;
        store::reply(&sessions.0 .0, &sessions.0 .1, &asked, &words).map_err(request_error)?;
        Ok::<_, DomainStateError>(sessions)
    })
    .await
    .map_err(|_| DomainStateError::corrupt_state("The secret request stopped unexpectedly."))??;
    republish(state, &project_id, &session_id, forwarded.as_ref()).await;
    let (state, sent) = (state.clone(), id.clone());
    tokio::spawn(async move {
        for _ in 0..TELL_TRIES {
            tokio::time::sleep(REPLY_PICKUP).await;
            let Some((label, words)) = store::take_unheard_reply(&sent) else {
                return;
            };
            let text = format!(
                "About your secret request \"{label}\": {words}\n\n(The card is still open. Run the same `ghostex secret request` again to wait for the answer.)"
            );
            if tell_agent(&state, &project_id, &session_id, &text).await {
                return;
            }
            store::return_unheard_reply(&sent, words);
        }
    });
    Ok(json!({ "requestId": id, "ok": true }))
}

/// The session a request belongs to and the chat its card is forwarded to, when `answering` is one of
/// the two; `closing` is a Got it, which works in a coordinator's chat after its thread is done too.
fn answerable_sessions(
    paths: &crate::paths::GxserverPaths,
    answering: &(String, String),
    id: &str,
    closing: bool,
) -> Result<((String, String), Option<(String, String)>), DomainStateError> {
    let not_found = || request_error(SecretRequestError::NotFound);
    let (asked_by, forwarded) = store::sessions_of(id).ok_or_else(not_found)?;
    let allowed = asked_by == *answering
        || forwarded.as_ref() == Some(answering)
            && open_gxserver_database(paths).ok().is_some_and(|db| {
                let (project_id, session_id) = (&asked_by.0, &asked_by.1);
                let thread = crate::coordinators::read_thread(&db, project_id, session_id)
                    .ok()
                    .flatten()
                    .filter(|thread| thread.coordinator_key() == *answering);
                match thread {
                    Some(thread) => closing || !thread.is_resolved(),
                    // The Lead chat a linked session's card is forwarded to.
                    None => crate::agents::lead_links::read_lead_link(&db, project_id, session_id)
                        .ok()
                        .flatten()
                        .is_some_and(|link| link.lead_key() == *answering),
                }
            });
    if allowed {
        Ok((asked_by, forwarded))
    } else {
        Err(not_found())
    }
}

/// Only a missing choice comes from a client that predates Keep.
pub(super) fn answer_keep(value: Option<&Value>) -> Result<SecretKeep, DomainStateError> {
    match value {
        None => Ok(SecretKeep::default()),
        Some(value) => value.as_str().and_then(SecretKeep::parse).ok_or_else(|| {
            DomainStateError::bad_request(
                "answer.keep must be always, hour, day, threeDays, week or month.",
            )
        }),
    }
}

/// The user's answer. The value is only ever moved: into the private file, or (for a 1Password
/// reference) into 1Password's read and then the file. Errors never repeat it.
///
/// Only the owner's devices answer (`Capability::OwnerSecrets`); the route gate refuses everyone
/// else already, and this check keeps a reference from ever being read for them.
async fn answer(
    state: &Arc<AppState>,
    caller: &Principal,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    if !caller.has(Capability::OwnerSecrets) {
        return Err(forbidden(
            "Only you can answer a secret request, from Ghostex on your computer or phone.",
        ));
    }
    let project_id = required(&params, "projectId")?;
    let session_id = required(&params, "sessionId")?;
    let id = required(&params, "requestId")?;
    let answer = params
        .get("answer")
        .and_then(Value::as_object)
        .ok_or_else(|| DomainStateError::bad_request("answer is required."))?;
    if answer.get("type").and_then(Value::as_str) == Some("reply") {
        let words = answer
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default();
        return reply(state, &params, words).await;
    }
    let reply = match answer.get("type").and_then(Value::as_str) {
        Some("decline") => SecretAnswer::Decline,
        Some("dismiss") => SecretAnswer::Dismiss,
        Some("save" | "attach") => SecretAnswer::Save(
            answer
                .get("secret")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            answer_keep(answer.get("keep"))?,
        ),
        _ => {
            return Err(DomainStateError::bad_request(
                "answer.type must be save, attach, decline, reply or dismiss.",
            ))
        }
    };
    let paths = state.paths.clone();
    // Attach is an owner-only write on this chat's server. No provider lookup,
    // waiter, public card, caller-supplied filename or agent input.
    if answer.get("type").and_then(Value::as_str) == Some("attach") {
        let SecretAnswer::Save(value, keep) = reply else {
            unreachable!()
        };
        let about = About {
            // The name the user gave it; an older app sends none.
            label: answer
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            project_id,
            session_id,
            ..Default::default()
        };
        let file = tokio::task::spawn_blocking(move || store::attach(&paths, &value, keep, about))
            .await
            .map_err(|_| request_error(SecretRequestError::StoreFailed))?
            .map_err(request_error)?;
        return Ok(json!({"file":file}));
    }
    let (answer_project, answer_session, answer_id) =
        (project_id.clone(), session_id.clone(), id.clone());
    let (republish_owner, republish_forwarded) = tokio::task::spawn_blocking(move || {
        let dismiss = matches!(reply, SecretAnswer::Dismiss);
        let answering = (answer_project, answer_session);
        if dismiss && store::sessions_of(&answer_id).is_none() {
            return Ok((answering, None));
        }
        let ((req_project, req_session), forwarded) =
            answerable_sessions(&paths, &answering, &answer_id, dismiss)?;
        let reply = match reply {
            SecretAnswer::Save(value, keep) => {
                match crate::secret_providers::resolve_typed_reference(&paths, &value) {
                    Some(Ok(read)) => SecretAnswer::Save(read, keep),
                    Some(Err(message)) => return Err(DomainStateError::bad_request(message)),
                    None => SecretAnswer::Save(value, keep),
                }
            }
            decline => decline,
        };
        match store::answer(&paths, &req_project, &req_session, &answer_id, reply) {
            // Already gone (dropped at its deadline): the card only needs the frame that removes it.
            Err(SecretRequestError::NotFound) if dismiss => {
                Ok(((req_project, req_session), forwarded))
            }
            Ok(()) => Ok(((req_project, req_session), forwarded)),
            Err(error) => Err(request_error(error)),
        }
    })
    .await
    .map_err(|_| DomainStateError::corrupt_state("The secret request stopped unexpectedly."))??;
    republish(
        state,
        &republish_owner.0,
        &republish_owner.1,
        republish_forwarded.as_ref(),
    )
    .await;
    if store::unheard_answer(&id).is_some() {
        let (state, id) = (state.clone(), id.clone());
        let (project_id, session_id) = republish_owner;
        tokio::spawn(async move {
            for _ in 0..TELL_TRIES {
                tokio::time::sleep(ANSWER_PICKUP).await;
                let Some((label, status)) = store::unheard_answer(&id) else {
                    return;
                };
                let text = if status == SecretRequestStatus::Saved {
                    format!("I saved \"{label}\". Run the same `ghostex secret request` again to get its file.")
                } else {
                    format!("I declined \"{label}\". Carry on without it.")
                };
                if tell_agent(&state, &project_id, &session_id, &text).await {
                    return;
                }
            }
        });
    }
    Ok(json!({ "requestId": id, "ok": true }))
}

pub(crate) async fn handle_secret_request_http(
    state: &Arc<AppState>,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let result = match endpoint_path.as_str() {
        "/api/createSecretRequest" => create(state, caller, &params).await,
        "/api/waitSecretRequest" => wait(state, caller, params).await,
        "/api/cancelSecretRequest" => cancel(state, caller, &params).await,
        "/api/answerSecretRequest" => answer(state, caller, params).await,
        saved::LIST_ENDPOINT | saved::DESCRIBE_ENDPOINT => {
            let (state, caller) = (state.clone(), caller.clone());
            let list = endpoint_path == saved::LIST_ENDPOINT;
            tokio::task::spawn_blocking(move || {
                if list {
                    saved::list(&state, &caller, &params)
                } else {
                    saved::describe(&state, &caller, &params)
                }
            })
            .await
            .unwrap_or_else(|_| {
                Err(DomainStateError::corrupt_state(
                    "Reading the saved secrets stopped unexpectedly.",
                ))
            })
        }
        _ => Err(DomainStateError::not_found(
            "Unknown secret request endpoint.",
        )),
    };
    match result {
        Ok(value) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, value),
        ),
        Err(error) if error.code == "forbidden" => routed_json(
            Some(endpoint_path),
            StatusCode::FORBIDDEN,
            rpc_error(error.code, error.message, Some(request_id)),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}
