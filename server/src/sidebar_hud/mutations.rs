use super::*;

/// The id of the row a sidebar agent save writes, as `sidebar_agent_save_mutation` works it out:
/// the id sent, or the hidden built-in the icon names (which the save turns back on). `None` is
/// a new custom row, whose id the save makes up.
fn resolved_save_agent_id(
    stored_agents: &[StoredSidebarAgent],
    params: &Map<String, Value>,
) -> Option<String> {
    let requested_agent_id = optional_trimmed_param(params, "agentId");
    let selected_default_agent_id = params
        .get("icon")
        .and_then(Value::as_str)
        .and_then(strict_sidebar_agent_icon)
        .and_then(default_sidebar_agent_by_icon)
        .map(|agent| agent.agent_id);
    let should_restore_hidden_default = requested_agent_id.is_none()
        && selected_default_agent_id
            .map(|agent_id| !is_sidebar_agent_enabled(stored_agents, agent_id))
            .unwrap_or(false);
    requested_agent_id.or_else(|| {
        should_restore_hidden_default
            .then_some(selected_default_agent_id)
            .flatten()
            .map(str::to_string)
    })
}

/// The icon a sidebar agent save stores on row `agent_id` (`previous_agent` is the stored row of
/// exactly that id): none for "Plain command" (`custom`) on a row that is not a built-in, else
/// the agent icon sent, else the row's own, else the built-in's.
///
/// CDXC:Security 2026-11-30 WHY:
/// The save (`sidebar_agent_save_mutation`) and the rule that an agent's row keeps its icon (`sidebar_agent_row_refusal`) both read the icon a save stores from here. When the rule read the sent icon its own way, `custom` passed as "icon unchanged" while the save stored no icon, so an agent's token could take the agent off any of the user's rows and every later start of it lost what Ghostex adds for that agent (model, effort, `--settings`; delta review 3 of PR #891, finding 1).
fn saved_row_icon(
    params: &Map<String, Value>,
    agent_id: &str,
    previous_agent: Option<&StoredSidebarAgent>,
) -> Option<String> {
    let sent = params.get("icon").and_then(Value::as_str);
    let default_agent = default_sidebar_agent_by_id(agent_id);
    if sent.is_some_and(|icon| icon.trim() == "custom") && default_agent.is_none() {
        return None;
    }
    sent.and_then(strict_sidebar_agent_icon)
        .map(str::to_string)
        .or_else(|| previous_agent.and_then(|agent| agent.icon.clone()))
        .or_else(|| default_agent.map(|agent| agent.icon.to_string()))
}

/// What an agent is told when a stored agent row has no command or no id, so it cannot start
/// and a change to the list would remove it.
pub const SAVED_AGENT_INCOMPLETE_MESSAGE: &str = "A saved agent in Settings > Agents is incomplete and can't start, so an agent can't change the list. Ask the user to open Settings > Agents and turn any agent off and on again, which saves the list without that agent.";

/// What an agent is told when a project's stored agent list holds a row the newest list lacks.
pub const AGENT_LISTS_DIFFER_MESSAGE: &str = "Two projects hold different agent lists, so an agent can't change the list. Ask the user to open Settings > Agents and turn any agent off and on again, which saves one list for every project.";

