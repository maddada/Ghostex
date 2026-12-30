//! How many terminals and agents an update of this computer's Ghostex ends, for whoever starts it from another computer or a phone.
//!
//! In native Windows the updater ends them, everywhere else they keep running: the reason is in apps/desktop/src/app/updates/ends_sessions.rs, which counts the same running chats and terminals for the update window on the computer itself. In WSL this gxserver runs inside Linux, so it says nothing here.
use serde_json::{json, Value};

use crate::agents::session_is_draft;
use crate::domain::DomainRepository;
use crate::presentation::provider_session_state;
use crate::server::AppState;
use crate::storage::open_gxserver_database;

/// `updateEndsSessions` of the update status: how many run now, or null where an update keeps them and when the list can't be read. A client reads null from a Windows computer, or a status without the field (an older Ghostex), as "some may end".
pub(super) fn sessions_app_update_ends(state: &AppState) -> Value {
    if !cfg!(windows) {
        return Value::Null;
    }
    let count = open_gxserver_database(&state.paths).ok().and_then(|db| {
        DomainRepository::new(&db, &state.metadata.server_id)
            .running_sessions()
            .ok()
            .map(|sessions| {
                sessions
                    .iter()
                    .filter(|session| has_started(session))
                    .count()
            })
    });
    json!(count)
}

/// Not a new chat that nobody wrote in yet: it is `running` too, with no program behind it until its agent starts.
fn has_started(session: &Value) -> bool {
    !session_is_draft(session) || provider_session_state(session) == "exists"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_chat_counts_once_its_agent_has_started() {
        let session = |draft: bool, provider: &str| {
            json!({
                "sessionId": "G1",
                "kind": "agent",
                "lifecycleState": "running",
                "runtimeSettings": if draft { json!({ "draftStatus": "draft" }) } else { json!({}) },
                "providerState": { "lifecycleState": provider },
            })
        };
        assert!(!has_started(&session(true, "unknown")));
        assert!(!has_started(&session(true, "missing")));
        assert!(has_started(&session(true, "exists")));
        assert!(has_started(&session(false, "unknown")));
    }
}
