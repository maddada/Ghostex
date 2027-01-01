use serde_json::{json, Map, Value};

use super::*;
use crate::domain::DomainStateError;
use crate::session_status::normalize_agent_activity_value;
use rusqlite::Connection;

/*
CDXC:ServerApi 2026-06-22-05:39:
`createAgentSession` is a CRUD endpoint, but its durable row is shaped by the same project agent config and persisted agent settings as TypeScript gxserver. Build the launch plan before repository insertion so listSessions returns the same launchSettings and runtimeSettings immediately after creation.
*/
/// The `account` a create names, checked before anything is made for it (a worktree thread's
/// checkout comes first): the same agent and command `create_agent_session_params_for_project` reads.
pub(crate) fn check_requested_account(
    db: &Connection,
    project: &Value,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let mut runtime = params
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let named = crate::accounts::named_by::take_named(params, &mut runtime);
    let Some(wanted) = read_text(params, "account").or(named) else {
        return Ok(());
    };
    let global_agents_project = project_with_global_agent_list(db, project);
    let project = global_agents_project.as_ref().unwrap_or(project);
    let agent_id =
        read_text(params, "agentId").unwrap_or_else(|| DEFAULT_PROMPT_AGENT_ID.to_string());
    let launch_settings = params
        .get("launchSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let agent_config = resolve_project_agent_config(project, &agent_id, Some(&launch_settings));
    let icon = read_text_from_map(&agent_config, "icon")
        .or_else(|| read_text_from_map(&launch_settings, "icon"));
    let command = read_text_from_map(&agent_config, "command")
        .or_else(|| read_text_from_map(&launch_settings, "agentCommand"));
    crate::accounts::launch::requested_account(
        db,
        &agent_id,
        icon.as_deref(),
        command.as_deref(),
        &wanted,
        account_user_named(params),
    )
    .map(|_| ())
}

/// `accountUserNamed`: the user named the create's `account` (`start-thread --user-named`), so a
/// manual-only account is allowed (accounts/launch.rs `requested_account`).
pub(crate) fn account_user_named(params: &Map<String, Value>) -> bool {
    params.get("accountUserNamed").and_then(Value::as_bool) == Some(true)
}

/// The CLI family (`claude`, `codex`…) of the agent a create starts, read from the same agent
/// config `create_agent_session_params_for_project` launches it with.
pub(crate) fn requested_agent_family_id(
    db: &Connection,
    project: &Value,
    params: &Map<String, Value>,
) -> Option<String> {
    let global_agents_project = project_with_global_agent_list(db, project);
    let project = global_agents_project.as_ref().unwrap_or(project);
    let agent_id =
        read_text(params, "agentId").unwrap_or_else(|| DEFAULT_PROMPT_AGENT_ID.to_string());
    let launch_settings = params
        .get("launchSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let agent_config = resolve_project_agent_config(project, &agent_id, Some(&launch_settings));
    resume_agent_family_id(Some(agent_id), &agent_config, &launch_settings)
}

pub(crate) fn create_agent_session_params_for_project(
    db: &Connection,
    project: &Value,
    params: &Map<String, Value>,
) -> Result<Map<String, Value>, DomainStateError> {
    let global_agents_project = project_with_global_agent_list(db, project);
    let project = global_agents_project.as_ref().unwrap_or(project);
    let settings = read_agent_settings(db)?;
    let project_id = project
        .get("projectId")
        .and_then(Value::as_str)
        .ok_or_else(|| DomainStateError::corrupt_state("Project missing projectId."))?;
    let agent_id =
        read_text(params, "agentId").unwrap_or_else(|| DEFAULT_PROMPT_AGENT_ID.to_string());
    let mut launch_settings = params
        .get("launchSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut runtime_settings = params
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    // Starting ACP approval level comes from project/agent/global acceptAll defaults, never from
    // client-supplied `runtimeSettings` (so a caller cannot override `acceptAllMode: "disabled"`).
    runtime_settings.remove(crate::acp::SESSION_ACP_APPROVAL_LEVEL_KEY);
    runtime_settings.remove(crate::acp::approval::SESSION_ACP_APPROVAL_LEVEL_PICKED_KEY);
    runtime_settings.remove(crate::acp::approval::SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY);
    // Autopilot's supervisor starts without asking; the mark is read once and never kept, so a
    // copy of the session starts as its agent's setting says.
    let supervisor_launch = runtime_settings
        .remove(crate::autopilot::SUPERVISOR_LAUNCH_KEY)
        .and_then(|mark| mark.as_bool())
        == Some(true);
    let agent_config = resolve_project_agent_config(project, &agent_id, Some(&launch_settings));
    // A saved pick (an automation's, a GBot's, a coordinator's, Autopilot's) starts on the newest
    // version of its family; a model named for this start only runs as named (agent_model_follow.rs).
    let followed_saved_pick = crate::agent_model_follow::follow_saved_pick(
        params,
        resume_agent_family_id(Some(agent_id.clone()), &agent_config, &launch_settings).as_deref(),
        &settings,
    );
    let (params, followed_from) = match &followed_saved_pick {
        Some((followed, saved)) => (followed, Some(saved.clone())),
        None => (params, None),
    };
    let agent_icon = read_text_from_map(&agent_config, "icon")
        .or_else(|| read_text_from_map(&launch_settings, "icon"));
    let configured_command = read_text_from_map(&agent_config, "command")
        .or_else(|| read_text_from_map(&launch_settings, "agentCommand"));
    let raw_owner_configured_command = configured_command.clone();
    let (configured_command, empryo_session_id) = apply_requested_agent_model(
        project,
        &agent_id,
        &agent_config,
        &launch_settings,
        params,
        configured_command,
        &mut runtime_settings,
    )?;
    // An agent's `runtimeSettings.accountId` is read as `account`; of two, `account` counts.
    let named = crate::accounts::named_by::take_named(params, &mut runtime_settings);
    let mut account_wanted = read_text(params, "account").or(named);
    // A Claude cloud session runs Ghostex's cloud client, not a local agent: its record and account
    // are settled here (server/src/claude_cloud/create.rs); no other create may carry a record.
    if agent_id == crate::claude_cloud::CLAUDE_CLOUD_AGENT_ID {
        if let Some(wanted) = account_wanted.take() {
            let id = crate::accounts::named_by::for_new_chat(
                db,
                project,
                &runtime_settings,
                params,
                ("claude", Some("claude"), None),
                &wanted,
                account_user_named(params),
            )?;
            runtime_settings.insert("accountId".to_string(), json!(id));
        }
        crate::claude_cloud::prepare_cloud_runtime(db, project, params, &mut runtime_settings)?;
    } else {
        crate::claude_cloud::strip_client_record(&mut runtime_settings);
    }
    let agentbox_provider = crate::agentbox::requested_agentbox_provider(params)?;
    // Only a box create writes a box record; a client cannot make a session a box session.
    if agentbox_provider.is_none() {
        runtime_settings.remove("agentbox");
    }
    let agentbox_family = match agentbox_provider {
        Some(_) => {
            if crate::coordinators::coordinator_create_request(params)?.is_some() {
                return Err(DomainStateError::bad_request(
                    "A coordinator runs on this computer. Start it without a box.",
                ));
            }
            Some(crate::agentbox::box_agent_family(
                resume_agent_family_id(Some(agent_id.clone()), &agent_config, &launch_settings)
                    .as_deref(),
            )?)
        }
        None => None,
    };
    // A local agent whose CLI isn't installed is refused before any session exists
    // (CDXC:AgentLauncher 2026-11-21 in cli_missing.rs); boxes and custom agents (`custom-...`)
    // are not refused here.
    if agentbox_provider.is_none()
        && !agent_id.starts_with("custom-")
        && super::should_check_launch_cli()
    {
        let family =
            resume_agent_family_id(Some(agent_id.clone()), &agent_config, &launch_settings);
        if let Some(family) = family.as_deref() {
            let home_dir = super::agent_probe_home();
            if super::launch_cli_missing(family, configured_command.as_deref(), &home_dir) {
                crate::telemetry::reliability_error_at(
                    "cli_not_found",
                    Some(family),
                    Some("launch_refused"),
                );
                let name = read_text_from_map(&agent_config, "name")
                    .or_else(|| crate::sidebar_hud::default_agent_name(family).map(str::to_string))
                    .unwrap_or_else(|| family.to_string());
                return Err(super::agent_not_installed_error(&name));
            }
        }
    }
    let configured_command = if agentbox_provider.is_none() {
        pin_remembered_agent_model(
            &agent_id,
            &agent_config,
            &launch_settings,
            &settings,
            params,
            configured_command,
            &mut runtime_settings,
        )?
    } else {
        configured_command
    };
    if let Some(saved) = followed_from {
        crate::agent_model_follow::mark_followed(&mut runtime_settings, saved);
    }
    // `start-thread --read-only` (CDXC:Coordinators 2026-11-13 in coordinators/read_only.rs): an
    // agent with no read-only mode is refused here, before any session exists; a box keeps its
    // own launch, so it is refused too. The marker keeps every later launch read-only, a copy of
    // the session (fork) included.
    let read_only_family = if crate::coordinators::read_only_thread_requested(params)
        || crate::coordinators::is_read_only_thread(Some(&runtime_settings))
    {
        if agentbox_provider.is_some() {
            return Err(DomainStateError::bad_request(
                "A read-only thread runs on this computer's agent, not in a box. Leave out --read-only or the box.",
            ));
        }
        let family =
            resume_agent_family_id(Some(agent_id.clone()), &agent_config, &launch_settings);
        crate::coordinators::check_read_only_thread_family(family.as_deref())?;
        runtime_settings.insert(
            crate::coordinators::READ_ONLY_THREAD_KEY.to_string(),
            json!(true),
        );
        family
    } else {
        None
    };
    // `--chrome` is still accepted (Settings > Agents > Claude Code > Claude in Chrome decides,
    // acp/claude_chrome.rs) and still refused where Chrome cannot be reached.
    if crate::acp::claude_chrome::claude_chrome_requested(params) {
        let family =
            resume_agent_family_id(Some(agent_id.clone()), &agent_config, &launch_settings);
        crate::acp::claude_chrome::check_claude_chrome_family(
            family.as_deref(),
            agentbox_provider.is_some(),
        )?;
    }
    // An old saved choice from the retired Mode menu switch no longer decides.
    runtime_settings.remove("claudeChrome");
    // `coordinator start-thread` marks its thread, for Lean Codex workers (codex_lean.rs), and
    // `ghostex lead start` / `agents create --lead --worktree|--computer` marks a lead worker via
    // the top-level param so worktree and remote creates start lean on turn 1. Only those top-level
    // params set the markers, so a copy or fork of a session starts without them.
    let coordinator_thread = params
        .get(super::codex_lean::COORDINATOR_THREAD_KEY)
        .and_then(Value::as_bool)
        == Some(true);
    let lead_worker = params
        .get(super::codex_lean::LEAD_WORKER_KEY)
        .and_then(Value::as_bool)
        == Some(true);
    runtime_settings.remove(super::codex_lean::COORDINATOR_THREAD_KEY);
    runtime_settings.remove(super::codex_lean::LEAD_WORKER_KEY);
    if coordinator_thread {
        runtime_settings.insert(
            super::codex_lean::COORDINATOR_THREAD_KEY.to_string(),
            json!(true),
        );
    }
    if lead_worker {
        runtime_settings.insert(super::codex_lean::LEAD_WORKER_KEY.to_string(), json!(true));
    }
    // The models a coordinator's thread may go on with (coordinators/thread_models.rs), the same way.
    runtime_settings.remove(crate::coordinators::THREAD_MODELS_KEY);
    if let Some(models) = params
        .get(crate::coordinators::THREAD_MODELS_KEY)
        .filter(|models| models.is_object())
    {
        runtime_settings.insert(
            crate::coordinators::THREAD_MODELS_KEY.to_string(),
            models.clone(),
        );
    }
    let thread_marked_handovers =
        params.get("markedHandovers").and_then(Value::as_bool) == Some(true);
    if thread_marked_handovers {
        runtime_settings.insert("markedHandovers".to_string(), json!(true));
    }
    let configured_command = if agentbox_provider.is_none() {
        apply_thread_marked_handovers(
            &agent_id,
            &agent_config,
            &launch_settings,
            params,
            configured_command,
        )
    } else {
        configured_command
    };
    // An account the create itself carries is one a person picked in the launcher, whose own pick
    // sends none; a rebuilt launch and a fork bring the command that goes with theirs.
    let mut person_picked = read_text_from_map(&runtime_settings, "accountId").is_some()
        && !runtime_settings.contains_key("accountCommand");
    // `coordinator start-thread --account`: the account is checked here, where the agent and its command are known, and stored as the picked account `apply_new_session` honours (or, for a hub, the hub below starts on).
    let account_named = account_wanted.is_some();
    if let Some(wanted) = account_wanted {
        if agentbox_provider.is_some() {
            return Err(DomainStateError::bad_request(
                "A session that runs in a box takes no account. Leave out --account.",
            ));
        }
        person_picked = account_user_named(params);
        let id = crate::accounts::named_by::for_new_chat(
            db,
            project,
            &runtime_settings,
            params,
            (
                agent_id.as_str(),
                agent_icon.as_deref(),
                configured_command.as_deref(),
            ),
            &wanted,
            person_picked,
        )?;
        runtime_settings.insert("accountId".to_string(), json!(id));
    } else if agentbox_provider.is_none() && !runtime_settings.contains_key("accountId") {
        // New sessions start on a hub (CDXC:AgentProviders 2026-11-19 in accounts/hub/launch.rs),
        // unless the workspace picks an eligible account of its own or the command chooses its own
        // login. GBot API chats and Help chats never inherit workspace account pools.
        if let Some(provider) =
            crate::accounts::launch::agent_provider(&agent_id, agent_icon.as_deref())
        {
            let base = configured_command
                .clone()
                .or_else(|| default_agent_command(&agent_id).map(str::to_string))
                .unwrap_or_else(|| provider.id().to_string());
            if !crate::accounts::launch::uses_own_login(&base, provider) {
                let registry = crate::accounts::store::read(db)?;
                let pool = crate::accounts::workspace_pool::new_session_pool(
                    db,
                    project,
                    &runtime_settings,
                    params,
                    provider,
                )?;
                if !pool.is_some_and(|pool| pool.decides(&registry, provider, &base)) {
                    if let Some(hub) =
                        crate::accounts::hub::launch::default_hub(&registry, provider)
                    {
                        runtime_settings.insert(
                            "accountId".to_string(),
                            json!(format!(
                                "{}{hub}",
                                crate::accounts::hub::launch::ACCOUNT_PREFIX
                            )),
                        );
                    }
                }
            }
        }
    }
    // On the hub (CDXC:AgentProviders 2026-11-18 in accounts/hub/launch.rs): a launcher that picked
    // a CLIProxyAPI hub as the account starts the session in that hub's profile folder, which makes
    // it a session on its own login that `apply_new_session` leaves alone.
    let mut kept_on_hub = None;
    let configured_command = match crate::accounts::hub::launch::picked_hub(&runtime_settings) {
        Some(_) if agentbox_provider.is_some() => {
            return Err(DomainStateError::bad_request(
                "A session that runs in a box can't start on the hub. Leave out the box.",
            ));
        }
        Some(hub_id) => {
            let provider =
                crate::accounts::launch::agent_provider(&agent_id, agent_icon.as_deref())
                    .ok_or_else(|| {
                        DomainStateError::bad_request(
                            "Only Claude and Codex sessions can start on the hub.",
                        )
                    })?;
            let base = configured_command
                .clone()
                .or_else(|| default_agent_command(&agent_id).map(str::to_string));
            // CDXC:AgentProviders 2026-11-19 WHY: a hub that is down, or refuses the key, is said at the start (security review of the hub work), not as a failed first message the user has to decode. A launch that only follows New sessions start on (the launchers send the rule's hub as the account; phones, automations, Chief, GBots and threads without --account send none) starts on the account Auto would pick and says so; only a hub named on purpose (--account, or a hub other than the rule's) refuses.
            // CDXC:AgentProviders 2026-11-27: a hub that holds a Google login is treated like one
            // that can't be reached (Q5230, "Start elsewhere"): a launch that only follows the rule
            // starts elsewhere and the user is warned once per hub; a hub named on purpose refuses
            // (`google_login_refusal`).
            let paths = crate::paths::get_gxserver_paths(None);
            let google_login = crate::accounts::hub::google_login_refusal_for(&paths, &hub_id);
            let ready = match &google_login {
                Some(reason) => Err(DomainStateError::bad_request(reason.clone())),
                None => crate::accounts::hub::launch::check_reachable(&paths, &hub_id),
            };
            match ready {
                Ok(()) => {
                    let (base, kept) = crate::agent_model_follow::keep_on_hub(
                        &paths,
                        &hub_id,
                        provider.id(),
                        base,
                        &mut runtime_settings,
                    );
                    kept_on_hub = kept;
                    Some(crate::accounts::hub::launch::apply(
                        &paths,
                        provider,
                        &hub_id,
                        base.as_deref(),
                        &mut runtime_settings,
                    )?)
                }
                Err(error) => {
                    let registry = crate::accounts::store::read(db)?;
                    let from_rule = !account_named
                        && crate::accounts::hub::launch::default_hub(&registry, provider)
                            .as_deref()
                            == Some(hub_id.as_str());
                    if !from_rule {
                        return Err(error);
                    }
                    let why = if google_login.is_some() {
                        crate::accounts::hub::warn_google_login_once(db, &paths, &hub_id);
                        crate::accounts::hub::launch::NotOnHub::GoogleLogin
                    } else {
                        crate::accounts::hub::launch::NotOnHub::Unreachable
                    };
                    crate::accounts::hub::launch::start_elsewhere(
                        &paths,
                        &registry,
                        provider,
                        &hub_id,
                        why,
                        &mut runtime_settings,
                    );
                    configured_command
                }
            }
        }
        None => configured_command,
    };
    // A saved pick the hub sent back to its saved model runs that model everywhere, Native's
    // model arguments included, which read `agentModel` before the session's pin.
    let kept_params;
    let params = match (&kept_on_hub, &followed_saved_pick) {
        (Some(kept), Some(_)) => {
            let mut back = params.clone();
            back.insert("agentModel".to_string(), json!(kept.model));
            match &kept.effort {
                Some(effort) => back.insert("agentEffort".to_string(), json!(effort)),
                None => back.remove("agentEffort"),
            };
            kept_params = back;
            &kept_params
        }
        _ => params,
    };
    let account_command = if agentbox_provider.is_some() {
        None
    } else {
        if let Some(command) = configured_command.as_ref() {
            runtime_settings
                .entry("accountBaseCommand")
                .or_insert(json!(command));
        }
        let pool = crate::accounts::launch::agent_provider(&agent_id, agent_icon.as_deref())
            .map(|provider| {
                crate::accounts::workspace_pool::new_session_pool(
                    db,
                    project,
                    &runtime_settings,
                    params,
                    provider,
                )
            })
            .transpose()?
            .flatten();
        let command = crate::accounts::launch::apply_new_session(
            db,
            &agent_id,
            agent_icon.as_deref(),
            pool.as_ref(),
            &mut runtime_settings,
        )?;
        if person_picked
            && command.is_some()
            && crate::flow_lanes::flow_on(&crate::paths::get_gxserver_paths(None))
        {
            crate::accounts::space_pool::note_pick(&mut runtime_settings, false);
        }
        command
    };
    /*
    CDXC:SessionIdentity 2026-09-30 WHY: A create that names no agent Ghostex knows and only carries a command (Find's resume sends `os-integration-terminal` with `claude --resume <id>`) locked the row to that placeholder id, so `launch_agent_mismatch` refused every hook the agent sent and only the ~20s live-process scan could name it. Chat View cannot open before that, so a session resumed from Find sat in the terminal (observed 2026-09-30, session S90:P3lv0:G41ci: its SessionStart hook arrived 1.5s after launch and was dropped). The agent the command starts is the session's agent from creation; the launch command and account are still resolved under the requested id, so the command runs exactly as given.
    */
    // A new local Pi session runs on an id Ghostex chose (CDXC:SessionIdentity in pi_session_id.rs).
    let pi_session_id = (agentbox_provider.is_none()
        && read_text_from_map(&runtime_settings, "agentSessionId").is_none()
        && resume_agent_family_id(Some(agent_id.clone()), &agent_config, &launch_settings)
            .as_deref()
            == Some("pi"))
    .then(|| {
        let base = configured_command
            .clone()
            .or_else(|| default_agent_command("pi").map(str::to_string))
            .unwrap_or_else(|| "pi".to_string());
        super::pi_session_id::mint_pi_session_id(&base)
    })
    .flatten();
    if let Some(id) = pi_session_id.as_deref() {
        runtime_settings.insert("agentSessionId".to_string(), json!(id));
    }
    // A new local OpenCode session too (CDXC:SessionIdentity in opencode_session_id.rs).
    let opencode_session_id = (agentbox_provider.is_none()
        && read_text_from_map(&runtime_settings, "agentSessionId").is_none()
        && resume_agent_family_id(Some(agent_id.clone()), &agent_config, &launch_settings)
            .as_deref()
            == Some("opencode"))
    .then(|| {
        let base = configured_command
            .clone()
            .or_else(|| default_agent_command("opencode").map(str::to_string))
            .unwrap_or_else(|| "opencode".to_string());
        let directory = read_text(params, "cwd").or_else(|| read_text_value(project, "path"));
        super::opencode_session_id::mint_opencode_session_id(&base, directory.as_deref())
    })
    .flatten();
    if let Some(id) = opencode_session_id.as_deref() {
        runtime_settings.insert("agentSessionId".to_string(), json!(id));
    }
    /*
    CDXC:SessionIdentity 2026-10-07 WHY:
    A plain Empryo launch ran bare `empryo`, which reopens the folder's latest session: the row never learned an agent session id (its chat had no transcript), and a second launch in the same repo shared the first one's session (seen live on 3.9.1-beta). Every new local Empryo session gets a seeded folder of its own, as a launch model's does, on the folder's current default model. Resume and fork arrive with their id and keep it.
    */
    let empryo_session_id = match empryo_session_id {
        None if agentbox_provider.is_none()
            && read_text_from_map(&runtime_settings, "agentSessionId").is_none()
            && resume_agent_family_id(Some(agent_id.clone()), &agent_config, &launch_settings)
                .as_deref()
                == Some("empryo") =>
        {
            let id = crate::session_chat_empryo_launch_selection::seed_empryo_launch_session(
                &empryo_cwd(params, project)?,
                None,
                &mut runtime_settings,
            )?;
            Some(id)
        }
        seeded => seeded,
    };
    let session_agent_id = (agent_icon.is_none()
        && !agent_id.starts_with("custom-")
        && default_agent_command(&agent_id).is_none()
        && resolve_project_agent_config(project, &agent_id, None).is_empty())
    .then(|| {
        configured_command
            .as_deref()
            .and_then(infer_agent_id_from_command_executable)
    })
    .flatten()
    .unwrap_or_else(|| agent_id.clone());
    let launch_plan = match (agentbox_provider.as_deref(), agentbox_family.as_deref()) {
        (Some(provider), Some(family)) => {
            let project_path = read_text(params, "cwd")
                .or_else(|| read_text_value(project, "path"))
                .unwrap_or_default();
            let claude_sign_in_first = crate::accounts::launch::home()
                .is_ok_and(|home| !crate::agentbox::claude_signed_in_for_boxes(&home));
            crate::agentbox::prepare_box_launch(
                provider,
                family,
                &project_path,
                configured_command.as_deref(),
                claude_sign_in_first,
                &mut runtime_settings,
            )
            .launch_plan
        }
        _ => {
            let coordinator = session_is_coordinator(&runtime_settings);
            let acp_account_command = account_command.clone();
            let workspace_note = if crate::workspaces::session_skips_workspace_context(
                project,
                Some(&runtime_settings),
            ) {
                None
            } else {
                crate::workspaces::project_workspace_info(db, project)
                    .ok()
                    .flatten()
                    .map(|(workspace_id, workspace_name)| WorkspaceNoteContext {
                        workspace_id,
                        workspace_name,
                    })
            };
            // A GBot chat below Full asks first whatever the agent's row or the global setting
            // says (`gbot_asks_first`).
            let gbot_asks = gbot_asks_first(&runtime_settings, &launch_settings);
            let launch_level = super::permission_level::launch_level(&settings, project);
            let full_gbot = crate::connectors::full_gbot_terminal(
                project,
                &runtime_settings,
                &launch_settings,
                &agent_config,
                launch_level,
            );
            // Autopilot's supervisor runs without asking whatever its agent's own setting says
            // (crate::autopilot::starts_without_asking).
            let forced_mode = supervisor_launch
                .then(|| "enabled".to_string())
                .or_else(|| gbot_asks.then(|| GBOT_ASKS_MODE.to_string()));
            let own_mode = forced_mode
                .is_none()
                .then(|| super::permission_level::own_mode(&agent_config, &launch_settings))
                .flatten();
            let mut plan = build_session_launch_plan_for_workspace(
                AgentLaunchInput {
                    accept_all_mode: forced_mode.or_else(|| {
                        super::permission_level::mode_or_level(own_mode.clone(), launch_level)
                    }),
                    own_mode,
                    full_gbot,
                    agent_id: agent_id.clone(),
                    command: account_command.or(configured_command),
                    delayed_send_deadline_at: read_text_from_map(
                        &launch_settings,
                        "delayedSendDeadlineAt",
                    ),
                    first_user_message: read_text_from_map(&runtime_settings, "firstUserMessage"),
                    global_accept_all_enabled: super::permission_level::accept_all_fallback(
                        launch_level,
                    ),
                    icon: agent_icon.clone(),
                    extra_folders: super::extra_folders::launch_extra_folders(db, project),
                    without_notes: supervisor_launch,
                },
                coordinator,
                workspace_note.as_ref(),
            );
            if gbot_asks {
                refuse_gbot_command_that_skips_asking(&plan)?;
            }
            // Only the command this launch runs names the id; `agentCommand` stays the base that
            // resume, fork and account wrapping rebuild from. Pi's id is minted here; Empryo's names
            // the session folder seeded for a launch model (session_chat_empryo_launch_selection.rs).
            // A Claude cloud session brought to this computer teleports on this one launch; its
            // later resumes use the local conversation teleport made (claude_cloud/bring_back.rs).
            let teleport = runtime_settings
                .remove(crate::claude_cloud::TELEPORT_RUNTIME_KEY)
                .and_then(|id| id.as_str().map(str::to_string))
                .filter(|id| crate::claude_cloud::is_cloud_session_id(id))
                .filter(|_| {
                    resume_agent_family_id(Some(agent_id.clone()), &agent_config, &launch_settings)
                        .as_deref()
                        == Some("claude")
                });
            let session_command =
                |command: &str| match (&pi_session_id, &empryo_session_id, &teleport) {
                    (Some(id), _, _) => Some(super::pi_session_id::with_pi_session_id(command, id)),
                    (None, Some(id), _) => Some(format!("{} --session {id}", command.trim_end())),
                    (None, None, Some(id)) => {
                        Some(format!("{} --teleport {id}", command.trim_end()))
                    }
                    (None, None, None) => opencode_session_id.as_deref().map(|id| {
                        super::opencode_session_id::with_opencode_session_id(command, id)
                    }),
                };
            if let Some(plan) = plan.as_object_mut() {
                // A read-only thread starts in its agent's read-only mode, accept-all taken off.
                if let Some(command) = plan
                    .get("command")
                    .and_then(Value::as_str)
                    .filter(|command| !command.trim().is_empty())
                    .filter(|_| read_only_family.is_some())
                    .map(|command| {
                        crate::coordinators::read_only_thread_command(
                            command,
                            read_only_family.as_deref(),
                        )
                    })
                {
                    plan.insert(
                        "startupText".to_string(),
                        Value::String(as_atuin_ignored_shell_input(&command)),
                    );
                    plan.insert("command".to_string(), Value::String(command));
                }
                if let Some(command) = plan
                    .get("command")
                    .and_then(Value::as_str)
                    .filter(|command| !command.trim().is_empty())
                    .and_then(session_command)
                {
                    plan.insert(
                        "startupText".to_string(),
                        Value::String(as_atuin_ignored_shell_input(&command)),
                    );
                    plan.insert("command".to_string(), Value::String(command));
                }
                // The workspace's own gh and gws sign-ins (crate::connectors), on this run only.
                let family =
                    resume_agent_family_id(Some(agent_id.clone()), &agent_config, &launch_settings);
                if let Some(command) = plan
                    .get("command")
                    .and_then(Value::as_str)
                    .filter(|command| !command.trim().is_empty())
                    .map(|command| {
                        (
                            command.to_string(),
                            crate::connectors::with_project_cli_env(
                                db,
                                project,
                                crate::flow_lanes::space_of_new_session(
                                    db,
                                    project,
                                    &runtime_settings,
                                    params,
                                ),
                                family.as_deref(),
                                command,
                            ),
                        )
                    })
                    .and_then(|(before, after)| (after != before).then_some(after))
                {
                    plan.insert(
                        "startupText".to_string(),
                        Value::String(as_atuin_ignored_shell_input(&command)),
                    );
                    plan.insert("command".to_string(), Value::String(command));
                }
                // Claude's Bypass Permissions warning, consented to for a bypass launch (bypass_consent.rs).
                if let Some(command) = plan
                    .get("command")
                    .and_then(Value::as_str)
                    .map(|command| {
                        (
                            command.to_string(),
                            with_claude_bypass_consent(family.as_deref(), command),
                        )
                    })
                    .and_then(|(before, after)| (after != before).then_some(after))
                {
                    plan.insert(
                        "startupText".to_string(),
                        Value::String(as_atuin_ignored_shell_input(&command)),
                    );
                    plan.insert("command".to_string(), Value::String(command));
                }
                let launch_cwd =
                    read_text(params, "cwd").or_else(|| read_text_value(project, "path"));
                // Claude's idle compaction and cache length from Settings (claude_idle_compaction.rs),
                // in the same one `--settings` JSON.
                if let Some(command) = plan
                    .get("command")
                    .and_then(Value::as_str)
                    .map(|command| {
                        (
                            command.to_string(),
                            // Ghostex's skills, slash-only for a Claude Ghostex didn't start,
                            // back on for the model here (agent_skills_session.rs).
                            // and a named effort level's Ultracode switch off
                            // (claude_launch_ultracode.rs), and Claude asks before another model
                            // carries on after a safety check (model_switch_question.rs).
                            crate::agent_skills_session::with_ghostex_skills_on(
                                family.as_deref(),
                                &super::with_claude_launch_ultracode(
                                    family.as_deref(),
                                    &crate::model_switch_question::with_ask_first(
                                        family.as_deref(),
                                        &super::with_claude_compaction_settings(
                                            family.as_deref(),
                                            command,
                                        ),
                                        launch_cwd.as_deref(),
                                    ),
                                ),
                            ),
                        )
                    })
                    .and_then(|(before, after)| (after != before).then_some(after))
                {
                    plan.insert(
                        "startupText".to_string(),
                        Value::String(as_atuin_ignored_shell_input(&command)),
                    );
                    plan.insert("command".to_string(), Value::String(command));
                }
                // The home folder's secret folders, denied through the agent's own settings on
                // this run (home_secret_folders.rs).
                if let Some(command) = plan
                    .get("command")
                    .and_then(Value::as_str)
                    .map(|command| {
                        (
                            command.to_string(),
                            // A GBot that may not use the screen is started without its
                            // tools (gbot_computer_use.rs), and a coordinator's Codex thread
                            // lean while Lean Codex workers is on (codex_lean.rs).
                            super::with_lean_codex_worker(
                                family.as_deref(),
                                Some(&runtime_settings),
                                &crate::acp::claude_chrome::with_claude_chrome_flag(
                                    family.as_deref(),
                                    Some(&runtime_settings),
                                    &super::with_gbot_computer_use(
                                        family.as_deref(),
                                        Some(&runtime_settings),
                                        &with_home_secret_folders_denied(
                                            family.as_deref(),
                                            launch_cwd.as_deref(),
                                            is_gbot_chat(Some(&runtime_settings)),
                                            // The agent's own connectors, started when
                                            // used (connectors/agent/when_used.rs).
                                            &crate::connectors::with_connectors_when_used(
                                                family.as_deref(),
                                                Some(&runtime_settings),
                                                launch_cwd.as_deref(),
                                                command,
                                            ),
                                        ),
                                    ),
                                ),
                            ),
                        )
                    })
                    .and_then(|(before, after)| (after != before).then_some(after))
                {
                    plan.insert(
                        "startupText".to_string(),
                        Value::String(as_atuin_ignored_shell_input(&command)),
                    );
                    plan.insert("command".to_string(), Value::String(command));
                }
                // A GBot API chat is always held to the secret folders and gxserver's own files
                // (home_secret_folders.rs `with_api_chat_sandbox`); one Ghostex can't hold to
                // them doesn't start.
                if let Some(command) = plan
                    .get("command")
                    .and_then(Value::as_str)
                    .filter(|_| is_gbot_api_chat(Some(&runtime_settings)))
                    .map(str::to_string)
                {
                    let Some(command) =
                        with_api_chat_sandbox(family.as_deref(), launch_cwd.as_deref(), &command)
                    else {
                        return Err(DomainStateError::bad_request(GBOT_API_CHAT_UNSANDBOXED));
                    };
                    plan.insert(
                        "startupText".to_string(),
                        Value::String(as_atuin_ignored_shell_input(&command)),
                    );
                    plan.insert("command".to_string(), Value::String(command));
                }
                if family.as_deref() == Some("dsh") {
                    if let Some(command) = plan
                        .get("command")
                        .and_then(Value::as_str)
                        .map(with_dsh_launch_env)
                    {
                        plan.insert(
                            "startupText".to_string(),
                            Value::String(as_atuin_ignored_shell_input(&command)),
                        );
                        plan.insert("command".to_string(), Value::String(command));
                    }
                }
                // Opt-in per-agent ACP transport (CDXC:AgentProviders 2026-11-22 in acp/mod.rs):
                // wrap the local launch inside `ghostex acp-host` so the agent stays alive inside
                // `zmx` across `gxserver` reloads and can switch in-place to the CLI terminal.
                let explicit_acp = params
                    .get(crate::acp::SESSION_NON_CLI_ACTIVE_KEY)
                    .and_then(Value::as_bool)
                    .or_else(|| {
                        params
                            .get(crate::acp::SESSION_ACP_ACTIVE_KEY)
                            .and_then(Value::as_bool)
                    });
                let runtime_acp_off = runtime_settings
                    .get(crate::acp::SESSION_NON_CLI_ACTIVE_KEY)
                    .and_then(Value::as_bool)
                    == Some(false)
                    || runtime_settings
                        .get(crate::acp::SESSION_ACP_ACTIVE_KEY)
                        .and_then(Value::as_bool)
                        == Some(false);
                // fx and a saved local ACP command run only Native.
                let local_acp = family
                    .as_deref()
                    .is_some_and(crate::acp::family_options::native_only);
                // A Settings "Any ACP agent" saves its command where the host reads it first, so
                // the spec below exists on its very first start.
                if local_acp {
                    sync_saved_acp_agent(project, &agent_id);
                }
                let use_acp = agentbox_provider.is_none()
                    && (local_acp || !runtime_acp_off)
                    && teleport.is_none()
                    && family.as_deref().is_some_and(|fam| {
                        crate::acp::supports_acp(fam)
                            && (local_acp
                                || match explicit_acp {
                                    Some(flag) => flag,
                                    None => crate::acp::agent_acp_setting(&settings, fam)
                                        .unwrap_or_else(|| {
                                            crate::acp::agent_acp_enabled_in_shared_settings(fam)
                                        }),
                                })
                    });
                if use_acp {
                    if let Some(raw_fam) = family.as_deref() {
                        let fam = crate::acp::canonical_native_family(raw_fam).unwrap_or(raw_fam);
                        let base_cli_cmd = plan
                            .get("command")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                        let resume_id = read_text_from_map(&runtime_settings, "agentSessionId");
                        let read_only_acp = read_only_family.is_some();
                        let api_chat = is_gbot_api_chat(Some(&runtime_settings));
                        let approval_level: Option<crate::acp::AcpApprovalLevel> =
                            if read_only_acp || api_chat {
                                Some(crate::acp::AcpApprovalLevel::Ask)
                            } else if let Some(bot_id) = runtime_settings
                                .get("gbot")
                                .and_then(|g| g.get("botId"))
                                .and_then(Value::as_str)
                                .filter(|s| !s.trim().is_empty())
                            {
                                // Local GBot chat: read the configured approval directly from
                                // Ghostex's server-side GBot DB record (never from client params).
                                match crate::gbots::read_bot(db, bot_id).ok().flatten() {
                                    // It follows the computer, as every other chat does.
                                    Some(bot) if bot.approval == crate::gbots::FOLLOWS_COMPUTER => {
                                        crate::acp::approval::resolve_explicit_starting_level_in(
                                            fam,
                                            &runtime_settings,
                                            &agent_config,
                                            &launch_settings,
                                            &settings,
                                            Some(project),
                                        )
                                    }
                                    Some(bot) => Some(match bot.approval.as_str() {
                                        "edits" => crate::acp::AcpApprovalLevel::AutoEdits,
                                        "auto" => crate::acp::AcpApprovalLevel::Auto,
                                        "full" => crate::acp::AcpApprovalLevel::FullAccess,
                                        _ => crate::acp::AcpApprovalLevel::Ask,
                                    }),
                                    None => Some(crate::acp::AcpApprovalLevel::Ask),
                                }
                            } else if let Some(remote_approval) = runtime_settings
                                .get("gbotHome")
                                .and_then(|g| g.get("approval"))
                                .and_then(Value::as_str)
                            {
                                // Remote GBot chat opened by a paired computer (`Principal::Peer`;
                                // `guard_create_session_params` strips `gbotHome` for non-user devices).
                                Some(match remote_approval {
                                    "edits" => crate::acp::AcpApprovalLevel::AutoEdits,
                                    "auto" => crate::acp::AcpApprovalLevel::Auto,
                                    "full" => crate::acp::AcpApprovalLevel::FullAccess,
                                    _ => crate::acp::AcpApprovalLevel::Ask,
                                })
                            } else {
                                crate::acp::approval::resolve_explicit_starting_level_in(
                                    fam,
                                    &runtime_settings,
                                    &agent_config,
                                    &launch_settings,
                                    &settings,
                                    Some(project),
                                )
                            };
                        // A custom agent that runs its own Command (acp/custom_command.rs) takes
                        // no remembered or default model: only a requested one or its command's.
                        let (custom_agent, custom_agent_asks) =
                            native_custom_agent(project, &agent_id, fam, &launch_settings);
                        let pin_obj = runtime_settings
                            .get(crate::agent_model_pins::SESSION_PIN_KEY)
                            .and_then(Value::as_object);
                        let (cmd_model, cmd_effort) = raw_owner_configured_command
                            .as_deref()
                            .map(|cmd| {
                                crate::acp::spec::extract_safe_model_and_effort_from_command(
                                    fam, cmd,
                                )
                            })
                            .unwrap_or((None, None));
                        let resolved_default = custom_agent
                            .is_none()
                            .then(|| {
                                crate::agent_model_pins::resolve_launch_default(
                                    crate::agent_model_pins::default_key(&agent_id, fam),
                                    Some(&settings),
                                )
                            })
                            .flatten();
                        let non_placeholder = |value: Option<String>| {
                            value.filter(|v| {
                                !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(v)
                            })
                        };
                        let req_model = non_placeholder(read_text(params, "agentModel"))
                            .or_else(|| non_placeholder(cmd_model))
                            .or_else(|| {
                                non_placeholder(
                                    pin_obj.and_then(|m| read_text_from_map(m, "model")),
                                )
                            })
                            .or_else(|| resolved_default.as_ref().map(|p| p.model.clone()));
                        let req_effort = read_text(params, "agentEffort")
                            .or(cmd_effort)
                            .or_else(|| pin_obj.and_then(|m| read_text_from_map(m, "effort")))
                            .or_else(|| resolved_default.as_ref().and_then(|p| p.effort.clone()));
                        if let Some(ref model) = req_model {
                            if pin_obj
                                .and_then(|m| read_text_from_map(m, "model"))
                                .is_none()
                            {
                                let pin = crate::agent_model_pins::ModelPin {
                                    model: model.clone(),
                                    effort: req_effort.clone(),
                                    ..Default::default()
                                };
                                runtime_settings.insert(
                                    crate::agent_model_pins::SESSION_PIN_KEY.to_string(),
                                    crate::agent_model_pins::session_marker(
                                        crate::agent_model_pins::ORIGIN_DEFAULT,
                                        Some(&pin),
                                    ),
                                );
                            }
                        }
                        // Record any owner-configured flags/env/custom binary skipped by Non-CLI
                        // mode so logs and Chat View both surface a visible one-line notice.
                        // For GBot chats, only inspect the owner's agent config command (never
                        // GBot's own synthesized `launchSettings.agentCommand` approval flags).
                        let owner_notice_command = if is_gbot_chat(Some(&runtime_settings)) {
                            read_text_from_map(&agent_config, "command")
                        } else {
                            raw_owner_configured_command.clone()
                        };
                        let ignored_owner_tokens = if custom_agent.is_some() {
                            Vec::new()
                        } else {
                            crate::acp::spec::ignored_owner_command_tokens(
                                fam,
                                owner_notice_command.as_deref(),
                            )
                        };
                        let joined = ignored_owner_tokens.join(" ");
                        // Dismissed for this agent while it named these flags: no card
                        // (acp/ignored_flags.rs).
                        if !ignored_owner_tokens.is_empty()
                            && !crate::acp::ignored_flags::dismissed(db, &agent_id, &joined)
                        {
                            eprintln!(
                                "[Native] Ignoring extra flags/env in command string for {fam} ({agent_id}): {joined}"
                            );
                            crate::acp::channel::log(
                                crate::logging::LogLevel::Warn,
                                "acp.non_cli.ignored_command_tokens",
                                json!({
                                    "family": fam,
                                    "agentId": agent_id,
                                    "ignored": joined,
                                }),
                            );
                            runtime_settings.insert(
                                crate::acp::SESSION_NON_CLI_IGNORED_COMMAND_KEY.to_string(),
                                json!(joined),
                            );
                        } else {
                            runtime_settings
                                .remove(crate::acp::SESSION_NON_CLI_IGNORED_COMMAND_KEY);
                        }
                        // Build Ghostex's server-side structured `AcpLaunchProfile` strictly from
                        // Ghostex's own account state and settings (never parsing `agentCommand`).
                        let account_wrapper =
                            crate::acp::spec::account_wrapper_from_ghostex_account(
                                fam,
                                Some(&runtime_settings),
                                acp_account_command.as_deref(),
                            );
                        let (append_system_prompt_file, developer_instructions) =
                            if supervisor_launch {
                                (None, None)
                            } else {
                                super::acp_launch_note(
                                    fam,
                                    session_is_coordinator(&runtime_settings),
                                    thread_marked_handovers,
                                    approval_level,
                                    workspace_note.as_ref(),
                                )
                            };
                        let hermes_profile = (fam == "hermes")
                            .then(|| {
                                crate::acp::hermes::resolve_hermes_profile_for_launch(
                                    &launch_settings,
                                    raw_owner_configured_command.as_deref(),
                                )
                            })
                            .flatten();
                        let acp_profile = crate::acp::spec::AcpLaunchProfile {
                            account_wrapper,
                            hub_id: crate::accounts::hub::launch::session_hub_id(&runtime_settings),
                            connector_envs: crate::connectors::project_cli_env_for_acp(
                                db,
                                project,
                                crate::flow_lanes::space_of_new_session(
                                    db,
                                    project,
                                    &runtime_settings,
                                    params,
                                ),
                            ),
                            append_system_prompt_file,
                            developer_instructions,
                            gbot_chat: is_gbot_chat(Some(&runtime_settings)),
                            full_gbot_connectors: full_gbot,
                            gbot_api_chat: api_chat,
                            gbot_computer_use_off: super::gbot_computer_use(Some(
                                &runtime_settings,
                            )) == Some(false),
                            lean_worker: super::is_lean_worker(Some(&runtime_settings)),
                            claude_chrome: fam == "claude"
                                && crate::acp::claude_chrome::is_claude_chrome_session(Some(
                                    &runtime_settings,
                                )),
                            claude_chrome_off: fam == "claude"
                                && crate::acp::claude_chrome::is_claude_chrome_off(Some(
                                    &runtime_settings,
                                )),
                            hermes_profile,
                            kiro_agent: (fam == "kiro")
                                .then(|| {
                                    crate::acp::family_options::kiro_agent_for_launch(
                                        gated_owner_command(project, &agent_id, &launch_settings)
                                            .as_deref(),
                                        None,
                                    )
                                })
                                .flatten(),
                            claude_add_dirs: crate::acp::claude_add_dirs::from_owner_command(
                                fam,
                                owner_notice_command.as_deref(),
                            ),
                            project_extra_folders: super::extra_folders::launch_extra_folders(
                                db, project,
                            ),
                            claude_config_dir: crate::acp::claude_config_dir::from_owner_command(
                                fam,
                                owner_notice_command.as_deref(),
                            ),
                            custom_agent,
                            custom_agent_asks,
                            chat_asks: false,
                        };
                        let acp_cmd = crate::acp::spec::build_acp_host_launch_command_with_profile(
                            fam,
                            base_cli_cmd.as_deref(),
                            resume_id.as_deref(),
                            approval_level,
                            &[],
                            req_model.as_deref(),
                            req_effort.as_deref(),
                            false,
                            read_only_acp,
                            &acp_profile,
                        );
                        runtime_settings.insert(
                            crate::acp::SESSION_NON_CLI_ACTIVE_KEY.to_string(),
                            json!(true),
                        );
                        runtime_settings
                            .insert(crate::acp::SESSION_ACP_ACTIVE_KEY.to_string(), json!(true));
                        runtime_settings
                            .insert(crate::acp::SESSION_ACP_FAMILY_KEY.to_string(), json!(fam));
                        if let Some(level) = approval_level {
                            runtime_settings.insert(
                                crate::acp::SESSION_ACP_APPROVAL_LEVEL_KEY.to_string(),
                                json!(level.as_str()),
                            );
                        } else {
                            runtime_settings.remove(crate::acp::SESSION_ACP_APPROVAL_LEVEL_KEY);
                        }
                        plan.insert(
                            "startupText".to_string(),
                            Value::String(as_atuin_ignored_shell_input(&acp_cmd)),
                        );
                        plan.insert("command".to_string(), Value::String(acp_cmd));
                    }
                }
            }
            plan
        }
    };
    let launch_plan_object = launch_plan.as_object().cloned().unwrap_or_default();
    let has_launch_command = launch_plan_object
        .get("command")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty());
    /*
    CDXC:AgentLauncher 2026-09-25 WHY: Every agent session gxserver creates must have a command to launch, whether or not the client sends `requireLaunchCommand`. A commandless row can never start: `startSessionProvider` declines it, so every attach surfaced as "gxserver did not confirm the zmx provider exists" (`ghostex create-agent hermes` resolved no command because the built-in id is `hermes-agent`). This supersedes the 2026-06-24 opt-in guard, which only remote GPUI starts, drafts, automations and board work set.
    */
    if !has_launch_command {
        return Err(DomainStateError::bad_request(format!(
            "Ghostex has no launch command for agent \"{agent_id}\", so it did not create the session. Use a built-in agent id (for example claude, codex or hermes-agent) or one configured for this project."
        )));
    }
    /*
    CDXC:SessionStatus 2026-10-18 WHY: Every new session starts idle, including one whose runtime settings carry a `firstUserMessage`: no local launch puts that prompt on its command line, the chat queue's startup send types it once the input box is up, and the agent's own hooks report working when the turn starts. Starting such a session "working" (the 2026-09-27 rule this supersedes) held that same startup send forever on an agent that reports nothing before its first turn, so Send Bug / Feedback's Start Agent never delivered its brief to ZCode (GitHub #254). A box session starts idle too: agentbox passes the prompt on its own command line and its activity poller reports working once the agent's screen shows it (see agentbox/activity.rs).
    */
    let agent_activity = if runtime_settings.get("agentActivity").is_some() {
        normalize_agent_activity_value(runtime_settings.get("agentActivity"), "idle")
    } else {
        default_activity(Some(&session_agent_id), None)
    };
    runtime_settings.insert("agentActivity".to_string(), agent_activity);
    runtime_settings.insert(
        "agentCommand".to_string(),
        Value::String(
            launch_plan_object
                .get("agentCommand")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        ),
    );
    runtime_settings.insert(
        "launchAgentId".to_string(),
        Value::String(session_agent_id.clone()),
    );
    if let Some(first_user_message) = launch_plan_object
        .get("firstUserMessage")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        runtime_settings.insert(
            "firstUserMessage".to_string(),
            Value::String(first_user_message.to_string()),
        );
    }
    /*
    CDXC:Drafts 2026-08-20:
    Arm the draft here, at creation, so only sessions that were created with one
    can ever consume it. A draft that is missing or blank leaves no marker and
    no key behind.
    */
    match runtime_settings
        .get(FIRST_USER_INPUT_DRAFT_KEY)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
    {
        Some(draft) => {
            runtime_settings.insert(FIRST_USER_INPUT_DRAFT_KEY.to_string(), Value::String(draft));
            runtime_settings.insert(
                FIRST_USER_INPUT_DRAFT_STATUS_KEY.to_string(),
                json!("pending"),
            );
        }
        None => {
            runtime_settings.remove(FIRST_USER_INPUT_DRAFT_KEY);
            runtime_settings.remove(FIRST_USER_INPUT_DRAFT_STATUS_KEY);
        }
    }
    /*
    CDXC:Drafts 2026-08-28:
    Arm the draft marker in the same place the first-input draft above is armed,
    and for the same reason: only a session created as a draft can ever be one.
    See `agents/drafts.rs` for what the marker means and where it is removed.
    */
    apply_draft_session_create_param(params, &mut runtime_settings);
    crate::empty_session_cleanup::apply_new_session_marker(params, &mut runtime_settings);

    let mut runtime_relevant = Map::new();
    if let Some(deadline_at) = launch_plan_object
        .get("delayedSend")
        .and_then(Value::as_object)
        .and_then(|delayed| delayed.get("deadlineAt"))
        .and_then(Value::as_str)
    {
        runtime_relevant.insert(
            "delayedSendDeadlineAt".to_string(),
            Value::String(deadline_at.to_string()),
        );
    }
    runtime_relevant.insert(
        "queueProviderStartupText".to_string(),
        Value::Bool(
            launch_plan_object
                .get("startupTextDisposition")
                .and_then(Value::as_str)
                == Some("queueAfterTerminalReady"),
        ),
    );
    if let Some(agent_icon) = agent_icon {
        launch_settings.insert("icon".to_string(), Value::String(agent_icon));
    }
    launch_settings.insert("agentLaunchPlan".to_string(), launch_plan);
    launch_settings.insert(
        "runtimeRelevant".to_string(),
        Value::Object(runtime_relevant),
    );

    let mut normalized = params.clone();
    normalized.insert("agentId".to_string(), Value::String(session_agent_id));
    normalized.insert("kind".to_string(), Value::String("agent".to_string()));
    normalized.insert("launchSettings".to_string(), Value::Object(launch_settings));
    normalized.insert(
        "projectId".to_string(),
        Value::String(project_id.to_string()),
    );
    normalized
        .entry("lifecycleState".to_string())
        .or_insert_with(|| Value::String("running".to_string()));
    if read_text(&normalized, "title").is_none() {
        let default_title =
            project_agent_session_default_title(project, &Value::Object(normalized.clone()));
        normalized.insert("title".to_string(), Value::String(default_title));
        /*
        CDXC:SessionTitles 2026-09-09 WHY:
        Custom-agent defaults previously used configured names such as "Claude 71 Session", which the first-prompt auto-title gates mistook for user-chosen titles.
        Stamp every launcher default as a placeholder so auto-naming depends on its source rather than a list of display names.
        */
        if runtime_settings
            .get("titleSource")
            .and_then(Value::as_str)
            .is_none_or(|value| value.trim().is_empty())
        {
            runtime_settings.insert(
                "titleSource".to_string(),
                Value::String("placeholder".to_string()),
            );
        }
    }
    normalized.insert(
        "runtimeSettings".to_string(),
        Value::Object(runtime_settings),
    );
    Ok(normalized)
}

/// CDXC:SessionTitles 2026-09-09 DECISION:
/// User: empty Claude/Codex sessions show "∗ Claude Session" / "∗ Codex Session", never the custom agent name or ID created for an account.
/// Identity updates used the custom configuration ID as a display name and overwrote the launcher's placeholder title.
/// SEE-ALSO: agents/identity/, agents/session_state_ingest.rs, agents/drafts.rs, presentation/session_attributes.rs.
pub(crate) fn project_agent_session_default_title(project: &Value, session: &Value) -> String {
    let agent_id = read_text_value(session, "agentId");
    let family = session_agent_family_id(project, session);
    if matches!(family.as_deref(), Some("claude" | "codex")) {
        return create_agent_session_default_title(None, family.as_deref());
    }
    let agent_config = resolve_project_agent_config(
        project,
        agent_id.as_deref().unwrap_or_default(),
        Some(&object_field(session, "launchSettings")),
    );
    // A custom agent this project has no copy of is named by its CLI family, never by its raw id.
    // Neon Hub's own name comes before OpenCode's.
    let name = read_text_from_map(&agent_config, "name").or_else(|| {
        agent_id
            .as_deref()
            .and_then(default_agent_session_title_name)
            .or_else(|| family.as_deref().and_then(default_agent_session_title_name))
            .map(str::to_string)
    });
    create_agent_session_default_title(name.as_deref(), agent_id.as_deref())
}

/// The folder an Empryo create starts in: the requested `cwd`, else the project's.
fn empryo_cwd(
    params: &Map<String, Value>,
    project: &Value,
) -> Result<std::path::PathBuf, DomainStateError> {
    read_text(params, "cwd")
        .or_else(|| read_text_value(project, "path"))
        .map(std::path::PathBuf::from)
        .ok_or_else(|| {
            DomainStateError::bad_request("The project has no folder to start Empryo in.")
        })
}

/// CDXC:AgentProviders 2026-10-06 DECISION:
/// User: "yes, Ghostex chooses Pi's model and thinking level at launch, like Claude and Codex." This extends the 2026-09-17 decision (an agent spawning another agent sets that worker's model and effort for the session only, and a resumed worker keeps them) from Claude and Codex to Pi, whose model is `provider/id` (`--model`) and whose effort is its thinking level (`--thinking`).
/// Typing `/model` or `/effort` into Claude Code saves the choice as the default for every new session, so the choice travels as launch flags instead.
/// The flags live in the session's saved base command, which resume, fork and account wrapping all rebuild from.
/// Sven extended it to Empryo on 2026-10-06 (Empryo harness spec). Empryo's terminal app ignores launch flags, so the model goes into a session folder Ghostex seeds and launches with `--session`, and the effort is typed with `/effort` once Empryo is up; neither changes Empryo's default. A resume keeps the model (it reopens that tab), but Empryo 3.9.0-beta drops a tab's effort when it resumes it (seen 2026-10-06), so the effort lasts until the session restarts (session_chat_empryo_launch_selection.rs).
/// Antigravity CLI joined on 2026-10-13 (user: port the launch flags after checking agy still accepts `--effort`): agy 1.2.14 takes `--model <id>` and `--effort low|medium|high|max` for that CLI session only.
/// On 2026-11-01 the user approved every other agent whose installed CLI has the flags, so a coordinator on any agent can start threads on its own model and effort (server/src/coordinators/playbook.md): OMP 18.13.2 (`--model`, `--thinking`), Copilot 1.0.103 (`--model`, `--reasoning-effort`), Grok Build 1.0.70 (`--model`, `--reasoning-effort`) and Hermes Agent 0.22.5 (`--model`, `--reasoning`) take both. DeepSeek Harness 0.17.0 and OpenCode 2.1.4 (the build `with_opencode2` launches; 1.19.4's `-m` is gone from its terminal app, only `opencode run` takes one) have no interactive model flag and stay refused, except an OpenCode coordinator and (since 2026-11-25, GitHub #747) a coordinator's OpenCode thread, whose model arrives as a `/model` line.
/// SEE-ALSO: server/src/ghostex_cli/actions/create.rs (create-agent), server/src/ghostex_cli/board.rs and server/src/board_start_work.rs (board start-work).
fn apply_requested_agent_model(
    project: &Value,
    agent_id: &str,
    agent_config: &Map<String, Value>,
    launch_settings: &Map<String, Value>,
    params: &Map<String, Value>,
    command: Option<String>,
    runtime_settings: &mut Map<String, Value>,
) -> Result<(Option<String>, Option<String>), DomainStateError> {
    let model = requested_agent_model_option(params, "agentModel")?;
    let effort = requested_agent_model_option(params, "agentEffort")?;
    if model.is_none() && effort.is_none() {
        return Ok((command, None));
    }
    // Its cloud start takes the model (claude_cloud/create.rs); whether one takes an effort is not
    // known, so that is refused rather than dropped.
    if agent_id == crate::claude_cloud::CLAUDE_CLOUD_AGENT_ID {
        return match effort {
            Some(_) => Err(DomainStateError::bad_request(
                "A Claude cloud session takes a model, but no effort choice.",
            )),
            None => Ok((command, None)),
        };
    }
    let family = resume_agent_family_id(Some(agent_id.to_string()), agent_config, launch_settings)
        .filter(|family| {
            matches!(
                family.as_str(),
                "claude"
                    | "codex"
                    | "pi"
                    | "omp"
                    | "copilot"
                    | "grok"
                    | "hermes-agent"
                    | "zcode"
                    | "empryo"
                    | "antigravity"
                    | "opencode"
                    | "muse"
            )
        })
        .ok_or_else(|| {
            DomainStateError::bad_request(
                "A launch model or effort can only be set for Claude, Codex, Pi, OMP, Copilot, Grok Build, Hermes Agent, Empryo, Muse Code and Antigravity agents; ZCode only a coordinator's or its thread's model, and OpenCode only a coordinator's or its thread's model and variant.",
            )
        })?;
    if family == "empryo" {
        use crate::session_chat_empryo_launch_selection as launch;
        let model = launch::empryo_launch_model(model.as_deref())?;
        let session_id = launch::seed_empryo_launch_session(
            &empryo_cwd(params, project)?,
            Some(model),
            runtime_settings,
        )?;
        if let Some(effort) = effort.as_deref() {
            launch::record_empryo_launch_effort(runtime_settings, model, effort);
        }
        // Only the launch plan's command names the seeded session (as Pi's `--session-id`), so
        // the saved base command that resume and fork rebuild from stays plain.
        return Ok((command, Some(session_id)));
    }
    if family == "zcode" {
        // CDXC:Coordinators 2026-12-16 WHY:
        // ZCode has no launch model flag, so a coordinator create's chosen model reaches the
        // session as a `/model` line the create flow queues before the first request, and since
        // GitHub #1698 a coordinator's ZCode thread gets the same line ahead of its brief from
        // `start-thread` (ghostex_cli/coordinator/threads.rs). Other
        // creates have no such delivery and stay refused rather than silently dropped, and ZCode
        // takes no effort choice at all. Supersedes the 2026-10-04 refusal of every thread model.
        if effort.is_some() {
            return Err(DomainStateError::bad_request(
                "ZCode agents take no effort choice.",
            ));
        }
        let coordinator_thread = params
            .get(super::codex_lean::COORDINATOR_THREAD_KEY)
            .and_then(Value::as_bool)
            == Some(true);
        if !coordinator_thread && crate::coordinators::coordinator_create_request(params)?.is_none()
        {
            return Err(DomainStateError::bad_request(
                "A ZCode session keeps its configured model; only a coordinator's model, or its thread's, can be set.",
            ));
        }
        return Ok((command, None));
    }
    if family == "opencode" {
        // CDXC:Coordinators 2026-11-02 WHY:
        // OpenCode 2's terminal app has no launch model flag, so a coordinator create's model and
        // variant reach the session as a deferred session-only model pick the create flow queues
        // before the first message (`start_orchestrator_role`; since GitHub #1845 instead of a
        // `/model` line, `coordinators::coordinator_model_selection`), applied through OpenCode's
        // server like the chat's model pill.
        // CDXC:Coordinators 2026-11-25 DECISION:
        // GitHub #747: `coordinator start-thread --agent opencode --model provider/model
        // [--effort <variant>]` was refused, so research threads started on OpenCode's saved
        // default, which any click in a model picker changes. `start-thread` now queues the same
        // model pick ahead of the brief (ghostex_cli/coordinator/threads.rs), applied with
        // scope session, so OpenCode's saved default never changes. Other creates (create-agent,
        // board start-work, automations) have no such delivery and stay refused.
        let coordinator_thread = params
            .get(super::codex_lean::COORDINATOR_THREAD_KEY)
            .and_then(Value::as_bool)
            == Some(true);
        if !coordinator_thread && crate::coordinators::coordinator_create_request(params)?.is_none()
        {
            return Err(DomainStateError::bad_request(
                "An OpenCode session keeps its configured model; only a coordinator's model and variant, or its thread's, can be set.",
            ));
        }
        let Some(model) = model.as_deref() else {
            return Err(DomainStateError::bad_request(
                "An OpenCode effort is a variant of the chosen model, so pick the model too.",
            ));
        };
        if !model
            .split_once('/')
            .is_some_and(|(provider, name)| !provider.is_empty() && !name.is_empty())
            || model.split_whitespace().nth(1).is_some()
            || effort
                .as_deref()
                .is_some_and(|effort| effort.split_whitespace().nth(1).is_some())
        {
            return Err(DomainStateError::bad_request(
                "An OpenCode model is provider/model, such as openai/gpt-6.1-terra, and its effort one of that model's variants.",
            ));
        }
        if !ghostex_gx_protocol::agent_presets::agent_offers_model(agent_id, model) {
            return Err(DomainStateError::bad_request(format!(
                "Neon Hub runs the models of Neon's AI Gateway, such as {}. Start \"{model}\" on OpenCode instead.",
                ghostex_gx_protocol::agent_presets::NEON_HUB_DEFAULT_MODEL
            )));
        }
        return Ok((command, None));
    }
    if family == "pi"
        && effort
            .as_deref()
            .is_some_and(|effort| !crate::session_chat_pi_models::is_pi_thinking_level(effort))
    {
        return Err(DomainStateError::bad_request(
            "A Pi effort is its thinking level: off, minimal, low, medium, high, xhigh or max.",
        ));
    }
    if let (Some(effort), Some((name, levels))) = (effort.as_deref(), launch_effort_levels(&family))
    {
        if !levels.contains(&effort) {
            return Err(DomainStateError::bad_request(format!(
                "A {name} effort is one of: {}.",
                levels.join(", ")
            )));
        }
    }
    let base = command
        .or_else(|| default_agent_command(&family).map(str::to_string))
        .unwrap_or_else(|| family.clone());
    with_agent_model_options(&base, &family, model.as_deref(), effort.as_deref())
        .map(|command| (Some(command), None))
}

/// Checks a launch model and effort for `agent_id` the way a create that names them would, without
/// starting or seeding anything, so a saved choice (an automation's, GitHub #662) is refused when it
/// is saved rather than first when it runs unattended.
pub(crate) fn check_requested_agent_model(
    db: &Connection,
    project: &Value,
    agent_id: &str,
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<(), DomainStateError> {
    let mut params = Map::new();
    for (key, value) in [("agentModel", model), ("agentEffort", effort)] {
        if let Some(value) = value {
            params.insert(key.to_string(), Value::String(value.to_string()));
        }
    }
    let model = requested_agent_model_option(&params, "agentModel")?;
    let effort = requested_agent_model_option(&params, "agentEffort")?;
    if model.is_none() && effort.is_none() {
        return Ok(());
    }
    let global_agents_project = project_with_global_agent_list(db, project);
    let project = global_agents_project.as_ref().unwrap_or(project);
    let agent_config = resolve_project_agent_config(project, agent_id, None);
    let family = resume_agent_family_id(Some(agent_id.to_string()), &agent_config, &Map::new());
    // Empryo's launch seeds a session folder, so only its model's shape is checked here.
    if family.as_deref() == Some("empryo") {
        return crate::session_chat_empryo_launch_selection::empryo_launch_model(model.as_deref())
            .map(|_| ());
    }
    if let (Some(model), Some(family)) = (model.as_deref(), family.as_deref()) {
        refuse_model_outside_picker(
            crate::agent_model_pins::default_key(agent_id, family),
            model,
        )?;
    }
    let command = read_text_from_map(&agent_config, "command");
    apply_requested_agent_model(
        project,
        agent_id,
        &agent_config,
        &Map::new(),
        &params,
        command,
        &mut Map::new(),
    )
    .map(|_| ())
}

/// CDXC:Automations 2026-11-18 WHY:
/// GitHub #669: `ghostex automation-save` stored a model the agent does not have, so the automation
/// failed first when it ran unattended. A saved model must be one the chat's model picker offers
/// for the agent (the effective catalog: the published lineup, or the one the agent's CLI printed);
/// a Claude alias whose 1M row the picker lists (`opus` for `opus[1m]`) is its 200K twin and passes.
/// An agent the catalog lists no models for (Pi, OMP, Copilot, Hermes) keeps its CLI's own check.
fn refuse_model_outside_picker(family: &str, model: &str) -> Result<(), DomainStateError> {
    let Some(agent) = crate::agent_model_catalog::catalog_agent(family) else {
        return Ok(());
    };
    let rows = agent
        .get("models")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let value = |row: &Value| row.get("value").and_then(Value::as_str).map(str::to_string);
    let values: Vec<String> = rows.iter().filter_map(value).collect();
    if values.is_empty()
        || values
            .iter()
            .any(|value| value == model || (family == "claude" && *value == format!("{model}[1m]")))
    {
        return Ok(());
    }
    let name = agent.get("name").and_then(Value::as_str).unwrap_or(family);
    let offered = rows
        .iter()
        .filter_map(|row| {
            let value = value(row)?;
            Some(match row.get("label").and_then(Value::as_str) {
                Some(label) if label != value => format!("{value} ({label})"),
                _ => value,
            })
        })
        .collect::<Vec<_>>()
        .join(", ");
    Err(DomainStateError::bad_request(format!(
        "{name} has no model \"{model}\", so nothing was saved. It takes: {offered}."
    )))
}

/// The effort levels a family's CLI lists for its launch effort flag, so a typo is refused here
/// instead of the CLI exiting to the shell. Grok Build lists none, so its value goes through.
fn launch_effort_levels(family: &str) -> Option<(&'static str, &'static [&'static str])> {
    match family {
        "omp" => Some((
            "OMP",
            &[
                "off", "minimal", "low", "medium", "high", "xhigh", "max", "auto",
            ],
        )),
        "copilot" => Some((
            "Copilot",
            &["none", "minimal", "low", "medium", "high", "xhigh", "max"],
        )),
        "hermes-agent" => Some((
            "Hermes Agent",
            &[
                "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
            ],
        )),
        _ => None,
    }
}

/// A new session starts on its explicit per-agent Settings choice (`agentDefaultModels`), else the
/// model the user last chose in chat (`launch_default`), else the concrete newest default from the
/// agent's reported model list (Opus for Claude, Sol for Codex, Neon for Antigravity, etc.). A
/// model the create names, or one the configured command already pins, stays this session's own
/// choice.
#[allow(clippy::too_many_arguments)]
fn pin_remembered_agent_model(
    agent_id: &str,
    agent_config: &Map<String, Value>,
    launch_settings: &Map<String, Value>,
    settings: &Map<String, Value>,
    params: &Map<String, Value>,
    command: Option<String>,
    runtime_settings: &mut Map<String, Value>,
) -> Result<Option<String>, DomainStateError> {
    use crate::agent_model_pins::{
        default_key, pin_family, resolve_launch_default, session_marker, ModelPin, ORIGIN_DEFAULT,
        ORIGIN_LEARN, ORIGIN_SESSION, SESSION_PIN_KEY,
    };
    let Some(family) =
        resume_agent_family_id(Some(agent_id.to_string()), agent_config, launch_settings)
            .as_deref()
            .and_then(pin_family)
    else {
        return Ok(command);
    };
    let requested_model = requested_agent_model_option(params, "agentModel")?;
    let requested_effort = requested_agent_model_option(params, "agentEffort")?;
    let base = command
        .clone()
        .or_else(|| default_agent_command(family).map(str::to_string))
        .unwrap_or_else(|| family.to_string());
    // A custom agent that runs its own Command starts on the model that command picks
    // (acp/custom_command.rs, GitHub #1091), unless the start asks for one. Its marker is a
    // session one, never "learn": its profile's model must not become built-in OMP's default.
    if requested_model.is_none()
        && requested_effort.is_none()
        && agent_id.starts_with("custom-")
        && read_text_from_map(agent_config, "command")
            .is_some_and(|saved| crate::acp::custom_command::runs_own_command(family, &saved))
    {
        runtime_settings.insert(
            SESSION_PIN_KEY.to_string(),
            session_marker(ORIGIN_SESSION, None),
        );
        return Ok(command);
    }
    if requested_model.is_some() || requested_effort.is_some() || command_names_model(&base, family)
    {
        let requested = requested_model.map(|model| ModelPin {
            model,
            effort: requested_effort,
            ..ModelPin::default()
        });
        runtime_settings.insert(
            SESSION_PIN_KEY.to_string(),
            session_marker(ORIGIN_SESSION, requested.as_ref()),
        );
        return Ok(command);
    }
    // OpenCode's terminal app has no launch model option: its command stays as it is, and the
    // marker carries the start model, which a Native start hands its host and a Terminal-based
    // start gets as a `/model` line ahead of its first message
    // (`session_chat_opencode::start_model_line`).
    if family == "opencode" {
        let marker = match resolve_launch_default(default_key(agent_id, family), Some(settings)) {
            Some(pin) => session_marker(ORIGIN_DEFAULT, Some(&pin)),
            None => session_marker(ORIGIN_LEARN, None),
        };
        runtime_settings.insert(SESSION_PIN_KEY.to_string(), marker);
        return Ok(command);
    }
    let pinned = crate::agent_model_pins::launch_default_and_saved_pick(family, Some(settings))
        .and_then(|(pin, followed_from)| {
            let effort = pin.effort.as_deref();
            with_agent_model_options(&base, family, Some(&pin.model), effort)
                .ok()
                .map(|command| (command, pin, followed_from))
        });
    Ok(match pinned {
        Some((pinned_command, pin, followed_from)) => {
            runtime_settings.insert(
                SESSION_PIN_KEY.to_string(),
                session_marker(ORIGIN_DEFAULT, Some(&pin)),
            );
            if let Some(saved) = followed_from {
                crate::agent_model_follow::mark_followed(runtime_settings, saved);
            }
            Some(pinned_command)
        }
        None => {
            runtime_settings.insert(
                SESSION_PIN_KEY.to_string(),
                session_marker(ORIGIN_LEARN, None),
            );
            command
        }
    })
}

/// CDXC:MarkedHandovers 2026-10-11 WHY:
/// A thread always marks its handovers, so `ghostex orchestrator start-thread` creates it with `markedHandovers`, and the note is saved in its base command beside the model flags, like an orchestrator's role, so resume, fork and account wrapping keep it whatever the setting says. ZCode threads get it from the SessionStart hook instead (activity.rs).
fn apply_thread_marked_handovers(
    agent_id: &str,
    agent_config: &Map<String, Value>,
    launch_settings: &Map<String, Value>,
    params: &Map<String, Value>,
    command: Option<String>,
) -> Option<String> {
    if params.get("markedHandovers").and_then(Value::as_bool) != Some(true) {
        return command;
    }
    let Some(family) =
        resume_agent_family_id(Some(agent_id.to_string()), agent_config, launch_settings)
            .filter(|family| matches!(family.as_str(), "claude" | "codex"))
    else {
        return command;
    };
    let base = command
        .or_else(|| default_agent_command(&family).map(str::to_string))
        .unwrap_or_else(|| family.clone());
    Some(with_thread_marked_handovers(&family, &base))
}

/// CDXC:AgentLauncher 2026-10-17 WHY:
/// The agent list is one global list (the sidebar reads it from the first project that has one, and an agent edit writes it to every project), but a project added after the last agent edit keeps an empty copy. The New session menu offered a custom agent there and worked only because it sends the command along; an id-only start (`ghostex create-agent`, board work, automations) failed with "no launch command", and the row was titled with the raw custom id. A project with no agent list of its own launches from the global one.
/// SEE-ALSO: server/src/sidebar_hud/buttons.rs (`sidebar_agent_state_from_projects`), server/src/sidebar_hud/mutations.rs.
pub(crate) fn project_with_global_agent_list(db: &Connection, project: &Value) -> Option<Value> {
    let non_empty = |value: &Value| value.as_array().is_some_and(|items| !items.is_empty());
    if project_has_own_agent_list(project) {
        return None;
    }
    let mut statement = db
        .prepare(
            "SELECT customAgentsJson, customAgentOrderJson FROM projects ORDER BY updatedAt DESC, projectId ASC",
        )
        .ok()?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .ok()?;
    for (agents, order) in rows.flatten() {
        let agents = serde_json::from_str::<Value>(&agents).unwrap_or_else(|_| json!([]));
        let order = serde_json::from_str::<Value>(&order).unwrap_or_else(|_| json!([]));
        if non_empty(&agents) || non_empty(&order) {
            let mut project = project.clone();
            let fields = project.as_object_mut()?;
            fields.insert("customAgents".to_string(), agents);
            fields.insert("customAgentOrder".to_string(), order);
            return Some(project);
        }
    }
    None
}

fn project_has_own_agent_list(project: &Value) -> bool {
    ["customAgents", "customAgentOrder"].iter().any(|key| {
        project
            .get(*key)
            .and_then(Value::as_array)
            .is_some_and(|items| !items.is_empty())
    })
}

/// [`project_with_global_agent_list`] for a caller that holds no database connection (the resume
/// plan); the database is opened only for a project with an empty agent list.
pub(crate) fn project_with_global_agent_list_from_state(project: &Value) -> Option<Value> {
    if cfg!(test) || project_has_own_agent_list(project) {
        return None;
    }
    let paths = crate::paths::get_gxserver_paths(None);
    let db = crate::storage::open_gxserver_database(&paths).ok()?;
    project_with_global_agent_list(&db, project)
}

pub(crate) fn create_agent_session_default_title(
    agent_name: Option<&str>,
    agent_id: Option<&str>,
) -> String {
    let title_name = normalize_agent_session_title_name(agent_name)
        .or_else(|| {
            default_agent_session_title_name(agent_id.unwrap_or_default()).map(str::to_string)
        })
        .or_else(|| normalize_agent_session_title_name(agent_id));
    title_name
        .map(|name| format!("{name} Session"))
        .unwrap_or_else(|| "Terminal Session".to_string())
}

pub(crate) fn normalize_agent_session_title_name(value: Option<&str>) -> Option<String> {
    let normalized = value?
        .split_whitespace()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    (!normalized.is_empty()).then_some(normalized)
}

pub(crate) fn default_agent_session_title_name(agent_id: &str) -> Option<&'static str> {
    match agent_id.trim().to_ascii_lowercase().as_str() {
        "amp" => Some("Amp CLI"),
        "antigravity" => Some("Antigravity"),
        "claude" => Some("Claude"),
        "codebuddy" => Some("CodeBuddy"),
        "codex" => Some("Codex"),
        "command-code" => Some("Command Code"),
        "copilot" => Some("Copilot"),
        "mastra" => Some("Mastra Code"),
        "devin" => Some("Devin"),
        "droid" => Some("Factory Droid"),
        "dsh" => Some("DeepSeek Harness"),
        "empryo" => Some("Empryo"),
        "freebuff" => Some("Freebuff"),
        "grok" => Some("Grok Build"),
        "hermes-agent" => Some("Hermes Agent"),
        "kimi" => Some("Kimi Code"),
        "kiro" => Some("Kiro"),
        "fx" => Some("fx"),
        "muse" => Some("Muse Code"),
        "neon-hub" => Some(ghostex_gx_protocol::agent_presets::NEON_HUB_NAME),
        "omp" => Some("OMP"),
        "openclaude" => Some("OpenClaude"),
        "opencode" => Some("OpenCode"),
        "pi" => Some("Pi"),
        "qoder" => Some("Qoder"),
        "rovodev" => Some("Rovo Dev"),
        _ => None,
    }
}

pub(crate) struct AgentLaunchInput {
    pub(crate) full_gbot: bool,
    pub(crate) accept_all_mode: Option<String>,
    /// The mode the agent or this launch names itself, unless something above it decides
    /// (`permission_level::own_mode`).
    pub(crate) own_mode: Option<String>,
    pub(crate) agent_id: String,
    pub(crate) command: Option<String>,
    pub(crate) delayed_send_deadline_at: Option<String>,
    pub(crate) first_user_message: Option<String>,
    pub(crate) global_accept_all_enabled: bool,
    pub(crate) icon: Option<String>,
    /// The project's extra folders (extra_folders.rs), behind the agent's own flag.
    pub(crate) extra_folders: Vec<String>,
    /// Autopilot's supervisor: no Ghostex note, reply format or workspace instructions
    /// (`with_launch_notes_for_workspace`), which tell a chat how to ask the user.
    pub(crate) without_notes: bool,
}

/// Attach the workspace instructions to the launch command when available.
pub(crate) fn build_session_launch_plan_for_workspace(
    input: AgentLaunchInput,
    coordinator: bool,
    workspace: Option<&WorkspaceNoteContext>,
) -> Value {
    let base_command = input
        .command
        .or_else(|| default_agent_command(&input.agent_id).map(str::to_string))
        .unwrap_or_default();
    // Only this run's command: the base stays as saved, for resume, fork and account wrapping.
    let command = resolve_session_launch_command_for_workspace(
        &input.agent_id,
        &with_own_mode(
            &base_command,
            &input.agent_id,
            input.icon.as_deref(),
            input.own_mode.as_deref(),
        ),
        input.accept_all_mode.as_deref(),
        input.global_accept_all_enabled,
        input.icon.as_deref(),
        input.full_gbot,
        coordinator,
        workspace,
        &input.extra_folders,
        input.without_notes,
    );
    let mut plan = Map::new();
    plan.insert("agentCommand".to_string(), Value::String(base_command));
    plan.insert("command".to_string(), Value::String(command.clone()));
    if let Some(deadline) = input.delayed_send_deadline_at {
        plan.insert(
            "delayedSend".to_string(),
            json!({ "deadlineAt": deadline, "disposition": "scheduled" }),
        );
    }
    if let Some(message) = input.first_user_message {
        plan.insert("firstUserMessage".to_string(), Value::String(message));
    }
    plan.insert(
        "startupText".to_string(),
        Value::String(if command.is_empty() {
            String::new()
        } else {
            as_atuin_ignored_shell_input(&command)
        }),
    );
    plan.insert(
        "startupTextDisposition".to_string(),
        Value::String(if command.is_empty() {
            "none".to_string()
        } else {
            "queueAfterTerminalReady".to_string()
        }),
    );
    Value::Object(plan)
}

/// The saved row of `agent_id` (a GBot's, or one of the project's agents), else the launch
/// settings of the request or the stored session when they name an `agentCommand`.
///
/// CDXC:Security 2026-11-30 WHY:
/// Launch settings are not a saved agent's row. A row's `command` is read before `agentCommand` by every reader of this config, while the checks on what a caller may pass read `agentCommand` only (acp/approval/session_params.rs `guard_create_session_params`), so a `command` in launch settings is dropped here: a request names its command as `agentCommand`, the one key every gate reads. No client sends `launchSettings.command` (the desktop, the web build, the phone from 11.2.1 on and the CLI send `agentCommand`). Every route passes this function: create, a worktree create, coordinator create and start-thread at launch, and resume, fork and an account switch with the stored settings. The guards also remove the key from a request, so it is not stored.
/// SEE-ALSO: server/src/acp/approval/session_params.rs (`guard_create_session_params`, `guard_update_session_params`, `agent_command_widens_reach`).
pub(crate) fn resolve_project_agent_config(
    project: &Value,
    agent_id: &str,
    launch_settings: Option<&Map<String, Value>>,
) -> Map<String, Value> {
    let normalized_agent_id = agent_id.trim().to_ascii_lowercase();
    if let Some(bot) = crate::bot_projects::bot_agent_config(project, agent_id) {
        return bot;
    }
    if let Some(agent) = saved_custom_agent(project, &normalized_agent_id) {
        return agent.clone();
    }
    // A saved local ACP command (acp/local_command.rs): its command stays in the store and the
    // host reads it there, so the session records only its id as the command.
    if let Some(saved) = crate::acp::local_command::find(&normalized_agent_id) {
        let mut config = Map::new();
        let family = crate::acp::local_command::family_for_id(&saved.id);
        config.insert("agentId".to_string(), Value::String(family.clone()));
        config.insert("name".to_string(), Value::String(saved.name));
        config.insert("command".to_string(), Value::String(family));
        return config;
    }
    // An agent that is not saved in Settings is described by the request's own launch settings.
    // Those are not a saved agent's row: the command they may name is `agentCommand`, which every
    // gate reads, and never `command`.
    launch_settings
        .filter(|settings| read_text_from_map(settings, "agentCommand").is_some())
        .cloned()
        .map(|mut settings| {
            settings.remove("command");
            settings
        })
        .unwrap_or_default()
}

/// The project's saved Settings agent `agent_id` (`customAgents`), never a request's own settings.
pub(crate) fn saved_custom_agent<'a>(
    project: &'a Value,
    agent_id: &str,
) -> Option<&'a Map<String, Value>> {
    let agent_id = agent_id.trim();
    project
        .get("customAgents")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(Value::as_object)
        .find(|agent| {
            agent
                .get("agentId")
                .and_then(Value::as_str)
                .is_some_and(|id| id.trim().eq_ignore_ascii_case(agent_id))
        })
}

