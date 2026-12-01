//! Who may save or change the command of an "Any ACP agent" (a custom agent with icon `acp`).
//!
//! CDXC:AgentProviders 2026-11-30 WHY: For an Any ACP agent the command is the whole agent: Ghostex runs that program as it is and no approval card ever covers it, and every later start of the agent (by the user, a coordinator or an automation) runs it. So only the user's own devices (the app, the terminal's token file, a paired phone) may save one, turn an agent into one or one into another type, or change its command; an agent's session token, another computer, a guest or an extension is refused on every route that writes the agent list (security review of PR #891, finding 4). Deleting one and changes that leave the command as it is stay open.
//! SEE-ALSO: server/src/acp/local_command.rs (the store the command is copied to), server/src/ghostex_cli/acp_agents.rs (`ghostex acp-agents add`, refused the same way in gxserver).

use serde_json::{Map, Value};

use crate::security::Principal;

use super::AppState;

pub(super) const REFUSED_MESSAGE: &str =
    "Only you, from Ghostex on your computer or phone or from a terminal, can save or change an Any ACP agent.";

/// Whether `caller` may write an Any ACP agent's command.
pub(crate) fn may_write_acp_agent_command(caller: &Principal) -> bool {
    matches!(
        caller,
        Principal::Owner { .. } | Principal::Device { .. } | Principal::LocalAgent
    )
}

fn is_acp_icon(icon: Option<&str>) -> bool {
    icon.map(str::trim)
        .is_some_and(|icon| icon.eq_ignore_ascii_case("acp"))
}

/// Whether a write that leaves an agent with `incoming_icon`/`incoming_command` (each `None` when
/// the write keeps the stored one) makes an Any ACP agent, changes its command or its type.
fn writes_acp_command(
    stored: Option<(Option<&str>, &str)>,
    incoming_icon: Option<&str>,
    incoming_command: Option<&str>,
) -> bool {
    let stored_icon = stored.and_then(|(icon, _)| icon);
    let stored_command = stored.map(|(_, command)| command.trim());
    let command = incoming_command.map(str::trim).or(stored_command);
    // A saved Any ACP agent's command is refused to change whatever icon comes with it: the save
    // handler drops an icon it does not know (empty, any other word) and keeps the stored `acp`,
    // so the icon as sent says nothing about what is saved (re-review R1). Turning it into
    // another type (`custom` makes it a plain command) is the user's too.
    if is_acp_icon(stored_icon) {
        return command != stored_command
            || incoming_icon.is_some_and(|icon| !is_acp_icon(Some(icon)));
    }
    is_acp_icon(incoming_icon)
}

fn agent_key(agent: &Value) -> Option<String> {
    agent
        .get("agentId")
        .or_else(|| agent.get("id"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
}

/// Whether a whole `customAgents` list written over `stored` adds or changes an Any ACP command.
fn list_writes_acp_command(stored: Option<&Value>, incoming: Option<&Value>) -> bool {
    let stored: Vec<(String, Option<String>, String)> = stored
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|agent| {
            Some((
                agent_key(agent)?,
                agent
                    .get("icon")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                agent
                    .get("command")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            ))
        })
        .collect();
    incoming
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|agent| {
            let icon = agent.get("icon").and_then(Value::as_str);
            let command = agent.get("command").and_then(Value::as_str);
            let previous = agent_key(agent).and_then(|key| {
                stored
                    .iter()
                    .find(|(stored_key, _, _)| *stored_key == key)
                    .map(|(_, icon, command)| (icon.as_deref(), command.as_str()))
            });
            // A whole list names every field; an agent entry without its icon keeps none.
            writes_acp_command(previous, icon.or(Some("")), command.or(Some("")))
        })
}

/// `true` when the call must be refused with `REFUSED_MESSAGE`.
pub(super) fn refused(
    state: &AppState,
    caller: &Principal,
    endpoint_path: &str,
    params: &Map<String, Value>,
) -> bool {
    if may_write_acp_agent_command(caller) {
        return false;
    }
    let open_projects = || {
        let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
        let repo = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
        repo.list_projects_without_session_history().ok()
    };
    match endpoint_path {
        "/api/mutateSidebarHudSettings" => {
            let text = |key: &str| params.get(key).and_then(Value::as_str).map(str::trim);
            if text("target") != Some("agent") || text("operation") != Some("save") {
                return false;
            }
            let incoming_icon = text("icon");
            let incoming_command = text("command");
            // Fail closed when the stored list can't be read and the write could name one.
            let Some(projects) = open_projects() else {
                return is_acp_icon(incoming_icon) || incoming_command.is_some();
            };
            let stored = text("agentId").and_then(|id| {
                crate::sidebar_hud::stored_sidebar_agent_icon_and_command(&projects, id)
            });
            writes_acp_command(
                stored
                    .as_ref()
                    .map(|(icon, command)| (icon.as_deref(), command.as_str())),
                incoming_icon,
                incoming_command,
            )
        }
        // `/api/addProjectPath` makes a new project from the request as `/api/createProject` does.
        "/api/createProject" | "/api/addProjectPath" => {
            list_writes_acp_command(None, params.get("customAgents"))
        }
        "/api/updateProject" => {
            if !params.contains_key("customAgents") {
                return false;
            }
            let stored_project = params
                .get("projectId")
                .and_then(Value::as_str)
                .and_then(|pid| {
                    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
                    let repo = crate::domain::DomainRepository::new(
                        &db,
                        state.metadata.server_id.as_str(),
                    );
                    repo.get_project(pid).ok().flatten()
                });
            let Some(stored_project) = stored_project else {
                return true;
            };
            list_writes_acp_command(
                stored_project.get("customAgents"),
                params.get("customAgents"),
            )
        }
        _ => false,
    }
}
