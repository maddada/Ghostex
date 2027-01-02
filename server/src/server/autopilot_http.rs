//! `/api/autopilot`: Settings > Autopilot, the chat pills, the sidebar's project menu and
//! `ghostex autopilot` read and change Autopilot here.
//!
//! - `op: "read"` (default): the choices, the projects and the sessions set one by one, the
//!   summary since the switch went on, and the newest log lines (`limit`, 200 by default).
//! - `op: "set"`: `patch` holds the choices to change (`enabled`, `scope`, `tier`, `limits`,
//!   `answerQuestions`, `answerAfterMinutes`, `answerApprovals`, `readOnlyLeavePlan`,
//!   `flaggedRemovals` (`leaveForMe` or `askSupervisor`; the old `leaveFlaggedRemovals: true |
//!   false` still sets it), `ghCommands` (`allowAll`, `checkSupervisor` or `holdRisky`),
//!   `useLimitResets`, `supervisor`, `supervisorPick`,
//!   `supervisorFallbacks`, `sweepSeconds`, `checkupMinutes`, `allowedFolders`: the whole list of
//!   Allowed folders, server/src/autopilot/allowed_folders.rs). `supervisorPick` is `{agent, model, effort}` (effort empty for a model
//!   with none); `supervisor` is the old `opusMedium` / `solHigh` (`custom` for any other pick).
//!   Only the user's own computer or phone may turn `useLimitResets` on, change
//!   `supervisorPick` / `supervisorFallbacks`, turn Autopilot on (`enabled`), widen its `scope`,
//!   or let it do more (a `limits` switch on, a folder added to `allowedFolders`, a `ghCommands` choice that holds less, a wider
//!   `tier`, `answerApprovals`,
//!   `answerQuestions` or `readOnlyLeavePlan` on, a shorter `answerAfterMinutes`,
//!   `checkupMinutes` on from off); an agent's call is refused.
//! - `op: "supervisorMenu"` / `op: "supervisorPick"`: the Supervisor model and When it's at its
//!   limit rows' pickers (autopilot_supervisor_menu.rs).
//! - `op: "setProject"`: `projectId` and `on`; a worktree's main project is changed instead.
//! - `op: "setSession"`: `projectId`, `sessionId` and `on` (`toggle: true` flips it). Putting a
//!   project or a session in is the user's too; taking one out is open to everyone.
//! - `op: "leaveCard"`: `projectId` and `sessionId`; "Leave it" on the card that waits in
//!   that chat: Autopilot never answers that card (autopilot/card.rs). `{ left }` says whether a
//!   card was taken back (false once Autopilot already decided). Open to everyone, as it only
//!   narrows what Autopilot does.
//! - `op: "decide"`: the supervisor's decision for one session (`ghostex autopilot decide`):
//!   `projectId`, `sessionId`, and `answers` (one pick per open question, in order), `message`
//!   (sent to it as the user's), `reload: true` (reload it on its own conversation), `ask` (a
//!   question only the user can decide, with its `choices` and the `recommended` one: it goes to the
//!   chat it is about, autopilot_ask.rs), `leave` (a note: its own card waits for the user), `fine` (a note: it needs nothing), or for a removal Claude flagged as dangerous that Autopilot handed
//!   it, `approve: true` or `decline` (a note telling the agent what to do instead). Ghostex
//!   applies it and logs it; the supervisor never answers a prompt or types into a session itself.
//!
//! Every change republishes the projects (the sidebar's Advanced > Autopilot row) and the open
//! chats (their pill).

use super::*;

use crate::autopilot::{self, AutopilotConfig};

pub(crate) const AUTOPILOT_ENDPOINTS: &[&str] = &["/api/autopilot"];

pub(crate) async fn handle_autopilot_http(
    state: &Arc<AppState>,
    caller: &crate::security::Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => {
            return routed_json(
                Some(endpoint_path),
                StatusCode::BAD_REQUEST,
                rpc_error("badRequest", error.message, Some(request_id)),
            );
        }
    };
    let result = if params.get("op").and_then(Value::as_str) == Some("decide") {
        decide(state, caller, &params).await
    } else {
        handle(state, caller, &params)
    };
    match result {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => routed_json(
            Some(endpoint_path),
            if error.code == "badRequest" {
                StatusCode::BAD_REQUEST
            } else if error.code == "forbidden" {
                StatusCode::FORBIDDEN
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            },
            rpc_error(error.code, error.message, Some(request_id)),
        ),
    }
}

