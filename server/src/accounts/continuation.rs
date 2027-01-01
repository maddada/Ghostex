use super::endpoint;
use crate::{
    domain::{DomainRepository, DomainStateError},
    server::AppState,
};
use serde_json::{json, Map, Value};
use std::{sync::Arc, time::Duration};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SwitchSource {
    Manual,
    Automatic,
    /// `ghostex agents switch-account --force`: chosen by hand, interrupts a running turn and continues it with "." like an automatic switch (accounts/cli.rs).
    Forced,
    /// The limit card's "Use Personal once" in a Space (space_pool.rs): chosen by hand for now. A chat the limit stopped goes on at once; one that wasn't running has nothing to go on with.
    Once {
        goes_on: bool,
    },
    /// Ghostex's own pick for the message being sent, which is the continuation (disabled.rs).
    WithMessage,
}

impl SwitchSource {
    /// Whether the switch sends nothing by itself.
    pub(super) fn stays_quiet(self) -> bool {
        matches!(
            self,
            Self::Manual | Self::WithMessage | Self::Once { goes_on: false }
        )
    }
}

/// Refused before anything reached the agent: Ghostex's own message has to wait, or is not wanted
/// any more (`still_wanted`).
pub(crate) const NOT_READY: &str = "accountRecoveryNotReady";

/// Whether a refused send never reached the agent, so sending it again cannot repeat it: the input
/// is busy or not there yet, the session is starting, or its Native host never picked it up
/// (`ChannelError::Unavailable` withdraws the command). A send the agent took without confirming
/// (`deliveryUnconfirmed`) is never one of these.
pub(crate) fn not_ready(error: &DomainStateError) -> bool {
    matches!(
        error.code,
        "composerNotReady"
            | "promptWaiting"
            | NOT_READY
            | crate::session_chat_send_wake::SESSION_CHAT_SESSION_STARTING
            | crate::session_chat_send_wake::SESSION_CHAT_AGENT_BUSY
    )
}

/// Whether choosing `account` for the session retries a failed switch that was to carry the chat on.
///
/// CDXC:AgentProviders 2026-12-23 DECISION:
/// User picked the repair of the card's Retry on the page "Why some chats stop for good at a usage limit": Retry switched the account but, being a choice by hand, never told the chat to carry on, so the chat sat there switched and silent. It now continues exactly when the switch that failed would have.
pub(crate) fn retries_owed_carry_on(session: &Value, account: &str) -> bool {
    let switch = &session["runtimeSettings"]["accountSwitch"];
    switch["phase"] == "failed"
        && switch["toAccountId"] == account
        && switch["carriesOn"]
            .as_bool()
            // A switch an older version recorded.
            .unwrap_or_else(|| matches!(switch["source"].as_str(), Some("automatic" | "autopilot")))
}

/// Whether the message Ghostex is about to send by itself is still wanted: its recovery (or its
/// wait for a reset, quota_wait.rs) is still trying, and a carry-on still holds its claim. Stop, a
/// message of the user's and a newer switch all end that.
pub(crate) fn still_wanted(
    session: &Value,
    source: crate::session_chat_queue_runtime::SessionChatMessageSource,
) -> bool {
    use crate::session_chat_queue_runtime::SessionChatMessageSource;
    let runtime = &session["runtimeSettings"];
    let retrying = runtime["accountRecovery"]["status"] == "retrying";
    match source {
        SessionChatMessageSource::AccountSwitch(claim) => {
            retrying && runtime["accountRecovery"]["claim"] == claim.to_string()
        }
        SessionChatMessageSource::AutomaticRecovery => {
            retrying || runtime[super::quota_wait::RUNTIME_KEY]["status"] == "resuming"
        }
        _ => true,
    }
}

