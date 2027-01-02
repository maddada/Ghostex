//! How many terminals and agents an update of this computer's Ghostex ends, for whoever starts it from another computer or a phone.
//!
//! Only some installs in native Windows end them, everywhere else they keep running: the reason is in apps/desktop/src/app/updates/ends_sessions.rs, which counts the same running chats and terminals for the update window on the computer itself. In WSL this gxserver runs inside Linux, so it says nothing here.
use serde_json::{json, Value};

use crate::agents::session_is_draft;
use crate::domain::DomainRepository;
use crate::presentation::{effective_lifecycle_state, provider_session_state};
use crate::server::AppState;
use crate::storage::open_gxserver_database;

/// Whether an update of this computer's Ghostex leaves its terminals and agents running.
#[cfg(windows)]
pub(crate) fn app_update_keeps_sessions() -> bool {
    crate::platform::windows_app_dirs::windows_app_dirs()
        .iter()
        .find(|app| app.is_dir())
        .is_some_and(|app| ghostex_paths::windows_running_programs::update_keeps_sessions(app))
}

#[cfg(not(windows))]
pub(crate) fn app_update_keeps_sessions() -> bool {
    true
}

/// `updateEndsSessions` of the update status: how many an update ends now, 0 on a Windows computer that keeps them (`updateKeepsSessions` says it always does, so nothing that starts later ends either). Null on other systems and when the list can't be read: a client reads null from a Windows computer, or a status without the field (an older Ghostex), as "some may end".
pub(super) fn sessions_app_update_ends(state: &AppState) -> Value {
    if !cfg!(windows) {
        return Value::Null;
    }
    if app_update_keeps_sessions() {
        return json!(0);
    }
    let count = open_gxserver_database(&state.paths).ok().and_then(|db| {
        DomainRepository::new(&db, &state.metadata.server_id)
            .running_sessions()
            .ok()
            .map(|sessions| {
                sessions
                    .iter()
                    .filter(|session| runs_a_program(session))
                    .count()
            })
    });
    json!(count)
}

/// Not one whose terminal is known to be gone, as after a restart of the computer, and not a new chat that nobody wrote in yet: both are stored as `running`, with no program behind them.
fn runs_a_program(session: &Value) -> bool {
    effective_lifecycle_state(session) == "running"
        && (!session_is_draft(session) || provider_session_state(session) == "exists")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_has_a_program_counts() {
        let session = |draft: bool, provider: &str| {
            json!({
                "sessionId": "G1",
                "kind": "agent",
                "lifecycleState": "running",
                "runtimeSettings": if draft { json!({ "draftStatus": "draft" }) } else { json!({}) },
                "providerState": { "lifecycleState": provider },
            })
        };
        assert!(!runs_a_program(&session(true, "unknown")));
        assert!(!runs_a_program(&session(true, "missing")));
        assert!(runs_a_program(&session(true, "exists")));
        assert!(runs_a_program(&session(false, "exists")));
        assert!(runs_a_program(&session(false, "unknown")));
        assert!(!runs_a_program(&session(false, "missing")));
    }
}