fn text(params: &Map<String, Value>, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn saved(result: Result<AutopilotConfig, String>) -> Result<AutopilotConfig, DomainStateError> {
    result.map_err(|message| DomainStateError {
        code: "internalError",
        message,
    })
}

/// CDXC:Autopilot 2026-11-21 DECISION:
/// "Use a limit reset when an account hits its limit" spends the user's banked limit resets, so only the user turns it on: the desktop app's owner session, the token file their own terminal uses, or a paired phone. An agent's session token, another computer, an extension or a Collab guest is refused and the refusal is kept in the security log. Turning it off is open to everyone. As on every owner route, an agent that reads the token file itself instead of using its session token is the one way around this.
const LIMIT_RESETS_ONLY_YOU: &str = "Only the user can turn on \"Use a limit reset when an account hits its limit\", in Settings > Autopilot or with ghostex autopilot limit-resets on in their own terminal outside Ghostex. Tell the user; never turn it on for them.";

/// The supervisor runs without asking, so only the user picks the agent it runs on.
const SUPERVISOR_ONLY_YOU: &str = "Only the user can change the agent, model or effort Autopilot's supervisor runs on, in Settings > Autopilot. Tell the user; never change it for them.";

/// Lets Autopilot's supervisor approve removals Claude flagged as dangerous.
const FLAGGED_SUPERVISOR_ONLY_YOU: &str = "Only the user can turn on \"Approve dangerous commands after checking with supervisor model\", with ghostex autopilot flagged-removals supervisor in their own terminal outside Ghostex. Tell the user; never turn it on for them.";

/// What Autopilot may approve without the user is the user's to widen.
const MORE_ONLY_YOU: &str = "Only the user can let Autopilot do more: allow a hard limit, add an allowed folder, raise its level, let it answer approval cards or questions, turn on its check-up, or let it take read-only threads out of plan mode. They change it in Settings > Autopilot or Settings > Agent Permissions, or with ghostex autopilot in their own terminal outside Ghostex. Tell the user; never change it for them.";

/// CDXC:Autopilot 2026-11-30 DECISION:
/// User (Q306, "Stop agents turning Autopilot on themselves?"): "Only me". Turning Autopilot on, and putting a project or a session in it (or widening which sessions the switch covers), is the user's own call only: this computer's app, the CLI outside a Ghostex pane, a paired phone of any version. An agent's session token, or an agent in a pane that dropped it, is refused on `/api/autopilot` and in `ghostex autopilot` alike, and the refusal is kept in the security log. Turning it off, or taking a project or a session out, stays open to agents. Supersedes "turning Autopilot on is open to everyone unless the limit-reset switch is on" (2026-11-21).
const COVER_ONLY_YOU: &str = "Only the user can turn Autopilot on or put a project or a session in it: in Settings > Autopilot, on their phone, or with ghostex autopilot in their own terminal outside Ghostex. Tell the user; never do it for them. Turning it off or taking a project or a session out is open to you.";

/// CDXC:Security 2026-11-21 DECISION:
/// Fable's security review (findings 4 and 5, proven live): `env -u GHOSTEX_SESSION_TOKEN ghostex autopilot limit-resets on` inside a session reached gxserver through the token file and was taken as the user, and with the switch already on an agent's own token could turn Autopilot on, which arms the spending again. The user is the desktop app's owner session, a paired phone, or the token file from a terminal that names no Ghostex session (the CLI sends the session it runs in, `token_file_names_session`); and while the switch is on, turning Autopilot on is the user's too. What stays open is the same-user limit Ghostex can't close: an agent that sends the token file without the session header, or edits autopilot.json.
pub(super) fn is_user(caller: &crate::security::Principal, token_file_names_session: bool) -> bool {
    caller.is_owner_device()
        && !(matches!(caller, crate::security::Principal::LocalAgent) && token_file_names_session)
}

/// Why this patch is refused to a caller that is not the user, or `None`: it turns on "Use a limit
/// reset when an account hits its limit", changes the supervisor's agent, model or effort, lets
/// Autopilot do more, or turns it on or widens what it covers.
fn refuses_limit_resets(
    before: &AutopilotConfig,
    patch: &Value,
    caller: &crate::security::Principal,
    token_file_names_session: bool,
) -> Option<(&'static str, &'static str)> {
    if is_user(caller, token_file_names_session) {
        return None;
    }
    let resets_on = patch["useLimitResets"] == true;
    if resets_on && !before.use_limit_resets {
        return Some((
            "Turn on Autopilot's \"Use a limit reset when an account hits its limit\"",
            LIMIT_RESETS_ONLY_YOU,
        ));
    }
    // CDXC:Autopilot 2026-11-26 DECISION:
    // The supervisor runs without asking (#765), so which agent, model and effort it runs on is the
    // user's to pick: an agent may still pick between the two old choices (`supervisor`), as before.
    let changes = |key: &str| {
        patch.get(key).is_some_and(|value| {
            serde_json::to_value(before)
                .ok()
                .and_then(|before| before.get(key).cloned())
                != Some(value.clone())
        })
    };
    if changes("supervisorPick") || changes("supervisorFallbacks") {
        return Some((
            "Change the agent, model or effort Autopilot's supervisor runs on",
            SUPERVISOR_ONLY_YOU,
        ));
    }
    // CDXC:Autopilot 2026-11-30 DECISION: user (Q262), "Yes, you and the supervisor only": turning on "Approve dangerous commands after checking with supervisor model" (`flaggedRemovals: askSupervisor`, or the old `leaveFlaggedRemovals: false`) is the user's alone, like the limit resets; turning it off stays open to everyone. See server/src/server/flagged_card_gate.rs.
    let mut after = before.clone();
    autopilot::apply_patch(&mut after, patch);
    // Judged as it is saved: a value out of range is put back in range before it is kept.
    let after = after.normalized();
    if let Some(summary) = lets_autopilot_do_more(before, &after) {
        return Some((summary, MORE_ONLY_YOU));
    }
    if after.flagged_removals() == autopilot::FlaggedRemovals::AskSupervisor
        && before.flagged_removals() != autopilot::FlaggedRemovals::AskSupervisor
    {
        return Some((
            "Turn on Autopilot's \"Approve dangerous commands after checking with supervisor model\"",
            FLAGGED_SUPERVISOR_ONLY_YOU,
        ));
    }
    covers_more(before, &after).map(|summary| (summary, COVER_ONLY_YOU))
}

/// What this change adds to what Autopilot covers, or `None`: the switch itself going on, or a
/// wider choice of which sessions it covers.
fn covers_more(before: &AutopilotConfig, after: &AutopilotConfig) -> Option<&'static str> {
    let width = |scope: autopilot::Scope| match scope {
        autopilot::Scope::Sessions => 0,
        autopilot::Scope::Projects => 1,
        autopilot::Scope::All => 2,
    };
    if after.enabled && !before.enabled {
        Some("Turn Autopilot on")
    } else if width(after.scope) > width(before.scope) {
        Some("Make Autopilot cover more sessions")
    } else {
        None
    }
}

