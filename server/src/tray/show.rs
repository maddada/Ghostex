//! `/api/trayShowSession`: shows a connected computer's session in the app, for the tray menu's
//! rows below this computer's. `/api/focusSession` names only this computer's sessions, so the
//! request goes to the app as a `focusSession` renderer command with that computer's server id,
//! and the app shows it the way it shows a notification's session.
//!
//! SEE-ALSO: apps/desktop/src/app/gx_store/renderer_commands/perform.rs (`serverId` focus).

use serde_json::{json, Map, Value};

use crate::server::AppState;

pub(crate) const TRAY_SHOW_SESSION_ENDPOINT: &str = "/api/trayShowSession";

fn id(params: &Value, key: &str) -> Result<String, String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| {
            !value.is_empty()
                && value.len() <= 200
                && value
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
        .map(str::to_string)
        .ok_or_else(|| format!("{key} is missing or not an id."))
}

/// Asks the app to show `sessionId` of `projectId` on the connected computer `serverId`.
pub(crate) async fn tray_show_session(state: &AppState, params: &Value) -> Result<Value, String> {
    let server_id = id(params, "serverId")?;
    let project_id = id(params, "projectId")?;
    let session_id = id(params, "sessionId")?;
    if crate::connected_computers::find(&server_id).is_none() {
        return Err("That computer is not connected.".to_string());
    }
    let mut payload = Map::new();
    payload.insert("serverId".to_string(), json!(server_id));
    payload.insert("projectId".to_string(), json!(project_id));
    payload.insert("sessionId".to_string(), json!(session_id));
    state
        .event_hub
        .dispatch_renderer_command("focusSession".to_string(), payload, 15_000)
        .await
        .map_err(|error| error.message)
}
