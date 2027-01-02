//! Where gxserver asks or refuses before a route handler runs (GitHub #495, option B since 10 Nov,
//! CDXC:Security 2026-11-10 in security/policy.rs):
//!
//! - The capability a route needs (`security::route_access`): for an agent's session token only
//!   approving requests and secrets are out of reach; peers, guests and extensions keep their own
//!   allow-lists.
//! - A GBot API chat takes input only from you (`api_chat_refused`), checked before everything else.
//! - Secret references are read only for you (`owner_secret_refused`), and a tracker's key or
//!   sign-in is set only by you (`tracker_sign_in_refused`).
//! - What the voice agent reads out is changed only by you (`voice_read_out_refused`).
//! - Chief turned off, and coordinators managing only their own threads.
//! - What still asks here: `/api/updateTailcatState` turning Easy Connect on or letting a device in,
//!   when an agent's session token does it. Pairing and Collab ask in their own handlers. Steering
//!   other sessions never asks; Chief's is written to the security log as `allowed`.

use std::collections::HashSet;

use axum::http::StatusCode;
use serde_json::{Map, Value};

use crate::{
    domain::read_domain_rpc_params,
    protocol::rpc_error,
    security::{self, ActionRequest, Principal, RouteAccess, SensitiveAction},
};

use super::{require_owner_presence, routed_json, AppState, RoutedResponse};

mod acp_agent_commands;
pub(crate) use acp_agent_commands::may_write_acp_agent_command;

/// `Some(response)` when the call must stop here: refused, or waiting for an approval.
pub(crate) fn gate(
    state: &AppState,
    caller: &Principal,
    endpoint_path: &str,
    request_id: &str,
    body: &Value,
) -> Option<RoutedResponse> {
    if endpoint_path == crate::coordinators::task_wait::ENDPOINT {
        let own = matches!(caller, Principal::Session { .. })
            && read_domain_rpc_params(body)
                .is_ok_and(|params| !session_token_names_another_session(caller, &params));
        if !own {
            return Some(forbidden(
                endpoint_path,
                request_id,
                "Only a local session can wait on its own task.",
            ));
        }
    }
    // A GBot API chat takes input from the owner's devices only (`api_chat_refused`), whoever asks.
    if SESSION_INPUT_ROUTES.contains(&endpoint_path) {
        if let Ok(params) = read_domain_rpc_params(body) {
            if api_chat_refused(state, caller, endpoint_path, &params) {
                return Some(forbidden(
                    endpoint_path,
                    request_id,
                    "This chat takes messages from an app through the GBot API, so only you, from Ghostex on your computer or phone, answer what it waits on or send it anything.",
                ));
            }
            if let Some(message) = relayed_card_refusal(caller, endpoint_path, &params) {
                return Some(forbidden(endpoint_path, request_id, message));
            }
            if let Some(message) =
                super::own_call_card_gate::refusal(caller, endpoint_path, &params)
            {
                return Some(forbidden(endpoint_path, request_id, message));
            }
            if let Some(message) =
                commandcode_mode_route_refusal(state, caller, endpoint_path, &params)
            {
                return Some(forbidden(endpoint_path, request_id, &message));
            }
            if let Some(message) =
                super::flagged_card_gate::refusal(state, caller, endpoint_path, &params)
            {
                return Some(forbidden(endpoint_path, request_id, message));
            }
        }
    }
    if let Ok(params) = read_domain_rpc_params(body) {
        if let Some(message) =
            super::flagged_card_gate::supervisor_refusal(state, caller, endpoint_path, &params)
        {
            return Some(forbidden(endpoint_path, request_id, message));
        }
        if let Some(message) = standing_rule_confirm_refusal(state, caller, endpoint_path, &params)
        {
            return Some(forbidden(endpoint_path, request_id, message));
        }
    }
    if let Some(message) = visual_page_user_action_refusal(caller, endpoint_path) {
        return Some(forbidden(endpoint_path, request_id, message));
    }
    // Defense-in-depth: enforce accept-all default gating before the early return for
    // Guest/Extension/Anonymous so future allow-list changes cannot accidentally bypass it.
    if let Ok(params) = read_domain_rpc_params(body) {
        if let Some(message) = agent_row_change_refusal(state, caller, endpoint_path, &params) {
            return Some(forbidden(endpoint_path, request_id, message));
        }
        if accept_all_default_raise_refused(state, caller, endpoint_path, &params) {
            return Some(forbidden(
                endpoint_path,
                request_id,
                accept_all_refusal(endpoint_path, &params),
            ));
        }
        if acp_agent_commands::refused(state, caller, endpoint_path, &params) {
            return Some(forbidden(
                endpoint_path,
                request_id,
                acp_agent_commands::REFUSED_MESSAGE,
            ));
        }
    }
    if other_session_event_refused(caller, endpoint_path, body) {
        return Some(forbidden(
            endpoint_path,
            request_id,
            "A session's token can post events only for its own session.",
        ));
    }
    if other_session_rename_refused(caller, endpoint_path, body) {
        return Some(forbidden(
            endpoint_path,
            request_id,
            "A session's token renames another session by its title only.",
        ));
    }
    // Before the early return below, so no caller kind slips past it.
    if tracker_sign_in_refused(caller, endpoint_path) {
        return Some(forbidden(
            endpoint_path,
            request_id,
            TRACKER_SIGN_IN_ONLY_YOU,
        ));
    }
    if freefall_refused(caller, endpoint_path) {
        return Some(forbidden(endpoint_path, request_id, FREEFALL_ONLY_YOU));
    }
    if voice_read_out_refused(caller, endpoint_path, body) {
        // A speed or a call mode sent beside `readOut` is not saved either.
        let carried_more = read_domain_rpc_params(body).is_ok_and(|params| params.len() > 1);
        return Some(forbidden(
            endpoint_path,
            request_id,
            &crate::settings_agent_writable::with_nothing_saved(
                crate::settings_agent_writable::READ_OUT_NOT_CHANGED,
                carried_more,
            ),
        ));
    }
    // Guests and extensions keep their own endpoint allow-lists, checked at the auth gate; agents
    // on a connected computer keep theirs too, but answering a prompt or typing into a session
    // here asks like it does for an agent here.
    let peer = matches!(caller, Principal::Peer { .. });
    if !peer
        && !matches!(
            caller,
            Principal::Owner { .. }
                | Principal::Device { .. }
                | Principal::Session { .. }
                | Principal::LocalAgent
        )
    {
        return None;
    }
    if !peer {
        if let RouteAccess::Needs(capability) = security::route_access(endpoint_path) {
            if !caller.has(capability) {
                let message = match capability {
                    security::Capability::OwnerSecrets => OWNER_SECRETS_MESSAGE,
                    _ => "Only your own computer or phone can do this.",
                };
                return Some(forbidden(endpoint_path, request_id, message));
            }
        }
    }
    let params = read_domain_rpc_params(body).ok()?;
    if owner_secret_refused(caller, endpoint_path, &params) {
        return Some(forbidden(endpoint_path, request_id, OWNER_SECRETS_MESSAGE));
    }
    if let Some(message) = coordinator_refusal(caller, endpoint_path, &params) {
        return Some(forbidden(endpoint_path, request_id, message));
    }
    // More for the cloud boxes: a higher daily limit, or a chat's box that needs it to start.
    let _one_ask = (endpoint_path == "/api/cloudBoxes" && crate::cloud_boxes::may_raise(&params))
        .then(crate::cloud_boxes::hold_raises);
    let more = _one_ask
        .is_some()
        .then(|| crate::cloud_boxes::raise_asked(state, caller, &params))
        .flatten();
    if let Some(ask) = &more {
        if let Some(message) =
            crate::cloud_boxes::raise_refusal(&state.paths, &state.security, caller, ask, &params)
        {
            return Some(forbidden(endpoint_path, request_id, &message));
        }
    }
    let own_raise = more.as_ref().and_then(crate::cloud_boxes::own_raise);
    let action = match &more {
        Some(ask) => crate::cloud_boxes::raise_request(&state.paths, ask, &params),
        None => sensitive_action(state, caller, endpoint_path, &params)?,
    };
    // Only what lets someone new in asks (CDXC:Security 2026-11-10 in security/policy.rs).
    if state.security.skips_approval(caller, &action) {
        if let Some(raise) = own_raise {
            record_allowed(caller, &raise);
        } else if caller.is_head() {
            record_allowed(caller, &action);
        }
        return None;
    }
    require_owner_presence(state, caller, action, body, endpoint_path, request_id).err()
}

