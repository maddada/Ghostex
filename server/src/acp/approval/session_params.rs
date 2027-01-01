//! What a caller may set when it creates or updates a session.

use super::*;

/// The `runtimeSettings` keys that hold the command a session wakes and forks with
/// (`agentCommand`, the account's `accountCommand` and its `accountBaseCommand`) and the marks
/// that start a Terminal-based Claude in bypass mode. gxserver writes them itself at launch, on
/// an account switch and when the user picks Restart in Full permissions; no client sends them.
///
/// CDXC:Security 2026-11-30 WHY:
/// A wake and a fork of a Terminal-based session build their command from these stored keys (agents/resume_plan.rs), not from the launch settings the other checks read, and an update replaces the stored runtime settings with what the request sent. So for a caller that is not one of the user's own devices a create drops them and an update keeps their stored values, in the same place and way the Native keys and the approval level are kept. That also holds when the request is about another chat of the same project.
/// SEE-ALSO: server/src/session_chat_mode_restart.rs (the marks), server/src/previous_session_restore.rs (a restore carries the commands over and checks them).
const LAUNCH_RUNTIME_KEYS: &[&str] = &[
    "agentCommand",
    "accountCommand",
    "accountBaseCommand",
    crate::session_chat_mode_restart::START_IN_BYPASS_KEY,
    crate::session_chat_mode_restart::RESTART_KEY,
];

/// The `runtimeSettings` keys that say which conversation a session is and where its agent
/// keeps it: the conversation's id and transcript (`agentSessionId`, `agentSessionPath`), and
/// for a conversation gxserver found on disk the mark and the agent's own folder it was found
/// in (`externalSession`, `externalAgentHome`).
///
/// CDXC:Security 2026-11-30 WHY:
/// A wake reads these. For a conversation found on disk it starts the agent's CLI with that folder as its home (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, a Hermes profile; agents/resume_plan.rs), so the folder decides which settings, permission rules, hooks and sign-in the agent runs with, and the id decides which conversation opens. gxserver writes them itself: when it finds a conversation on disk (external_sessions.rs), when it restores one (`create_session` copies the stored row), and from the agent's hooks and its own readings as a chat runs (agents/session_state_ingest.rs, which is not this route). No client sends them through a session create or update, so for a caller that is not one of the user's own devices a create drops them and an update keeps the stored values, beside `LAUNCH_RUNTIME_KEYS`.
const SESSION_CONVERSATION_KEYS: &[&str] = &[
    "externalSession",
    "externalAgentHome",
    "agentSessionId",
    "agentSessionPath",
    // The agent gxserver read the session as running (agents/identity): with one of these a
    // plain terminal counts as an agent's session, and a rename then makes it one.
    "agentName",
    "agentId",
];

/// The `runtimeSettings` keys gxserver writes for Ghostex Flow: the lane a chat was made in, the
/// Space it kept, who picked its account, and the mark of Flow's own chat. The first three decide
/// which accounts and connected apps a chat gets, the last hides a chat outside Flow and holds what that chat may do,
/// so for a caller that is not one of the user's own devices a create drops them and an update
/// keeps the stored values, beside `LAUNCH_RUNTIME_KEYS`.
const FLOW_RUNTIME_KEYS: &[&str] = &[
    crate::flow_lanes::MADE_IN_KEY,
    crate::flow_lanes::KEPT_KEY,
    crate::accounts::space_pool::PICK_KEY,
    crate::flow_agent::FLOW_CHAT_KEY,
];

/// The `runtimeSettings` keys only gxserver writes, straight into the row, whoever calls: the
/// record of a chat's earlier agents (joined_chat/record.rs) and the marks of a chat that gets a
/// project (project_chat/start.rs, no_project/after_turn.rs), and when the user last wrote to it,
/// which keeps its work from being slowed (free_computers/slow.rs). An update replaces `runtimeSettings`
/// whole, so it keeps them as stored, and a create starts without them.
const GXSERVER_RUNTIME_KEYS: &[&str] = &[
    crate::joined_chat::record::JOINED_CHAT_KEY,
    crate::project_chat::PROJECT_CHAT_KEY,
    crate::no_project::GOES_TO_KEY,
    crate::agents::own_terminal::OPENED_BY_CHAT_KEY,
    crate::session_chat_send::sender_mark::LAST_USER_MESSAGE_AT_KEY,
];