/// The refusal of a change only the user makes, kept in the security log.
fn refused(summary: &'static str, message: &'static str) -> DomainStateError {
    crate::audit::record(
        crate::audit::Action::new("autopilot.widen", summary),
        crate::audit::Actor::current(),
        crate::audit::Outcome::Refused(message.to_string()),
        None,
    );
    DomainStateError {
        code: "forbidden",
        message: message.to_string(),
    }
}

/// CDXC:Security 2026-11-30 WHY:
/// The switches under Hard limits, the level (Safe steps or All but limits) and the two choices for approval cards and read-only threads decide what Autopilot approves without the user. An agent that could change them with its own session token would decide for itself what it may do unasked, so a change toward more is the user's alone, like the limit resets above: the desktop app, a paired phone of any version, or the user's own terminal outside Ghostex. A change toward less stays open to everyone. Turning Autopilot on and what it covers have their own decision (`COVER_ONLY_YOU`). The refusal is kept in the security log.
fn lets_autopilot_do_more(
    before: &AutopilotConfig,
    after: &AutopilotConfig,
) -> Option<&'static str> {
    let level = |tier: autopilot::Tier| match tier {
        autopilot::Tier::Heal => 0,
        autopilot::Tier::Decide => 1,
        autopilot::Tier::Everything => 2,
    };
    let limits = |config: &AutopilotConfig| {
        serde_json::to_value(config.limits)
            .ok()
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default()
    };
    let allowed_before = limits(before);
    let allows_a_limit = limits(after).iter().any(|(limit, allowed)| {
        *allowed == Value::Bool(true) && allowed_before.get(limit) != Some(&Value::Bool(true))
    });
    // CDXC:Autopilot 2026-12-07 SEE-ALSO: server/src/autopilot/allowed_folders.rs (an added
    // Allowed folder lets it change and delete there, so only the user adds one).
    let adds_a_folder = after
        .allowed_folders
        .iter()
        .any(|folder| !before.allowed_folders.contains(folder));
    if allows_a_limit {
        Some("Let Autopilot cross a hard limit")
    } else if adds_a_folder {
        Some("Let Autopilot change and delete files in another folder outside the project")
    } else if after.gh_commands.lets_more_than(before.gh_commands) {
        Some("Let Autopilot run more GitHub commands")
    } else if level(after.tier) > level(before.tier) {
        Some("Raise the level of what Autopilot approves")
    } else if after.answer_approvals && !before.answer_approvals {
        Some("Let Autopilot answer approval cards")
    } else if after.read_only_leave_plan && !before.read_only_leave_plan {
        Some("Let Autopilot take read-only threads out of plan mode")
    } else if after.answer_questions && !before.answer_questions {
        Some("Let Autopilot answer questions")
    } else if after.answer_after_minutes < before.answer_after_minutes {
        // Also while it answers none: the shorter wait holds once the user turns that on.
        Some("Let Autopilot answer questions sooner")
    } else if after.answer_live_pages && !before.answer_live_pages {
        Some("Let Autopilot answer Live pages")
    } else if after.answer_live_pages_after_minutes < before.answer_live_pages_after_minutes {
        Some("Let Autopilot answer Live pages sooner")
    } else if after.checkup_minutes > 0
        && (before.checkup_minutes == 0 || after.checkup_minutes < before.checkup_minutes)
    {
        Some("Turn on Autopilot's supervisor check-up, or make it more frequent")
    } else {
        None
    }
}

