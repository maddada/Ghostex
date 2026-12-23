//! Whether a chat Ghostex moved to another account, or continued after a limit, has carried on.
use chrono::{DateTime, Duration, Utc};
use serde_json::Value;

/// How long a chat that never answers holds back what waits for its answer.
const ANSWER_WAIT: Duration = Duration::minutes(10);

fn time(value: &Value) -> Option<DateTime<Utc>> {
    value
        .as_str()
        .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
        .map(|at| at.with_timezone(&Utc))
}

/// BLOCKING. Whether the agent wrote or finished something after `since`: its conversation says so,
/// or its hooks reported the end of a turn (a conversation Ghostex cannot read).
pub(crate) fn answered_since(session: &Value, since: DateTime<Utc>) -> bool {
    crate::session_chat_notice_progress::last_answer_at(session).is_some_and(|at| at > since)
        || super::api_errors::last_try_answered(
            session["projectId"].as_str().unwrap_or_default(),
            session["sessionId"].as_str().unwrap_or_default(),
            Some(since),
        )
}

/// Whether the session is on its way to another account or being continued, or was continued and
/// has not answered yet. Restarting its agent now would lose the message that carries it on.
/// `sentAt` is when that message was about to go out, so a quick answer still counts; a recovery
/// that ended because the agent answered has none.
pub(crate) async fn unanswered(session: &Value) -> bool {
    let runtime = &session["runtimeSettings"];
    if runtime["accountSwitchAttempt"].is_string()
        || matches!(
            runtime["accountSwitch"]["phase"].as_str(),
            Some("switching" | "resuming" | "continuing")
        )
        || runtime["accountRecovery"]["status"] == "retrying"
    {
        return true;
    }
    let Some(sent_at) = (runtime["accountRecovery"]["status"] == "resumed")
        .then(|| time(&runtime["accountRecovery"]["sentAt"]))
        .flatten()
        .filter(|at| Utc::now() - *at < ANSWER_WAIT)
    else {
        return false;
    };
    let session = session.clone();
    tokio::task::spawn_blocking(move || !answered_since(&session, sent_at))
        .await
        .unwrap_or(true)
}