/// The launch setting that names the Hermes profile a session starts on
/// (`acp::hermes::resolve_hermes_profile_for_launch`).
///
/// CDXC:Security 2026-11-30 WHY:
/// A caller that is not one of the user's own devices may not name a profile in a command (`hermes -p <profile>` is not on any list of `agent_command_widens_reach`), so it may not name one beside the command either: a create from such a caller drops this key and an update keeps the stored value. A Hermes chat in a bot's project still starts on that bot's profile, which comes from the project's marks (`bot_projects::bot_agent_config`).
const SESSION_BOT_PROFILE_KEY: &str = "botProfile";

fn value_has_non_empty_text(val: Option<&Value>) -> bool {
    val.and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
}

/// Who asks for a new session, for what the request may name.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CreateBy {
    /// One of the user's own devices, or the user on a connected computer.
    User,
    /// A connected computer where the user did not act: an agent there, or its gxserver. Names what
    /// an agent here may, and also the thread and chat marks only that computer knows.
    OtherComputer,
    Agent,
}

/// [`guard_create_session_params`] for the caller of a request, with a connected computer's own
/// words for a refusal (connected_computers/user_acted.rs).
pub(crate) fn guard_create_from(
    caller: &crate::security::Principal,
    params: &Map<String, Value>,
    strip_raw_launch_plan: bool,
) -> Result<Map<String, Value>, DomainStateError> {
    let by = match caller {
        caller if caller.may_raise_level() => CreateBy::User,
        crate::security::Principal::Peer { .. } => CreateBy::OtherComputer,
        _ => CreateBy::Agent,
    };
    guard_create(params, by, strip_raw_launch_plan).map_err(|mut error| {
        if let Some(message) = crate::connected_computers::user_acted::start_refusal(caller) {
            error.message = message;
        }
        error
    })
}

/// `words` when a start an agent here sends to another computer asks for more than that computer
/// lets an agent start with, so it is refused before it leaves (connected_computers/relay.rs).
pub(crate) fn start_raise_refusal(
    endpoint: &str,
    params: &Map<String, Value>,
    words: impl FnOnce() -> String,
) -> Option<String> {
    let strip_raw_launch_plan = match endpoint {
        "/api/createSession" => true,
        "/api/createAgentSession" | "/api/createWorktreeSession" => false,
        "/api/startSessionProvider" | "/api/wakeSession" => {
            return value_has_non_empty_text(params.get("startupText")).then(words);
        }
        _ => return None,
    };
    guard_create(params, CreateBy::OtherComputer, strip_raw_launch_plan)
        .is_err()
        .then(words)
}

/// Guard and normalize session creation parameters across `/api/createSession`,
/// `/api/createAgentSession`, and `/api/createWorktreeSession`:
/// - Non-user-device callers (`Principal::Session`, guests, extensions) trying to force
///   `launchSettings.acceptAllMode` (`"enabled"` / `"acceptAll"`), raise
///   `runtimeSettings.acpApprovalLevel` above `Ask`, or pass accept-all flags in `agentCommand`
///   are explicitly refused (`403 forbidden`).
/// - On `/api/createSession` (`strip_raw_launch_plan == true`), non-user-device callers are also
///   refused when supplying raw `launchSettings.agentLaunchPlan` or `launchSettings.startupText`
///   so they cannot smuggle `--approval-level full-access` or `--dangerously-skip-permissions`.
/// - For all callers, client-supplied `runtimeSettings.acpApprovalLevel` is stripped so project,
///   agent, launch, and global `acceptAllMode` defaults always govern the starting level.
pub fn guard_create_session_params(
    params: &Map<String, Value>,
    is_user_device: bool,
    strip_raw_launch_plan: bool,
) -> Result<Map<String, Value>, DomainStateError> {
    let by = if is_user_device {
        CreateBy::User
    } else {
        CreateBy::Agent
    };
    guard_create(params, by, strip_raw_launch_plan)
}