/// Every route that types, sends, queues, answers, changes mode/model, switches ACP/CLI, or interrupts in a session.
const SESSION_INPUT_ROUTES: &[&str] = &[
    "/api/answerSessionChatPrompt",
    "/api/selectSessionChatModel",
    "/api/sendSessionText",
    "/api/sendSessionEnter",
    "/api/sendSessionMessage",
    "/api/sendSessionChatMessage",
    "/api/queueSessionChatPrompt",
    "/api/updateSessionChatQueuedPrompt",
    "/api/interruptSessionChat",
    "/api/switchSessionAcpToCli",
    "/api/switchSessionCliToAcp",
    "/api/switchEligibleSessionsToAcp",
    // `ghostex clear-command` types the agent's own clear command (session_clear_http.rs).
    "/api/clearSessionConversation",
    // `ghostex compact-command`, the same route with the agent's own `/compact`.
    "/api/compactSessionConversation",
    // Standing role line injects context on SessionStart or after compaction (agents/standing_role.rs).
    "/api/sessionStandingRole",
    // Settings > Coordinators' Tell it to re-read queues a message to a coordinator (coordinators/settings.rs).
    "/api/tellCoordinatorReread",
];

/// A custom agent's id and icon, which say which CLI Ghostex reads its command as
/// (`acp::approval::agent_command_widens_reach`).
fn agent_hints(agent: &Value) -> [Option<&str>; 2] {
    [
        agent.get("agentId").and_then(Value::as_str),
        agent.get("icon").and_then(Value::as_str),
    ]
}

/// Whether a project's agent list would change a row's icon to or from an agent's
/// (`acp::approval::agent_row_icon_change_refused`). The row's icon now is the stored
/// one, or the built-in agent's own when the row's id is a built-in's; a row that is neither
/// stored nor a built-in is new and has no icon to change. The id is read as a start reads it
/// (`resolve_project_agent_config`): trimmed and without regard to case, so `Claude` is the
/// built-in `claude`.
fn row_icon_change_refused(agent: &Value, stored_icon: Option<&str>, stored: bool) -> bool {
    let [id, icon] = agent_hints(agent);
    let default_icon = id
        .map(|id| id.trim().to_ascii_lowercase())
        .and_then(|id| crate::sidebar_hud::default_sidebar_agent_identity(&id))
        .map(|(_, icon)| icon);
    if !stored && default_icon.is_none() {
        return false;
    }
    let current = stored_icon
        .filter(|icon| !icon.trim().is_empty())
        .or(default_icon);
    let next = icon.filter(|icon| !icon.trim().is_empty()).or(default_icon);
    crate::acp::approval::agent_row_icon_change_refused(current, next)
}

/// Why an agent list sent by a caller that is not one of the user's own devices is refused:
/// `own` are the rows the project starts its chats from today, none of which may be missing from
/// `incoming`, and `elsewhere` the rows of the other projects, which say what an id `own` does
/// not have already is.
fn agent_list_refusal(
    own: &[Value],
    elsewhere: &[&Value],
    incoming: &[Value],
) -> Option<&'static str> {
    use crate::acp::approval::{
        agent_command_changes_agent, agent_command_widens_reach, refused_agent_command_message,
        AgentCommandUse, AGENT_ROW_USER_ONLY_MESSAGE,
    };
    let mut stored: std::collections::HashMap<String, &Value> = std::collections::HashMap::new();
    for row in own.iter().chain(elsewhere.iter().copied()) {
        if let Some(key) = custom_agent_identity_key(row) {
            stored.entry(key).or_insert(row);
        }
    }
    let mut seen: HashSet<String> = HashSet::new();
    for agent in incoming {
        let command = agent.get("command").and_then(Value::as_str);
        let Some(key) = custom_agent_identity_key(agent) else {
            // No reader uses a row without an id; its command is held to the rule all the same.
            if let Some(cmd) = command.filter(|cmd| {
                agent_command_widens_reach(cmd, &agent_hints(agent), AgentCommandUse::SavedRow)
            }) {
                return Some(refused_agent_command_message(cmd));
            }
            continue;
        };
        let stored_row = stored.get(&key).copied();
        seen.insert(key.clone());
        // A stored row comes back as the row it is: its id written the same way, and with a
        // name, without which the sidebar no longer lists it.
        if let Some(stored_row) = stored_row {
            let text = |row: &Value, field: &str| {
                row.get(field)
                    .and_then(Value::as_str)
                    .filter(|text| !text.trim().is_empty())
                    .map(str::to_string)
            };
            if text(agent, "agentId") != text(stored_row, "agentId")
                || (text(stored_row, "name").is_some() && text(agent, "name").is_none())
            {
                return Some(AGENT_ROW_USER_ONLY_MESSAGE);
            }
        }
        let stored_icon = stored_row
            .and_then(|row| row.get("icon"))
            .and_then(Value::as_str);
        if row_icon_change_refused(agent, stored_icon, stored_row.is_some()) {
            return Some(AGENT_ROW_USER_ONLY_MESSAGE);
        }
        let stored_command = stored_row
            .and_then(|row| row.get("command"))
            .and_then(Value::as_str)
            .filter(|stored| !stored.trim().is_empty());
        // A row that has a command is sent back with one: left out, the row would stop
        // starting, and its next command would count as a new row's.
        if stored_command.is_some() && command.is_none_or(|cmd| cmd.trim().is_empty()) {
            return Some(AGENT_ROW_USER_ONLY_MESSAGE);
        }
        if let Some(cmd) = command {
            let unchanged = stored_command == Some(cmd);
            let [id, icon] = agent_hints(agent);
            let hints = [id, icon, stored_icon];
            // The row keeps the program its command runs now: the stored one, or the built-in
            // agent's own when the row is a built-in the user never changed.
            let built_in_command = crate::sidebar_hud::default_sidebar_agent_command(&key);
            let another_agent = stored_command
                .or(built_in_command)
                .is_some_and(|stored| agent_command_changes_agent(stored, cmd));
            if !unchanged
                && (another_agent
                    || agent_command_widens_reach(cmd, &hints, AgentCommandUse::SavedRow))
            {
                return Some(refused_agent_command_message(cmd));
            }
        }
    }
    if own
        .iter()
        .filter_map(custom_agent_identity_key)
        .any(|key| !seen.contains(&key))
    {
        return Some(AGENT_ROW_USER_ONLY_MESSAGE);
    }
    // And by the sidebar's own reading: every agent Settings > Agents lists from the rows today
    // is still listed from the rows sent.
    let listed =
        |rows: &[Value]| crate::sidebar_hud::listed_sidebar_agent_ids(&Value::Array(rows.to_vec()));
    let after = listed(incoming);
    listed(own)
        .iter()
        .any(|agent_id| !after.contains(agent_id))
        .then_some(AGENT_ROW_USER_ONLY_MESSAGE)
}