/// The agent command a Native launch may read flags from: the saved agent's (`customAgents`) or
/// the request's `agentCommand`, which the create gate checks for callers that are not the user's
/// own devices; never a request's `launchSettings.command`, which no gate reads.
pub(crate) fn gated_owner_command(
    project: &Value,
    agent_id: &str,
    launch_settings: &Map<String, Value>,
) -> Option<String> {
    saved_custom_agent(project, agent_id)
        .and_then(|agent| read_text_from_map(agent, "command"))
        .or_else(|| read_text_from_map(launch_settings, "agentCommand"))
}

/// The custom agent whose own saved Command a Native launch of `family` runs, copied where the
/// host reads it (acp/custom_command.rs). With it: whether the chat's own mode is Ask for
/// everything (`AcpLaunchProfile::custom_agent_asks`).
pub(crate) fn native_custom_agent(
    project: &Value,
    agent_id: &str,
    family: &str,
    launch_settings: &Map<String, Value>,
) -> (Option<String>, bool) {
    let Some((id, command, agent)) = custom_agent_with_own_command(project, agent_id, family)
    else {
        return (None, false);
    };
    if let Err(error) = crate::acp::custom_command::sync(&id, &command) {
        eprintln!("[Native] Could not save the custom agent's command: {error}");
    }
    let asks = super::permission_level::native_mode_asks(&agent, launch_settings);
    (Some(id), asks)
}