fn handle(
    state: &AppState,
    caller: &crate::security::Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let op = text(params, "op").unwrap_or_else(|| "read".to_string());
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: error.to_string(),
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let before = autopilot::read_config(&state.paths);
    let after = match op.as_str() {
        "read" => None,
        "supervisorMenu" => {
            return Ok(super::autopilot_supervisor_menu::menu(
                &repository,
                &before,
                params,
            ))
        }
        "supervisorPick" => {
            if !is_user(caller, crate::audit::token_file_names_session()) {
                return Err(refused(
                    "Change the agent, model or effort Autopilot's supervisor runs on",
                    SUPERVISOR_ONLY_YOU,
                ));
            }
            let (slot, pick) =
                super::autopilot_supervisor_menu::pick(&repository, &before, params)?;
            Some(saved(autopilot::update_config(&state.paths, |config| {
                super::autopilot_supervisor_menu::apply(config, slot, pick)
            }))?)
        }
        "set" => {
            let patch = params
                .get("patch")
                .cloned()
                .ok_or_else(|| DomainStateError::bad_request("patch is required."))?;
            if let Some((summary, message)) = refuses_limit_resets(
                &before,
                &patch,
                caller,
                crate::audit::token_file_names_session(),
            ) {
                return Err(refused(summary, message));
            }
            Some(saved(autopilot::update_config(&state.paths, |config| {
                autopilot::apply_patch(config, &patch)
            }))?)
        }
        "setProject" => {
            let project_id = text(params, "projectId")
                .ok_or_else(|| DomainStateError::bad_request("projectId is required."))?;
            let on = params
                .get("on")
                .and_then(Value::as_bool)
                .ok_or_else(|| DomainStateError::bad_request("on is required (true or false)."))?;
            let project = repository
                .get_project(&project_id)?
                .ok_or_else(|| DomainStateError::not_found("Project not found."))?;
            let main = autopilot::main_project_of(&project).unwrap_or(project_id);
            let mut next = before.clone();
            next.set_project(&main, on);
            if on && next != before && !is_user(caller, crate::audit::token_file_names_session()) {
                return Err(refused("Put a project in Autopilot", COVER_ONLY_YOU));
            }
            Some(saved(autopilot::update_config(&state.paths, |config| {
                config.set_project(&main, on)
            }))?)
        }
        "setSession" => {
            let project_id = text(params, "projectId")
                .ok_or_else(|| DomainStateError::bad_request("projectId is required."))?;
            let session_id = text(params, "sessionId")
                .ok_or_else(|| DomainStateError::bad_request("sessionId is required."))?;
            let main = repository
                .get_project(&project_id)?
                .as_ref()
                .and_then(autopilot::main_project_of);
            let toggle = params.get("toggle").and_then(Value::as_bool) == Some(true);
            let on = match params.get("on").and_then(Value::as_bool) {
                Some(on) => on,
                None if toggle => !before.covers(&project_id, main.as_deref(), &session_id),
                None => {
                    return Err(DomainStateError::bad_request(
                        "on is required (true or false), or toggle: true.",
                    ))
                }
            };
            let mut next = before.clone();
            next.set_session(&project_id, main.as_deref(), &session_id, on);
            if on && next != before && !is_user(caller, crate::audit::token_file_names_session()) {
                return Err(refused("Put a session in Autopilot", COVER_ONLY_YOU));
            }
            Some(saved(autopilot::update_config(&state.paths, |config| {
                config.set_session(&project_id, main.as_deref(), &session_id, on)
            }))?)
        }
        "leaveCard" => {
            let project_id = text(params, "projectId")
                .ok_or_else(|| DomainStateError::bad_request("projectId is required."))?;
            let session_id = text(params, "sessionId")
                .ok_or_else(|| DomainStateError::bad_request("sessionId is required."))?;
            let left = autopilot::card::take_back(&project_id, &session_id);
            if left {
                super::autopilot_judge::drop_flagged_check(&(project_id.clone(), session_id.clone()));
                crate::server::republish_session_chat(state, &project_id, &session_id);
                // A thread's card relayed to its coordinator's chat loses its line there too.
                crate::coordinators::republish_relaying_coordinators(
                    state,
                    &project_id,
                    &session_id,
                );
            }
            return Ok(json!({ "left": left }));
        }
        other => {
            return Err(DomainStateError::bad_request(format!(
                "Unknown op \"{other}\": use read, set, setProject, setSession, leaveCard, supervisorMenu or supervisorPick."
            )))
        }
    };
    if let Some(after) = &after {
        if *after != before {
            if let Some(summary) = autopilot_widening(&before, after) {
                crate::audit::record(
                    crate::audit::Action::new("autopilot.widen", summary),
                    crate::audit::Actor::current(),
                    crate::audit::Outcome::Done,
                    None,
                );
            }
            publish_change(state, &db, &repository, &before, after);
            state.accounts.recovery.wake_all();
        }
    }
    let config = after.unwrap_or(before);
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(200)
        .min(2_000) as usize;
    Ok(read_view(state, &repository, &config, limit))
}