fn guard_create(
    params: &Map<String, Value>,
    by: CreateBy,
    strip_raw_launch_plan: bool,
) -> Result<Map<String, Value>, DomainStateError> {
    let is_user_device = by == CreateBy::User;
    let mut cleaned = params.clone();
    if by == CreateBy::Agent {
        // Which coordinator on another computer started a session is named only by that
        // computer's own create (`start-thread --computer`, a connected computer, so a user
        // device) or one of the user's own doors here; an agent's create never names one
        // (security review of #996). Both places a create carries it: `createWorktreeSession`'s
        // own param and the new session's `runtimeSettings`.
        cleaned.remove(crate::coordinators::REMOTE_COORDINATOR_THREAD_OF_PARAM);
        // `createWorktreeSession` takes the lane beside the runtime settings.
        cleaned.remove(crate::flow_lanes::MADE_IN_KEY);
        if let Some(runtime) = cleaned
            .get_mut("runtimeSettings")
            .and_then(Value::as_object_mut)
        {
            runtime.remove(crate::coordinators::REMOTE_COORDINATOR_THREAD_KEY);
        }
    }
    if !is_user_device {
        // A GBot's chat for another computer names the level the GBot has there.
        let gbot_level = cleaned
            .get("runtimeSettings")
            .and_then(|runtime| runtime.pointer("/gbotHome/approval"))
            .and_then(Value::as_str);
        if by == CreateBy::OtherComputer && gbot_level.is_some_and(|level| level != "ask") {
            return Err(DomainStateError {
                code: "forbidden",
                message: crate::acp::channel::RAISE_REFUSED.to_string(),
            });
        }
        if let Some(raw_level) = cleaned
            .get("runtimeSettings")
            .and_then(Value::as_object)
            .and_then(|rt| rt.get(SESSION_ACP_APPROVAL_LEVEL_KEY))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if AcpApprovalLevel::parse(raw_level) != Some(AcpApprovalLevel::Ask) {
                return Err(DomainStateError {
                    code: "forbidden",
                    message: "Only your own devices can start a session above Ask approval."
                        .to_string(),
                });
            }
        }
        // The agent the request names, by its id and icon: what Ghostex reads its command as.
        let hints = [
            cleaned.get("agentId").and_then(Value::as_str),
            cleaned
                .get("launchSettings")
                .and_then(|launch| launch.get("icon"))
                .and_then(Value::as_str),
        ];
        // A session of one agent never carries another agent's icon: for a built-in agent with
        // no saved row the request's own icon is the one the session keeps.
        if let [Some(by_id), Some(by_icon)] = hints.map(|hint| hint.and_then(hint_agent)) {
            if by_id != by_icon {
                return Err(DomainStateError {
                    code: "forbidden",
                    message: AGENT_ROW_USER_ONLY_MESSAGE.to_string(),
                });
            }
        }
        if let Some(cmd) = cleaned.get("agentCommand").and_then(Value::as_str) {
            if agent_command_widens_reach(cmd, &hints, AgentCommandUse::Session) {
                return Err(DomainStateError {
                    code: "forbidden",
                    message: refused_agent_command_message(cmd).to_string(),
                });
            }
        }
        if let Some(launch) = cleaned.get("launchSettings").and_then(Value::as_object) {
            let incoming_accept = launch.get("acceptAllMode").and_then(Value::as_str);
            if is_accept_all_enabled_value(incoming_accept)
                || is_accept_all_auto_value(incoming_accept)
            {
                return Err(DomainStateError {
                    code: "forbidden",
                    message: "Only your own devices can start a session with elevated permissions."
                        .to_string(),
                });
            }
            if let Some(cmd) = launch.get("agentCommand").and_then(Value::as_str) {
                if agent_command_widens_reach(cmd, &hints, AgentCommandUse::Session) {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message: refused_agent_command_message(cmd).to_string(),
                    });
                }
            }
            let has_raw_startup = value_has_non_empty_text(launch.get("startupText"));
            let has_raw_plan = strip_raw_launch_plan
                && launch.get("agentLaunchPlan").is_some_and(|v| !v.is_null());
            if has_raw_plan || has_raw_startup {
                return Err(DomainStateError {
                    code: "forbidden",
                    message:
                        "Only your own devices can supply a raw launch plan or startup command."
                            .to_string(),
                });
            }
        }
    }
    if let Some(runtime) = cleaned
        .get_mut("runtimeSettings")
        .and_then(Value::as_object_mut)
    {
        runtime.remove(SESSION_ACP_APPROVAL_LEVEL_KEY);
        runtime.remove(SESSION_ACP_APPROVAL_LEVEL_PICKED_KEY);
        runtime.remove(SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY);
        for key in GXSERVER_RUNTIME_KEYS {
            runtime.remove(*key);
        }
        if !is_user_device {
            // Non-user-device callers may never spoof GBot chat metadata (`gbot` / `gbotHome`),
            // which Non-CLI `launch_plan.rs` reads to raise starting `acpApprovalLevel`.
            // A connected computer opens a chat for a GBot of its own, whose level was read above.
            runtime.remove("gbot");
            if by == CreateBy::Agent {
                runtime.remove("gbotHome");
            }
            // Nor Autopilot's supervisor mark, which starts the agent without asking
            // (`crate::autopilot::starts_without_asking`).
            runtime.remove(crate::autopilot::SUPERVISOR_LAUNCH_KEY);
            // Nor the commands and marks a wake or fork starts the agent with, nor which
            // conversation the session is and where its agent keeps it, nor what Ghostex Flow
            // notes about a chat: gxserver writes them itself.
            let flow_keys: &[&str] = match by {
                CreateBy::OtherComputer => &[crate::flow_agent::FLOW_CHAT_KEY],
                _ => FLOW_RUNTIME_KEYS,
            };
            for key in LAUNCH_RUNTIME_KEYS
                .iter()
                .chain(SESSION_CONVERSATION_KEYS)
                .chain(flow_keys)
            {
                runtime.remove(*key);
            }
        }
    }
    if !is_user_device {
        if let Some(launch) = cleaned
            .get_mut("launchSettings")
            .and_then(Value::as_object_mut)
        {
            if strip_raw_launch_plan {
                launch.remove("agentLaunchPlan");
            }
            launch.remove("startupText");
            // Which Hermes profile a session runs on comes from its project's bot marks or
            // from the saved agent's command, never from the request (`SESSION_BOT_PROFILE_KEY`).
            launch.remove(SESSION_BOT_PROFILE_KEY);
        }
    }
    // From any caller: launch settings name their command as `agentCommand`, the key the checks
    // above read. Nothing reads a `command` there (CDXC:Security 2026-11-30 in
    // agents/launch_plan.rs `resolve_project_agent_config`), so none is stored.
    if let Some(launch) = cleaned
        .get_mut("launchSettings")
        .and_then(Value::as_object_mut)
    {
        launch.remove("command");
    }
    Ok(cleaned)
}