/// The Command the host of a Native chat starts, with every switch typed into it: a custom agent's
/// own one (acp/custom_command.rs) or a saved ACP command (acp/local_command.rs). The most such a
/// chat may do: one whose own mode asks loses the switches that skip asking. None when the host
/// starts the agent's plain program.
pub(crate) fn native_own_command(project: &Value, agent_id: &str, family: &str) -> Option<String> {
    if !crate::acp::local_command::is_local_family(family) {
        return custom_agent_with_own_command(project, agent_id, family)
            .map(|(_, command, _)| command);
    }
    let global_agents_project = project_with_global_agent_list_from_state(project);
    let project = global_agents_project.as_ref().unwrap_or(project);
    saved_custom_agent(project, agent_id)
        .filter(|agent| {
            read_text_from_map(agent, "icon").is_some_and(|icon| icon.eq_ignore_ascii_case("acp"))
        })
        .and_then(|agent| read_text_from_map(agent, "command"))
        .or_else(|| crate::acp::local_command::find(family).map(|saved| saved.command))
}

/// The custom agent that runs its own saved Command in Native, with that Command and as it is
/// saved. Only the saved agent (`customAgents`) is read, never the request's `launchSettings`
/// (CDXC:AgentProviders 2026-11-30 below).
fn custom_agent_with_own_command(
    project: &Value,
    agent_id: &str,
    family: &str,
) -> Option<(String, String, Map<String, Value>)> {
    // A project added after the last agent edit launches from the global list (CDXC:AgentLauncher
    // 2026-10-17 below), so a fork or wake there still finds the agent.
    let global_agents_project = project_with_global_agent_list_from_state(project);
    let project = global_agents_project.as_ref().unwrap_or(project);
    let agent = saved_custom_agent(project, agent_id)?;
    let id = read_text_from_map(agent, "agentId")?;
    let command = read_text_from_map(agent, "command")?;
    if !crate::acp::custom_command::is_valid_custom_agent_id(&id)
        || !crate::acp::custom_command::runs_own_command(family, &command)
    {
        return None;
    }
    let agent = agent.clone();
    Some((id, command, agent))
}