/// The security log's sentence for a change that lets Autopilot do more (turned on, answers
/// approvals, a wider tier, a hard limit it may now cross, more projects or sessions); `None` when
/// the change only narrows it.
fn autopilot_widening(before: &AutopilotConfig, after: &AutopilotConfig) -> Option<String> {
    let mut changes = Vec::new();
    if after.enabled && !before.enabled {
        changes.push("turned on Autopilot".to_string());
    }
    // Turning Autopilot on with approvals already on (their default) widens it to them too.
    if after.answer_approvals && (!before.answer_approvals || (after.enabled && !before.enabled)) {
        changes.push("Autopilot may answer approvals".to_string());
    }
    if after.tier != before.tier {
        changes.push(format!("Autopilot's level set to {:?}", after.tier));
    }
    if after.use_limit_resets && !before.use_limit_resets {
        changes.push(
            "Autopilot may use a Claude limit reset when an account hits its limit".to_string(),
        );
    }
    if after.read_only_leave_plan && !before.read_only_leave_plan {
        changes.push("Autopilot may take read-only threads out of plan mode".to_string());
    }
    if after.gh_commands.lets_more_than(before.gh_commands) {
        changes.push(format!(
            "Autopilot's GitHub commands choice set to {:?}",
            after.gh_commands
        ));
    }
    if after.flagged_removals() == autopilot::FlaggedRemovals::AskSupervisor
        && before.flagged_removals() != autopilot::FlaggedRemovals::AskSupervisor
    {
        changes.push(
            "Autopilot may approve removals Claude flagged as dangerous once its supervisor approves them"
                .to_string(),
        );
    }
    let limits = |config: &AutopilotConfig| {
        serde_json::to_value(&config.limits)
            .ok()
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default()
    };
    let old_limits = limits(before);
    for (limit, allowed) in limits(after) {
        if allowed == Value::Bool(true) && old_limits.get(&limit) != Some(&Value::Bool(true)) {
            changes.push(format!("Autopilot may now {limit}"));
        }
    }
    for folder in &after.allowed_folders {
        if !before.allowed_folders.contains(folder) {
            changes.push(format!("Autopilot may change and delete files in {folder}"));
        }
    }
    let added = after
        .projects
        .keys()
        .chain(after.sessions.keys())
        .filter(|key| !before.projects.contains_key(*key) && !before.sessions.contains_key(*key))
        .count();
    if added > 0 {
        changes.push(format!(
            "Autopilot covers {}",
            ghostex_gx_protocol::plural(
                added,
                "more project or session",
                "more projects or sessions"
            )
        ));
    }
    let mut summary = changes.join(", ");
    let first = summary.chars().next()?.to_uppercase().to_string();
    summary.replace_range(..1, &first);
    Some(summary)
}

/// What Settings > Autopilot and `ghostex autopilot status` show.
fn read_view(
    state: &AppState,
    repository: &DomainRepository<'_>,
    config: &AutopilotConfig,
    limit: usize,
) -> Value {
    let projects = repository.list_projects().unwrap_or_default();
    let name_of = |project_id: &str| {
        projects
            .iter()
            .find(|project| project["projectId"].as_str() == Some(project_id))
            .and_then(|project| project["name"].as_str())
            .unwrap_or_default()
            .to_string()
    };
    let project_rows: Vec<Value> = projects
        .iter()
        .filter(|project| autopilot::main_project_of(project).is_none())
        .filter(|project| !autopilot::is_supervisor_project(project))
        .filter(|project| project["isRecentProject"].as_bool() != Some(true))
        .filter_map(|project| {
            let project_id = project["projectId"].as_str()?;
            Some(json!({
                "projectId": project_id,
                "name": project["name"],
                "path": project["path"],
                "in": config.project_in(project_id, None),
            }))
        })
        .collect();
    let session_rows: Vec<Value> = config
        .sessions
        .iter()
        .filter_map(|(key, membership)| {
            let (project_id, session_id) = key.split_once(':')?;
            let session = repository.get_session(project_id, session_id).ok()??;
            Some(json!({
                "projectId": project_id,
                "sessionId": session_id,
                "title": session["title"],
                "project": name_of(project_id),
                "on": *membership == autopilot::Membership::On,
            }))
        })
        .collect();
    let since_ms = config
        .enabled_at
        .as_deref()
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.timestamp_millis())
        .unwrap_or_else(|| chrono::Utc::now().timestamp_millis() - 24 * 60 * 60 * 1000);
    let mut config_value = serde_json::to_value(config).unwrap_or_default();
    if let Some(object) = config_value.as_object_mut() {
        object.remove("projects");
        object.remove("sessions");
    }
    json!({
        "config": config_value,
        "projects": project_rows,
        "sessions": session_rows,
        "summary": autopilot::summary(&state.paths, since_ms),
        "log": autopilot::read_log(&state.paths, limit),
        "watching": super::autopilot_runtime::autopilot_runtime_watching(),
        "supervisor": supervisor_view(state, config),
        // The Supervisor model and When it's at its limit rows' buttons (logo, model, effort).
        "supervisorLabels": super::autopilot_supervisor_menu::labels(config),
        // The question waits this computer takes, Right away (0) among them; the phone offers Right
        // away and words approvals as answered at once only when this is here.
        "answerWaits": autopilot::ANSWER_WAITS,
    })
}