/// Why a `/api/mutateSidebarHudSettings` call on the agent list is refused for a caller that is
/// not one of the user's own devices, when it would change which agent a row is, name a command
/// such a caller may not name, or remove a row. `None` when the rows allow it.
///
/// CDXC:Security 2026-11-30 WHY:
/// The rows of Settings > Agents are what every later chat starts with, so from a caller that is not the user's device a row keeps its agent: its icon stays (`agent_row_icon_change_refused`), a new or changed command is the CLI of that agent with a model and an effort (`agent_command_widens_reach`), and no row is removed. Removal is refused because a row that is gone can be added again under the same id as a new one, with another agent's icon and command, and the chats that name that id would start it. Every change to the agent list writes the one list to all projects, so a change is also refused while some project's list holds a row the list lacks: the write would remove it there.
/// SEE-ALSO: server/src/server/security_gates.rs (`agent_row_change_refusal`, the same rules for a project's agent list).
pub fn sidebar_agent_row_refusal(
    projects: &[Value],
    params: &Map<String, Value>,
) -> Option<&'static str> {
    use crate::acp::approval::{
        agent_command_changes_agent, agent_command_widens_reach, agent_row_icon_change_refused,
        refused_agent_command_message, AgentCommandUse, AGENT_ROW_USER_ONLY_MESSAGE,
    };
    if optional_trimmed_param(params, "target").as_deref() != Some("agent") {
        return None;
    }
    let (stored_agents, _) = sidebar_agent_state_from_projects(projects);
    let listed = |agent_id: &str| {
        stored_agents
            .iter()
            .any(|agent| agent.agent_id.trim().eq_ignore_ascii_case(agent_id.trim()))
    };
    // The stored rows as they are, not as the list reads them: a row the list does not read
    // (no name, no command, its id under another key) is one the write would remove too. Only
    // the rows of the two agents Ghostex dropped are left out, as the list leaves them out.
    let would_drop = projects
        .iter()
        .filter_map(|project| project.get("customAgents").and_then(Value::as_array))
        .flatten()
        .find(|row| {
            let agent_id = row.get("agentId").and_then(Value::as_str).map(str::trim);
            !matches!(agent_id, Some("campfire" | "gemini")) && !agent_id.is_some_and(listed)
        });
    if let Some(row) = would_drop {
        // The agent did nothing wrong here, so it is told what is in the way and what the user
        // can do: any change the user makes in Settings > Agents writes the list afresh.
        let incomplete =
            normalized_stored_sidebar_agents(Some(&Value::Array(vec![row.clone()]))).is_empty();
        return Some(if incomplete {
            SAVED_AGENT_INCOMPLETE_MESSAGE
        } else {
            AGENT_LISTS_DIFFER_MESSAGE
        });
    }
    match optional_trimmed_param(params, "operation").as_deref() {
        Some("save") => {
            let requested_icon = params
                .get("icon")
                .and_then(Value::as_str)
                .and_then(strict_sidebar_agent_icon);
            let resolved_agent_id = resolved_save_agent_id(&stored_agents, params);
            let resolved_agent_id = resolved_agent_id.as_deref();
            // Match case-sensitively (`==`) to stay identical to `sidebar_agent_save_mutation`.
            let existing_agent = resolved_agent_id
                .and_then(|id| stored_agents.iter().find(|agent| agent.agent_id == id));
            // The row this id names to a start, which finds a saved row and a built-in without
            // regard to case (`resolve_project_agent_config`): the save itself would store
            // `Claude` as a row of its own beside `claude`, and a start of `claude` can use it.
            // So the icon rule and the command's agent are read from that row; `existing_agent`
            // stays the exact match the save replaces.
            let row_id = resolved_agent_id.map(str::to_ascii_lowercase);
            let named_agent = existing_agent.or_else(|| {
                let row_id = row_id.as_deref()?;
                stored_agents
                    .iter()
                    .find(|agent| agent.agent_id.trim().eq_ignore_ascii_case(row_id))
            });
            let default_agent = row_id.as_deref().and_then(default_sidebar_agent_by_id);
            // The icon the row has now and the one this save would give it: an agent's row keeps
            // its icon, and no other row takes an agent's.
            let current_icon = named_agent
                .and_then(|agent| agent.icon.as_deref())
                .or(default_agent.map(|agent| agent.icon));
            // The icon is the one the save stores (`saved_row_icon`), so "Plain command" counts
            // as taking the agent's icon off.
            let saved_icon = resolved_agent_id.map(|id| saved_row_icon(params, id, existing_agent));
            if (named_agent.is_some() || default_agent.is_some())
                && agent_row_icon_change_refused(
                    current_icon,
                    saved_icon.as_ref().map_or(current_icon, Option::as_deref),
                )
            {
                return Some(AGENT_ROW_USER_ONLY_MESSAGE);
            }
            let cmd = optional_trimmed_param(params, "command")?;
            let unchanged = existing_agent.is_some_and(|a| a.command.trim() == cmd);
            // The row's id and icon say which agent Ghostex reads it as. The icon is the one the
            // save would store (`requested_icon`), never the parameter as sent: an icon the save
            // drops must not pick the list the command is held to.
            let hints = [resolved_agent_id, requested_icon, current_icon];
            // The row keeps the program its command runs now: the stored one, or the built-in
            // agent's own when the row is a built-in the user never changed.
            let another_agent = named_agent
                .map(|agent| agent.command.as_str())
                .or(default_agent.map(|agent| agent.command))
                .is_some_and(|stored| agent_command_changes_agent(stored, &cmd));
            (!unchanged
                && (another_agent
                    || agent_command_widens_reach(&cmd, &hints, AgentCommandUse::SavedRow)))
            .then(|| refused_agent_command_message(&cmd))
        }
        // A built-in is only hidden by a delete, and keeps its row.
        Some("delete") => {
            let agent_id = optional_trimmed_param(params, "agentId")?;
            (!is_default_sidebar_agent_id(&agent_id)
                && stored_agents.iter().any(|agent| agent.agent_id == agent_id))
            .then_some(AGENT_ROW_USER_ONLY_MESSAGE)
        }
        _ => None,
    }
}