/// Why a change to the agent rows is refused for a caller that is not one of the user's own
/// devices (an agent's session token, a guest, an extension): on a project's agent list
/// (`/api/updateProject`), the list a new project is created with, and the sidebar's agent list.
///
/// CDXC:Security 2026-11-30 WHY:
/// The rows of Settings > Agents are what every later chat starts with, so from these callers a row keeps its agent on every route: its icon stays, a new or changed command is the CLI of an agent Ghostex knows and of the agent the row is for, with a model and an effort (`acp::approval::agent_command_widens_reach`), and no row is removed from the list. Removal is refused because a removed row can be added again under its id as a new one, with another agent's icon and command. A project that has no list of its own starts its chats from the most recently changed list (`project_with_global_agent_list`), so that list is the one its rows are compared with, and an id that only another project's list has is judged as that project's row. The refusal tells the agent to ask the user to do it in Settings > Agents. An unchanged command passes, so the user's own custom agents keep working.
/// SEE-ALSO: server/src/sidebar_hud/mutations.rs (`sidebar_agent_row_refusal`), server/src/acp/approval/session_params.rs (`guard_create_session_params`, `guard_update_session_params` for a session's own command and icon).
fn agent_row_change_refusal(
    state: &AppState,
    caller: &Principal,
    endpoint_path: &str,
    params: &Map<String, Value>,
) -> Option<&'static str> {
    use crate::acp::approval::AGENT_ROW_USER_ONLY_MESSAGE;
    if caller.is_user_device() {
        return None;
    }
    let sidebar = endpoint_path == "/api/mutateSidebarHudSettings";
    // `/api/addProjectPath` makes a new project from the request as `/api/createProject` does.
    let project_list = matches!(
        endpoint_path,
        "/api/createProject" | "/api/addProjectPath" | "/api/updateProject"
    ) && (params.contains_key("customAgents")
        || params.contains_key("customAgentOrder"));
    if !sidebar && !project_list {
        return None;
    }
    // Fail closed when the stored rows cannot be read.
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return Some(AGENT_ROW_USER_ONLY_MESSAGE);
    };
    let repo = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    if sidebar {
        return repo
            .with_project_metadata(|projects| {
                crate::sidebar_hud::sidebar_agent_row_refusal(projects, params)
            })
            .unwrap_or(Some(AGENT_ROW_USER_ONLY_MESSAGE));
    }
    let Ok(projects) = repo.list_projects_without_session_history() else {
        return Some(AGENT_ROW_USER_ONLY_MESSAGE);
    };
    let project = if endpoint_path == "/api/updateProject" {
        let stored = params
            .get("projectId")
            .and_then(Value::as_str)
            .and_then(|project_id| repo.get_project(project_id).ok().flatten());
        match stored {
            Some(stored) => stored,
            None => return Some(AGENT_ROW_USER_ONLY_MESSAGE),
        }
    } else {
        Value::Object(Map::new())
    };
    let rows = |project: &Value| {
        project
            .get("customAgents")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    // An order alone makes a project's list its own (`project_has_own_agent_list`), and a list
    // of its own without rows starts none of the agents the project started before. So an order
    // comes with rows: the project's own, or the ones this request sends.
    let sends_order = params
        .get("customAgentOrder")
        .and_then(Value::as_array)
        .is_some_and(|order| !order.is_empty());
    let rows_after = match params.get("customAgents") {
        Some(sent) => sent.as_array().cloned().unwrap_or_default(),
        None => rows(&project),
    };
    if sends_order && rows_after.is_empty() {
        return Some(AGENT_ROW_USER_ONLY_MESSAGE);
    }
    if !params.contains_key("customAgents") {
        return None;
    }
    let project = crate::agents::project_with_global_agent_list(&db, &project).unwrap_or(project);
    let own = rows(&project);
    let elsewhere: Vec<Value> = projects.iter().flat_map(rows).collect();
    let incoming = params
        .get("customAgents")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    agent_list_refusal(&own, &elsewhere.iter().collect::<Vec<_>>(), &incoming)
}

/// The routes a running session's own events arrive on: what its agent's hooks report (its
/// conversation and transcript, its turns, its questions), its terminal's title, its activity,
/// and the stop of its first prompt's automatic title.
const SESSION_EVENT_ROUTES: &[&str] = &[
    "/api/ingestAgentHookEvent",
    "/api/updateAgentActivity",
    "/api/ingestTerminalTitleEvent",
    "/api/cancelFirstPromptAutoTitle",
];

/// Whether a session's token posts one of `SESSION_EVENT_ROUTES` for a session other than its
/// own.
///
/// CDXC:Security 2026-11-30 WHY:
/// These routes write to the session the request names: a hook event sets which conversation and transcript the session has (a wake then opens that conversation) and may settle a question or an approval it waits on, an activity event sets what the session is doing and marks its attention seen, and a title event names it. They say what a session's own agent did, so a session's token posts them for that session only, the rule `/api/agentChatChannel` has for a session's chat channel. The agents' hook programs post with the token file and Ghostex's own apps with the user's devices, neither of which is a session's token, and gxserver's own watchers call the handlers directly, so all of those post as before.
/// SEE-ALSO: server/src/server/route_http/agents.rs (the routes, and the chat channel's rule), server/src/agent_hooks/notify_runtime.rs (the hook program's post), server/src/acp/host/ (a Native chat's host, which posts for its own session).
fn other_session_event_refused(caller: &Principal, endpoint_path: &str, body: &Value) -> bool {
    let Principal::Session {
        project_id: own_project,
        session_id: own_session,
        ..
    } = caller
    else {
        return false;
    };
    if !SESSION_EVENT_ROUTES.contains(&endpoint_path) {
        return false;
    }
    // A body the route cannot read is answered by the route itself.
    let Ok(params) = read_domain_rpc_params(body) else {
        return false;
    };
    let named = |key: &str| params.get(key).and_then(Value::as_str).map(str::trim);
    named("projectId") != Some(own_project.as_str())
        || named("sessionId") != Some(own_session.as_str())
}

/// Whether `caller` is a session's token and `params` name a session other than its own.
pub(crate) fn session_token_names_another_session(
    caller: &Principal,
    params: &Map<String, Value>,
) -> bool {
    let Principal::Session {
        project_id: own_project,
        session_id: own_session,
        ..
    } = caller
    else {
        return false;
    };
    let named = |key: &str| params.get(key).and_then(Value::as_str).map(str::trim);
    named("projectId") != Some(own_project.as_str())
        || named("sessionId") != Some(own_session.as_str())
}

/// The fields of `/api/requestSessionRename` that say which agent and conversation the renamed
/// session is, beside its title.
const RENAME_IDENTITY_FIELDS: &[&str] = &["agentName", "agentSessionId", "agentSessionPath"];

/// Whether a session's token asks `/api/requestSessionRename` to rename another session and
/// sends more than a title.
///
/// CDXC:Security 2026-11-30 WHY:
/// A rename request may carry the agent and the conversation of the session it renames, which the route stores for a session that is not a Native chat. Renaming another session is something a session's token does (a coordinator names its threads), so the title is taken; which agent and conversation another session is, is not that token's to say, the same as on the event routes above. Such a request is refused, as those are, and the route marks a title-only one so it never makes a terminal an agent's session (`agents::RENAME_TITLE_ONLY_KEY`). A session's token on its own session, the token file and the user's devices send these fields as before (a phone's rename does).
/// SEE-ALSO: server/src/agents/fork.rs (`request_session_rename`), server/src/server/route_http/agents.rs (sets the mark).
fn other_session_rename_refused(caller: &Principal, endpoint_path: &str, body: &Value) -> bool {
    if endpoint_path != "/api/requestSessionRename" {
        return false;
    }
    let Ok(params) = read_domain_rpc_params(body) else {
        return false;
    };
    session_token_names_another_session(caller, &params)
        && RENAME_IDENTITY_FIELDS.iter().any(|field| {
            params.get(*field).is_some_and(|value| match value {
                Value::Null => false,
                Value::String(text) => !text.trim().is_empty(),
                _ => true,
            })
        })
}

/// Whether a chat message's text is Command Code's `/mode` command (`/mode`, `/mode <name>`,
/// `/mode:<name>`).
fn is_mode_command(message: &str) -> bool {
    crate::coordinators::trim_start_as_agents_do(message)
        .strip_prefix("/mode")
        .is_some_and(|rest| {
            rest.is_empty() || rest.starts_with(|c: char| c.is_whitespace() || c == ':')
        })
}