/// [`still_wanted`] read from the stored session at the moment it is asked, for the sends that go
/// straight to an agent; `None` for messages somebody wrote, which always go.
///
/// CDXC:AgentProviders 2026-12-23 WHY:
/// A carry-on for a Native chat used to be checked only before the several seconds of screen and channel reads that come ahead of the send, so a Stop pressed in between was followed by the "." anyway. The check now runs under the lock that puts the message in the agent's queue, and Stop then takes back what the agent has not picked up (`pi_chat_channel::withdraw_unwanted`).
pub(crate) fn still_wanted_check(
    state: &AppState,
    target: &crate::session_chat_send::SessionChatSendTarget,
    source: crate::session_chat_queue_runtime::SessionChatMessageSource,
) -> Option<crate::pi_chat_channel::StillWanted> {
    use crate::session_chat_queue_runtime::SessionChatMessageSource;
    if !matches!(
        source,
        SessionChatMessageSource::AccountSwitch(_) | SessionChatMessageSource::AutomaticRecovery
    ) {
        return None;
    }
    let paths = state.paths.clone();
    let server_id = state.metadata.server_id.clone();
    let (project, session) = (target.project_id.clone(), target.session_id.clone());
    Some(Arc::new(move || {
        crate::storage::open_gxserver_database(&paths)
            .ok()
            .and_then(|db| {
                DomainRepository::new(&db, &server_id)
                    .get_session(&project, &session)
                    .ok()
                    .flatten()
            })
            .is_some_and(|row| still_wanted(&row, source))
    }))
}

pub(crate) fn not_ready_error() -> DomainStateError {
    DomainStateError {
        code: NOT_READY,
        message: "Automatic recovery is waiting for the session to be ready.".into(),
    }
}

