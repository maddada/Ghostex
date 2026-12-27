//! A model change that cannot be applied: the red sidebar dot it raises and the log line that
//! explains it.

use serde_json::{json, Value};

use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;
use crate::session_chat_compacting::SessionChatCompactingPublisher;
use crate::session_chat_model_selection::PendingModelSelection;
use crate::storage::open_gxserver_database;

/// Runtime-settings key holding the reason, published as `modelSelectionFailure`.
pub(crate) const MODEL_SELECTION_FAILURE_KEY: &str = "sessionChatModelSelectionFailure";

/// How long a retrying change may keep failing before it counts as failed. A change can wait a
/// few seconds for the agent's input box or a brief rate limit on any ordinary turn; that must
/// not flash the dot, and nothing waits past this.
pub(crate) const STUCK_AFTER_MS: i64 = 30_000;

/// The failure reason a session carries, while it carries one.
pub(crate) fn session_model_selection_failure(session: &Value) -> Option<String> {
    session
        .get("runtimeSettings")
        .and_then(|settings| settings.get(MODEL_SELECTION_FAILURE_KEY))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// CDXC:SessionChat 2026-12-15 DECISION:
/// User, answering Q1580 on GitHub #1596 ("Send on the current model"): a failed model change never blocks later messages. A model change the agent refused for good, or one still failing after 30 seconds of retries, still marks the session (the sidebar draws a red dot with the reason) and writes one `sessionChatModelSelectionFailed` line with the terminal screen to the send-failure log, but messages after it go to the agent on whatever model it runs now. Picking a model again, or Codex's screen later showing the pick, clears the mark. This supersedes the 2026-09-27 decision ("we shouldn't send on wrong model"), under which messages stayed held behind the failed change (a Codex pick that ended on xhigh instead of high refused every later message until someone picked again).
/// CDXC:SessionChat 2026-10-31 DECISION:
/// User, answering Q1 on GitHub #374: a refused mode gets no red dot, since the menu now explains it. A mode the agent's own cycle leaves out ends quietly in session_chat_model_selection.rs (`mode_was_refused`) and is greyed with how to turn it on (session_chat_mode_availability.rs). Any other failed model change keeps the dot.
/// CDXC:SessionChat 2026-12-27 WHY:
/// GitHub #2774: previously this module tracked `first_failures()` only in memory and emitted
/// `final: false` after 30 seconds without transitioning `session_chat_model_selections.state` to
/// `'failed'`, leaving the chat stuck on "Changing model" with no "Model change failed" row.
/// `session_chat_model_selection.rs` now persists `failingSince` in SQLite and promotes both
/// permanent refusals and changes still failing after `STUCK_AFTER_MS` to `state = 'failed'`,
/// calling this only once the change has actually failed so the dot, the card, the log line and
/// unblocking waiting messages stay in lockstep.
/// SEE-ALSO: session_chat_queue_runtime/scheduler.rs (lets prompts past a failed change), session_chat_send/send_http.rs (holds a new send behind a pending change, not a failed one), packages/gx-core/src/sidebar_view/rows.rs and apps/desktop/src/app/native_sidebar/status.rs (the red dot).
pub(crate) async fn note_model_selection_failure(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    pending: &PendingModelSelection,
    error: &DomainStateError,
    final_failure: bool,
    failing_since: i64,
) {
    if !final_failure {
        return;
    }
    let since = if failing_since > 0 {
        failing_since
    } else {
        chrono::Utc::now().timestamp_millis()
    };
    // The connection must not live across the log write's await.
    let session = {
        let Ok(db) = open_gxserver_database(&state.paths) else {
            return;
        };
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
            return;
        };
        session
    };
    if session_model_selection_failure(&session).is_some() {
        return;
    }
    let reason = ghostex_gx_chat_core::menus::picker::hold_card::model_selection_failure_reason(
        &pending.model,
        &pending.effort,
        &error.message,
    );
    SessionChatCompactingPublisher::new(state).replace_marker(
        project_id,
        session_id,
        MODEL_SELECTION_FAILURE_KEY,
        &reason,
        false,
    );
    let zmx_name = session
        .get("zmxName")
        .and_then(Value::as_str)
        .map(str::to_string);
    crate::session_chat_send_diagnostics::record_model_selection_failure(
        state,
        project_id,
        session_id,
        zmx_name,
        json!({
            "selectionId": pending.id,
            "model": pending.model,
            "effort": pending.effort,
            "scope": pending.scope,
            "options": pending.options,
            "code": error.code,
            "message": error.message,
            "final": final_failure,
            "failingSinceMs": since,
        }),
    )
    .await;
}

pub(crate) fn clear_model_selection_failure(state: &AppState, project_id: &str, session_id: &str) {
    SessionChatCompactingPublisher::new(state).publish_marker(
        project_id,
        session_id,
        MODEL_SELECTION_FAILURE_KEY,
        None,
    );
}
