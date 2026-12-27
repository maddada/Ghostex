//! Creating a coordinator: `/api/createAgentSession` with a `coordinator` object.

use rusqlite::Connection;
use serde_json::{Map, Value};

use super::records::{
    insert_coordinator, COORDINATOR_GOAL_MAX_CHARS, COORDINATOR_INSTRUCTIONS_MAX_CHARS,
};
use crate::domain::DomainStateError;

/// The `/model` line a new ZCode orchestrator's chosen model goes in ahead of its first message:
/// `/model <model>` for ZCode, `/model <provider/model> [<variant>]` for OpenCode (its send path
/// sets both for that session only through OpenCode's server, `session_chat_opencode::Client::send`).
/// `coordinator start-thread` queues a ZCode thread's the same way ahead of its brief (GitHub
/// #1698, ghostex_cli/coordinator/threads.rs). On this computer an OpenCode orchestrator's or
/// thread's goes as a model pick instead ([`coordinator_model_selection`]); the OpenCode line is
/// left only for a thread started on a connected computer, whose relay does not pass model picks.
pub fn coordinator_model_line(family: &str, params: &Map<String, Value>) -> Option<String> {
    let model = create_text(params, "agentModel")?;
    match family {
        "zcode" => Some(format!("/model {model}")),
        "opencode" => Some(match create_text(params, "agentEffort") {
            Some(effort) => format!("/model {model} {effort}"),
            None => format!("/model {model}"),
        }),
        _ => None,
    }
}

/// The `/api/selectSessionChatModel` parameters that set a new OpenCode orchestrator's or
/// thread's chosen model and variant for that session only, queued (`defer`) so the session's
/// queue applies it before the first message or brief.
///
/// CDXC:Coordinators 2026-12-18 WHY:
/// GitHub #1845: a `/model provider/model variant` line queued ahead of an OpenCode thread's brief left OpenCode 2.5.1's session model unset, so every message ran on opencode.json's default while start-thread reported the chosen model. The deferred session-scoped pick (what `ghostex select-session-chat-model --scope session --defer` sends) sets it; do not go back to the `/model` line for OpenCode.
/// SEE-ALSO: server/src/ghostex_cli/coordinator/threads.rs, server/src/server/coordinator_runtime/start_role.rs (`start_orchestrator_role`).
pub fn coordinator_model_selection(family: &str, params: &Map<String, Value>) -> Option<Value> {
    if family != "opencode" {
        return None;
    }
    let model = create_text(params, "agentModel")?;
    let effort = create_text(params, "agentEffort").unwrap_or_default();
    Some(serde_json::json!({
        "model": model,
        "effort": effort,
        "scope": "session",
        "defer": true,
    }))
}

fn create_text<'a>(params: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// The `coordinator` object of a create request: `{ goal?, instructions?, firstRequest? }`.
/// `firstRequest` follows the skill line in the orchestrator's first message
/// (`orchestrator_first_message`); a client that queues its first request itself instead (the
/// phone before 2026-10-17) gets it as the second message.
pub struct CoordinatorCreateRequest {
    pub goal: String,
    pub instructions: String,
    pub first_request: String,
}

pub fn coordinator_create_request(
    params: &Map<String, Value>,
) -> Result<Option<CoordinatorCreateRequest>, DomainStateError> {
    let Some(object) = params.get("coordinator") else {
        return Ok(None);
    };
    if object.is_null() {
        return Ok(None);
    }
    let object = object.as_object().ok_or_else(|| {
        DomainStateError::bad_request("coordinator must be an object with an optional goal.")
    })?;
    let field = |key: &str| {
        object
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    };
    if let Some(value) = object.get("control") {
        let draft = super::control::validate_create(value)?;
        return Ok(Some(CoordinatorCreateRequest {
            goal: draft.goal,
            instructions: draft.instructions,
            first_request: draft.first_request,
        }));
    }
    let goal = field("goal");
    let instructions = field("instructions");
    if goal.chars().count() > COORDINATOR_GOAL_MAX_CHARS {
        return Err(DomainStateError::bad_request(format!(
            "Keep the goal under {COORDINATOR_GOAL_MAX_CHARS} characters; put details in the instructions."
        )));
    }
    if instructions.chars().count() > COORDINATOR_INSTRUCTIONS_MAX_CHARS {
        return Err(DomainStateError::bad_request(format!(
            "Standing instructions are limited to {COORDINATOR_INSTRUCTIONS_MAX_CHARS} characters."
        )));
    }
    Ok(Some(CoordinatorCreateRequest {
        goal,
        instructions,
        first_request: field("firstRequest"),
    }))
}