/// True when a `/api/mutateSidebarHudSettings` call would enable accept-all on a sidebar agent
/// or clear a `"disabled"` override while global `agentAcceptAllEnabled` is `true`.
pub fn sidebar_hud_mutation_raises_accept_all(
    projects: &[Value],
    params: &Map<String, Value>,
    global_accept_all_enabled: bool,
) -> bool {
    let target = optional_trimmed_param(params, "target");
    let operation = optional_trimmed_param(params, "operation");
    if target.as_deref() != Some("agent") {
        return false;
    }
    match operation.as_deref() {
        Some("save") => {
            let (stored_agents, _) = sidebar_agent_state_from_projects(projects);
            let resolved_agent_id = resolved_save_agent_id(&stored_agents, params);
            let resolved_agent_id = resolved_agent_id.as_deref();
            // Match case-sensitively (`==`) to stay identical to `sidebar_agent_save_mutation`.
            let existing_agent = resolved_agent_id
                .and_then(|id| stored_agents.iter().find(|agent| agent.agent_id == id));
            let incoming = match params.get("acceptAllMode") {
                // Omitted means preserve the existing agent's stored acceptAllMode (no raise).
                None => return false,
                Some(Value::String(raw)) => match raw.trim() {
                    "inherit" => None,
                    "disabled" => return false,
                    mode @ ("enabled" | "acceptAll" | "auto") => Some(mode),
                    // Invalid values will be rejected by `sidebar_agent_accept_all_mode_update`.
                    _ => return false,
                },
                _ => return false,
            };
            let stored_mode = existing_agent.and_then(|agent| agent.accept_all_mode.as_deref());
            crate::acp::approval::accept_all_mode_change_raises(
                stored_mode,
                incoming,
                global_accept_all_enabled,
            )
        }
        Some("delete") => {
            if !global_accept_all_enabled {
                return false;
            }
            let Some(agent_id) = optional_trimmed_param(params, "agentId") else {
                return false;
            };
            if !is_default_sidebar_agent_id(&agent_id) {
                return false;
            }
            let (stored_agents, _) = sidebar_agent_state_from_projects(projects);
            stored_agents
                .iter()
                .find(|agent| agent.agent_id == agent_id)
                .is_some_and(|agent| {
                    crate::acp::approval::is_accept_all_disabled_value(
                        agent.accept_all_mode.as_deref(),
                    )
                })
        }
        _ => false,
    }
}

/// Check just the part of the shared list this request can overwrite. In particular,
/// a save can create a missing row, so replaying it blindly can undo a deletion.
pub(crate) fn can_retry_agent_mutation(
    first: &[Value],
    current: &[Value],
    params: &Map<String, Value>,
) -> bool {
    let (before, old_order) = sidebar_agent_state_from_projects(first);
    let (now, order) = sidebar_agent_state_from_projects(current);
    let prior = |id: &str| before.iter().find(|agent| agent.agent_id == id);
    let latest = |id: &str| now.iter().find(|agent| agent.agent_id == id);
    match optional_trimmed_param(params, "operation").as_deref() {
        Some("save") => {
            // Adding by icon must still mean the same thing (restore or create).
            let id = resolved_save_agent_id(&before, params);
            if id != resolved_save_agent_id(&now, params) {
                return false;
            }
            id.is_none_or(|id| match (prior(&id), latest(&id)) {
                (Some(a), Some(b)) => {
                    // Saves keep visibility and omitted overrides from the fresh row.
                    a.name == b.name
                        && a.command == b.command
                        && a.icon == b.icon
                        && (!params.contains_key("acceptAllMode")
                            || a.accept_all_mode == b.accept_all_mode)
                }
                (a, b) => a == b,
            })
        }
        Some("delete") => optional_trimmed_param(params, "agentId")
            .is_some_and(|id| latest(&id).is_none() || prior(&id) == latest(&id)),
        Some("setEnabled") => {
            let enabled = params.get("enabled").and_then(Value::as_bool) == Some(true);
            normalized_string_order(params.get("agentIds"))
                .into_iter()
                .chain(optional_trimmed_param(params, "agentId"))
                .all(|id| {
                    (is_default_sidebar_agent_id(&id) || latest(&id).is_some())
                        && (is_sidebar_agent_enabled(&now, &id) == enabled
                            || is_sidebar_agent_enabled(&before, &id) != enabled)
                })
        }
        Some("order") => {
            // Only the requested ids refill their slots. Ignore additions and deletions
            // but never reverse another reorder of the surviving rows.
            let old = full_sidebar_agent_order(&before, &old_order);
            let new = full_sidebar_agent_order(&now, &order);
            let mut requested = normalized_string_order(params.get("agentIds"));
            requested.retain(|id| old.contains(id) && new.contains(id));
            let selected = |ids: Vec<String>| {
                ids.into_iter()
                    .filter(|id| requested.contains(id))
                    .collect::<Vec<_>>()
            };
            let current = selected(new);
            current == requested || current == selected(old)
        }
        _ => false,
    }
}

