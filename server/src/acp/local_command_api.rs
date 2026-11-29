//! `/api/acpAgents`: `ghostex acp-agents add` and `remove` go through gxserver, so the caller is
//! known and an agent's session token is refused (CDXC:AgentProviders 2026-11-30 in
//! server/src/server/security_gates/acp_agent_commands.rs). Listing stays a local read in the CLI.

use serde_json::{json, Value};

use crate::domain::DomainStateError;
use crate::security::Principal;

use super::local_command;

pub(crate) const ACP_AGENTS_ENDPOINT: &str = "/api/acpAgents";

pub(crate) fn handle(caller: &Principal, params: &Value) -> Result<Value, DomainStateError> {
    if !crate::server::may_write_acp_agent_command(caller) {
        return Err(DomainStateError {
            code: "forbidden",
            message: "Only you, from Ghostex on your computer or phone or from a terminal, can save or remove an Any ACP agent's command.".to_string(),
        });
    }
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    match text("action") {
        Some("add") => {
            let name = text("name")
                .ok_or_else(|| DomainStateError::bad_request("Give the agent a name."))?;
            let command = text("command")
                .ok_or_else(|| DomainStateError::bad_request("Give the agent's command."))?;
            let id = text("id")
                .map(str::to_string)
                .unwrap_or_else(|| local_command::id_from_name(name));
            let replace = params.get("replace").and_then(Value::as_bool) == Some(true);
            if !replace {
                if let Some(existing) = local_command::find(&local_command::family_for_id(&id)) {
                    return Err(DomainStateError {
                        code: "conflict",
                        message: format!(
                            "acp-{id} is already saved as \"{}\" ({}). Add --replace to change it, or pick another --id.",
                            existing.name, existing.command
                        ),
                    });
                }
            }
            let saved = local_command::save(&id, name, command)
                .map_err(|message| DomainStateError::bad_request(message))?;
            log_change("add", &saved.id);
            Ok(json!({
                "id": saved.id,
                "agentId": local_command::family_for_id(&saved.id),
                "name": saved.name,
            }))
        }
        Some("remove") => {
            let id = text("id")
                .map(|id| id.trim_start_matches("acp-").to_string())
                .ok_or_else(|| DomainStateError::bad_request("Name the agent to remove."))?;
            let removed = local_command::remove(&id)
                .map_err(|message| DomainStateError::bad_request(message))?;
            if removed {
                log_change("remove", &id);
            }
            Ok(json!({ "removed": removed, "id": id }))
        }
        _ => Err(DomainStateError::bad_request("Unknown acp-agents action.")),
    }
}

fn log_change(action: &str, id: &str) {
    let logger = crate::logging::GxserverLogger::new(crate::paths::get_gxserver_paths(None));
    let _ = logger.log(crate::logging::GxserverLogInput {
        level: crate::logging::LogLevel::Info,
        event: "acpAgentCommandSaved".to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(json!({ "action": action, "agentId": local_command::family_for_id(id) })),
    });
}
