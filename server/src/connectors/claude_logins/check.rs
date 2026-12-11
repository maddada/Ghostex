//! `/api/checkClaudeLoginConnectors` (`accountId`, optional `service`): the helper's Check, after
//! the user connected a service on claude.ai or signed in to a server Ghostex added. Reads the
//! login's servers (probe.rs), keeps what it saw (seen.rs) and says whether `service` landed.
//! Blocking, up to 45 seconds.

use serde_json::{json, Map, Value};

use crate::domain::DomainStateError;
use crate::server::AppState;

use super::super::map::service_key;
use super::{claude_account, probe, seen};

pub(crate) fn check_claude_login_connectors(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let account = claude_account(state, params)?;
    let found = probe::probe_login(&account).map_err(DomainStateError::bad_request)?;
    let statuses: Vec<(String, String)> = found
        .servers
        .iter()
        .map(|server| (server.name.clone(), server.status.clone()))
        .collect();
    seen::update(&account.identity, |login| {
        login.claude_ai = found.claude_ai.clone();
        for (name, added) in login.added.iter_mut() {
            added.status = statuses
                .iter()
                .find(|(listed, _)| listed == name)
                .map(|(_, status)| status.clone());
        }
        login.checked_at = Some(chrono::Utc::now().to_rfc3339());
    });
    // The hub's tool descriptions name the apps a login has on claude.ai (map/own_wins.rs), and
    // the map reads them again; chats on this login reload through connectors/reload/watch.rs.
    super::super::bump_tools_revision();
    let service = params
        .get("service")
        .and_then(Value::as_str)
        .map(service_key)
        .filter(|service| !service.is_empty());
    let added = seen::login(&account.identity).added;
    let landed = service.as_ref().map(|service| {
        found
            .claude_ai
            .iter()
            .any(|app| &service_key(app) == service)
            || added.iter().any(|(name, server)| {
                &service_key(&server.service) == service
                    && statuses
                        .iter()
                        .any(|(listed, status)| listed == name && status == "connected")
            })
    });
    Ok(json!({
        "accountId": account.id,
        "claudeAi": found.claude_ai,
        "servers": found.servers.iter().map(|server| json!({ "name": server.name, "status": server.status })).collect::<Vec<_>>(),
        "service": service,
        "landed": landed,
    }))
}