pub fn create_sidebar_hud_settings_mutation(
    projects: &[Value],
    params: &Map<String, Value>,
) -> Result<SidebarHudSettingsMutation, DomainStateError> {
    let target = required_trimmed_param(params, "target")?;
    let operation = required_trimmed_param(params, "operation")?;
    match (target.as_str(), operation.as_str()) {
        ("agent", "save") => sidebar_agent_save_mutation(projects, params),
        ("agent", "delete") => sidebar_agent_delete_mutation(projects, params),
        ("agent", "order") => sidebar_agent_order_mutation(projects, params),
        ("agent", "setEnabled") => sidebar_agent_set_enabled_mutation(projects, params),
        ("command", "save") => sidebar_command_save_mutation(projects, params),
        ("command", "delete") => sidebar_command_delete_mutation(projects, params),
        ("command", "order") => sidebar_command_order_mutation(projects, params),
        ("globalCommand", "save") => global_sidebar_command_save_mutation(params),
        ("globalCommand", "delete") => global_sidebar_command_delete_mutation(params),
        ("globalCommand", "order") => global_sidebar_command_order_mutation(params),
        _ => Err(DomainStateError::bad_request(
            "Unsupported sidebar Settings mutation.",
        )),
    }
}

fn sidebar_agent_save_mutation(
    projects: &[Value],
    params: &Map<String, Value>,
) -> Result<SidebarHudSettingsMutation, DomainStateError> {
    let name = required_trimmed_param(params, "name")?;
    let command = required_trimmed_param(params, "command")?;
    let requested_agent_id = optional_trimmed_param(params, "agentId");
    let requested_icon = params
        .get("icon")
        .and_then(Value::as_str)
        .and_then(strict_sidebar_agent_icon)
        .map(str::to_string);
    let accept_all_mode = sidebar_agent_accept_all_mode_update(params)?;
    let (stored_agents, stored_order) = sidebar_agent_state_from_projects(projects);
    let selected_default_agent_id = requested_icon
        .as_deref()
        .and_then(default_sidebar_agent_by_icon)
        .map(|agent| agent.agent_id);
    /*
    CDXC:AgentLauncher 2026-10-06 WHY:
    Adding an agent whose type is a built-in that is off turns that built-in back on instead of making a custom-* copy. The check uses `is_sidebar_agent_enabled`, so a built-in that starts hidden and was never stored (Kiro, OMP, Devin…) counts as off too; before, it read as visible and every re-add made a copy.
    */
    let should_restore_hidden_default = requested_agent_id.is_none()
        && selected_default_agent_id
            .map(|agent_id| !is_sidebar_agent_enabled(&stored_agents, agent_id))
            .unwrap_or(false);
    let agent_id = requested_agent_id
        .or_else(|| {
            should_restore_hidden_default
                .then_some(selected_default_agent_id)
                .flatten()
                .map(str::to_string)
        })
        .unwrap_or_else(|| create_custom_sidebar_agent_id(&name));
    let existing_index = stored_agents
        .iter()
        .position(|agent| agent.agent_id == agent_id);
    let previous_agent = existing_index.and_then(|index| stored_agents.get(index));
    let default_agent = default_sidebar_agent_by_id(&agent_id);
    // An edit keeps the agent on or off; only a new or restored agent is saved as on.
    let hidden = !should_restore_hidden_default
        && (previous_agent.is_some() || default_agent.is_some())
        && !is_sidebar_agent_enabled(&stored_agents, &agent_id);
    let next_agent = StoredSidebarAgent {
        accept_all_mode: match accept_all_mode {
            SidebarAgentAcceptAllModeUpdate::Preserve => previous_agent
                .and_then(|agent| agent.accept_all_mode.as_ref())
                .cloned(),
            SidebarAgentAcceptAllModeUpdate::Set(mode) => mode,
        },
        agent_id: agent_id.clone(),
        command,
        hidden,
        icon: saved_row_icon(params, &agent_id, previous_agent),
        name,
    };
    let forget_acp = previous_agent.is_some_and(|agent| is_acp_icon(agent.icon.as_deref()))
        && !is_acp_icon(next_agent.icon.as_deref());
    let mut next_agents = stored_agents.clone();
    if let Some(existing_index) = existing_index {
        next_agents[existing_index] = next_agent;
    } else {
        next_agents.push(next_agent);
    }
    let next_order = if existing_index.is_some()
        || stored_order.iter().any(|candidate| candidate == &agent_id)
        || is_default_sidebar_agent_id(&agent_id)
    {
        stored_order
    } else {
        let mut next_order = full_sidebar_agent_order(&stored_agents, &stored_order);
        next_order.retain(|candidate| candidate != &agent_id);
        next_order.push(agent_id.clone());
        next_order
    };
    sidebar_agent_projects_mutation(
        projects,
        next_agents,
        next_order,
        params,
        forget_acp.then_some(agent_id),
    )
}