/// The supervisor's session and wakes, with `label` naming the agent and model it runs on for the
/// status line ("Antigravity, Orchestrator (Neon)"), and `standIn`, the line that says why it runs on
/// something else than the user's first choice, `null` while it doesn't.
fn supervisor_view(state: &AppState, config: &AutopilotConfig) -> Value {
    let mut view = super::autopilot_judge::supervisor_view(&state.paths);
    view["standIn"] = json!(super::autopilot_judge::stand_in_line(&state.paths, config));
    if let Some(record) = autopilot::read_supervisor_record(&state.paths) {
        let label = super::autopilot_supervisor_menu::pick_label(&autopilot::SupervisorPick::new(
            &record.agent,
            &record.model,
            "",
        ));
        let agent = label["agentName"].as_str().unwrap_or(&record.agent);
        view["label"] = json!(
            match label["model"].as_str().filter(|model| !model.is_empty()) {
                Some(model) if !record.model.is_empty() => format!("{agent}, {model}"),
                _ => agent.to_string(),
            }
        );
    }
    view
}

/// Republishes what shows Autopilot: every project row (the sidebar menu's row comes and goes
/// with the switch and the scope) and every running session's open chat (its pill).
fn publish_change(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    before: &AutopilotConfig,
    after: &AutopilotConfig,
) {
    let projects_changed = before.enabled != after.enabled
        || before.scope != after.scope
        || before.projects != after.projects;
    if projects_changed {
        for project in repository.list_projects().unwrap_or_default() {
            if let Some(project_id) = project["projectId"].as_str() {
                let _ = schedule_presentation_project_delta(
                    state,
                    db,
                    repository,
                    project_id,
                    "projectUpdated",
                );
            }
        }
    }
    republish_open_chats(state, repository);
}

/// Re-sends every running session's open chat, so its Autopilot pill follows.
pub(super) fn republish_open_chats(state: &AppState, repository: &DomainRepository<'_>) {
    if let Ok(sessions) = repository.list_sessions_with_lifecycle_state("running") {
        for session in sessions {
            if let (Some(project_id), Some(session_id)) =
                (session["projectId"].as_str(), session["sessionId"].as_str())
            {
                super::coordinator_runtime::republish_session_chat(state, project_id, session_id);
            }
        }
    }
}

/// Applies what a small check came to (autopilot_small_check.rs), as the supervisor's own decision:
/// the same refusals, log line and card. `Err` says why it was refused.
pub(super) async fn decide_small_check(
    state: &Arc<AppState>,
    key: &crate::coordinators::SessionKey,
    mut params: Value,
) -> Result<String, String> {
    params["projectId"] = json!(key.0);
    params["sessionId"] = json!(key.1);
    let caller = crate::security::Principal::Owner {
        device_id: "autopilot".to_string(),
    };
    let params = params.as_object().cloned().unwrap_or_default();
    decide(state, &caller, &params)
        .await
        .map(|done| done["did"].as_str().unwrap_or_default().to_string())
        .map_err(|error| error.message)
}