/// Copies a saved Settings "Any ACP agent"'s command into the ACP store under its family before
/// it starts or wakes, so the host runs what Settings shows.
///
/// CDXC:AgentProviders 2026-11-30 WHY: Only the saved agent (`customAgents`) is read, never the request's `launchSettings`: a create from an agent's session token that named `icon: "acp"` and its own `command` for a saved agent's id replaced the user's saved command in the store, and every later start of that agent ran the agent's program (security review of PR #891, finding 1). Wakes copy it too, so a store entry changed behind Settings' back is put back before the host reads it.
pub(crate) fn sync_saved_acp_agent(project: &Value, agent_id: &str) {
    let Some(agent) = saved_custom_agent(project, agent_id) else {
        return;
    };
    if !read_text_from_map(agent, "icon").is_some_and(|icon| icon.eq_ignore_ascii_case("acp")) {
        return;
    }
    let (Some(family), Some(command)) = (
        crate::acp::local_command::family_for_custom_agent(agent_id),
        read_text_from_map(agent, "command"),
    ) else {
        return;
    };
    let name = read_text_from_map(agent, "name").unwrap_or_else(|| "ACP agent".to_string());
    if let Err(error) = crate::acp::local_command::sync_custom_agent(&family, &name, &command) {
        eprintln!("[Native] Could not save the ACP agent's command: {error}");
    }
}