fn is_acp_icon(icon: Option<&str>) -> bool {
    icon.is_some_and(|icon| icon.trim().eq_ignore_ascii_case("acp"))
}

/// An agent that stops being an "Any ACP agent" (deleted, or turned into a plain command or
/// another type) leaves nothing startable behind in the ACP store (the next start of a kept one
/// copies its command back, launch_plan.rs `sync_saved_acp_agent`).
pub(crate) fn forget_saved_acp_command(agent_id: &str) {
    if let Some(id) = crate::acp::local_command::family_for_custom_agent(agent_id)
        .as_deref()
        .and_then(|family| family.strip_prefix("acp-"))
    {
        let _ = crate::acp::local_command::remove(id);
    }
}

fn sidebar_agent_delete_mutation(
    projects: &[Value],
    params: &Map<String, Value>,
) -> Result<SidebarHudSettingsMutation, DomainStateError> {
    let agent_id = required_trimmed_param(params, "agentId")?;
    let (stored_agents, stored_order) = sidebar_agent_state_from_projects(projects);
    if !is_default_sidebar_agent_id(&agent_id) {
        // A deleted "Any ACP agent" leaves nothing startable behind in the ACP store (the next
        // start of a kept one copies its command back, launch_plan.rs `sync_saved_acp_agent`).
        let forget_acp = stored_agents
            .iter()
            .any(|agent| agent.agent_id == agent_id && is_acp_icon(agent.icon.as_deref()));
        let next_agents = stored_agents
            .into_iter()
            .filter(|agent| agent.agent_id != agent_id)
            .collect::<Vec<_>>();
        let next_order = stored_order
            .into_iter()
            .filter(|candidate| candidate != &agent_id)
            .collect::<Vec<_>>();
        return sidebar_agent_projects_mutation(
            projects,
            next_agents,
            next_order,
            params,
            forget_acp.then_some(agent_id),
        );
    }
    let Some(default_agent) = default_sidebar_agent_by_id(&agent_id) else {
        return sidebar_agent_projects_mutation(
            projects,
            stored_agents,
            stored_order,
            params,
            None,
        );
    };
    let existing_index = stored_agents
        .iter()
        .position(|agent| agent.agent_id == agent_id);
    let previous_agent = existing_index.and_then(|index| stored_agents.get(index));
    let next_agent = StoredSidebarAgent {
        accept_all_mode: None,
        agent_id: default_agent.agent_id.to_string(),
        command: previous_agent
            .map(|agent| agent.command.clone())
            .unwrap_or_else(|| default_agent.command.to_string()),
        hidden: true,
        icon: previous_agent
            .and_then(|agent| agent.icon.as_ref())
            .cloned()
            .or_else(|| Some(default_agent.icon.to_string())),
        name: previous_agent
            .map(|agent| agent.name.clone())
            .unwrap_or_else(|| default_agent.name.to_string()),
    };
    let mut next_agents = stored_agents.clone();
    if let Some(existing_index) = existing_index {
        next_agents[existing_index] = next_agent;
    } else {
        next_agents.push(next_agent);
    }
    // A removed built-in is only turned off, so it keeps its slot like any agent that is off.
    let next_order = full_sidebar_agent_order(&stored_agents, &stored_order);
    sidebar_agent_projects_mutation(projects, next_agents, next_order, params, None)
}