/// The waiting card (`agentActivity.sessionChatPrompt`) stays as stored through
/// `/api/updateSession`, whoever calls: an update that leaves `agentActivity` out keeps the stored
/// one while it holds a card, and one that names it gets the stored card put back (or taken out
/// when none is stored).
///
/// CDXC:Security 2026-11-30 WHY:
/// The card is written only by the agent's own reports (hooks, its Native host) and gxserver's own cards. `/api/updateSession` replaces `runtimeSettings` whole, so an update that named it without the card erased an open card, and one with another card in it, from any session's token, rewrote what the card said the agent asked.
fn keep_stored_session_chat_prompt(
    stored_runtime: Option<&Map<String, Value>>,
    incoming_runtime: &mut Map<String, Value>,
) {
    let stored_activity = stored_runtime
        .and_then(|m| m.get("agentActivity"))
        .and_then(Value::as_object);
    let stored_prompt = stored_activity.and_then(|m| m.get("sessionChatPrompt"));
    match incoming_runtime
        .get_mut("agentActivity")
        .and_then(Value::as_object_mut)
    {
        Some(incoming_activity) => match stored_prompt {
            Some(prompt) => {
                incoming_activity.insert("sessionChatPrompt".to_string(), prompt.clone());
            }
            None => {
                incoming_activity.remove("sessionChatPrompt");
            }
        },
        None => {
            if let Some(activity) = stored_activity.filter(|_| stored_prompt.is_some()) {
                incoming_runtime
                    .insert("agentActivity".to_string(), Value::Object(activity.clone()));
            }
        }
    }
}