/// Why a caller that is not one of the user's own devices may not use this chat route on a Command
/// Code session, or `None`: the Shift+Tab key walks into Accept edits and Bypass, and a chat or
/// queued message that starts with `/mode` sets a mode by name (CDXC:Security 2026-11-30 at
/// `mode_needs_owner` in session_chat_model_selection.rs). An agent on a connected computer is no
/// such device (connected_computers/user_acted.rs).
fn commandcode_mode_route_refusal(
    state: &AppState,
    caller: &Principal,
    endpoint_path: &str,
    params: &Map<String, Value>,
) -> Option<String> {
    if caller.may_raise_level() {
        return None;
    }
    let message = match endpoint_path {
        "/api/sendSessionChatMessage"
            if text(params, "key").is_some_and(|key| key.eq_ignore_ascii_case("shift-tab")) =>
        {
            crate::acp::channel::RAISE_REFUSED
        }
        "/api/sendSessionChatMessage"
        | "/api/queueSessionChatPrompt"
        | "/api/updateSessionChatQueuedPrompt"
            if text(params, "text").is_some_and(is_mode_command) =>
        {
            "Only your own devices can send /mode to Command Code; an agent can pick Default or Plan instead."
        }
        _ => return None,
    };
    let message = match caller {
        Principal::Peer { .. } => crate::connected_computers::user_acted::raise_refusal(caller)?,
        _ => message.to_string(),
    };
    let (project_id, session_id) = (text(params, "projectId")?, text(params, "sessionId")?);
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return Some(message);
    };
    let repository = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    match repository.get_session(project_id, session_id) {
        Ok(Some(session)) => (!crate::acp::session_is_acp(&session)
            && crate::session_chat_follower::session_chat_agent_for_session(&session).as_deref()
                == Some("command-code"))
        .then_some(message),
        Ok(None) => None,
        Err(_) => Some(message),
    }
}

/// A Mode change, or a Kiro agent pick (which changes what the agent may do without asking).
pub(super) fn requests_mode_change(params: &Map<String, Value>) -> bool {
    let options = params.get("options").and_then(Value::as_object);
    ["mode", "agent"].iter().any(|key| {
        options
            .and_then(|opts| opts.get(*key))
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty())
    })
}

/*
CDXC:GBots 2026-11-09 WHY:
Plan piece 14: a GBot API chat runs on text from outside Ghostex, "with no head answering for it". So what it waits on (an approval, a question), and anything typed, sent, queued or interrupted in it, is the owner's alone: every input route (security review finding 3: the three first covered missed sending a message, queueing, editing the queue and interrupting) is refused for every caller but your own computer and phone, the chat itself aside, agents (Chief of Staff included), the token file, other computers, extensions and Collab guests alike. It is checked before every other gate. The agents' general freedom to answer and type into other sessions (CDXC:Security at `SecurityState::skips_approval`) stays for every other chat.
*/
fn api_chat_refused(
    state: &AppState,
    caller: &Principal,
    endpoint_path: &str,
    params: &Map<String, Value>,
) -> bool {
    if !SESSION_INPUT_ROUTES.contains(&endpoint_path) {
        return false;
    }
    let Some(session_id) = text(params, "sessionId") else {
        return false;
    };
    let project_id = text(params, "projectId").unwrap_or_default();
    match caller {
        Principal::Owner { .. } | Principal::Device { .. } | Principal::LocalAgent => false,
        Principal::Session {
            project_id: own_project,
            session_id: own_session,
            ..
        } if own_session == session_id
            && (project_id.is_empty() || own_project == project_id)
            && !matches!(
                endpoint_path,
                "/api/switchSessionAcpToCli" | "/api/switchSessionCliToAcp"
            )
            && !(endpoint_path == "/api/selectSessionChatModel"
                && requests_mode_change(params))
            && !(endpoint_path == "/api/sendSessionChatMessage"
                && text(params, "key")
                    .is_some_and(|key| key.eq_ignore_ascii_case("shift-tab"))) =>
        {
            false
        }
        _ => crate::gbots::is_api_chat_session(state, project_id, session_id),
    }
}

/*
CDXC:Coordinators 2026-11-11 DECISION:
User (Q2272, on GitHub PR #548): gxserver itself refuses an agent that answers a thread's approval card relayed to its coordinator's chat. Until now only the CLI refused it (`refuse_relayed_answer`, and the `agentCaller` mark `coordinators::refuse_agent_answer` reads), so a raw HTTP call or `send-key`/`send-text` into the thread's terminal answered the card around it. The caller decides here, not a mark in the body: your own computer (its owner session, or the token file the desktop app, the GPUI web build and your own terminal use) and your paired phones pass, so your click on the card, in the thread or in the coordinator's chat, still answers it. An agent's session token, another computer's agents, extensions and Collab guests are refused: a relayed answer (`relayedFrom`) always, and while the thread's card waits on you, an approval answer to that thread and any typing or Enter into its terminal. Escape and Ctrl-C still go through (coordinators stop stuck threads that way; they cancel, they never approve). The token file stays allowed because it is how the user's own tools call; an agent that reads that file directly instead of using its session token is the one way left, as for every other owner route.
SEE-ALSO: server/src/coordinators/relay.rs (`thread_card_waits_on_user`), server/src/ghostex_cli/rpc.rs (`refuse_relayed_answer`), server/src/session_chat_send/answer_http.rs.
*/
const VISUAL_PAGE_USER_ACTION_ONLY_YOU: &str = "Only the user can withdraw a Live page, undo a withdrawal, take back an answer, or send a user change request. Agents use `ghostex page retire` or `ghostex show --replaces`.";

/// Refuses non-owner callers (`gxs_` session tokens, peers, guests, extensions) from calling the
/// user-initiated Live page withdraw, undo-withdraw, take-back, or change-request RPCs.
fn visual_page_user_action_refusal(
    caller: &Principal,
    endpoint_path: &str,
) -> Option<&'static str> {
    if !matches!(
        endpoint_path,
        crate::visual_pages::WITHDRAW_VISUAL_PAGE_ENDPOINT
            | crate::visual_pages::UNDO_WITHDRAW_VISUAL_PAGE_ENDPOINT
            | crate::visual_pages::REQUEST_VISUAL_PAGE_CHANGES_ENDPOINT
            | crate::visual_pages::TAKE_BACK_VISUAL_PAGE_ANSWERS_ENDPOINT
    ) {
        return None;
    }
    if caller.is_users_own_caller() {
        None
    } else {
        Some(VISUAL_PAGE_USER_ACTION_ONLY_YOU)
    }
}

const STANDING_RULE_CONFIRM_ONLY_YOU: &str = "Only the user can confirm a pending standing rule. Tell them the confirmation card is waiting in chat and Inbox.";

/// Refuses non-owner callers (`Session`, `Peer`, `Guest`, `Extension`, `Anonymous`, or an agent
/// reading the token file with a session header) from confirming or restoring a pending
/// standing-rule confirmation card via `/api/coordinatorBoard` (W218 review B1).
/// `op: "cancel"` (reject/dismiss) stays allowed so a coordinator can withdraw its own pending
/// confirmation card.
fn standing_rule_confirm_refusal(
    state: &AppState,
    caller: &Principal,
    endpoint_path: &str,
    params: &Map<String, Value>,
) -> Option<&'static str> {
    // Board requests from peers have already passed the owner mark and op checks
    // in route_http/dispatch.rs. No other peer endpoint gets this permission.
    if endpoint_path != crate::connected_computers::BOARD_ENDPOINT
        || caller.is_users_own_caller()
        || matches!(caller, Principal::Peer { .. })
    {
        return None;
    }
    let op = text(params, "op").unwrap_or_default();
    if !matches!(op, "answer" | "reply" | "restore") {
        return None;
    }
    let item = text(params, "item").unwrap_or_default();
    if !item
        .strip_prefix(['Q', 'q'])
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let project_id = text(params, "projectId").unwrap_or_default();
    let session_id = text(params, "sessionId").unwrap_or_default();
    if project_id.is_empty() || session_id.is_empty() {
        return None;
    }
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return None;
    };
    let coord = (project_id.to_string(), session_id.to_string());
    if crate::coordinators::standing_rules::is_pending_confirm_tag(&db, &coord, item) {
        return Some(STANDING_RULE_CONFIRM_ONLY_YOU);
    }
    if op == "restore" {
        let repo = crate::domain::DomainRepository::new(&db, "");
        if let Ok(Some(session)) = repo.get_session(project_id, session_id) {
            let record = crate::session_needs_you::NeedsYouRecord::of(&session);
            if record
                .settled_of(item)
                .is_some_and(|s| s.title.trim() == "Save standing rule?")
            {
                return Some(STANDING_RULE_CONFIRM_ONLY_YOU);
            }
        }
    }
    None
}