/// Turns agents on or off (`agentIds` or `agentId`, and `enabled`). Built-in and custom agents
/// both keep their row, settings and order slot; an agent turned on that the order never named
/// goes to the end.
fn sidebar_agent_set_enabled_mutation(
    projects: &[Value],
    params: &Map<String, Value>,
) -> Result<SidebarHudSettingsMutation, DomainStateError> {
    let enabled = params
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| DomainStateError::bad_request("Missing enabled flag."))?;
    let mut agent_ids = normalized_string_order(params.get("agentIds"));
    if let Some(agent_id) = optional_trimmed_param(params, "agentId") {
        if !agent_ids.contains(&agent_id) {
            agent_ids.push(agent_id);
        }
    }
    if agent_ids.is_empty() {
        return Err(DomainStateError::bad_request("Missing agent id."));
    }
    // Cursor CLI can't be turned back on: it is no longer offered (agents/retired.rs).
    if enabled {
        agent_ids.retain(|agent_id| !crate::agents::retired::retired_for_new_chats(agent_id));
        if agent_ids.is_empty() {
            return Err(DomainStateError::bad_request(
                crate::agents::retired::NEW_SESSION_REFUSED,
            ));
        }
    }
    let (stored_agents, stored_order) = sidebar_agent_state_from_projects(projects);
    let mut next_order = full_sidebar_agent_order(&stored_agents, &stored_order);
    let mut next_agents = stored_agents.clone();
    for agent_id in &agent_ids {
        if let Some(agent) = next_agents
            .iter_mut()
            .find(|agent| &agent.agent_id == agent_id)
        {
            agent.hidden = !enabled;
        } else if let Some(default_agent) = default_sidebar_agent_by_id(agent_id) {
            next_agents.push(StoredSidebarAgent {
                accept_all_mode: None,
                agent_id: default_agent.agent_id.to_string(),
                command: default_agent.command.to_string(),
                hidden: !enabled,
                icon: Some(default_agent.icon.to_string()),
                name: default_agent.name.to_string(),
            });
        } else {
            return Err(DomainStateError::bad_request("Unknown agent."));
        }
        if enabled && !stored_order.contains(agent_id) {
            next_order.retain(|candidate| candidate != agent_id);
            next_order.push(agent_id.clone());
        }
    }
    sidebar_agent_projects_mutation(projects, next_agents, next_order, params, None)
}

fn sidebar_agent_order_mutation(
    projects: &[Value],
    params: &Map<String, Value>,
) -> Result<SidebarHudSettingsMutation, DomainStateError> {
    let agent_ids = normalized_string_order(params.get("agentIds"));
    let (stored_agents, stored_order) = sidebar_agent_state_from_projects(projects);
    /*
    CDXC:AgentLauncher 2026-10-06 WHY:
    The order holds agents that are off too, so they come back where they were. A reorder may name only the agents a client shows (the launcher lists only agents that are on; Settings also lists off agents used before), so the requested ids refill their own slots and every agent left out keeps its place.
    */
    let full_order = full_sidebar_agent_order(&stored_agents, &stored_order);
    let next_order = merge_sidebar_agent_order(&full_order, &agent_ids);
    let item_ids = sidebar_button_ids(
        &sidebar_agent_buttons_from_state(&stored_agents, &next_order),
        "agentId",
    );
    let mut mutation =
        sidebar_agent_projects_mutation(projects, stored_agents, next_order, params, None)?;
    mutation.item_ids = Some(item_ids);
    Ok(mutation)
}

fn sidebar_agent_projects_mutation(
    projects: &[Value],
    agents: Vec<StoredSidebarAgent>,
    order: Vec<String>,
    params: &Map<String, Value>,
    forget_acp_command: Option<String>,
) -> Result<SidebarHudSettingsMutation, DomainStateError> {
    if !projects
        .iter()
        .filter_map(Value::as_object)
        .any(|project| trimmed_json_string_field(project, "projectId").is_some())
    {
        return Err(DomainStateError::bad_request(
            "No project metadata is available for sidebar agent mutation.",
        ));
    }
    Ok(SidebarHudSettingsMutation {
        agent_roster: Some(SidebarAgentRosterUpdate {
            agents: stored_sidebar_agents_value(&agents),
            order: string_array_value(&order),
            forget_acp_command,
        }),
        global_command_update: None,
        hud_active_project_id: optional_trimmed_param(params, "activeProjectId"),
        item_ids: None,
        updates: Vec::new(),
    })
}