/// Applies the supervisor's decision for one session and logs it.
async fn decide(
    state: &Arc<AppState>,
    caller: &crate::security::Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let project_id = text(params, "projectId")
        .ok_or_else(|| DomainStateError::bad_request("projectId is required."))?;
    let session_id = text(params, "sessionId")
        .ok_or_else(|| DomainStateError::bad_request("sessionId is required."))?;
    let key = (project_id.clone(), session_id.clone());
    let answers: Vec<String> = params
        .get("answers")
        .and_then(Value::as_array)
        .map(|answers| {
            answers
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|answer| !answer.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let message = text(params, "message");
    let leave = text(params, "leave");
    let fine = text(params, "fine");
    let ask = super::autopilot_ask::Question::of(params)?;
    let reload = params.get("reload").and_then(Value::as_bool) == Some(true);
    let approve = params.get("approve").and_then(Value::as_bool) == Some(true);
    let decline = text(params, "decline");
    if approve && decline.is_some() {
        return Err(DomainStateError::bad_request(
            "Give one answer: --approve or --decline, not both.",
        ));
    }
    if ask.is_some()
        && (approve
            || decline.is_some()
            || reload
            || !answers.is_empty()
            || message.is_some()
            || leave.is_some()
            || fine.is_some())
    {
        return Err(DomainStateError::bad_request("Give --ask on its own."));
    }
    if approve || decline.is_some() {
        return decide_flagged(state, caller, &key, text(params, "check"), approve, decline).await;
    }
    let (title, project, bot, session) = {
        let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: error.to_string(),
        })?;
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let session = repository
            .get_session(&project_id, &session_id)?
            .ok_or_else(|| DomainStateError::not_found("Session not found."))?;
        let project = repository.get_project(&project_id)?;
        let bot = project
            .as_ref()
            .is_some_and(crate::bot_projects::is_bot_project);
        let project = project
            .and_then(|project| project["name"].as_str().map(str::to_string))
            .unwrap_or_default();
        (
            session["title"].as_str().unwrap_or_default().to_string(),
            project,
            bot,
            session,
        )
    };
    // The user pressed "Leave it" on the card that waits (an approval, a question or a
    // Ghostex question form): the supervisor neither answers it nor acts on the session while it
    // waits. Blocking: a Native chat's host is asked which card it waits on.
    let taken = {
        let (state, key, session) = (state.clone(), key.clone(), session.clone());
        tokio::task::spawn_blocking(move || {
            super::autopilot_answers::waiting_card_taken_back(&state, &session, &key)
        })
        .await
        .unwrap_or(false)
    };
    if taken && (!answers.is_empty() || message.is_some() || reload || ask.is_some()) {
        return Err(DomainStateError {
            code: "invalidState",
            message:
                "The user took this card back with \"Leave it\", so Autopilot leaves it to them."
                    .to_string(),
        });
    }
    // A bot's conversation is a chat, not a task: Autopilot types nothing into it (CDXC:Bots
    // 2026-11-08, bot_projects.rs).
    if bot && (message.is_some() || !answers.is_empty() || reload || ask.is_some()) {
        return Err(DomainStateError {
            code: "invalidState",
            message: "That is a bot's conversation: Autopilot never sends it anything.".to_string(),
        });
    }
    let failed = |message: String| DomainStateError {
        code: "invalidState",
        message,
    };
    // A note reaches nobody: it only goes with a card the user already has. Without one the supervisor
    // has to say which it is, or something only the user can do would end as a line in the log.
    if leave.is_some()
        && answers.is_empty()
        && message.is_none()
        && !reload
        && !crate::session_approval::session_waits_on_user(
            &session,
            &crate::coordinators::now_iso(),
        )
    {
        return Err(failed(
            super::autopilot_ask::NOTHING_WAITS_THERE.to_string(),
        ));
    }
    let mut outcome = autopilot::Outcome::Done;
    let did = if let Some(question) = &ask {
        let handed =
            super::autopilot_ask::hand_over(state, caller, &key, session, question).await?;
        // Either way it isn't looked at again until something about it changes.
        outcome = match handed {
            super::autopilot_ask::Handed::Card => autopilot::Outcome::Parked,
            super::autopilot_ask::Handed::Coordinator => autopilot::Outcome::Fine,
        };
        handed.did(question)
    } else if !answers.is_empty() {
        super::autopilot_runtime::answer_with_picks(state, &key, &answers)
            .await
            .map_err(failed)?
    } else if let Some(message) = message {
        super::autopilot_runtime::send_text(
            state,
            &key,
            &format!("Ghostex: [Autopilot] {message}"),
        )
        .await
        .map_err(failed)?;
        format!("Told it: \"{message}\"")
    } else if reload {
        super::autopilot_runtime::reload(state, &key)
            .await
            .map_err(failed)?
    } else if let Some(note) = &leave {
        outcome = autopilot::Outcome::Parked;
        format!("Left it for you: {note}")
    } else if let Some(note) = &fine {
        outcome = autopilot::Outcome::Fine;
        format!("Nothing needed: {note}")
    } else {
        return Err(DomainStateError::bad_request(
            "Give --answer (once per question), --message, --reload, --ask, --leave, --fine, or for a card handed to you to check --approve or --decline.",
        ));
    };
    autopilot::append_log(
        &state.paths,
        &autopilot::LogEntry {
            at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            project_id,
            session_id,
            title,
            project,
            saw: "The supervisor looked at it.".to_string(),
            did: did.clone(),
            rule: "supervisor".to_string(),
            why: String::new(),
            outcome,
        },
    );
    if let Some(note) = leave
        .as_deref()
        .filter(|_| outcome == autopilot::Outcome::Parked)
    {
        autopilot::card::supervisor_left(&key.0, &key.1, &autopilot::card::wont_run_reason(note));
    }
    crate::server::republish_session_chat(state, &key.0, &key.1);
    crate::coordinators::republish_relaying_coordinators(state, &key.0, &key.1);
    super::autopilot_judge::forget_session(&key);
    autopilot::note_look(
        &state.paths,
        &key.0,
        &key.1,
        autopilot::Watched {
            at_ms: chrono::Utc::now().timestamp_millis(),
            note: fine.or(leave).unwrap_or_default(),
            did: did.clone(),
            look_again_ms: None,
        },
    );
    Ok(json!({ "did": did }))
}

/// What the agent is told when the supervisor declines a removal Claude flagged as dangerous.
const FLAGGED_DECLINE_MESSAGE: &str = "Ghostex: [Autopilot] I declined that command: Claude's safety check flagged it as a dangerous removal, and Autopilot's supervisor didn't approve it. {note} Do it another way: remove the files or folders you need gone by name, not with a wildcard, `.` or the whole folder. If it really must go as it is, leave it for the user and say so at the end.";