/// Refuses creating an ordinary coordinator via `/api/createAgentSession` that attempts to clone
/// Chief's goal outside `chief::session::create_chief_session` (preventing duplicate unpinned
/// Chiefs during handoff/export, GitHub #1604).
pub fn refuse_duplicate_chief_create(
    db: &Connection,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let Some(request) = coordinator_create_request(params)? else {
        return Ok(());
    };
    if request.goal.trim() == crate::chief::CHIEF_GOAL {
        if crate::chief::read_record(db).is_some() {
            return Err(DomainStateError {
                code: "forbidden",
                message: "Ghostex AI already has its chat on this computer. To move it to another agent, right-click Ghostex AI in the sidebar and pick Change Agent."
                    .to_string(),
            });
        }
    }
    Ok(())
}

/// Stores the coordinator row for a session `/api/createAgentSession` just created.
pub fn register_created_coordinator(
    db: &Connection,
    params: &Map<String, Value>,
    session: &Value,
) -> Result<bool, DomainStateError> {
    let Some(request) = coordinator_create_request(params)? else {
        return Ok(false);
    };
    let text = |key: &str| {
        session
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    insert_coordinator(
        db,
        &text("projectId"),
        &text("sessionId"),
        &request.goal,
        &request.instructions,
    )?;
    let key = (text("projectId"), text("sessionId"));
    if let Some(value) = params.get("coordinator").and_then(|v| v.get("control")) {
        super::control::save(db, &key, &super::control::validate_create(value)?)?;
    }
    super::playbook::mark_new_coordinator(db, &key)?;
    super::v2_rollout::stamp_coordinator(db, &key, super::versions::new_coordinator_generation())?;
    let server_id = {
        let explicit = text("serverId");
        if !explicit.is_empty() {
            explicit
        } else {
            text("globalRef")
                .split(':')
                .next()
                .filter(|id| crate::ids::is_gxserver_server_id(id))
                .unwrap_or_default()
                .to_string()
        }
    };
    let _ = super::role_addresses::ensure_default_coordinator_role_address(
        db,
        &server_id,
        &key,
        &text("title"),
    );
    Ok(true)
}

/// CDXC:Coordinators 2026-10-01 SEE-ALSO: DEFAULT_CLAUDE_COORDINATOR_MODEL in apps/desktop/src/app/window/new_coordinator_modal.rs (the user's Opus 5.5 decision); a Claude coordinator created without a model uses the same, a Codex agent keeps its configured model.
pub const DEFAULT_CLAUDE_COORDINATOR_MODEL: &str = "opus[1m]";

fn row_text<'a>(row: &'a Value, key: &str) -> &'a str {
    row.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

/// The orchestrator family of a launcher row from `/api/readSidebarHud`
/// (`COORDINATOR_AGENT_FAMILIES`): by its icon, its agent id, or the executable its command runs.
/// SEE-ALSO: packages/gx-core/src/session_create/agents.rs (`coordinator_launcher_family`, the clients' copy a handoff reads).
pub fn coordinator_launcher_family(row: &Value) -> Option<&'static str> {
    let by_icon =
        crate::agents::default_agent_icon_to_id(row_text(row, "icon")).map(str::to_string);
    let by_id = Some(row_text(row, "agentId").to_string());
    let by_command =
        crate::agents::infer_agent_id_from_command_executable(row_text(row, "command"));
    [by_icon, by_id, by_command]
        .into_iter()
        .flatten()
        .find_map(|family| {
            super::COORDINATOR_AGENT_FAMILIES
                .into_iter()
                .find(|supported| *supported == family)
        })
}