/// CDXC:AgentProviders 2026-09-04 DECISION:
/// User: Agent approvals defaults to Ask first, so interactive Claude and Codex launches must not force permission-bypass flags unless the global or per-agent policy explicitly selects Run without asking.
/// SEE-ALSO: packages/shared/ghostex-settings/defaults.ts, packages/find/src/agent.rs, apps/history-cli/src/ui/resume.rs.
pub(crate) fn resolve_agent_launch_command(
    agent_id: &str,
    command: &str,
    accept_all_mode: Option<&str>,
    global_accept_all_enabled: bool,
    icon: Option<&str>,
) -> String {
    resolve_session_launch_command(
        agent_id,
        command,
        accept_all_mode,
        global_accept_all_enabled,
        icon,
        false,
    )
}

/// Whether a session's runtime settings mark it as a coordinator (`coordinatorRole`), whose launch
/// note takes no extension lines (marked_handovers.rs `with_launch_notes`).
pub(crate) fn session_is_coordinator(runtime_settings: &Map<String, Value>) -> bool {
    runtime_settings
        .get(crate::coordinators::COORDINATOR_ROLE_SETTING)
        .and_then(Value::as_str)
        .is_some_and(|role| !role.is_empty())
}

/// Whether this launch is a GBot chat whose GBot is below Full permissions (its approval level
/// writes `acceptAllMode: disabled`, gbots/session.rs `apply_approval`).
///
/// CDXC:GBots 2026-11-30 WHY: GBots on every agent (PR #918 review): a Terminal launch read the
/// agent row's own Run without asking before the launch's, so a GBot at Ask ran without asking on
/// a row set to it, or on a row that follows the global setting while that is on. Letting a GBot
/// do more than ask first is the user's alone (CDXC:GBots 2026-11-08 in gbots/endpoint.rs), so for
/// a GBot chat below Full its own level decides. Only "disabled" is taken from the launch first:
/// a GBot at Full on a row set to ask still asks.
pub(crate) fn gbot_asks_first(
    runtime_settings: &Map<String, Value>,
    launch_settings: &Map<String, Value>,
) -> bool {
    runtime_settings.contains_key(crate::gbots::CHAT_KEY)
        && read_text_from_map(launch_settings, "acceptAllMode").as_deref() == Some("disabled")
}