const RELAYED_CARD_ONLY_YOU: &str = "Only the user can answer this thread's approval: it is waiting on its card in the coordinator's chat. Tell the user it is there; never answer it for them.";

/// Why this caller may not answer, type or press Enter for a thread whose approval card was
/// relayed to its coordinator's chat, or `None`.
fn relayed_card_refusal(
    caller: &Principal,
    endpoint_path: &str,
    params: &Map<String, Value>,
) -> Option<&'static str> {
    if caller.is_owner_device() {
        return None;
    }
    let session_id = text(params, "sessionId").unwrap_or_default();
    let project_id = text(params, "projectId").unwrap_or_default();
    match endpoint_path {
        "/api/answerSessionChatPrompt" => {
            if params.contains_key("relayedFrom") {
                return Some(RELAYED_CARD_ONLY_YOU);
            }
            // The user's pick on this thread's card in a coordinator's chat on another computer,
            // which that computer's gxserver sends (route_http/dispatch.rs keeps `peerRelay` only
            // with its header); the thread's own card checks follow (relay.rs
            // `begin_peer_relayed_answer`).
            if matches!(caller, Principal::Peer { .. })
                && params.contains_key(crate::coordinators::PEER_RELAY_PARAM)
            {
                return None;
            }
            let kind = text(params, "kind").unwrap_or_default();
            (crate::coordinators::is_relayed_answer_kind(kind)
                && crate::coordinators::thread_card_waits_on_user(project_id, session_id))
            .then_some(RELAYED_CARD_ONLY_YOU)
        }
        "/api/selectSessionChatModel" => (requests_mode_change(params)
            && crate::coordinators::thread_card_waits_on_user(project_id, session_id))
        .then_some(RELAYED_CARD_ONLY_YOU),
        "/api/sendSessionChatMessage" => {
            let is_mode_cycle =
                text(params, "key").is_some_and(|key| key.eq_ignore_ascii_case("shift-tab"));
            (is_mode_cycle
                && crate::coordinators::thread_card_waits_on_user(project_id, session_id))
            .then_some(RELAYED_CARD_ONLY_YOU)
        }
        // clear-command types the agent's own `/clear` and Enter (session_clear_http.rs).
        "/api/sendSessionText"
        | "/api/sendSessionEnter"
        | "/api/sendSessionMessage"
        | "/api/clearSessionConversation"
        | "/api/compactSessionConversation"
        | "/api/switchSessionAcpToCli"
        | "/api/switchSessionCliToAcp" => {
            let typed = params
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if endpoint_path == "/api/sendSessionText" && is_interrupt(typed) {
                return None;
            }
            crate::coordinators::thread_card_waits_on_user(project_id, session_id)
                .then_some(RELAYED_CARD_ONLY_YOU)
        }
        _ => None,
    }
}

/// The security-log entry for what went through without an approval (Chief steering another
/// session, the agents' bigger moves the user stopped being asked about): kept in the log with the
/// quiet `allowed` outcome, which the bell leaves out (audit/notify.rs).
fn record_allowed(caller: &Principal, request: &ActionRequest) {
    let mut action = crate::audit::Action::new(request.action.as_str(), request.summary.clone());
    if let Some(target) = &request.target {
        action = action.target(target.clone());
    }
    crate::audit::record(
        action,
        match crate::audit::Actor::from(caller) {
            crate::audit::Actor::Session { session_id } if caller.is_head() => {
                crate::audit::Actor::Chief { session_id }
            }
            other => other,
        },
        crate::audit::Outcome::Allowed,
        None,
    );
}

/// A row's id as every reader takes it (a start, the sidebar): its `agentId`, and nothing else.
fn custom_agent_identity_key(agent: &Value) -> Option<String> {
    agent
        .get("agentId")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
}

/// What a call refused by [`accept_all_default_raise_refused`] is told: a step of Sync names the
/// page where the user makes it.
fn accept_all_refusal(endpoint_path: &str, params: &Map<String, Value>) -> &'static str {
    let raises_the_default = params
        .get("payload")
        .and_then(|payload| payload.pointer("/patch/agentAcceptAllEnabled"))
        .and_then(Value::as_bool)
        == Some(true);
    match endpoint_path {
        "/api/undoSettingsSyncChange" | "/api/restoreSettingsSyncComputer" => {
            crate::settings_sync::STEP_REFUSAL
        }
        "/api/dispatchRendererCommand" if !raises_the_default => {
            crate::settings_sync::RISKY_SWITCH_REFUSAL
        }
        _ => "Only your own devices can turn on accept-all defaults.",
    }
}

/// Non-user-device callers (`Principal::Session`, guests, extensions) may not raise global,
/// sidebar-agent, or per-project accept-all defaults (`agentAcceptAllEnabled: true`,
/// `customAgents[].acceptAllMode: "enabled"`, or clearing `"disabled"` while global
/// `agentAcceptAllEnabled` is `true`). Your own devices (desktop/web/CLI, paired phones, and
/// paired computers) are allowed.
fn accept_all_default_raise_refused(
    state: &AppState,
    caller: &Principal,
    endpoint_path: &str,
    params: &Map<String, Value>,
) -> bool {
    use crate::acp::approval::{
        accept_all_mode_change_raises, global_accept_all_enabled_in_shared_settings,
        is_accept_all_auto_value, is_accept_all_disabled_value, is_accept_all_enabled_value,
    };
    let is_elevated_mode =
        |mode: Option<&str>| is_accept_all_enabled_value(mode) || is_accept_all_auto_value(mode);

    if caller.is_user_device() {
        return false;
    }
    match endpoint_path {
        "/api/updateAgentSettings" => {
            params.get("agentAcceptAllEnabled").and_then(Value::as_bool) == Some(true)
        }
        "/api/dispatchRendererCommand" => {
            if params.get("action").and_then(Value::as_str) != Some("updateSettingsPatch") {
                return false;
            }
            let Some(payload) = params.get("payload") else {
                return false;
            };
            // Refuse turning on global accept-all or enabling settings-sync categories that could
            // smuggle `agentAcceptAllEnabled` or `customAgents[].acceptAllMode` from another peer.
            [
                "/patch/agentAcceptAllEnabled",
                "/patch/syncAgentDefaults",
                "/patch/syncAgents",
            ]
            .iter()
            .any(|ptr| payload.pointer(ptr).and_then(Value::as_bool) == Some(true))
        }
        "/api/undoSettingsSyncChange" | "/api/restoreSettingsSyncComputer" => true,
        // `/api/addProjectPath` makes a new project from the request as `/api/createProject` does.
        "/api/createProject" | "/api/addProjectPath" => {
            if is_elevated_mode(params.get("acceptAllMode").and_then(Value::as_str))
                || is_elevated_mode(
                    params
                        .get("launchSettings")
                        .and_then(Value::as_object)
                        .and_then(|ls| ls.get("acceptAllMode"))
                        .and_then(Value::as_str),
                )
            {
                return true;
            }
            params
                .get("customAgents")
                .and_then(Value::as_array)
                .is_some_and(|arr| {
                    arr.iter().any(|agent| {
                        is_elevated_mode(agent.get("acceptAllMode").and_then(Value::as_str))
                    })
                })
        }
        "/api/updateProject" => {
            // Check `contains_key` (not `as_array`/`as_object`) so sending `"customAgents": null`
            // or `"launchSettings": null` cannot skip the guard and wipe stored `"disabled"` overrides.
            let has_custom_agents = params.contains_key("customAgents");
            let has_launch_settings = params.contains_key("launchSettings");
            let has_top_accept = params.contains_key("acceptAllMode");
            if !has_custom_agents && !has_launch_settings && !has_top_accept {
                return false;
            }
            let global_enabled = global_accept_all_enabled_in_shared_settings(&state.paths);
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
                // Fail closed if we cannot compare against the stored project state.
                return true;
            };
            if has_top_accept {
                let stored_top = stored_project.get("acceptAllMode").and_then(Value::as_str);
                let incoming_top = params.get("acceptAllMode").and_then(Value::as_str);
                if accept_all_mode_change_raises(stored_top, incoming_top, global_enabled) {
                    return true;
                }
            }
            if has_launch_settings {
                let stored_launch = stored_project
                    .pointer("/launchSettings/acceptAllMode")
                    .and_then(Value::as_str);
                let incoming_launch = params
                    .get("launchSettings")
                    .and_then(Value::as_object)
                    .and_then(|ls| ls.get("acceptAllMode"))
                    .and_then(Value::as_str);
                if accept_all_mode_change_raises(stored_launch, incoming_launch, global_enabled) {
                    return true;
                }
            }
            if has_custom_agents {
                let mut stored_modes: std::collections::HashMap<String, Option<String>> =
                    std::collections::HashMap::new();
                if let Some(stored_arr) =
                    stored_project.get("customAgents").and_then(Value::as_array)
                {
                    for agent in stored_arr {
                        if let Some(key) = custom_agent_identity_key(agent) {
                            let mode = agent
                                .get("acceptAllMode")
                                .and_then(Value::as_str)
                                .map(|s| s.trim().to_string());
                            stored_modes.insert(key, mode);
                        }
                    }
                }
                let empty: Vec<Value> = Vec::new();
                let incoming_agents = params
                    .get("customAgents")
                    .and_then(Value::as_array)
                    .unwrap_or(&empty);
                let mut seen_keys: HashSet<String> = HashSet::new();
                for agent in incoming_agents {
                    let incoming_mode = agent.get("acceptAllMode").and_then(Value::as_str);
                    let Some(key) = custom_agent_identity_key(agent) else {
                        // Fail closed when an agent entry lacks an identity key and tries to
                        // enable accept-all (or could mask a disabled agent when global is on).
                        if is_elevated_mode(incoming_mode) || global_enabled {
                            return true;
                        }
                        continue;
                    };
                    seen_keys.insert(key.clone());
                    let stored_mode = stored_modes.get(&key).and_then(|m| m.as_deref());
                    if accept_all_mode_change_raises(stored_mode, incoming_mode, global_enabled) {
                        return true;
                    }
                }
                // Dropping (or nulling) a stored `"disabled"` agent entry while global
                // `agentAcceptAllEnabled` is `true` causes that agent to fall back to global accept-all.
                if global_enabled {
                    let dropped_disabled = stored_modes.iter().any(|(key, mode)| {
                        is_accept_all_disabled_value(mode.as_deref()) && !seen_keys.contains(key)
                    });
                    if dropped_disabled {
                        return true;
                    }
                }
            }
            false
        }
        "/api/mutateSidebarHudSettings" => {
            if params.get("target").and_then(Value::as_str).map(str::trim) != Some("agent") {
                return false;
            }
            let op = params
                .get("operation")
                .and_then(Value::as_str)
                .map(str::trim);
            if !matches!(op, Some("save" | "delete")) {
                return false;
            }
            let global_enabled = global_accept_all_enabled_in_shared_settings(&state.paths);
            let raises = crate::storage::open_gxserver_database(&state.paths)
                .ok()
                .and_then(|db| {
                    let repo = crate::domain::DomainRepository::new(
                        &db,
                        state.metadata.server_id.as_str(),
                    );
                    repo.with_project_metadata(|projects| {
                        crate::sidebar_hud::sidebar_hud_mutation_raises_accept_all(
                            projects,
                            params,
                            global_enabled,
                        )
                    })
                    .ok()
                });
            // Fail closed on an unreadable project registry.
            raises.unwrap_or(true)
        }
        _ => false,
    }
}