/// Enforce the single-source-of-truth rule on `/api/updateSession`:
/// - Non-user-device callers trying to raise `runtimeSettings.acpApprovalLevel`, wipe stored
///   `acpApprovalLevel` via `"runtimeSettings": null`, enable `launchSettings.acceptAllMode`,
///   remove a `"disabled"` override (including via `"launchSettings": null`) while global
///   `agentAcceptAllEnabled` is `true`, or inject/modify `agentLaunchPlan`, `startupText`, or
///   accept-all `agentCommand` flags are explicitly refused (`403 forbidden`).
/// - For ALL callers, `runtimeSettings.acpApprovalLevel` is preserved from the stored session so
///   only `acp::channel::set_approval_level` can change a session's approval level.
pub fn guard_update_session_params(
    current_session: Option<&Value>,
    params: &Map<String, Value>,
    is_user_device: bool,
    global_accept_all_enabled: bool,
) -> Result<Map<String, Value>, DomainStateError> {
    let mut cleaned = params.clone();
    let stored_runtime = current_session
        .and_then(|s| s.get("runtimeSettings"))
        .and_then(Value::as_object);
    let stored_launch = current_session
        .and_then(|s| s.get("launchSettings"))
        .and_then(Value::as_object);
    let stored_level = current_session
        .and_then(stored_session_approval_level)
        .unwrap_or(AcpApprovalLevel::Ask);
    let stored_is_or_was_non_cli = stored_runtime.is_some_and(|m| {
        m.contains_key(crate::acp::SESSION_NON_CLI_ACTIVE_KEY)
            || m.contains_key(crate::acp::SESSION_ACP_ACTIVE_KEY)
            || m.contains_key(crate::acp::SESSION_ACP_FAMILY_KEY)
            || m.contains_key(SESSION_ACP_APPROVAL_LEVEL_KEY)
    });

    if cleaned.contains_key("runtimeSettings") {
        let is_object = cleaned.get("runtimeSettings").is_some_and(Value::is_object);
        let stored_is_read_only_non_cli = stored_is_or_was_non_cli
            && stored_runtime
                .and_then(|m| m.get(crate::coordinators::READ_ONLY_THREAD_KEY))
                .and_then(Value::as_bool)
                == Some(true);
        if !is_object {
            // Passing `"runtimeSettings": null` (or a non-object) would overwrite the stored
            // runtime object with `{}` in `merge_session_update`, wiping `acpApprovalLevel`.
            if !is_user_device {
                if stored_is_read_only_non_cli {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message: "Only your own devices can clear read-only mode on a session."
                            .to_string(),
                    });
                }
                if stored_runtime
                    .and_then(|m| m.get(SESSION_ACP_APPROVAL_LEVEL_KEY))
                    .is_some()
                {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message:
                            "Only your own devices can clear or raise a session's approval level."
                                .to_string(),
                    });
                }
            }
            cleaned.insert("runtimeSettings".to_string(), Value::Object(Map::new()));
        }
        if let Some(incoming_runtime) = cleaned
            .get_mut("runtimeSettings")
            .and_then(Value::as_object_mut)
        {
            if !is_user_device {
                if stored_is_read_only_non_cli
                    && incoming_runtime
                        .get(crate::coordinators::READ_ONLY_THREAD_KEY)
                        .and_then(Value::as_bool)
                        != Some(true)
                {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message: "Only your own devices can clear read-only mode on a session."
                            .to_string(),
                    });
                }
                if let Some(raw_requested) = incoming_runtime
                    .get(SESSION_ACP_APPROVAL_LEVEL_KEY)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let requested = AcpApprovalLevel::parse(raw_requested);
                    let allowed = requested.is_some_and(|target| {
                        AcpApprovalLevel::may_transition_without_owner(stored_level, target)
                    });
                    if !allowed {
                        return Err(DomainStateError {
                            code: "forbidden",
                            message: "Only your own devices can raise a session's approval level."
                                .to_string(),
                        });
                    }
                }
                // Preserve Non-CLI mode identity from the stored session so non-user-device
                // callers cannot toggle a Non-CLI session's mode flags in SQLite.
                for protected_key in [
                    crate::acp::SESSION_NON_CLI_ACTIVE_KEY,
                    crate::acp::SESSION_ACP_ACTIVE_KEY,
                    crate::acp::SESSION_ACP_FAMILY_KEY,
                ] {
                    match stored_runtime.and_then(|m| m.get(protected_key)) {
                        Some(val) => {
                            incoming_runtime.insert(protected_key.to_string(), val.clone());
                        }
                        None => {
                            incoming_runtime.remove(protected_key);
                        }
                    }
                }
                if stored_is_read_only_non_cli {
                    incoming_runtime.insert(
                        crate::coordinators::READ_ONLY_THREAD_KEY.to_string(),
                        Value::Bool(true),
                    );
                }
                // The commands and marks a wake or fork starts the agent with stay as stored,
                // and so does which conversation the session is and where its agent keeps it.
                // Which coordinator on another computer started this session as its thread is set
                // by that create only: an agent may not make a session (its own included) into
                // one, or take that away (security review of #996, finding 4).
                for key in LAUNCH_RUNTIME_KEYS
                    .iter()
                    .chain(SESSION_CONVERSATION_KEYS)
                    .chain(FLOW_RUNTIME_KEYS)
                    .chain(&[crate::coordinators::REMOTE_COORDINATOR_THREAD_KEY])
                    .chain(&crate::agents::subworker_links::REMOTE_SUBWORKER_PARAMS)
                {
                    match stored_runtime.and_then(|m| m.get(*key)) {
                        Some(val) => {
                            incoming_runtime.insert((*key).to_string(), val.clone());
                        }
                        None => {
                            incoming_runtime.remove(*key);
                        }
                    }
                }
            }
            keep_stored_session_chat_prompt(stored_runtime, incoming_runtime);
            // Always keep the stored `acpApprovalLevel` (and whether the user picked it or Ghostex
            // must keep it) so `/api/updateSession` cannot diverge from
            // `acp::channel::set_approval_level`, and what only gxserver writes.
            for key in [
                SESSION_ACP_APPROVAL_LEVEL_KEY,
                SESSION_ACP_APPROVAL_LEVEL_PICKED_KEY,
                SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY,
            ]
            .iter()
            .chain(GXSERVER_RUNTIME_KEYS)
            .copied()
            {
                match stored_runtime.and_then(|m| m.get(key)) {
                    Some(val) => {
                        incoming_runtime.insert(key.to_string(), val.clone());
                    }
                    None => {
                        incoming_runtime.remove(key);
                    }
                }
            }
        }
    }

    if !is_user_device && cleaned.contains_key("launchSettings") {
        let incoming_launch = cleaned.get("launchSettings").and_then(Value::as_object);
        let stored_accept = stored_launch
            .and_then(|m| m.get("acceptAllMode"))
            .and_then(Value::as_str);
        let incoming_accept = incoming_launch
            .and_then(|m| m.get("acceptAllMode"))
            .and_then(Value::as_str);
        if accept_all_mode_change_raises(stored_accept, incoming_accept, global_accept_all_enabled)
        {
            return Err(DomainStateError {
                code: "forbidden",
                message: "Only your own devices can enable accept-all on a session.".to_string(),
            });
        }
        // A session keeps its icon: an update replaces the stored launch settings, so the icon
        // is compared with the stored one here and put back below when the request leaves it out.
        let stored_icon = stored_launch
            .and_then(|m| m.get("icon"))
            .and_then(Value::as_str);
        let built_in_icon = current_session
            .and_then(|s| s.get("agentId"))
            .and_then(Value::as_str)
            .map(|id| id.trim().to_ascii_lowercase())
            .and_then(|id| crate::sidebar_hud::default_sidebar_agent_identity(&id))
            .map(|(_, icon)| icon);
        let current_icon = stored_icon
            .filter(|icon| !icon.trim().is_empty())
            .or(built_in_icon);
        let incoming_icon = incoming_launch
            .and_then(|m| m.get("icon"))
            .and_then(Value::as_str)
            .filter(|icon| !icon.trim().is_empty());
        if incoming_icon.is_some() && agent_row_icon_change_refused(current_icon, incoming_icon) {
            return Err(DomainStateError {
                code: "forbidden",
                message: AGENT_ROW_USER_ONLY_MESSAGE.to_string(),
            });
        }
        if let Some(launch) = incoming_launch {
            let stored_plan = stored_launch.and_then(|m| m.get("agentLaunchPlan"));
            if let Some(incoming_plan) = launch.get("agentLaunchPlan").filter(|v| !v.is_null()) {
                if stored_plan != Some(incoming_plan) {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message: "Only your own devices can modify a session's launch plan."
                            .to_string(),
                    });
                }
            }
            let stored_startup = stored_launch
                .and_then(|m| m.get("startupText"))
                .and_then(Value::as_str);
            if let Some(incoming_startup) = launch
                .get("startupText")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                if stored_startup != Some(incoming_startup) {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message: "Only your own devices can set a session's startup command."
                            .to_string(),
                    });
                }
            }
            let stored_cmd = stored_launch
                .and_then(|m| m.get("agentCommand"))
                .and_then(Value::as_str);
            if let Some(incoming_cmd) = launch.get("agentCommand").and_then(Value::as_str) {
                let hints = [
                    current_session
                        .and_then(|s| s.get("agentId"))
                        .and_then(Value::as_str),
                    launch.get("icon").and_then(Value::as_str),
                    current_icon,
                ];
                // The session keeps the program its command runs now. One that has no command
                // of its own takes one only when its id or icon says which agent it is.
                // A built-in agent's session that stores none has that agent's own command.
                let built_in_command = current_session
                    .and_then(|s| s.get("agentId"))
                    .and_then(Value::as_str)
                    .map(|id| id.trim().to_ascii_lowercase())
                    .and_then(|id| crate::sidebar_hud::default_sidebar_agent_command(&id));
                let another_agent = match stored_cmd
                    .filter(|stored| !stored.trim().is_empty())
                    .or(built_in_command)
                {
                    Some(stored) => agent_command_changes_agent(stored, incoming_cmd),
                    None => !hints
                        .iter()
                        .flatten()
                        .any(|hint| hint_agent(hint).is_some()),
                };
                if stored_cmd != Some(incoming_cmd)
                    && (another_agent
                        || agent_command_widens_reach(
                            incoming_cmd,
                            &hints,
                            AgentCommandUse::Session,
                        ))
                {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message: refused_agent_command_message(incoming_cmd).to_string(),
                    });
                }
            }
        }
    }
    // Launch settings sent as `null` would drop the stored icon and command with everything
    // else; as an empty object they get both back below.
    if !is_user_device
        && cleaned
            .get("launchSettings")
            .is_some_and(|v| !v.is_object())
    {
        cleaned.insert("launchSettings".to_string(), Value::Object(Map::new()));
    }
    // From any caller: never a command beside `agentCommand` (see `guard_create_session_params`).
    if let Some(launch) = cleaned
        .get_mut("launchSettings")
        .and_then(Value::as_object_mut)
    {
        launch.remove("command");
        // An update replaces the stored launch settings, so what says which agent the session
        // is stays when the request leaves it out: its icon and its command.
        if !is_user_device {
            // The Hermes profile stays as stored, whatever the request says.
            match stored_launch.and_then(|m| m.get(SESSION_BOT_PROFILE_KEY)) {
                Some(stored) => launch.insert(SESSION_BOT_PROFILE_KEY.to_string(), stored.clone()),
                None => launch.remove(SESSION_BOT_PROFILE_KEY),
            };
            for key in ["icon", "agentCommand"] {
                if !value_has_non_empty_text(launch.get(key)) {
                    match stored_launch.and_then(|m| m.get(key)) {
                        Some(stored) => launch.insert(key.to_string(), stored.clone()),
                        None => launch.remove(key),
                    };
                }
            }
        }
    }

    Ok(cleaned)
}