/// Refuses a GBot chat below Full whose agent command still runs without asking after Ghostex
/// took its own flags off: a flag written into the row's command that Ghostex can't remove for
/// that agent.
fn refuse_gbot_command_that_skips_asking(plan: &Value) -> Result<(), DomainStateError> {
    let command = plan
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if command_skips_asking(command) {
        return Err(DomainStateError::bad_request(GBOT_COMMAND_SKIPS_ASKING));
    }
    Ok(())
}

/// What a GBot below Full is told about an agent whose command runs without asking.
pub(crate) const GBOT_COMMAND_SKIPS_ASKING: &str = "This agent's command in Settings > Agents runs without asking, so it can't run a GBot that asks first. Take that option out of the command, or give the GBot Full permissions.";

/// The accept-all mode a GBot chat below Full launches and wakes with: nothing that skips asking
/// is added or kept, and no Auto mode for a hidden mode picker (CDXC:GBots 2026-11-30 at
/// `gbot_asks_first`).
pub(crate) const GBOT_ASKS_MODE: &str = "gbotAsks";

/// Why a Bot API chat doesn't start (or wake) where the sandbox step answers nothing.
pub(crate) const GBOT_API_CHAT_UNSANDBOXED: &str = "This Bot API chat didn't start: Ghostex can't keep it out of your secret folders on this agent. Run the GBot on Claude Code or Codex.";