/// The supervisor's `--approve` or `--decline` for the removal Claude flagged as dangerous that
/// Autopilot handed it (autopilot_judge.rs `FlaggedCheck`).
///
/// CDXC:Autopilot 2026-11-30 WHY:
/// An approval is the one decision here that lets an agent run something, so it is held to the card Autopilot handed over: only the supervisor's own session (or the user) may give it, it must name that card (`--check`, the card's id from the wake file), only while that card is still the one open in the session and its check has not run out, and only while Autopilot as set now would still hand that card over (the rules run again, so a lowered level, the approvals switch turned off or "Leave for me" stops it). Otherwise an agent could approve its own flagged removal with `ghostex autopilot decide`, or a late answer could approve a card the user had already left waiting. Anything that does not fit is refused and the card stays with the user.
async fn decide_flagged(
    state: &Arc<AppState>,
    caller: &crate::security::Principal,
    key: &crate::coordinators::SessionKey,
    check_id: Option<String>,
    approve: bool,
    decline: Option<String>,
) -> Result<Value, DomainStateError> {
    let refused = |message: &str| DomainStateError {
        code: "invalidState",
        message: message.to_string(),
    };
    let supervisor = super::autopilot_judge::supervisor_key(&state.paths);
    let from_supervisor = matches!(
        caller,
        crate::security::Principal::Session { project_id, session_id, .. }
            if supervisor.as_ref() == Some(&(project_id.clone(), session_id.clone()))
    );
    if !from_supervisor && !is_user(caller, crate::audit::token_file_names_session()) {
        return Err(DomainStateError {
            code: "forbidden",
            message: "Only Autopilot's supervisor answers a card Autopilot handed it to check (a removal Claude flagged as dangerous, a GitHub command). Leave the card for the user.".to_string(),
        });
    }
    let Some(check_id) = check_id else {
        return Err(refused(
            "Name the card: add --check with the id the wake file gives for it.",
        ));
    };
    let now = chrono::Utc::now().timestamp_millis();
    let check = super::autopilot_judge::peek_flagged_check(key, now).ok_or_else(|| {
        refused("No card waits for the supervisor's check in that session (it was answered, or its time ran out and it waits for the user).")
    })?;
    if check.tool_use_id != check_id {
        return Err(refused(
            "That --check id isn't the card waiting in that session (it was answered or replaced). Read the newest wake file and answer the card it names.",
        ));
    }
    let config = autopilot::read_config(&state.paths);
    // Asks the chat's host, which can take a few seconds: off the async workers.
    let (card, title, project) = {
        let (state, key, check, config) =
            (state.clone(), key.clone(), check.clone(), config.clone());
        tokio::task::spawn_blocking(move || {
            super::autopilot_judge::flagged_card_now(&state, &key, &check, &config, now)
        })
        .await
        .map_err(|_| refused("Could not read the card again, so it waits for the user."))??
    };
    match card {
        super::autopilot_judge::FlaggedCard::HandsOver => {}
        super::autopilot_judge::FlaggedCard::Gone => {
            return Err(refused(
                "That card isn't open any more (it was answered, or another one replaced it).",
            ))
        }
        super::autopilot_judge::FlaggedCard::ForTheUser => {
            return Err(refused("Autopilot as it is set now doesn't let the supervisor answer this card, so it waits for the user."))
        }
    }
    let check = super::autopilot_judge::take_flagged_check(key, &check_id)
        .ok_or_else(|| refused("That card was just answered or replaced."))?;
    let failed = |message: String| DomainStateError {
        code: "invalidState",
        message,
    };
    let command = check.command.chars().take(160).collect::<String>();
    let did = if approve {
        super::autopilot_runtime::answer(state, key, &check.approve)
            .await
            .map_err(failed)?;
        format!(
            "The supervisor checked {} and approved it: {command}",
            check.kind.card()
        )
    } else {
        let note = decline.unwrap_or_default();
        let mut params = check.approve.clone();
        params["approvalSend"] = json!("");
        // An explicit decision outranks `approvalSend` for a Native chat (answer_http.rs), so a
        // decline must never carry the approve answer's.
        if let Some(object) = params.as_object_mut() {
            object.remove("decision");
        }
        super::autopilot_runtime::answer(state, key, &params)
            .await
            .map_err(failed)?;
        let said = note.trim().trim_end_matches('.');
        let message = match check.kind {
            super::autopilot_judge::CheckKind::Removal => FLAGGED_DECLINE_MESSAGE,
            super::autopilot_judge::CheckKind::Github => {
                super::autopilot_github_check::DECLINE_MESSAGE
            }
            super::autopilot_judge::CheckKind::Delete => super::delete_check::DECLINE_MESSAGE,
        }
        .replace(
            "{note} ",
            &if said.is_empty() {
                String::new()
            } else {
                format!("The supervisor says: {said}. ")
            },
        );
        super::autopilot_runtime::send_after_prompt_closes(state, key, &message)
            .await
            .map_err(failed)?;
        format!(
            "The supervisor declined {} ({command}) and told the agent to do it another way: \"{said}\"",
            check.kind.card()
        )
    };
    autopilot::append_log(
        &state.paths,
        &autopilot::LogEntry {
            at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            project_id: key.0.clone(),
            session_id: key.1.clone(),
            title,
            project,
            saw: format!("{}: {command}", check.kind.saw()),
            did: did.clone(),
            rule: check.kind.rule().to_string(),
            why: String::new(),
            outcome: autopilot::Outcome::Done,
        },
    );
    super::autopilot_judge::forget_session(key);
    Ok(json!({ "did": did }))
}