fn sidebar_command_save_mutation(
    projects: &[Value],
    params: &Map<String, Value>,
) -> Result<SidebarHudSettingsMutation, DomainStateError> {
    let command_scope = sidebar_command_scope(projects, params)?;
    let mut state = sidebar_command_state(command_scope.owner_project);
    let current_command_ids = sidebar_button_ids(
        &sidebar_command_buttons_from_state(
            &state.commands,
            &state.order,
            &state.deleted_default_command_ids,
        ),
        "commandId",
    );
    let command_id = optional_trimmed_param(params, "commandId")
        .unwrap_or_else(create_custom_sidebar_command_id);
    let next_command = stored_sidebar_command_from_save_params(params, command_id.clone())?;
    reject_duplicate_sidebar_command_title(
        &next_command,
        &state.commands,
        &state.order,
        &state.deleted_default_command_ids,
    )?;
    let existing_index = state
        .commands
        .iter()
        .position(|command| command.command_id == command_id);
    if let Some(existing_index) = existing_index {
        state.commands[existing_index] = next_command;
    } else {
        state.commands.push(next_command);
    }
    state.order = if existing_index.is_some()
        || state.order.iter().any(|candidate| candidate == &command_id)
        || is_default_sidebar_command_id(&command_id)
    {
        state.order
    } else if current_command_ids
        .iter()
        .any(|candidate| candidate == &command_id)
    {
        current_command_ids
    } else {
        let mut next_order = current_command_ids;
        next_order.push(command_id.clone());
        next_order
    };
    if is_default_sidebar_command_id(&command_id) {
        state
            .deleted_default_command_ids
            .retain(|candidate| candidate != &command_id);
    }
    sidebar_command_project_mutation(command_scope, state)
}

fn sidebar_command_delete_mutation(
    projects: &[Value],
    params: &Map<String, Value>,
) -> Result<SidebarHudSettingsMutation, DomainStateError> {
    let command_scope = sidebar_command_scope(projects, params)?;
    let command_id = required_trimmed_param(params, "commandId")?;
    let mut state = sidebar_command_state(command_scope.owner_project);
    state
        .commands
        .retain(|command| command.command_id != command_id);
    state.order.retain(|candidate| candidate != &command_id);
    if is_default_sidebar_command_id(&command_id)
        && !state
            .deleted_default_command_ids
            .iter()
            .any(|candidate| candidate == &command_id)
    {
        state.deleted_default_command_ids.push(command_id);
    }
    sidebar_command_project_mutation(command_scope, state)
}

fn sidebar_command_order_mutation(
    projects: &[Value],
    params: &Map<String, Value>,
) -> Result<SidebarHudSettingsMutation, DomainStateError> {
    let command_scope = sidebar_command_scope(projects, params)?;
    let mut state = sidebar_command_state(command_scope.owner_project);
    let current_command_ids = sidebar_button_ids(
        &sidebar_command_buttons_from_state(
            &state.commands,
            &state.order,
            &state.deleted_default_command_ids,
        ),
        "commandId",
    );
    let mut next_order = normalized_string_order(params.get("commandIds"))
        .into_iter()
        .filter(|command_id| {
            current_command_ids
                .iter()
                .any(|candidate| candidate == command_id)
        })
        .collect::<Vec<_>>();
    for command_id in current_command_ids {
        if !next_order.iter().any(|candidate| candidate == &command_id) {
            next_order.push(command_id);
        }
    }
    state.order = next_order;
    let item_ids = sidebar_button_ids(
        &sidebar_command_buttons_from_state(
            &state.commands,
            &state.order,
            &state.deleted_default_command_ids,
        ),
        "commandId",
    );
    let mut mutation = sidebar_command_project_mutation(command_scope, state)?;
    mutation.item_ids = Some(item_ids);
    Ok(mutation)
}