/// Whether `command` carries a switch that stops its agent asking (`command_has_accept_all_flag`,
/// which knows every agent's switches, whatever row runs the command).
pub(crate) fn command_skips_asking(command: &str) -> bool {
    crate::acp::approval::command_has_accept_all_flag(command)
}

/// [`resolve_agent_launch_command`] for a session that may be a `coordinator`. `accept_all_mode`
/// is the launch's own mode here.
pub(crate) fn resolve_session_launch_command(
    agent_id: &str,
    command: &str,
    accept_all_mode: Option<&str>,
    global_accept_all_enabled: bool,
    icon: Option<&str>,
    coordinator: bool,
) -> String {
    resolve_session_launch_command_for_workspace(
        agent_id,
        &with_own_mode(command, agent_id, icon, accept_all_mode),
        accept_all_mode,
        global_accept_all_enabled,
        icon,
        false,
        coordinator,
        None,
        &[],
        false,
    )
}

/// [`resolve_session_launch_command`] with optional workspace context for workspace instructions.
pub(crate) fn resolve_session_launch_command_for_workspace(
    agent_id: &str,
    command: &str,
    accept_all_mode: Option<&str>,
    global_accept_all_enabled: bool,
    icon: Option<&str>,
    full_gbot: bool,
    coordinator: bool,
    workspace: Option<&WorkspaceNoteContext>,
    extra_folders: &[String],
    without_notes: bool,
) -> String {
    // A preset entry (Neon Hub) takes every launch step of the CLI it runs.
    let agent_id =
        ghostex_gx_protocol::agent_presets::preset_agent_family(agent_id).unwrap_or(agent_id);
    let is_auto = accept_all_mode == Some("auto");
    let gbot_asks = accept_all_mode == Some(GBOT_ASKS_MODE);
    let enabled = match accept_all_mode {
        Some("enabled") => true,
        Some("disabled") | Some("auto") | Some(GBOT_ASKS_MODE) => false,
        _ => global_accept_all_enabled,
    };
    let command = crate::agent_cli::opencode::with_opencode2(agent_id, icon, command);
    let command = apply_accept_all_spec(
        &command,
        agent_id,
        enabled,
        icon,
        accept_all_mode == Some("disabled") || is_auto || gbot_asks,
    );
    let command = if is_auto {
        apply_auto_permission_mode(&command, agent_id, icon)
    } else {
        command
    };
    let command = with_codex_no_daemon(agent_id, icon, &command);
    let command = super::extra_folders::with_extra_folders(agent_id, icon, &command, extra_folders);
    let command = if without_notes {
        command
    } else {
        with_launch_notes_for_workspace(agent_id, icon, &command, coordinator, workspace)
    };
    // A coordinator starts without its agent's own question tool or native subagent tools where
    // the agent can turn them off (CDXC:Coordinators 2026-12-03 & 2026-12-09 in
    // coordinators/question_ping.rs). Worker threads keep their subagents.
    let command = if coordinator {
        let family = default_agent_session_title_name(agent_id)
            .map(|_| agent_id.to_string())
            .or_else(|| icon.and_then(default_agent_icon_to_id).map(str::to_string))
            .or_else(|| infer_agent_id_from_command_executable(&command));
        crate::coordinators::coordinator_launch_tools_off(family.as_deref(), &command)
    } else {
        command
    };
    let command =
        crate::connectors::with_connector_tools(agent_id, icon, &command, full_gbot && enabled);
    // Last, so the steps above still read the program's own name (agent_cli/launch_path.rs).
    let command = crate::agent_cli::launch_path::with_reachable_program(&command);
    #[cfg(windows)]
    let command = native_cli_command(&command);
    command
}