/// CDXC:AgentProviders 2026-09-11 DECISION:
/// User: manually switching accounts must not send a "." or start a turn, even on a prompted session. This supersedes the earlier continuation after every prompted switch.
/// The one exception is `ghostex agents switch-account --force` (user, 2026-10-14: "also add --force but force needs to send \".\" after the switch"), which continues like an automatic switch.
/// Automatic switches send one literal "." once the agent input is ready. Drafts keep their input unsent, and configured same-account error recovery keeps its own continuation flow.
/// Stop or a manual send cancels the claim.
/// Since 2026-12-24 a line under that "." tells the agent that Ghostex sent it, which is how the chat knows not to show it (session_chat_queue_runtime/ghostex_mark.rs); a "." alone can't be told from the user's.
///
/// CDXC:AgentProviders 2026-12-23 DECISION:
/// User (Q2379 `once-more`): an uncertain "." is sent once more, only if the chat is idle and has no new answer; after that the card shows. This replaces "an uncertain delivery is never replayed" of 2026-09-11, which left the chat silent for good. What is owed is kept in carry_on.rs; a send the agent took, or may have taken, ends here and the 30-second pass there decides the rest.
pub(crate) fn start(
    state: &AppState,
    repo: &DomainRepository<'_>,
    session: &Value,
    source: SwitchSource,
) -> Result<(), DomainStateError> {
    let project = session["projectId"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let id = session["sessionId"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let session = repo
        .get_session(&project, &id)?
        .ok_or_else(|| DomainStateError::not_found("Session not found."))?;
    // Nothing to continue in a session with no conversation yet (agents/no_conversation.rs).
    if source.stays_quiet()
        || super::apart::has_no_conversation(repo.db, &super::store::read(repo.db)?, &session)?
    {
        let mut runtime = session["runtimeSettings"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        super::switch_progress::set_phase(&mut runtime, "success", None);
        endpoint::update_session_changes(repo, &session, &runtime, Map::new())?;
        super::switch_progress::publish(state, &session);
        crate::server::request_report_retry(&(project, id));
        return Ok(());
    }
    let mut runtime = session["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    super::switch_progress::set_phase(&mut runtime, "continuing", None);
    super::carry_on::owe(&mut runtime, &session, None, None);
    begin(
        state,
        repo,
        &session,
        runtime,
        source == SwitchSource::Automatic,
    )
}

/// Sends the "." a chat still has to get (carry_on.rs), without the card of a running switch. The
/// caller holds `accounts.mutations`.
pub(super) fn send_again(
    state: &AppState,
    repo: &DomainRepository<'_>,
    session: &Value,
) -> Result<(), DomainStateError> {
    let runtime = session["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    begin(state, repo, session, runtime, true)?;
    endpoint::publish(state, repo, session)
}

/// Claims the session for one "." and sends it as soon as the agent takes it.
fn begin(
    state: &AppState,
    repo: &DomainRepository<'_>,
    session: &Value,
    mut runtime: Map<String, Value>,
    automatic: bool,
) -> Result<(), DomainStateError> {
    let project = session["projectId"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let id = session["sessionId"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let claim = uuid::Uuid::new_v4();
    runtime.insert("accountRecoverySuppressed".into(), json!(false));
    super::api_errors::switch_recovery(
        &mut runtime,
        Some(json!({
            "status":"retrying", "trigger":"accountSwitch", "claim":claim.to_string(), "attempt":0,
            "reason":"Waiting for the agent input to continue on this account.",
            "updatedAt":chrono::Utc::now().to_rfc3339()
        })),
        automatic,
    );
    let sending = Sending::new(claim);
    endpoint::update_session_changes(repo, session, &runtime, Map::new())?;
    super::switch_progress::publish(state, session);
    let state = Arc::new(state.clone());
    tokio::spawn(async move {
        let _sending = sending;
        deliver(state, project, id, claim).await;
    });
    Ok(())
}

/// The claims this gxserver is sending for, so a claim nobody works on any more (its task ended
/// without an answer) is not waited for.
static SENDING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

struct Sending(String);

impl Sending {
    fn new(claim: uuid::Uuid) -> Self {
        let claim = claim.to_string();
        SENDING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(claim.clone());
        Self(claim)
    }
}

impl Drop for Sending {
    fn drop(&mut self) {
        SENDING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

/// Whether a "." for the session is on its way right now.
pub(super) fn sending(session: &Value) -> bool {
    let recovery = &session["runtimeSettings"]["accountRecovery"];
    recovery["status"] == "retrying"
        && recovery["claim"].as_str().is_some_and(|claim| {
            SENDING
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(claim)
        })
}

/// How long a chat that is not ready is tried again before its card says so. The card that covers
/// the chat meanwhile must not stay up for good.
const READY_WAIT: Duration = Duration::from_secs(300);

async fn deliver(state: Arc<AppState>, project: String, session_id: String, claim: uuid::Uuid) {
    let claim_text = claim.to_string();
    let detector = crate::session_chat_options::SessionChatOptionDetector::new(&state);
    let mut shutdown = state.shutdown_tx.subscribe();
    let give_up = tokio::time::Instant::now() + READY_WAIT;
    let mut sent_at = Value::Null;
    let result = loop {
        let row = {
            let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
                return;
            };
            let repo = DomainRepository::new(&db, &state.metadata.server_id);
            let Ok(Some(row)) = repo.get_session(&project, &session_id) else {
                return;
            };
            row
        };
        if row
            .pointer("/runtimeSettings/accountRecovery/claim")
            .and_then(Value::as_str)
            != Some(claim_text.as_str())
        {
            return;
        }
        // Nothing is owed any more: it answered (the 30-second pass saw it), or was closed.
        if !super::carry_on::owed(&row) {
            break Ok(());
        }
        // It got going by itself (a message typed in its terminal, a background task that ended).
        let answered = {
            let row = row.clone();
            tokio::task::spawn_blocking(move || super::carry_on::already_answered(&row)).await
        };
        if answered.unwrap_or(false) {
            break Ok(());
        }
        if row["lifecycleState"] == "running" {
            let agent = crate::session_chat_composer::session_chat_composer_agent_id(&row);
            let detection = detector
                .detect(&project, &session_id, agent.as_deref(), true)
                .await;
            let blocked = detection.notice.as_ref().is_some_and(|notice| {
                notice.blocks_queued_delivery() && !super::recovery::retryable(notice)
            });
            // A model change queued with the switch (model_fallback.rs) goes first, so the "."
            // runs on the new model; one that failed holds nothing back.
            let model_pending = {
                let db = crate::storage::open_gxserver_database(&state.paths).ok();
                db.and_then(|db| {
                    crate::session_chat_model_selection::read_pending(&db, &project, &session_id)
                })
                .is_some_and(|pending| pending.state != "failed")
            };
            if detection.captured
                && !blocked
                && !model_pending
                && detection.prompt.is_none()
                && detection.composer.state
                    == crate::session_chat_composer::SessionChatComposerState::Ready
                // Not counted: Stop, a message or a newer switch took the claim, the note is gone, or
                // the row can't be written. The next look tells which.
                && super::carry_on::count_send(&state, &project, &session_id, &claim_text, true)
            {
                super::api_errors::note_continuation(&project, &session_id, &claim_text, ".");
                sent_at = json!(chrono::Utc::now().to_rfc3339());
                let sent = crate::session_chat_queue_runtime::send_session_chat_message_internal(
                    &state,
                    &project,
                    &session_id,
                    ".",
                    &[],
                    crate::session_chat_queue_runtime::SessionChatMessageSource::AccountSwitch(
                        claim,
                    ),
                )
                .await;
                match sent {
                    Err(error) if not_ready(&error) => {
                        super::carry_on::count_send(
                            &state,
                            &project,
                            &session_id,
                            &claim_text,
                            false,
                        );
                    }
                    result => break result.map(|_| ()),
                }
            }
        }
        if tokio::time::Instant::now() >= give_up {
            break Err(DomainStateError {
                code: NOT_READY,
                message: "The agent didn't get ready to carry on.".to_string(),
            });
        }
        tokio::select! {
            _ = shutdown.recv() => return,
            _ = tokio::time::sleep(Duration::from_secs(1)) => {},
        }
    };
    let _gate = state.accounts.mutation_gate();
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let repo = DomainRepository::new(&db, &state.metadata.server_id);
    let Ok(Some(row)) = repo.get_session(&project, &session_id) else {
        return;
    };
    if row
        .pointer("/runtimeSettings/accountRecovery/claim")
        .and_then(Value::as_str)
        != Some(claim_text.as_str())
    {
        return;
    }
    let mut runtime = row["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let ok = result.is_ok();
    // The account is there either way; whether the chat carried on is the note's (carry_on.rs).
    super::switch_progress::set_phase(&mut runtime, "success", None);
    runtime["accountRecovery"]["status"] = json!("resumed");
    runtime["accountRecovery"]["reason"] = json!(match &result {
        Ok(()) => "Continuation sent on the selected account.",
        Err(error) => error.message.as_str(),
    });
    runtime["accountRecovery"]["updatedAt"] = json!(chrono::Utc::now().to_rfc3339());
    if ok {
        runtime["accountRecovery"]["sentAt"] = sent_at;
    }
    if result.is_err_and(|error| not_ready(&error)) {
        super::carry_on::give_up(&mut runtime);
    }
    if endpoint::update_session_changes(&repo, &row, &runtime, Map::new()).is_ok() {
        let _ = endpoint::publish(&state, &repo, &row);
    }
    if ok {
        // Flush any coordinator reports held while this coordinator waited on its old account's limit.
        crate::server::request_report_retry(&(project.clone(), session_id.clone()));
    }
    // Looks again once the chat had time to answer.
    super::api_errors::wake_at(
        &state,
        &project,
        &session_id,
        chrono::Utc::now() + super::carry_on::SETTLE + chrono::Duration::seconds(1),
    );
}