/// The first configured launcher a coordinator can run on, in `COORDINATOR_AGENT_FAMILIES` order
/// (Claude first).
pub fn default_coordinator_launcher(rows: &[Value]) -> Option<String> {
    super::COORDINATOR_AGENT_FAMILIES.iter().find_map(|family| {
        rows.iter()
            .find(|row| coordinator_launcher_family(row) == Some(*family))
            .map(|row| row_text(row, "agentId").to_string())
    })
}

/// `{ agentCommand, icon }` of a launcher from `/api/readSidebarHud`, the way the desktop sends
/// it: custom agents are listed per machine, so a project that does not list one still launches it.
pub fn launcher_launch_settings(rows: &[Value], agent_id: &str) -> Value {
    let mut settings = Map::new();
    if let Some(row) = rows.iter().find(|row| row_text(row, "agentId") == agent_id) {
        for (from, to) in [("command", "agentCommand"), ("icon", "icon")] {
            let value = row_text(row, from);
            if !value.is_empty() {
                settings.insert(to.to_string(), Value::String(value.to_string()));
            }
        }
    }
    Value::Object(settings)
}

/// A new coordinator as `ghostex coordinator create` and the voice agent's `start_coordinator`
/// ask for it.
pub struct CoordinatorLaunch<'a> {
    /// The launchers of `/api/readSidebarHud` (plus a hidden one the caller allowed).
    pub agent_rows: &'a [Value],
    pub project_id: &'a str,
    pub agent_id: &'a str,
    /// `None`: the placeholder "Coordinator" the agent's first name may replace.
    pub title: Option<String>,
    pub goal: String,
    /// Follows the skill line in its first message.
    pub task: String,
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// The `/api/createAgentSession` params of a new coordinator, with the defaults `create` applies:
/// Opus 5.5 for a Claude coordinator, and the orchestrator effort where its launch takes one.
pub fn coordinator_create_params(launch: CoordinatorLaunch<'_>) -> Value {
    let family = launch
        .agent_rows
        .iter()
        .find(|row| row_text(row, "agentId") == launch.agent_id)
        .and_then(coordinator_launcher_family);
    // CDXC:Coordinators 2026-10-03 SEE-ALSO: keeps_its_given_title in server/src/coordinators/title.rs; an unnamed coordinator's "Coordinator" is a placeholder the agent's first name may replace.
    let title_source = if launch.title.is_some() {
        "user"
    } else {
        "placeholder"
    };
    let mut params = serde_json::json!({
        "projectId": launch.project_id,
        "agentId": launch.agent_id,
        "launchSettings": launcher_launch_settings(launch.agent_rows, launch.agent_id),
        "title": launch.title.unwrap_or_else(|| "Coordinator".to_string()),
        "runtimeSettings": { "titleSource": title_source },
        "coordinator": { "goal": launch.goal, "firstRequest": launch.task },
    });
    // CDXC:Coordinators 2026-10-17 SEE-ALSO: packages/gx-chat-core/src/menus/orchestrator_effort.rs (Low to XHigh, starting on High); without an effort an orchestrator starts on High where its launch takes an effort. ZCode takes no effort choice; its model rides agentModel and gxserver queues it as a `/model` line ahead of the first message.
    // Neither given: the defaults below, which gxserver swaps for the model and effort the user
    // last switched a coordinator of this agent to (`apply_coordinator_choice` in
    // agent_model_pins.rs). The phone's New Coordinator and the voice agent come this way too.
    if launch.model.is_none() && launch.effort.is_none() {
        params["coordinator"][crate::agent_model_pins::COORDINATOR_LAST_MODEL_KEY] =
            Value::Bool(true);
    }
    let effort = launch.effort.or_else(|| {
        family
            .and_then(super::default_orchestrator_effort)
            .map(str::to_string)
    });
    if let Some(effort) = effort {
        params["agentEffort"] = Value::String(effort);
    }
    let model = launch.model.or_else(|| {
        family.and_then(|fam| {
            crate::agent_model_pins::coordinator_default_model(launch.agent_id, fam)
                .or_else(|| (fam == "claude").then(|| DEFAULT_CLAUDE_COORDINATOR_MODEL.to_string()))
        })
    });
    if let Some(model) = model {
        params["agentModel"] = Value::String(model);
    }
    params
}