/// CDXC:AgentProviders 2026-09-28 WHY:
/// PowerShell picks an agent's .ps1 shim before its vendor-supplied .cmd launcher, which fails under the default Restricted policy. Resolve known bare agent commands before adding launch or resume wrappers so both paths use the native launcher selected by CLI discovery, preserving custom shell commands and arguments.
#[cfg(windows)]
fn native_cli_command(command: &str) -> String {
    // Unit tests assert exact commands, which must not depend on the CLIs installed on the machine.
    if cfg!(test) {
        return command.to_string();
    }
    let command = crate::agent_cli::launch_path::rewrite_program(command, |binary| {
        if !crate::agent_cli::catalog::CATALOG
            .iter()
            .any(|agent| agent.binary == binary)
        {
            return None;
        }
        let path = crate::platform::live_path::find(binary, &[])?;
        let extension = path.extension().and_then(|extension| extension.to_str())?;
        (extension.eq_ignore_ascii_case("cmd") || extension.eq_ignore_ascii_case("bat"))
            .then(|| format!("{binary}.{extension}"))
    });
    crate::agent_cli::launch_path::with_batch_native_args(&command)
}

/// Validate supplied launch options before an empty or non-string value can be mistaken for an omitted option.
pub(crate) fn requested_agent_model_option(
    params: &Map<String, Value>,
    key: &str,
) -> Result<Option<String>, DomainStateError> {
    let value = match params.get(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => value.trim(),
        _ => {
            return Err(DomainStateError::bad_request(format!(
                "{key} needs a non-empty string value."
            )));
        }
    };
    // `@` names a pinned model version in some Pi providers (`vertex/<model>@<date>`); a value
    // with it is shell-quoted when the launch command is built.
    if value.len() > 160
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._[]():/@".contains(&byte))
    {
        return Err(DomainStateError::bad_request(format!(
            "\"{value}\" is not a valid model or effort."
        )));
    }
    Ok(Some(value.to_string()))
}

#[cfg(test)]
mod launch_choice_tests {
    use super::*;

    fn launch(
        agent_id: &str,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Result<Option<String>, String> {
        let mut params = Map::new();
        if let Some(model) = model {
            params.insert("agentModel".to_string(), Value::String(model.to_string()));
        }
        if let Some(effort) = effort {
            params.insert("agentEffort".to_string(), Value::String(effort.to_string()));
        }
        apply_requested_agent_model(
            &Value::Null,
            agent_id,
            &Map::new(),
            &Map::new(),
            &params,
            None,
            &mut Map::new(),
        )
        .map(|(command, _)| command)
        .map_err(|error| error.to_string())
    }

    #[test]
    fn every_agent_with_launch_flags_takes_the_model_and_effort() {
        assert_eq!(
            launch("omp", Some("anthropic/claude-opus-5-5"), Some("high"))
                .unwrap()
                .as_deref(),
            Some("omp --model anthropic/claude-opus-5-5 --thinking high")
        );
        assert_eq!(
            launch("copilot", Some("claude-opus-5.5"), Some("high"))
                .unwrap()
                .as_deref(),
            Some("copilot --model claude-opus-5.5 --reasoning-effort high")
        );
        assert_eq!(
            launch("grok", Some("grok-build"), Some("medium"))
                .unwrap()
                .as_deref(),
            Some("grok --model grok-build --reasoning-effort medium")
        );
        assert_eq!(
            launch(
                "hermes-agent",
                Some("anthropic/claude-sonnet-4.6"),
                Some("high")
            )
            .unwrap()
            .as_deref(),
            Some("hermes --model anthropic/claude-sonnet-4.6 --reasoning high")
        );
    }

    #[test]
    fn invalid_launch_models_and_efforts_are_refused() {
        assert!(launch("opencode", Some("opencode/big-pickle"), None)
            .unwrap_err()
            .contains("An OpenCode session keeps its configured model"));
        assert!(launch("dsh", Some("deepseek-v4"), None)
            .unwrap_err()
            .contains("A launch model or effort can only be set"));
        assert!(launch("copilot", None, Some("hgih"))
            .unwrap_err()
            .contains("A Copilot effort is one of"));
        assert!(launch("omp", None, Some("ultra"))
            .unwrap_err()
            .contains("A OMP effort"));
        assert!(launch("hermes-agent", None, Some("ultra")).is_ok());
    }
}