/// Why a caller without `Capability::OwnerSecrets` is refused.
const OWNER_SECRETS_MESSAGE: &str =
    "Only you can give a secret or use your saved keys and 1Password, from Ghostex on your computer or phone.";

/*
CDXC:Secrets 2026-11-08 DECISION:
Secret requests are answered only by the owner (GitHub #495 model): only the owner's devices hold `Capability::OwnerSecrets`, so only they answer a secret request, have gxserver read a secret provider reference, or get stored keys back. `/api/answerSecretRequest` and `/api/checkSecretReference` need it in `route_access`; here, `/api/setVoiceAgentKey` needs it when the key is an `op://` reference, and `/api/cloudBoxes` `cloudKit` (the provider keys and box logins a paired phone keeps) always. Agents, the token file, connected computers, guests and extensions are refused.
SEE-ALSO: server/src/secret_requests/api.rs (`answer` checks the caller again before reading a reference), server/src/cloud_boxes/kit.rs.
*/
/// Whether this call would read a secret provider reference, or return stored keys, for a
/// caller that may not.
fn owner_secret_refused(
    caller: &Principal,
    endpoint_path: &str,
    params: &Map<String, Value>,
) -> bool {
    let owner_only = match endpoint_path {
        "/api/setVoiceAgentKey" | "/api/setMediaGenKey" => {
            text(params, "apiKey").is_some_and(|key| key.starts_with("op://"))
        }
        "/api/cloudBoxes" => text(params, "action") == Some("cloudKit"),
        _ => false,
    };
    owner_only && !caller.has(security::Capability::OwnerSecrets)
}

const TRACKER_SIGN_IN_ONLY_YOU: &str = "Only you can set or remove a Linear API key or a Jira sign-in: in Settings > Workspaces (Settings > Projects for one project's Linear key), or from a terminal outside Ghostex. Agent sessions and Ghostex terminal panes can't.";

/*
CDXC:Security 2026-11-28 DECISION:
User, asked who may change a workspace's Jira sign-in (Q138): "Treat it as a secret"; asked whether the Linear key gets the same rule (Q139): "Yes, same rule". So setting or removing either needs `Capability::OwnerSecrets`: you (the desktop app, the web build, a paired phone, your own terminal outside Ghostex) may, and an agent's session token, the token file used from inside a session, another computer's agents, extensions and guests may not. Before this both routes answered any agent, which could sign a workspace out or point it at another Jira account. Reading which sign-ins exist (`/api/readWorkModeStatus`) stays open, and never returns a key.
*/
/// Whether this caller may not set or remove a tracker's key or sign-in.
fn tracker_sign_in_refused(caller: &Principal, endpoint_path: &str) -> bool {
    matches!(endpoint_path, "/api/setLinearApiKey" | "/api/setJiraSignIn")
        && (!caller.has(security::Capability::OwnerSecrets)
            || (matches!(caller, Principal::LocalAgent)
                && crate::audit::token_file_names_session()))
}

const FREEFALL_ONLY_YOU: &str = "Only you can install or start Freefall, or change its keys: from the Freefall button on the rail or Settings > Extensions > Freefall. Agent sessions can't.";

/// CDXC:Freefall 2026-12-15 WHY: Freefall sees the screen and clicks and types on it, so installing it, starting it and changing its keys take the user's own devices (`Capability::OwnerSecrets`), like the tracker sign-ins above; an agent's session token, the token file used from inside a session, other computers, extensions and guests are refused. Reading its state and stopping it stay open.
fn freefall_refused(caller: &Principal, endpoint_path: &str) -> bool {
    crate::freefall::owner_only(endpoint_path)
        && (!caller.has(security::Capability::OwnerSecrets)
            || (matches!(caller, Principal::LocalAgent)
                && crate::audit::token_file_names_session()))
}

/// Whether this caller may not change the read-out settings through `/api/setVoiceAgentSettings`
/// (its `readOut`); the route's other settings (voice, speed, call mode, language, turn words) stay
/// open to every caller that reaches it.
///
/// CDXC:VoiceMode 2026-11-30 SEE-ALSO: the decision that only the user changes the six read-out settings is at `VOICE_READ_OUT_SETTINGS` in packages/settings-catalog/src/help/mod.rs, which keeps them from `ghostex settings set` and `updateSettingsPatch`. This route is how the phone's Settings › Voice saves them (voice_agent/settings_http.rs), so it applies the same rule: your own devices (the desktop app, the web build, a paired phone, your own terminal outside Ghostex) may, and an agent's session token, a call with the token file that names the session it comes from (the `ghostex` CLI inside one does), another computer's agents, extensions and guests may not.
fn voice_read_out_refused(caller: &Principal, endpoint_path: &str, body: &Value) -> bool {
    endpoint_path == "/api/setVoiceAgentSettings"
        && read_domain_rpc_params(body).is_ok_and(|params| params.contains_key("readOut"))
        && (!caller.is_owner_device()
            || (matches!(caller, Principal::LocalAgent)
                && crate::audit::token_file_names_session()))
}