/*
CDXC:AgentLauncher 2026-08-01-16:00:
Project and Global Actions accept the exact same action definition from
Settings — only ownership differs — so both saves validate through one path.
Splitting the validation would let the two lists drift into accepting different
action shapes, which is how a Global Action that mobile cannot run gets saved.
*/
fn stored_sidebar_command_from_save_params(
    params: &Map<String, Value>,
    command_id: String,
) -> Result<StoredSidebarCommand, DomainStateError> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    let icon = params
        .get("icon")
        .and_then(Value::as_str)
        .and_then(sidebar_command_icon)
        .map(str::to_string);
    if name.is_empty() && icon.is_none() {
        return Err(DomainStateError::bad_request(
            "Sidebar action mutations require a name or icon.",
        ));
    }
    let action_type = match params.get("actionType").and_then(Value::as_str) {
        Some("browser") => "browser",
        Some("terminal") => "terminal",
        _ => {
            return Err(DomainStateError::bad_request(
                "Unsupported sidebar action type.",
            ));
        }
    };
    let command_text = optional_trimmed_param(params, "command");
    let url = optional_trimmed_param(params, "url");
    if action_type == "browser" && url.is_none() {
        return Err(DomainStateError::bad_request(
            "Browser sidebar actions require a URL.",
        ));
    }
    if action_type == "terminal" && command_text.is_none() {
        return Err(DomainStateError::bad_request(
            "Terminal sidebar actions require a command.",
        ));
    }
    Ok(StoredSidebarCommand {
        action_type,
        close_terminal_on_exit: action_type == "terminal"
            && params
                .get("closeTerminalOnExit")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        command: (action_type == "terminal")
            .then_some(command_text)
            .flatten(),
        is_default: is_default_sidebar_command_id(&command_id),
        command_id,
        icon,
        links: if action_type == "terminal" {
            normalized_sidebar_command_links(params.get("links"))
        } else {
            Vec::new()
        },
        name,
        play_completion_sound: action_type == "terminal"
            && params
                .get("playCompletionSound")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        show_on_project_row: params
            .get("showOnProjectRow")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        url: (action_type == "browser").then_some(url).flatten(),
    })
}

/*
CDXC:AgentLauncher 2026-08-01-16:00:
Global Action mutations never read or write project rows, so they do not resolve
a command scope, an owner project, or a worktree parent the way Project Action
mutations must. The repository owns ordering and the stored list; these arms only
validate the intent and hand it over.
*/
fn global_sidebar_command_save_mutation(
    params: &Map<String, Value>,
) -> Result<SidebarHudSettingsMutation, DomainStateError> {
    let command_id = optional_trimmed_param(params, "commandId")
        .unwrap_or_else(create_custom_sidebar_command_id);
    /*
    The four default actions (dev/build/test/setup) are project-scoped, so their
    ids are reserved and a Global Action may never claim one. Rejecting at save
    is what makes that hold on BOTH paths: the read projection recomputes
    is_default from the id itself, so a stored Global Action called "dev" would
    come back marked as a default however it was written. Rejecting here also
    keeps global and project ids from colliding on the reserved names, which a
    run-by-id selector could not otherwise tell apart.
    */
    if is_default_sidebar_command_id(&command_id) {
        return Err(DomainStateError::bad_request(
            "Global actions cannot use a built-in action id.",
        ));
    }
    let mut next_command = stored_sidebar_command_from_save_params(params, command_id.clone())?;
    next_command.is_default = false;
    Ok(SidebarHudSettingsMutation {
        agent_roster: None,
        global_command_update: Some(GlobalSidebarCommandUpdate::Save {
            command_id,
            definition: sidebar_command_button_value(&next_command),
        }),
        hud_active_project_id: optional_trimmed_param(params, "activeProjectId"),
        item_ids: None,
        updates: Vec::new(),
    })
}

fn global_sidebar_command_delete_mutation(
    params: &Map<String, Value>,
) -> Result<SidebarHudSettingsMutation, DomainStateError> {
    Ok(SidebarHudSettingsMutation {
        agent_roster: None,
        global_command_update: Some(GlobalSidebarCommandUpdate::Delete {
            command_id: required_trimmed_param(params, "commandId")?,
        }),
        hud_active_project_id: optional_trimmed_param(params, "activeProjectId"),
        item_ids: None,
        updates: Vec::new(),
    })
}

fn global_sidebar_command_order_mutation(
    params: &Map<String, Value>,
) -> Result<SidebarHudSettingsMutation, DomainStateError> {
    Ok(SidebarHudSettingsMutation {
        agent_roster: None,
        global_command_update: Some(GlobalSidebarCommandUpdate::Order {
            command_ids: normalized_string_order(params.get("commandIds")),
        }),
        hud_active_project_id: optional_trimmed_param(params, "activeProjectId"),
        item_ids: None,
        updates: Vec::new(),
    })
}