fn forbidden(endpoint_path: &str, request_id: &str, message: &str) -> RoutedResponse {
    routed_json(
        Some(endpoint_path.to_string()),
        StatusCode::FORBIDDEN,
        rpc_error("forbidden", message, Some(request_id.to_string())),
    )
}

fn text<'a>(params: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// A session may link threads to, edit, or promote only its own coordinator session
/// ("coordinators can manage their own threads"); the token file and the owner's devices may
/// manage any.
fn coordinator_refusal(
    caller: &Principal,
    endpoint_path: &str,
    params: &Map<String, Value>,
) -> Option<&'static str> {
    let Principal::Session {
        project_id,
        session_id,
        ..
    } = caller
    else {
        return None;
    };
    let (project_key, session_key) = match endpoint_path {
        // A session marks only threads of its own, never itself as one that stays.
        "/api/linkCoordinatorThread"
        | "/api/linkRemoteCoordinatorThread"
        | "/api/keepCoordinatorThreadHere" => ("coordinatorProjectId", "coordinatorSessionId"),
        // CDXC:Coordinators 2026-12-01 FIX (security review of #996, finding 3): a session renames
        // only itself (`rename-self`) or, as their coordinator, its own threads; the thread's own
        // record is checked in coordinators/rename.rs.
        "/api/renameCoordinatorThread" => {
            if params.get("selfRename").and_then(Value::as_bool) == Some(true) {
                ("projectId", "sessionId")
            } else {
                ("coordinatorProjectId", "coordinatorSessionId")
            }
        }
        // CDXC:Coordinators 2026-12-27 WK-5: allow read-only inspection of sibling coordinators
        // in the same project (`item list|show|ready|search|requests`, `board list|read`), while
        // keeping every mutation and every cross-project call strictly refused.
        "/api/coordinatorWork" => {
            let op = text(params, "op").unwrap_or("list");
            if text(params, "projectId") == Some(project_id.as_str())
                && matches!(op, "list" | "show" | "ready" | "search" | "requests")
            {
                return None;
            }
            ("projectId", "sessionId")
        }
        "/api/coordinatorBoard" => {
            let op = text(params, "op").unwrap_or("list");
            if text(params, "projectId") == Some(project_id.as_str())
                && matches!(op, "list" | "read")
            {
                return None;
            }
            ("projectId", "sessionId")
        }
        "/api/updateCoordinator"
        | "/api/setCoordinatorPlaybook"
        | "/api/promoteCoordinator"
        | "/api/convertCoordinatorToV2"
        | "/api/importCoordinatorWork"
        | "/api/tellCoordinatorReread" => ("projectId", "sessionId"),
        _ => return None,
    };
    let own = text(params, project_key) == Some(project_id.as_str())
        && text(params, session_key) == Some(session_id.as_str());
    (!own).then_some("A session can only manage its own threads and its own coordinator.")
}

/// The approval a call needs, or `None`. Under option B only what lets someone new in asks
/// (CDXC:Security 2026-11-10 in security/policy.rs): Easy Connect turning on or letting a device in.
/// The steering actions only name the change for Chief's `allowed` log entry; pairing and Collab ask
/// in their own handlers.
fn sensitive_action(
    state: &AppState,
    caller: &Principal,
    endpoint_path: &str,
    params: &Map<String, Value>,
) -> Option<ActionRequest> {
    match endpoint_path {
        "/api/updateTailcatState" => easy_connect_action(state, params),
        "/api/answerSessionChatPrompt" => prompt_action(caller, params),
        "/api/sendSessionText" | "/api/sendSessionEnter" | "/api/sendSessionMessage" => {
            input_action(state, caller, endpoint_path, params)
        }
        "/api/interruptSessionChat" => interrupt_action(state, caller, params),
        "/api/cloudBoxes" => crate::cloud_boxes::run_approval_for(&state.paths, params),
        "/api/setCoordinatorSettings"
        | "/api/setCoordinatorSetup"
        | "/api/copyCoordinatorSettings"
        | "/api/coordinatorWorkMenu"
        | "/api/updateExtensionState"
        | "/api/dispatchRendererCommand" => agent_controls_action(state, endpoint_path, params),
        _ => match security::route_access(endpoint_path) {
            RouteAccess::Presence(action) => Some(
                ActionRequest::new(
                    action,
                    endpoint_path.trim_start_matches("/api/").to_string(),
                )
                .params(Value::Object(params.clone())),
            ),
            _ => None,
        },
    }
}

/// The built-in features that are on once `patch` is saved and that it names. One that is on
/// already counts too: the user may turn it off before the save gets its turn.
fn features_left_on(state: &AppState, patch: &Map<String, Value>) -> Vec<&'static str> {
    use ghostex_settings_catalog::built_in_extensions as features;
    let saved = crate::shared_settings_file::read_shared_settings(&state.paths);
    // A value that is no switch position leaves the default, which may be on.
    let after = |key: &str| match patch.get(key) {
        Some(value) => value.as_bool(),
        None => saved.as_ref()?.get(key)?.as_bool(),
    };
    patch
        .keys()
        .filter_map(|key| crate::agent_controls::feature_of_switch(key))
        .filter(|id| features::enabled_with(id, after))
        .collect()
}

/// The older routes to what `/api/agentControls` asks for first (new threads' model, turning a
/// feature on), so an agent can't go around its card with them.
fn agent_controls_action(
    state: &AppState,
    endpoint_path: &str,
    params: &Map<String, Value>,
) -> Option<ActionRequest> {
    use ghostex_settings_catalog::built_in_extensions as features;
    let request = |action, summary: String| {
        Some(ActionRequest::new(action, summary).params(Value::Object(params.clone())))
    };
    let thread_models = || {
        request(
            SensitiveAction::ChangeThreadModels,
            "Change which model new threads use".to_string(),
        )
    };
    match endpoint_path {
        "/api/setCoordinatorSettings" => [
            "work",
            "kind",
            "removeKind",
            "carryOn",
            "lowUsage",
            "otherAgent",
        ]
        .iter()
        .any(|key| params.contains_key(*key))
        .then(thread_models)?,
        "/api/setCoordinatorSetup" => thread_models(),
        "/api/coordinatorWorkMenu" => (text(params, "op") == Some("pick")
            && params.get("draft") != Some(&Value::Bool(true)))
        .then(thread_models)?,
        "/api/copyCoordinatorSettings" => {
            matches!(text(params, "op"), Some("apply" | "undo")).then(thread_models)?
        }
        "/api/updateExtensionState" => {
            (params.get("patch")?.get("enabled")? == true).then_some(())?;
            let id = text(params, "id")?;
            let title = state
                .extension_registry
                .list()
                .ok()?
                .into_iter()
                .find(|extension| extension.id == id)?
                .manifest
                .title;
            request(SensitiveAction::TurnOnFeature, format!("Turn on {title}"))
        }
        _ => {
            (text(params, "action")? == "updateSettingsPatch").then_some(())?;
            let patch = params.get("payload")?.get("patch")?.as_object()?;
            let turned_on = features_left_on(state, patch);
            (!turned_on.is_empty()).then_some(())?;
            let titles: Vec<&str> = features::switchable()
                .filter(|(id, _)| turned_on.contains(id))
                .map(|(_, title)| title)
                .collect();
            request(
                SensitiveAction::TurnOnFeature,
                format!("Turn on {}", titles.join(", ")),
            )
        }
    }
}

fn easy_connect_action(state: &AppState, params: &Map<String, Value>) -> Option<ActionRequest> {
    use crate::tailcat::{read_tailcat_state_or_default, TailcatRepository, TailcatStateUpdate};
    let update: TailcatStateUpdate = serde_json::from_value(Value::Object(params.clone())).ok()?;
    let current = crate::storage::open_gxserver_database(&state.paths)
        .ok()
        .and_then(|db| read_tailcat_state_or_default(&TailcatRepository::new(&db)).ok());
    let exact = || Value::Object(params.clone());
    match &update {
        TailcatStateUpdate::SetEnabled { enabled: false } => None,
        // Asked once and remembered (Q2101); a computer that already has paired devices on its
        // allow-list was let in by an earlier approval, which keeps counting.
        TailcatStateUpdate::SetEnabled { enabled: true } => {
            if current
                .as_ref()
                .is_some_and(|state| !state.allowed_client_keys.is_empty())
            {
                state
                    .security
                    .remember(security::EASY_CONNECT_ENABLE, security::now_ms());
                return None;
            }
            Some(
                ActionRequest::new(SensitiveAction::EasyConnectEnable, "Turn on Easy Connect")
                    .params(exact()),
            )
        }
        // Turns Easy Connect on and lets the box ticket's devices in. The box's own boot runs it
        // with the token file (you); an agent asks every time, as for any device let in.
        TailcatStateUpdate::EnableForBoxDevices {} => {
            // Not a box, or a ticket naming no device: nothing to approve, the handler refuses it.
            let keys = crate::cloud_boxes::box_mode::boot::ticket_device_keys().ok()?;
            let devices = if keys.len() == 1 {
                "one device".to_string()
            } else {
                format!("{} devices", keys.len())
            };
            Some(
                ActionRequest::new(
                    SensitiveAction::EasyConnectAllowList,
                    format!("Turn on Easy Connect and let {devices} connect"),
                )
                // The devices are part of what is approved: a ticket changed afterwards asks again.
                .params(serde_json::json!({
                    "kind": "enableForBoxDevices",
                    "allowedClientKeys": keys,
                }))
                .detail(format!("Devices: {}", keys.join(", "))),
            )
        }
        // Only takes devices off a box, which never asks (as removing a device here never does).
        TailcatStateUpdate::PruneToBoxTicket {} => None,
        TailcatStateUpdate::SetPorts { ports } => {
            let open: HashSet<u16> = current
                .as_ref()
                .map(|state| state.ports.iter().copied().collect())
                .unwrap_or_default();
            let mut added: Vec<u16> = ports
                .iter()
                .copied()
                .filter(|port| !open.contains(port))
                .collect();
            added.sort_unstable();
            added.dedup();
            (!added.is_empty()).then(|| {
                let list = added
                    .iter()
                    .map(u16::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                ActionRequest::new(
                    SensitiveAction::EasyConnectPorts,
                    format!("Open port {list} to Easy Connect"),
                )
                .params(exact())
            })
        }
        TailcatStateUpdate::SetAllowedClientKeys {
            allowed_client_keys,
        } => {
            let known: HashSet<&str> = current
                .as_ref()
                .map(|state| {
                    state
                        .allowed_client_keys
                        .iter()
                        .map(String::as_str)
                        .collect()
                })
                .unwrap_or_default();
            let added = allowed_client_keys
                .iter()
                .filter(|key| !known.contains(key.trim()))
                .count();
            // An empty allow-list lets nobody in (8b3687891), so only a device added asks.
            (added > 0).then(|| {
                ActionRequest::new(
                    SensitiveAction::EasyConnectAllowList,
                    if added == 1 {
                        "Let one more device connect through Easy Connect".to_string()
                    } else {
                        format!("Let {added} more devices connect through Easy Connect")
                    },
                )
                .params(exact())
            })
        }
        TailcatStateUpdate::SetRelay { mode, custom_host } => {
            let where_to = if custom_host.trim().is_empty() {
                format!("{mode:?}").to_lowercase()
            } else {
                custom_host.trim().to_string()
            };
            Some(
                ActionRequest::new(
                    SensitiveAction::EasyConnectRelay,
                    format!("Send Easy Connect through the relay {where_to}"),
                )
                .params(exact()),
            )
        }
    }
}

fn prompt_action(caller: &Principal, params: &Map<String, Value>) -> Option<ActionRequest> {
    let project_id = text(params, "projectId")?;
    let session_id = text(params, "sessionId")?;
    if let Principal::Session {
        project_id: own_project,
        session_id: own_session,
        ..
    } = caller
    {
        if own_project == project_id && own_session == session_id {
            return None;
        }
    }
    Some(
        ActionRequest::new(
            SensitiveAction::AnswerOtherSessionPrompt,
            format!("Answer a permission prompt in session {session_id}"),
        )
        .target(format!("{project_id}:{session_id}"))
        .params(Value::Object(params.clone())),
    )
}

/// Escape and Ctrl-C: what `interrupt-session-chat` and `ghostex send-key escape|ctrl-c` send.
pub(super) fn is_interrupt(text: &str) -> bool {
    matches!(text, "\u{1b}" | "\u{3}")
}

/*
CDXC:Security 2026-11-08 DECISION:
User (#495 follow-up): raw terminal input (send-text / send-key) into another session, own threads included, and interrupting a session that is neither the caller's own nor one of its threads, were asked about from 11.1.0; since the user's "please let agents manage other sessions like before" (CDXC:Security at `SecurityState::skips_approval`) nobody is asked, and these requests only name the change for Chief's security log entry.
*/
fn input_action(
    state: &AppState,
    caller: &Principal,
    endpoint_path: &str,
    params: &Map<String, Value>,
) -> Option<ActionRequest> {
    let session_id = text(params, "sessionId")?;
    let project_id = text(params, "projectId").unwrap_or_default();
    if let Principal::Session {
        project_id: own_project,
        session_id: own_session,
        ..
    } = caller
    {
        if own_session == session_id && (project_id.is_empty() || own_project == project_id) {
            return None;
        }
        let typed = params
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default();
        // Its own thread is judged by the thread's record, not the token's start-time role: a
        // session promoted to coordinator keeps the role it started with (GitHub #554).
        if endpoint_path == "/api/sendSessionText"
            && is_interrupt(typed)
            && is_own_thread(state, own_project, own_session, project_id, session_id)
        {
            return None;
        }
    }
    let shown = match endpoint_path {
        "/api/sendSessionEnter" => "Enter".to_string(),
        _ => {
            let typed = params
                .get("text")
                .or_else(|| params.get("message"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let mut preview: String = typed.chars().take(120).collect();
            if typed.chars().count() > 120 {
                preview.push('…');
            }
            format!("\"{}\"", preview.escape_debug())
        }
    };
    Some(
        ActionRequest::new(
            SensitiveAction::TypeIntoOtherSession,
            format!("Type into the terminal of session {session_id}"),
        )
        .target(format!("{project_id}:{session_id}"))
        .params(Value::Object(params.clone()))
        .detail(format!("Typed: {shown}")),
    )
}

/*
CDXC:Security 2026-11-08 DECISION:
User (#495 follow-up): limit interrupt-session-chat to a session's own threads (and the owner), consistent with typing into a session. A session stops itself and a coordinator stops its own threads without asking (coordinators heal stuck threads that way); anyone else asks.
*/
fn interrupt_action(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Option<ActionRequest> {
    let session_id = text(params, "sessionId")?;
    let project_id = text(params, "projectId").unwrap_or_default();
    if let Principal::Session {
        project_id: own_project,
        session_id: own_session,
        ..
    } = caller
    {
        if own_session == session_id && (project_id.is_empty() || own_project == project_id) {
            return None;
        }
        // By the thread's record, not the token's start-time role (GitHub #554).
        if is_own_thread(state, own_project, own_session, project_id, session_id) {
            return None;
        }
    }
    Some(
        ActionRequest::new(
            SensitiveAction::InterruptOtherSession,
            format!("Stop what session {session_id} is doing"),
        )
        .target(format!("{project_id}:{session_id}"))
        .params(Value::Object(params.clone())),
    )
}

/// Whether session `session_id` of `project_id` is a thread of coordinator `coordinator`.
pub(super) fn is_own_thread(
    state: &AppState,
    coordinator_project: &str,
    coordinator_session: &str,
    project_id: &str,
    session_id: &str,
) -> bool {
    if project_id.is_empty() {
        return false;
    }
    crate::storage::open_gxserver_database(&state.paths)
        .ok()
        .and_then(|db| crate::coordinators::read_thread(&db, project_id, session_id).ok())
        .flatten()
        .is_some_and(|thread| {
            thread.coordinator_key()
                == (
                    coordinator_project.to_string(),
                    coordinator_session.to_string(),
                )
        })
}
