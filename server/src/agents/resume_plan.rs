use serde_json::{Map, Value};

mod claude_add_dirs;
#[cfg(not(windows))]
mod claude_background;
mod claude_identity;
mod empryo_wake;
mod hermes_profile;
#[cfg(windows)]
mod windows;
use super::*;
pub(super) use claude_add_dirs::{session_claude_add_dirs, session_claude_config_dir};
#[cfg(not(windows))]
use claude_background::build_claude_attach_or_resume_command;
pub(crate) use empryo_wake::seed_empryo_wake_session;
#[cfg(windows)]
pub(crate) use windows::*;

pub(crate) fn build_agent_resume_plan(
    project: &Value,
    session: &Value,
    settings: &Map<String, Value>,
) -> Value {
    resume_plan_for(project, session, settings, ResumeTarget::SameSession)
}

/// CDXC:Connectors 2026-12-13 WHY:
/// A fork reuses the source command and its secret-folder restrictions, but the new session has no GBot identity. Only the original chat may carry its connector approval into a terminal or a Native-to-Terminal switch.
pub(super) enum ResumeTarget {
    SameSession,
    Fork,
}

pub(super) fn resume_plan_for(
    project: &Value,
    session: &Value,
    settings: &Map<String, Value>,
    target: ResumeTarget,
) -> Value {
    if let Some(plan) = crate::agentbox::box_resume_plan(session) {
        return plan;
    }
    let paths = crate::paths::get_gxserver_paths(None);
    if let Some(reason) = crate::accounts::test_server_home::session_start_refusal(&paths, session)
    {
        return hub_refused_resume_plan(read_text_value(session, "agentId"), &reason);
    }
    let input = resume_input_for(project, session, settings, target);
    if input.missing_saved_codex_identity() {
        return hub_refused_resume_plan(
            input.agent_id.clone(),
            "Ghostex could not verify this saved Codex chat. Restore its history and try again.",
        );
    }
    if input.agent_command.is_none()
        && super::is_gbot_api_chat(session.get("runtimeSettings").and_then(Value::as_object))
    {
        return hub_refused_resume_plan(
            input.agent_id.clone(),
            super::launch_plan::GBOT_API_CHAT_UNSANDBOXED,
        );
    }
    // A chat that lives in Antigravity's private profile resumes as Native or not at all: its
    // terminal only prints why (acp/antigravity_profile.rs `terminal_refusal`).
    if !input.acp_mode {
        if let Some(reason) = crate::acp::antigravity_profile::terminal_refusal(session) {
            return hub_refused_resume_plan(input.agent_id.clone(), reason);
        }
    }
    // CDXC:Sessions 2026-09-08 WHY:
    // Detected conversations already have an exact transcript and provider home; resolving by title or the current account could open a different conversation.
    if session
        .pointer("/runtimeSettings/externalSession")
        .and_then(Value::as_bool)
        == Some(true)
    {
        if let (Some(agent @ ("claude" | "codex")), Some(id), Some(home), Some(command)) = (
            input.agent_id.as_deref(),
            input.agent_session_id.as_deref(),
            session
                .pointer("/runtimeSettings/externalAgentHome")
                .and_then(Value::as_str),
            input.agent_command.as_deref(),
        ) {
            let variable = if agent == "codex" {
                "CODEX_HOME"
            } else {
                "CLAUDE_CONFIG_DIR"
            };
            let selector = if agent == "codex" {
                "resume"
            } else {
                "--resume"
            };
            #[cfg(windows)]
            let command = format!(
                "$env:{variable}={}; {command} {selector} {}",
                quote_shell_arg(home),
                quote_shell_arg(id)
            );
            #[cfg(not(windows))]
            let command = format!(
                "env {variable}={} {command} {selector} {}",
                quote_shell_arg(home),
                quote_shell_arg(id)
            );
            let startup = wrap_restored_terminal_resume_command(&command, &command, None);
            return serde_json::json!({
                "agentId": agent, "primaryCommand": command, "displayCommand": command,
                "copyCommand": command, "startupText": as_atuin_ignored_shell_input(&startup),
                "startupTextDisposition": "queueAfterTerminalReady"
            });
        }
    }
    let primary_command =
        build_agent_resume_command(&input, ResumeCommandOptions { display: false });
    let display_command = primary_command
        .as_ref()
        .and_then(|_| build_agent_resume_command(&input, ResumeCommandOptions { display: true }))
        .or_else(|| primary_command.clone());
    let fallback_command = build_agent_resume_fallback_command(&input);
    let copy_command = build_agent_resume_copy_command(&input);
    let mut plan = Map::new();
    insert_optional_string(&mut plan, "agentId", input.agent_id.clone());
    insert_optional_string(&mut plan, "baseCommand", input.agent_lookup_command.clone());
    insert_optional_string(&mut plan, "copyCommand", copy_command);
    insert_optional_string(&mut plan, "displayCommand", display_command.clone());
    insert_optional_string(&mut plan, "fallbackCommand", fallback_command.clone());
    insert_optional_string(
        &mut plan,
        "lookupCommand",
        input.agent_lookup_command.clone(),
    );
    insert_optional_string(&mut plan, "primaryCommand", primary_command.clone());
    insert_optional_string(&mut plan, "runtimeCommand", input.agent_command.clone());
    insert_optional_string(&mut plan, "acpModel", input.acp_model.clone());
    insert_optional_string(&mut plan, "acpEffort", input.acp_effort.clone());
    if let Some(command) = primary_command {
        /*
        CDXC:Zmx 2026-06-22-06:58:
        Provider startup must feed zmx the same restored-session startup script shape as TypeScript gxserver. Wrap daemon-owned resume commands before they reach attach metadata or `startSessionProvider` so wake/start paths print restore context and keep the command in the initial provider startup text instead of changing zmx lifecycle decisions.

        CDXC:AgentProviders 2026-06-22-07:47:
        Resume planning must keep TypeScript's separate primary/display/copy/fallback command roles. Exact Codex restores validate the stored id first, then the startup wrapper can try a trusted-title fallback without making Copy Resume include lookup shell code.
        */
        let startup_text = wrap_restored_terminal_resume_command(
            &command,
            display_command.as_deref().unwrap_or(&command),
            fallback_command.as_deref(),
        );
        plan.insert(
            "startupText".to_string(),
            Value::String(as_atuin_ignored_shell_input(&startup_text)),
        );
        plan.insert(
            "startupTextDisposition".to_string(),
            Value::String("queueAfterTerminalReady".to_string()),
        );
    } else {
        plan.insert(
            "startupTextDisposition".to_string(),
            Value::String("none".to_string()),
        );
    }
    Value::Object(plan)
}

/// The plan of a session On a hub that holds a Google login (`google_login_refusal`): its terminal
/// only prints why, and it has no command to resume, fall back to or copy.
///
/// CDXC:AgentProviders 2026-11-27 WHY: The Fable re-review found resume skipped the hub refusal, so
/// every existing On the hub session kept running on a hub with a Google login. Every resume
/// (wake, restore, account switch, queue heal, automations) builds this plan, terminal and Native
/// alike, so the refusal sits here.
pub(crate) fn hub_refused_resume_plan(agent_id: Option<String>, reason: &str) -> Value {
    #[cfg(windows)]
    let notice = format!(
        "$Host.UI.WriteLine({})",
        crate::platform::shell::powershell_single_quote(reason)
    );
    #[cfg(not(windows))]
    let notice = format!("printf '%s\\n' {}", quote_shell_arg(reason));
    let mut plan = Map::new();
    insert_optional_string(&mut plan, "agentId", agent_id);
    plan.insert("hubRefusal".to_string(), Value::String(reason.to_string()));
    plan.insert(
        "startupText".to_string(),
        Value::String(as_atuin_ignored_shell_input(&notice)),
    );
    plan.insert(
        "startupTextDisposition".to_string(),
        Value::String("queueAfterTerminalReady".to_string()),
    );
    Value::Object(plan)
}

pub(crate) fn get_agent_resume_plan_startup_for_session(
    project: &Value,
    session: &Value,
    settings: &Map<String, Value>,
) -> (Option<String>, Option<String>) {
    /*
    CDXC:ServerApi 2026-06-22-06:53:
    zmx attach metadata must preserve TypeScript's startup-text precedence: explicit renderer text, then queued fresh-launch text, then the daemon-owned agent resume plan shaped by current agent settings. This keeps missing-provider reattach/wake metadata from dropping restorable agent commands after the Rust cutover.
    */
    let plan = build_agent_resume_plan(project, session, settings);
    let startup_text = plan
        .get("startupText")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|value| !value.trim().is_empty());
    let hub_refusal = plan
        .get("hubRefusal")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    (startup_text, hub_refusal)
}

#[cfg(test)]
pub(crate) fn get_agent_startup_text_for_session(
    project: &Value,
    session: &Value,
    settings: &Map<String, Value>,
) -> Option<String> {
    get_agent_resume_plan_startup_for_session(project, session, settings).0
}

/// CDXC:AgentProviders 2026-09-11 DECISION:
/// User: account switching submits one clean account-specific resume command in the existing terminal, without the restore script or title-lookup fallback.
pub(crate) fn account_switch_resume_command(
    project: &Value,
    session: &Value,
    settings: &Map<String, Value>,
) -> Option<String> {
    let input = to_agent_resume_input(project, session, settings);
    if input.missing_saved_codex_identity() {
        return None;
    }
    let command = input.agent_command.as_deref()?;
    let resume = match input.agent_id.as_deref()? {
        "claude" => {
            if input.acp_mode {
                let resume_ref = get_claude_session_reference(&input).filter(|exact| {
                    get_claude_session_id(Some(exact))
                        .is_none_or(|id| claude_transcript_written(&input, &id))
                });
                crate::acp::spec::build_acp_host_launch_command_with_profile(
                    "claude",
                    Some(command),
                    resume_ref.as_deref(),
                    input.acp_approval_level,
                    &[],
                    input.acp_model.as_deref(),
                    input.acp_effort.as_deref(),
                    false,
                    input.acp_read_only,
                    &input.acp_profile,
                )
            } else {
                let reference = get_claude_session_reference(&input)?;
                let id = get_claude_session_id(Some(&reference))?;
                if claude_transcript_written(&input, &id) {
                    build_claude_resume_invocation(command, &quote_shell_arg(&id))
                } else {
                    build_claude_fresh_invocation(command, &quote_shell_arg(&id))
                }
            }
        }
        "codex" => {
            if input.acp_mode {
                let resume_ref = get_codex_session_reference(&input).filter(|exact| {
                    input.codex_saved_history
                        || !is_uuid(exact)
                        || codex_rollout_written(&input, exact)
                });
                crate::acp::spec::build_acp_host_launch_command_with_profile(
                    "codex",
                    Some(command),
                    resume_ref.as_deref(),
                    input.acp_approval_level,
                    &[],
                    input.acp_model.as_deref(),
                    input.acp_effort.as_deref(),
                    false,
                    input.acp_read_only,
                    &input.acp_profile,
                )
            } else {
                let id = get_codex_session_reference(&input)?;
                if !is_uuid(&id) {
                    return None;
                }
                if codex_rollout_written(&input, &id) {
                    build_codex_resume_invocation(command, &quote_shell_arg(&id))
                } else {
                    command.to_string()
                }
            }
        }
        // Every Grok account shares its conversations, so the one it wrote opens on any of them. One
        // nobody has typed into starts fresh, as Claude's and Codex's do.
        "grok" => {
            let reference = get_exact_agent_session_reference("grok", &input).filter(|id| {
                !crate::session_chat_paths::is_safe_grok_session_id(id)
                    || crate::session_chat_paths::find_grok_chat_history(id).is_some()
            });
            if input.acp_mode {
                crate::acp::spec::build_acp_host_launch_command_with_profile(
                    "grok",
                    Some(command),
                    reference.as_deref(),
                    input.acp_approval_level,
                    &[],
                    input.acp_model.as_deref(),
                    input.acp_effort.as_deref(),
                    false,
                    input.acp_read_only,
                    &input.acp_profile,
                )
            } else {
                match reference {
                    Some(id) => format!("{command} -r {}", quote_shell_double_arg(&id)),
                    None => command.to_string(),
                }
            }
        }
        _ => return None,
    };
    // A raw shell write must be one input line, including custom command arguments. Grok Build takes
    // Ghostex's note only as text with line breaks (`--rules`, marked_handovers.rs), so in the
    // terminal its command goes through a file instead (`accounts::restart::typed_resume_command`).
    let from_file = !input.acp_mode && input.agent_id.as_deref() == Some("grok");
    resume
        .chars()
        .all(|c| !c.is_control() || (from_file && c == '\n'))
        .then_some(resume)
}

/// CDXC:AgentProviders 2026-10-04 WHY:
/// Claude writes no transcript until the first prompt, so switching the account of a session nobody has typed into resumed a conversation that does not exist: Claude printed "No conversation found with session ID" and exited, and the switch failed. Such a session starts fresh under the same id, which keeps the session's conversation identity, title and draft, and lets its hooks report the id Ghostex already stores.
fn claude_transcript_written(input: &AgentResumeInput, id: &str) -> bool {
    input
        .agent_session_path
        .as_deref()
        .map(crate::resume_lookup::expand_home)
        .is_some_and(|path| path.is_file())
        || crate::agent_transcripts::find_claude_transcript(id).is_some()
}

fn build_claude_fresh_invocation(agent_command: &str, shell_reference: &str) -> String {
    format!("{agent_command} --session-id {shell_reference}")
}

/// CDXC:SessionIdentity 2026-10-17 WHY:
/// Codex shows a thread id from launch but writes its rollout only once the first prompt arrives (codex-cli 0.163.0), so waking or switching the account of a Codex session nobody had typed into resumed a thread Codex never saved: it printed "No saved session found", Ghostex added "Unable to restore Codex session", the pane fell back to the shell and the message that woke it was lost. Such a session starts Codex fresh (Codex takes no thread id at launch); its hooks then report the new thread id. A stored rollout path that exists, or a rollout found in any Codex home, still resumes, also once Codex has compressed it to `.jsonl.zst` (Codex decompresses it on resume).
/// SEE-ALSO: server/src/zmx/provider.rs (`codex_launch_discards_unwritten_identity` clears the stale unwritten thread id before launching fresh so hooks for the new thread are not rejected as passive identity conflicts).
fn codex_rollout_written(input: &AgentResumeInput, id: &str) -> bool {
    if input.acp_mode {
        return crate::session_chat_paths::resolve_session_chat_transcript_path(
            crate::session_chat::SessionChatTranscriptAgent::Codex,
            Some(id),
            input.agent_session_path.as_deref(),
        )
        .is_some();
    }
    input
        .agent_session_path
        .as_deref()
        .map(crate::resume_lookup::expand_home)
        .is_some_and(|path| {
            let mut compressed = path.clone().into_os_string();
            compressed.push(".zst");
            path.is_file() || std::path::Path::new(&compressed).is_file()
        })
        || crate::agent_transcripts::find_codex_transcript(id).is_some()
}

/// CDXC:AgentProviders 2026-10-31 WHY:
/// Whether a wake of this Claude or Codex session resumes a conversation the agent wrote (`Some(true)`) or starts the agent fresh because nobody ever prompted it (`Some(false)`): the same transcript checks `account_switch_resume_command` and `build_agent_resume_plan` use. `None` for any other agent, which has no such rule here. Account recovery asks it before typing its "Continue the unfinished task" prompt (accounts/recovery.rs): the agent publishes its session id at launch, so the id alone says nothing about a conversation.
pub(crate) fn agent_conversation_written(
    project: &Value,
    session: &Value,
    settings: &Map<String, Value>,
) -> Option<bool> {
    let input = to_agent_resume_input(project, session, settings);
    match input.agent_id.as_deref()? {
        "claude" => {
            let id = get_claude_session_id(get_claude_session_reference(&input).as_deref())?;
            Some(claude_transcript_written(&input, &id))
        }
        "codex" => {
            // CDXC:SessionIdentity 2026-11-13 WHY: GitHub #595: a Codex that quit before
            // Ghostex learned its thread id has no id and, never prompted, no trusted title to
            // look one up by, so a wake starts it fresh (session_glue.rs falls back to its launch
            // command) and there is nothing to lose. Answering `None` here made the send heal
            // refuse with "the agent has no conversation to resume" and the chat stayed stuck.
            let Some(id) = get_codex_session_reference(&input) else {
                return agent_resume_title("codex", &input)
                    .is_none()
                    .then_some(false);
            };
            Some(codex_rollout_written(&input, &id))
        }
        _ => None,
    }
}

/// CDXC:SessionIdentity 2026-12-27 WHY:
/// When a Codex chat that was never prompted sleeps or moves, wake starts Codex fresh (without
/// `--resume`), so Codex creates a new thread UUID. If SQLite still holds the earlier unwritten
/// `agentSessionId`, every passive hook from the new Codex (`SessionStart`, `UserPromptSubmit`,
/// `Stop`) is rejected with `passive-agent-session-id-replacement`, and the chat follower skips
/// live-process probing because `agent_session_id` is still set — delaying the first answer by up
/// to a minute until an unrelated list/snapshot scan repairs it. Returning `true` here tells
/// `zmx/provider.rs` to clear that unwritten identity right before spawning the fresh Codex.
pub(crate) fn codex_launch_discards_unwritten_identity(
    project: &Value,
    session: &Value,
    settings: &Map<String, Value>,
    startup_text: &str,
) -> bool {
    let input = to_agent_resume_input(project, session, settings);
    if input.agent_id.as_deref() != Some("codex") || input.codex_saved_history {
        return false;
    }
    if input.agent_session_id.is_none() && input.agent_session_path.is_none() {
        return false;
    }
    if let Some(exact) = get_codex_session_reference(&input) {
        return is_uuid(&exact)
            && !startup_text.contains(&exact)
            && !codex_rollout_written(&input, &exact);
    }
    input
        .agent_session_path
        .as_deref()
        .map(crate::resume_lookup::expand_home)
        .is_some_and(|path| {
            let mut compressed = path.clone().into_os_string();
            compressed.push(".zst");
            !path.is_file() && !std::path::Path::new(&compressed).is_file()
        })
}

/// When Start fresh last set this Claude session's conversations aside (seconds since the epoch,
/// the hook store's clock): the pane's hook records from before it are never resumed again.
pub(crate) const CLAUDE_CONVERSATIONS_SET_ASIDE_AT: &str = "claudeConversationsSetAsideAt";

#[derive(Clone)]
pub(crate) struct AgentResumeInput {
    acp_approval_level: Option<crate::acp::AcpApprovalLevel>,
    acp_effort: Option<String>,
    acp_mode: bool,
    acp_model: Option<String>,
    acp_profile: crate::acp::spec::AcpLaunchProfile,
    acp_read_only: bool,
    agent_command: Option<String>,
    agent_id: Option<String>,
    agent_lookup_command: Option<String>,
    agent_session_id: Option<String>,
    agent_session_path: Option<String>,
    codex_saved_history: bool,
    first_user_message: Option<String>,
    project_path: Option<String>,
    /// References the agent said it could not find (`agentResumeRejected`, GitHub #456).
    rejected_references: Vec<String>,
    stored_command_candidates: Vec<String>,
    title: Option<String>,
    title_source: Option<String>,
}

#[derive(Clone, Copy)]
pub(crate) struct ResumeCommandOptions {
    display: bool,
}

impl AgentResumeInput {
    fn missing_saved_codex_identity(&self) -> bool {
        self.acp_mode
            && self.agent_id.as_deref() == Some("codex")
            && self.codex_saved_history
            && self.agent_session_id.is_none()
    }
}

pub(crate) fn to_agent_resume_input(
    project: &Value,
    session: &Value,
    settings: &Map<String, Value>,
) -> AgentResumeInput {
    resume_input_for(project, session, settings, ResumeTarget::SameSession)
}

/// The permission level this session's Native host would start in, whatever it runs as now.
/// `None` is the agent's own default.
pub(crate) fn native_starting_level(
    project: &Value,
    session: &Value,
    settings: &Map<String, Value>,
) -> Option<crate::acp::AcpApprovalLevel> {
    to_agent_resume_input(project, session, settings).acp_approval_level
}

fn resume_input_for(
    project: &Value,
    session: &Value,
    settings: &Map<String, Value>,
    target: ResumeTarget,
) -> AgentResumeInput {
    // CDXC:NativeApprovals 2026-11-25 WHY: GitHub #750, a session in a project added after the
    // last agent edit (an empty agent list) resumed without its agent's Full permissions or
    // bypass flag and came back in Ask; it resumes from the global list a new session starts from.
    let global_agents_project = project_with_global_agent_list_from_state(project);
    let project = global_agents_project.as_ref().unwrap_or(project);
    let configured_agent_id = read_text_value(session, "agentId");
    let runtime_settings = object_field(session, "runtimeSettings");
    let launch_settings = object_field(session, "launchSettings");
    let agent_config = resolve_project_agent_config(
        project,
        configured_agent_id.as_deref().unwrap_or(""),
        Some(&launch_settings),
    );
    /*
    CDXC:AgentProviders 2026-09-16 WHY:
    A custom agent id names a sidebar configuration; its icon declares the CLI family that supplies resume grammar, while its command selects the launcher.
    Supersedes the 2026-08-29 note: saved commands from a different known CLI must not win after live identity adoption, which otherwise pairs the old binary with the new family's grammar and conversation id.
    Commands with no inferable CLI remain usable so custom wrappers keep working; this also repairs previously saved mismatches without modifying the stored row.
    */
    let agent_id =
        resume_agent_family_id(configured_agent_id.clone(), &agent_config, &launch_settings);
    // A Settings "Any ACP agent" wakes on the command Settings shows (launch_plan.rs).
    if let (Some(family), Some(configured)) = (agent_id.as_deref(), configured_agent_id.as_deref())
    {
        if crate::acp::local_command::is_local_family(family) {
            super::launch_plan::sync_saved_acp_agent(project, configured);
        }
    }
    let stored_agent_command = read_text_from_map(&runtime_settings, "agentCommand");
    // A custom Empryo row whose launch settings lost the command still names it here.
    let agent_id = agent_id.map(|id| {
        if is_custom_agent_id(&id) && command_runs_empryo(stored_agent_command.as_deref()) {
            "empryo".to_string()
        } else {
            id
        }
    });
    let configured_agent_command = read_text_from_map(&agent_config, "command");
    let base_command = if let Some(command) =
        read_text_from_map(&runtime_settings, "accountCommand")
            .filter(|command| stored_agent_command_matches_family(agent_id.as_deref(), command))
    {
        reusable_account_command(&command, agent_id.as_deref().unwrap_or_default()).ok()
    } else {
        stored_agent_command
            .clone()
            .filter(|command| {
                !is_one_time_agent_session_command(agent_id.as_deref(), command)
                    && stored_agent_command_matches_family(agent_id.as_deref(), command)
            })
            .or_else(|| {
                configured_agent_command.filter(|command| {
                    !is_one_time_agent_session_command(agent_id.as_deref(), command)
                        && stored_agent_command_matches_family(agent_id.as_deref(), command)
                })
            })
            .or_else(|| {
                agent_id
                    .as_deref()
                    .and_then(default_agent_command)
                    .map(str::to_string)
            })
            .or(stored_agent_command)
    };
    let base_command = base_command.map(|command| {
        hermes_profile::with_session_hermes_profile(
            agent_id.as_deref(),
            command,
            &runtime_settings,
            &launch_settings,
        )
    });
    // A custom agent that runs its own Command keeps the model that command picks (acp/custom_command.rs).
    let own_command = configured_agent_id
        .as_deref()
        .is_some_and(|id| id.starts_with("custom-"))
        && agent_id
            .as_deref()
            .zip(read_text_from_map(&agent_config, "command"))
            .is_some_and(|(family, command)| {
                crate::acp::custom_command::runs_own_command(family, &command)
            });
    let base_command = base_command
        .map(|command| {
            with_resume_model_pin(agent_id.as_deref(), project, session, command, own_command)
        })
        .map(|command| with_codex_moved_cwd(agent_id.as_deref(), session, command));
    let workspace_note = if cfg!(test)
        || crate::workspaces::session_skips_workspace_context(
            project,
            session.get("runtimeSettings").and_then(Value::as_object),
        ) {
        None
    } else {
        crate::storage::open_gxserver_database(&crate::paths::get_gxserver_paths(None))
            .ok()
            .and_then(|db| {
                crate::workspaces::project_workspace_info(&db, project)
                    .ok()
                    .flatten()
            })
            .map(|(workspace_id, workspace_name)| WorkspaceNoteContext {
                workspace_id,
                workspace_name,
            })
    };
    // The project's extra folders (extra_folders.rs), read again at every resume so a chat picks
    // up folders added or removed since it started.
    let extra_folders = super::extra_folders::launch_extra_folders_opening_db(project);
    let launch_level = super::permission_level::launch_level(settings, project);
    let full_gbot = matches!(target, ResumeTarget::SameSession)
        && crate::connectors::full_gbot_terminal(
            project,
            &runtime_settings,
            &launch_settings,
            &agent_config,
            launch_level,
        );
    // CDXC:Permissions 2026-12-30 WHY:
    // The level the user picked for one chat holds when it wakes in Terminal too, as it does in Native, so it lasts through sleep, a restart and a switch of account. Without that, a chat set to Auto on a computer on Skip permissions came back on Skip permissions. A chat without a pick of its own follows its agent, project and computer, which may have become stricter since.
    let chat_level = crate::acp::approval::chat_names_level(session);
    let chat_asks = chat_level == Some(crate::acp::AcpApprovalLevel::Ask);
    let runtime_command = agent_id
        .as_ref()
        .and_then(|agent_id| {
            base_command.as_ref().map(|command| {
                // A Claude the user restarted in Bypass from the Mode menu keeps starting in
                // it (CDXC:SessionChat 2026-11-14 in session_chat_mode_restart.rs).
                let forced_mode = ((agent_id == "claude"
                    && crate::session_chat_mode_restart::starts_in_bypass(&runtime_settings))
                    // Autopilot's supervisor, by gxserver's own record of it.
                    || crate::autopilot::starts_without_asking(session))
                .then(|| "enabled".to_string())
                // A GBot below Full wakes asking first, as it starts (launch_plan.rs).
                .or_else(|| {
                    super::launch_plan::gbot_asks_first(&runtime_settings, &launch_settings)
                        .then(|| super::launch_plan::GBOT_ASKS_MODE.to_string())
                });
                let own_level = chat_level.filter(|_| forced_mode.is_none());
                let own_mode = match own_level {
                    Some(level) => Some(super::permission_level::mode_of(level).to_string()),
                    None => forced_mode
                        .is_none()
                        .then(|| super::permission_level::own_mode(&agent_config, &launch_settings))
                        .flatten(),
                };
                // Below Full, the chat's own level also counts over what the command says itself.
                let steps_back = match own_level {
                    Some(crate::acp::AcpApprovalLevel::FullAccess) | None => own_mode.as_deref(),
                    Some(_) => Some("disabled"),
                };
                let icon = read_text_from_map(&agent_config, "icon")
                    .or_else(|| read_text_from_map(&launch_settings, "icon"));
                let command = resolve_session_launch_command_for_workspace(
                    agent_id,
                    &super::with_own_mode(command, agent_id, icon.as_deref(), steps_back),
                    forced_mode
                        .or_else(|| {
                            super::permission_level::mode_or_level(own_mode.clone(), launch_level)
                        })
                        .as_deref(),
                    super::permission_level::accept_all_fallback(launch_level),
                    icon.as_deref(),
                    full_gbot,
                    session_is_coordinator(&runtime_settings),
                    workspace_note.as_ref(),
                    &extra_folders,
                    crate::autopilot::never_asks(session),
                );
                match own_level {
                    Some(level) => {
                        super::with_chats_level(command, agent_id, icon.as_deref(), level)
                    }
                    None => command,
                }
            })
        })
        .or_else(|| base_command.clone());
    // A side chat wakes with the permissions it started with, its main session's (CDXC:SideChats
    // 2026-12-14 in server/src/side_chats/launch.rs), unless it was set to Ask since.
    let side_chat_start_command = crate::side_chats::parent_of(session)
        .filter(|_| !chat_asks)
        .and_then(|_| session.pointer("/launchSettings/agentLaunchPlan/command"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let runtime_command = match (agent_id.as_deref(), side_chat_start_command) {
        (Some(agent_id), Some(start_command)) => runtime_command.map(|command| {
            crate::side_chats::starting_permissions_command(&command, &start_command, agent_id)
        }),
        _ => runtime_command,
    };
    // A read-only coordinator thread wakes in its read-only mode as it started (CDXC:Coordinators
    // 2026-11-13 in server/src/coordinators/read_only.rs).
    let runtime_command = if crate::coordinators::is_read_only_thread(Some(&runtime_settings)) {
        runtime_command.map(|command| {
            crate::coordinators::read_only_thread_command(&command, agent_id.as_deref())
        })
    } else {
        runtime_command
    };
    // The workspace's own gh and gws sign-ins (crate::connectors), on this run only.
    let runtime_command = runtime_command.map(|command| {
        let command = crate::connectors::with_project_cli_env_for_resume(
            project,
            session,
            agent_id.as_deref(),
            command,
        );
        // Claude's Bypass Permissions warning, consented to for a bypass resume (bypass_consent.rs).
        let command = super::with_claude_bypass_consent(agent_id.as_deref(), &command);
        // Claude's idle compaction and cache length from Settings (claude_idle_compaction.rs).
        let command = super::with_claude_compaction_settings(agent_id.as_deref(), &command);
        // Claude asks before another model carries on after a safety check (model_switch_question.rs).
        let command = crate::model_switch_question::with_ask_first(
            agent_id.as_deref(),
            &command,
            read_text_value(session, "cwd")
                .or_else(|| read_text_value(project, "path"))
                .as_deref(),
        );
        // A named effort level starts with Claude's Ultracode switch off (claude_launch_ultracode.rs).
        let command = super::with_claude_launch_ultracode(agent_id.as_deref(), &command);
        // Ghostex's skills, slash-only for a Claude Ghostex didn't start, back on for the model
        // here (agent_skills_session.rs).
        let command =
            crate::agent_skills_session::with_ghostex_skills_on(agent_id.as_deref(), &command);
        // The agent's own connectors, started when used (connectors/agent/when_used.rs).
        let command = crate::connectors::with_connectors_when_used(
            agent_id.as_deref(),
            session.get("runtimeSettings").and_then(Value::as_object),
            read_text_value(session, "cwd")
                .or_else(|| read_text_value(project, "path"))
                .as_deref(),
            &command,
        );
        // The home folder's secret folders (home_secret_folders.rs), a GBot's screen tools when
        // it may not use them (gbot_computer_use.rs), and a coordinator's Codex thread lean while
        // Lean Codex workers is on (codex_lean.rs).
        let command = super::with_home_secret_folders_denied(
            agent_id.as_deref(),
            read_text_value(session, "cwd")
                .or_else(|| read_text_value(project, "path"))
                .as_deref(),
            super::is_gbot_chat(session.get("runtimeSettings").and_then(Value::as_object)),
            &command,
        );
        let command = super::with_gbot_computer_use(
            agent_id.as_deref(),
            session.get("runtimeSettings").and_then(Value::as_object),
            &command,
        );
        let command = crate::acp::claude_chrome::with_claude_chrome_flag(
            agent_id.as_deref(),
            session.get("runtimeSettings").and_then(Value::as_object),
            &command,
        );
        super::with_lean_codex_worker(
            agent_id.as_deref(),
            session.get("runtimeSettings").and_then(Value::as_object),
            &command,
        )
    });
    // A GBot API chat is always held to the secret folders and gxserver's own files
    // (home_secret_folders.rs `with_api_chat_sandbox`); without the sandbox it has no command, and
    // its wake is refused (`build_agent_resume_plan`), as its start is.
    let runtime_command = runtime_command.and_then(|command| {
        if !super::is_gbot_api_chat(session.get("runtimeSettings").and_then(Value::as_object)) {
            return Some(command);
        }
        let cwd = read_text_value(session, "cwd").or_else(|| read_text_value(project, "path"));
        super::with_api_chat_sandbox(agent_id.as_deref(), cwd.as_deref(), &command)
    });
    let runtime_command = match agent_id.as_deref() {
        Some("dsh") => runtime_command.map(|command| with_dsh_launch_env(&command)),
        _ => runtime_command,
    };
    let agent_session_id = read_text_from_map(&runtime_settings, "agentSessionId");
    let agent_session_path = read_text_from_map(&runtime_settings, "agentSessionPath");
    let (agent_session_id, agent_session_path) = if agent_id.as_deref() == Some("claude") {
        claude_identity::written_claude_identity(
            read_text_value(session, "zmxName").as_deref(),
            agent_session_id,
            agent_session_path,
            runtime_settings
                .get(CLAUDE_CONVERSATIONS_SET_ASIDE_AT)
                .and_then(claude_identity::set_aside_seconds),
        )
    } else {
        (agent_session_id, agent_session_path)
    };
    // The session-list lookup must read the same OpenCode 2 the resumed terminal runs.
    let agent_lookup_command = base_command.map(|command| match agent_id.as_deref() {
        Some(id) => crate::agent_cli::opencode::with_opencode2(id, None, &command),
        None => command,
    });
    let acp_read_only = crate::coordinators::is_read_only_thread(Some(&runtime_settings));
    let force_ask = acp_read_only || crate::agents::is_gbot_api_chat(Some(&runtime_settings));
    let acp_approval_level = if force_ask {
        Some(crate::acp::AcpApprovalLevel::Ask)
    } else {
        let canonical_fam = agent_id
            .as_deref()
            .and_then(crate::acp::canonical_native_family)
            .unwrap_or_else(|| agent_id.as_deref().unwrap_or_default());
        crate::acp::approval::resolve_explicit_starting_level_in(
            canonical_fam,
            &runtime_settings,
            &agent_config,
            &launch_settings,
            settings,
            Some(project),
        )
    };
    let local_acp = agent_id
        .as_deref()
        .is_some_and(crate::acp::family_options::native_only);
    let acp_mode = local_acp
        || crate::acp::channel::session_is_switch_eligible(session)
            && match runtime_settings
                .get(crate::acp::SESSION_NON_CLI_ACTIVE_KEY)
                .and_then(Value::as_bool)
                .or_else(|| {
                    runtime_settings
                        .get(crate::acp::SESSION_ACP_ACTIVE_KEY)
                        .and_then(Value::as_bool)
                }) {
                Some(flag) => flag,
                None => agent_id.as_deref().is_some_and(|fam| {
                    crate::acp::agent_acp_setting(settings, fam)
                        .unwrap_or_else(|| crate::acp::agent_acp_enabled_in_shared_settings(fam))
                }),
            };
    let (acp_profile, acp_model, acp_effort) = if acp_mode {
        if let Some(raw_fam) = agent_id.as_deref() {
            let fam = crate::acp::canonical_native_family(raw_fam).unwrap_or(raw_fam);
            let stored_account_cmd = read_text_from_map(&runtime_settings, "accountCommand");
            let account_wrapper = crate::acp::spec::account_wrapper_from_ghostex_account(
                fam,
                Some(&runtime_settings),
                stored_account_cmd.as_deref(),
            );
            let thread_marked_handovers = runtime_settings
                .get("markedHandovers")
                .and_then(Value::as_bool)
                == Some(true)
                || super::is_lean_worker(Some(&runtime_settings));
            let (append_system_prompt_file, developer_instructions) =
                if crate::autopilot::never_asks(session) {
                    (None, None)
                } else {
                    super::acp_launch_note(
                        fam,
                        session_is_coordinator(&runtime_settings),
                        thread_marked_handovers,
                        acp_approval_level,
                        workspace_note.as_ref(),
                    )
                };
            let session_pin = read_text_value(session, "projectId")
                .or_else(|| read_text_value(project, "projectId"))
                .zip(read_text_value(session, "sessionId"))
                .and_then(|(project_id, session_id)| {
                    crate::agent_model_pins::session_choice(
                        &project_id,
                        &session_id,
                        fam,
                        agent_session_id.as_deref(),
                    )
                });
            let pin_obj = runtime_settings
                .get(crate::agent_model_pins::SESSION_PIN_KEY)
                .and_then(Value::as_object);
            let (runtime_cmd_model, runtime_cmd_effort) = runtime_command
                .as_deref()
                .map(|cmd| crate::acp::spec::extract_safe_model_and_effort_from_command(fam, cmd))
                .unwrap_or((None, None));
            let (cmd_model, cmd_effort) = read_text_from_map(&agent_config, "command")
                .as_deref()
                .map(|cmd| crate::acp::spec::extract_safe_model_and_effort_from_command(fam, cmd))
                .unwrap_or((None, None));
            // A custom agent that runs its own Command wakes on it, with no remembered or
            // default model (acp/custom_command.rs).
            let (custom_agent, custom_agent_asks) = super::launch_plan::native_custom_agent(
                project,
                configured_agent_id.as_deref().unwrap_or(""),
                fam,
                &launch_settings,
            );
            let default_pin = custom_agent
                .is_none()
                .then(|| {
                    let key = crate::agent_model_pins::default_key(
                        configured_agent_id.as_deref().unwrap_or_default(),
                        fam,
                    );
                    crate::agent_model_pins::resolve_launch_default(key, Some(settings))
                })
                .flatten();
            let non_placeholder = |value: Option<String>| {
                value.filter(|v| {
                    !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(v)
                })
            };
            let pin_obj_model =
                non_placeholder(pin_obj.and_then(|m| read_text_from_map(m, "model")));
            let runtime_cmd_model = non_placeholder(runtime_cmd_model);
            let raw_acp_model = non_placeholder(session_pin.as_ref().map(|p| p.model.clone()))
                .or_else(|| pin_obj_model.clone())
                .or_else(|| runtime_cmd_model.clone())
                .or_else(|| non_placeholder(cmd_model))
                .or_else(|| default_pin.as_ref().map(|p| p.model.clone()));
            let acp_model = raw_acp_model.map(|m| {
                if fam == "claude" {
                    let hint = pin_obj_model.as_deref().or(runtime_cmd_model.as_deref());
                    crate::agent_model_catalog::preserve_claude_1m_context(hint, &m, None)
                } else {
                    m
                }
            });
            let acp_effort = session_pin
                .as_ref()
                .and_then(|p| p.effort.clone())
                .or_else(|| pin_obj.and_then(|m| read_text_from_map(m, "effort")))
                .or(runtime_cmd_effort)
                .or(cmd_effort)
                .or_else(|| default_pin.as_ref().and_then(|p| p.effort.clone()));
            let hermes_profile = (fam == "hermes")
                .then(|| {
                    crate::acp::hermes::resolve_hermes_profile_for_resume(
                        &runtime_settings,
                        &launch_settings,
                        runtime_command.as_deref(),
                    )
                })
                .flatten();
            (
                crate::acp::spec::AcpLaunchProfile {
                    account_wrapper,
                    hub_id: crate::accounts::hub::launch::session_hub_id(&runtime_settings),
                    connector_envs: crate::connectors::project_cli_env_for_acp_resume(
                        project, session,
                    ),
                    append_system_prompt_file,
                    developer_instructions,
                    full_gbot_connectors: full_gbot,
                    gbot_chat: is_gbot_chat(Some(&runtime_settings)),
                    gbot_api_chat: is_gbot_api_chat(Some(&runtime_settings)),
                    gbot_computer_use_off: super::gbot_computer_use(Some(&runtime_settings))
                        == Some(false),
                    lean_worker: super::is_lean_worker(Some(&runtime_settings)),
                    claude_chrome: fam == "claude"
                        && crate::acp::claude_chrome::is_claude_chrome_session(Some(
                            &runtime_settings,
                        )),
                    claude_chrome_off: fam == "claude"
                        && crate::acp::claude_chrome::is_claude_chrome_off(Some(&runtime_settings)),
                    hermes_profile,
                    kiro_agent: (fam == "kiro")
                        .then(|| {
                            crate::acp::family_options::kiro_agent_for_launch(
                                super::launch_plan::gated_owner_command(
                                    project,
                                    configured_agent_id.as_deref().unwrap_or(""),
                                    &launch_settings,
                                )
                                .as_deref(),
                                runtime_command.as_deref(),
                            )
                        })
                        .flatten(),
                    claude_add_dirs: claude_add_dirs::owner_claude_add_dirs(
                        fam,
                        &agent_config,
                        &launch_settings,
                        &runtime_settings,
                    ),
                    project_extra_folders: extra_folders.clone(),
                    claude_config_dir: claude_add_dirs::owner_claude_config_dir(
                        fam,
                        &agent_config,
                        &launch_settings,
                        &runtime_settings,
                    ),
                    custom_agent,
                    custom_agent_asks,
                    chat_asks: false,
                },
                acp_model,
                acp_effort,
            )
        } else {
            (crate::acp::spec::AcpLaunchProfile::default(), None, None)
        }
    } else {
        (crate::acp::spec::AcpLaunchProfile::default(), None, None)
    };
    // Older imported records may only name the rollout. A saved path identifies
    // a Native thread only when its filename and session_meta agree.
    let saved_path_only = acp_mode
        && agent_id.as_deref() == Some("codex")
        && agent_session_id.is_none()
        && agent_session_path.is_some();
    let agent_session_id = if saved_path_only {
        agent_session_path.as_deref().and_then(|path| {
            crate::agent_transcripts::codex_lookup::saved_identity(
                &crate::resume_lookup::expand_home(path),
            )
        })
    } else {
        agent_session_id
    };
    AgentResumeInput {
        acp_approval_level,
        acp_effort,
        acp_mode,
        acp_model,
        acp_profile,
        acp_read_only,
        agent_command: runtime_command,
        agent_id,
        agent_lookup_command,
        agent_session_id,
        agent_session_path,
        codex_saved_history: (saved_path_only && !crate::agents::session_is_draft(session))
            || crate::zmx::session_has_ever_been_active(session)
            || runtime_settings.contains_key("importedFrom")
            || runtime_settings.contains_key("firstUserMessage")
            || runtime_settings
                .get("externalSession")
                .and_then(Value::as_bool)
                == Some(true),
        first_user_message: read_text_from_map(&runtime_settings, "firstUserMessage")
            .or_else(|| read_text_from_map(&launch_settings, "firstUserMessage")),
        project_path: read_text_value(session, "cwd").or_else(|| read_text_value(project, "path")),
        rejected_references: crate::session_chat_queue_runtime::rejected_resume_references(
            &runtime_settings,
        ),
        stored_command_candidates: collect_stored_agent_resume_command_candidates(session),
        title: read_text_value(session, "title"),
        title_source: read_text_from_map(&runtime_settings, "titleSource")
            .or_else(|| read_text_from_map(&runtime_settings, "restoreTitleSource"))
            .or_else(|| Some("user".to_string())),
    }
}

/// CDXC:Worktrees 2026-10-15 WHY:
/// Codex resumes into the folder its rollout recorded last, even when that folder was deleted: every shell call then fails with "No such file or directory" while the conversation itself loads (verified with codex-cli 0.162.1). A session moved out of its removed worktree (`plan_removed_worktree_move` in worktree_sessions.rs) therefore names its new folder with `-C`, which Codex takes ahead of the recorded one without asking which folder to use. So does a session that moved with its project's located folder (`relocate_project_moving_sessions` in domain/repository/project.rs).
fn with_codex_moved_cwd(family: Option<&str>, session: &Value, command: String) -> String {
    if family != Some("codex")
        || [
            crate::worktree_sessions::REMOVED_WORKTREE_SESSION_RUNTIME_KEY,
            crate::domain::repository::project::RELOCATED_PROJECT_SESSION_RUNTIME_KEY,
            // `ghostex move-project-folder` (project_folder_move/record.rs, risk 1 of its plan).
            crate::project_folder_move::MOVED_FOLDER_SESSION_RUNTIME_KEY,
            // A chat moved out of No project into a project (no_project/move_chat.rs).
            crate::no_project::MOVED_FROM_NO_PROJECT_KEY,
        ]
        .iter()
        .all(|key| {
            session
                .pointer(&format!("/runtimeSettings/{key}"))
                .is_none()
        })
    {
        return command;
    }
    match read_text_value(session, "cwd") {
        Some(cwd) => format!("{command} -C {}", quote_shell_arg(&cwd)),
        None => command,
    }
}

/// A resumed or woken Claude or Codex session comes back on the conversation's own model
/// and effort (CDXC:SessionChat 2026-10-08 in agent_model_pins.rs), which replace the flags its
/// saved command was launched with: a `/model` typed in its terminal, or a chat pick on a session
/// whose account command a pick never rewrote, otherwise came back on the launch model. With
/// nothing remembered, a command that names a model keeps it, and one that names none starts on
/// the agent's default (CDXC:AgentProviders 2026-10-07). A Hermes conversation brings its own model
/// back, so its `--resume` drops these flags again (`without_hermes_route_options`).
fn with_resume_model_pin(
    family: Option<&str>,
    project: &Value,
    session: &Value,
    command: String,
    own_command: bool,
) -> String {
    // OpenCode's terminal app takes no model option; its conversation keeps its own model.
    let Some(family) = family
        .and_then(crate::agent_model_pins::pin_family)
        .filter(|family| *family != "opencode")
    else {
        return command;
    };
    let agent_session_id = session
        .pointer("/runtimeSettings/agentSessionId")
        .and_then(Value::as_str);
    let remembered = read_text_value(session, "projectId")
        .or_else(|| read_text_value(project, "projectId"))
        .zip(read_text_value(session, "sessionId"))
        .and_then(|(project_id, session_id)| {
            crate::agent_model_pins::session_choice(
                &project_id,
                &session_id,
                family,
                agent_session_id,
            )
        });
    let pin = match remembered {
        Some(pin) => pin,
        None if own_command || command_names_model(&command, family) => return command,
        None => match crate::agent_model_pins::launch_default(family) {
            Some(pin) => pin,
            None => return command,
        },
    };
    let effort = pin.effort.as_deref();
    with_agent_model_options(&command, family, Some(&pin.model), effort).unwrap_or(command)
}

fn is_one_time_agent_session_command(agent_id: Option<&str>, command: &str) -> bool {
    /*
    CDXC:AgentProviders 2026-08-28:
    Find can create a terminal from an exact Codex history launch such as
    `codex --yolo resume <session>`. Once passive identity detection promotes that
    terminal to a Codex session, the one-time launch command remains in
    runtimeSettings.agentCommand. It is not a reusable agent base command: if
    full reload feeds it back into the ordinary resume planner, the planner
    appends another `resume <uuid>` and Codex rejects the duplicate positional
    arguments. Codex `resume` and `fork` are one-time session launch commands,
    not reusable base commands, so use the configured or built-in base command
    instead. Treat the invalid legacy `--resume` and `--fork` spellings the
    same way: they must never survive as the base command and get replayed by
    Full reload or Fork.
    Claude history launches have the same persistence shape. Its canonical
    `--resume` and `--continue` selectors, plus `--fork-session`, are also
    one-time session invocations rather than reusable agent commands.
    Existing affected rows are repaired at read time without mutating their
    saved metadata.
    */
    let tokens = command.split_whitespace();
    match agent_id {
        Some("codex") => tokens.into_iter().any(|token| {
            matches!(token, "resume" | "fork" | "--resume" | "--fork")
                || token.starts_with("--resume=")
                || token.starts_with("--fork=")
        }),
        Some("claude") => tokens.into_iter().any(|token| {
            matches!(token, "--resume" | "--continue" | "--fork-session")
                || token.starts_with("--resume=")
                || token.starts_with("--continue=")
                || token.starts_with("--fork-session=")
        }),
        _ => false,
    }
}

/// Whether a candidate base command still belongs to the resume family's CLI.
/// A command whose CLI is inferable and different is stale metadata left by an
/// earlier agent that owned the pane; resume must use the family default
/// instead of that binary. A command no known CLI claims is kept: custom
/// wrappers and unlisted launchers cannot be second-guessed. A family that is
/// not a built-in restorable id (a raw `custom-…` fallback) keeps every
/// command, because there is no family default to fall back to.
fn stored_agent_command_matches_family(family: Option<&str>, command: &str) -> bool {
    let Some(inferred) = infer_agent_id_from_command(command) else {
        return true;
    };
    match family.and_then(|family| restorable_agent_id(Some(family))) {
        Some(family) => family == inferred.as_str(),
        None => true,
    }
}

fn build_codex_resume_invocation(agent_command: &str, shell_reference: &str) -> String {
    format!("{agent_command} resume {shell_reference}")
}

pub(crate) fn build_codex_fork_invocation(agent_command: &str, shell_reference: &str) -> String {
    format!("{agent_command} fork {shell_reference}")
}

fn build_claude_resume_invocation(agent_command: &str, shell_reference: &str) -> String {
    format!("{agent_command} --resume {shell_reference}")
}

pub(crate) fn build_claude_fork_invocation(agent_command: &str, shell_reference: &str) -> String {
    format!("{agent_command} --resume {shell_reference} --fork-session")
}

pub(crate) fn build_agent_resume_command(
    input: &AgentResumeInput,
    options: ResumeCommandOptions,
) -> Option<String> {
    let agent_id = restorable_agent_id(input.agent_id.as_deref())?;
    let agent_command = input.agent_command.as_deref()?;
    let agent_lookup_command = input
        .agent_lookup_command
        .as_deref()
        .unwrap_or(agent_command);
    let resume_title = agent_resume_title(agent_id, input);
    let exact_reference = get_exact_agent_session_reference(agent_id, input);
    let codex_exact_reference = (agent_id == "codex")
        .then(|| get_codex_session_reference(input))
        .flatten();
    let codex_reference = if agent_id == "codex" {
        codex_exact_reference
            .clone()
            .or_else(|| resume_title.clone())
    } else {
        None
    };
    let claude_exact_reference = (agent_id == "claude")
        .then(|| get_claude_session_reference(input))
        .flatten();
    let opencode_reference = (agent_id == "opencode")
        .then(|| get_opencode_session_reference(input))
        .flatten();
    let pi_reference = (agent_id == "pi")
        .then(|| get_pi_session_reference(input))
        .flatten();

    match agent_id {
        "amp" => exact_reference.map(|reference| {
            format!(
                "{agent_command} threads continue {}",
                quote_shell_double_arg(&reference)
            )
        }),
        "antigravity" => exact_reference.map(|reference| {
            if input.acp_mode {
                crate::acp::spec::build_acp_host_launch_command_with_profile(
                    "antigravity",
                    Some(&agent_command),
                    Some(&reference),
                    input.acp_approval_level,
                    &[],
                    input.acp_model.as_deref(),
                    input.acp_effort.as_deref(),
                    false,
                    input.acp_read_only,
                    &input.acp_profile,
                )
            } else {
                format!(
                    "{agent_command} --conversation {}",
                    quote_shell_double_arg(&reference)
                )
            }
        }),
        "hermes-agent" => {
            if input.acp_mode {
                Some(
                    crate::acp::spec::build_acp_host_launch_command_with_profile(
                        "hermes",
                        Some(agent_command),
                        exact_reference.as_deref(),
                        input.acp_approval_level,
                        &[],
                        input.acp_model.as_deref(),
                        input.acp_effort.as_deref(),
                        false,
                        input.acp_read_only,
                        &input.acp_profile,
                    ),
                )
            } else {
                exact_reference.map(|reference| {
                    format!(
                        "{} --resume {}",
                        without_hermes_route_options(agent_command),
                        quote_shell_double_arg(&reference)
                    )
                })
            }
        }
        "codebuddy" | "command-code" | "copilot" | "droid" | "dsh" | "qoder" | "zcode" => {
            exact_reference.map(|reference| {
                format!(
                    "{agent_command} --resume {}",
                    quote_shell_double_arg(&reference)
                )
            })
        }
        "grok" => {
            if input.acp_mode {
                return Some(
                    crate::acp::spec::build_acp_host_launch_command_with_profile(
                        "grok",
                        Some(&agent_command),
                        exact_reference.as_deref(),
                        input.acp_approval_level,
                        &[],
                        input.acp_model.as_deref(),
                        input.acp_effort.as_deref(),
                        false,
                        input.acp_read_only,
                        &input.acp_profile,
                    ),
                );
            }
            exact_reference.map(|reference| {
                format!("{agent_command} -r {}", quote_shell_double_arg(&reference))
            })
        }
        "freebuff" => exact_reference.map(|reference| {
            format!(
                "{agent_command} --continue {}",
                quote_shell_double_arg(&reference)
            )
        }),
        "kiro" => exact_reference.map(|reference| {
            if input.acp_mode {
                native_acp_resume_command("kiro", agent_command, &reference, input)
            } else {
                format!(
                    "{agent_command} --resume-id {}",
                    quote_shell_double_arg(&reference)
                )
            }
        }),
        // fx and a saved local ACP command run only in Chat View.
        "fx" => exact_reference
            .map(|reference| native_acp_resume_command("fx", agent_command, &reference, input)),
        "muse" => {
            if input.acp_mode {
                return Some(
                    crate::acp::spec::build_acp_host_launch_command_with_profile(
                        "muse",
                        Some(&agent_command),
                        exact_reference.as_deref(),
                        input.acp_approval_level,
                        &[],
                        input.acp_model.as_deref(),
                        input.acp_effort.as_deref(),
                        false,
                        input.acp_read_only,
                        &input.acp_profile,
                    ),
                );
            }
            exact_reference.map(|reference| {
                format!(
                    "{agent_command} resume {}",
                    quote_shell_double_arg(&reference)
                )
            })
        }
        local if crate::acp::local_command::is_local_family(local) => exact_reference
            .map(|reference| native_acp_resume_command(local, agent_command, &reference, input)),
        // CDXC:AgentProviders 2026-10-06 DECISION: "Resume. `empryo --session <id>`. The process-identity scan reads `--session` from argv." SEE-ALSO: extract_agent_process_session_id in server/src/zmx/process_identity.rs.
        // A session with no written folder: see `get_empryo_session_reference`.
        "omp" | "empryo" => {
            if agent_id == "omp" && input.acp_mode {
                let resume_ref = match omp_wake_reference(input, exact_reference) {
                    OmpWakeReference::Resume(reference) => Some(reference),
                    OmpWakeReference::Fresh | OmpWakeReference::None => None,
                };
                return Some(
                    crate::acp::spec::build_acp_host_launch_command_with_profile(
                        "omp",
                        Some(agent_command),
                        resume_ref.as_deref(),
                        input.acp_approval_level,
                        &[],
                        input.acp_model.as_deref(),
                        input.acp_effort.as_deref(),
                        false,
                        input.acp_read_only,
                        &input.acp_profile,
                    ),
                );
            }
            match omp_wake_reference(input, exact_reference) {
                OmpWakeReference::Resume(reference) => Some(format!(
                    "{agent_command} --session {}",
                    quote_shell_double_arg(&reference)
                )),
                OmpWakeReference::Fresh => Some(agent_command.to_string()),
                OmpWakeReference::None => (agent_id == "empryo").then(|| agent_command.to_string()),
            }
        }
        "codex" => {
            if input.acp_mode {
                if input.missing_saved_codex_identity() {
                    return None;
                }
                let resume_ref = codex_exact_reference.as_deref().filter(|exact| {
                    input.codex_saved_history
                        || !is_uuid(exact)
                        || codex_rollout_written(input, exact)
                });
                return Some(
                    crate::acp::spec::build_acp_host_launch_command_with_profile(
                        "codex",
                        Some(agent_command),
                        resume_ref,
                        input.acp_approval_level,
                        &[],
                        input.acp_model.as_deref(),
                        input.acp_effort.as_deref(),
                        false,
                        input.acp_read_only,
                        &input.acp_profile,
                    ),
                );
            }
            let reference = codex_reference?;
            // See `codex_rollout_written`: a thread Codex never saved starts fresh.
            if codex_exact_reference
                .as_deref()
                .is_some_and(|exact| is_uuid(exact) && !codex_rollout_written(input, exact))
            {
                return Some(agent_command.to_string());
            }
            if options.display {
                return Some(if let Some(exact) = codex_exact_reference {
                    build_codex_resume_invocation(agent_command, &quote_shell_double_arg(&exact))
                } else {
                    format!(
                        "{}  # lookup Codex session id by title",
                        build_codex_resume_invocation(
                            agent_command,
                            &quote_shell_double_arg(&reference)
                        )
                    )
                });
            }
            if let Some(exact) = codex_exact_reference {
                Some(build_codex_validated_resume_command(agent_command, &exact))
            } else {
                Some(build_codex_resume_lookup_command(agent_command, &reference))
            }
        }
        "claude" => {
            if input.acp_mode {
                let resume_ref = claude_exact_reference.as_deref().filter(|exact| {
                    get_claude_session_id(Some(exact))
                        .is_none_or(|id| claude_transcript_written(input, &id))
                });
                return Some(
                    crate::acp::spec::build_acp_host_launch_command_with_profile(
                        "claude",
                        Some(agent_command),
                        resume_ref,
                        input.acp_approval_level,
                        &[],
                        input.acp_model.as_deref(),
                        input.acp_effort.as_deref(),
                        false,
                        input.acp_read_only,
                        &input.acp_profile,
                    ),
                );
            }
            // CDXC:SessionChat 2026-10-09 WHY:
            // A session whose Claude has no conversation yet has nothing to lose, so a wake starts it fresh under the same session id instead of resuming. A wake used to resume whatever id the session held, and a Claude that quit before its first message printed "No conversation found with session ID" and fell back to the shell, so the automatic send recovery and Fix it (session_chat_queue_runtime/send_heal.rs) both failed on it. Every wake now follows the account switch's rule (CDXC:AgentProviders 2026-10-04 above).
            if let Some(id) = claude_exact_reference
                .as_deref()
                .and_then(|exact| get_claude_session_id(Some(exact)))
                .filter(|id| !claude_transcript_written(input, id))
            {
                return Some(build_claude_fresh_invocation(
                    agent_command,
                    &quote_shell_double_arg(&id),
                ));
            }
            if let Some(exact) = claude_exact_reference {
                let resume_invocation =
                    build_claude_resume_invocation(agent_command, &quote_shell_double_arg(&exact));
                #[cfg(not(windows))]
                if !options.display {
                    return Some(build_claude_attach_or_resume_command(
                        agent_command,
                        &exact,
                        resume_invocation,
                    ));
                }
                return Some(resume_invocation);
            }
            let resume_title = resume_title?;
            if options.display {
                Some(format!(
                    "{}  # lookup Claude session id by title",
                    build_claude_resume_invocation(
                        agent_command,
                        &quote_shell_double_arg(&resume_title)
                    )
                ))
            } else {
                Some(build_claude_resume_lookup_command(
                    agent_command,
                    input,
                    &resume_title,
                ))
            }
        }
        "opencode" => {
            if input.acp_mode {
                return Some(
                    crate::acp::spec::build_acp_host_launch_command_with_profile(
                        "opencode",
                        Some(agent_command),
                        opencode_reference.as_deref(),
                        input.acp_approval_level,
                        &[],
                        input.acp_model.as_deref(),
                        input.acp_effort.as_deref(),
                        false,
                        input.acp_read_only,
                        &input.acp_profile,
                    ),
                );
            }
            if let Some(reference) = opencode_reference {
                return Some(format!(
                    "{agent_command} --session {}",
                    quote_shell_double_arg(&reference)
                ));
            }
            let resume_title = resume_title?;
            if options.display {
                Some(format!(
                    "{agent_command} -s {}  # lookup session id in OpenCode session list",
                    quote_shell_double_arg(&resume_title)
                ))
            } else {
                Some(build_opencode_resume_command(
                    agent_command,
                    &resume_title,
                    agent_lookup_command,
                ))
            }
        }
        "pi" => {
            if input.acp_mode {
                let written_path = input
                    .agent_session_path
                    .as_deref()
                    .map(str::trim)
                    .filter(|p| !p.is_empty() && crate::resume_lookup::expand_home(p).is_file())
                    .map(str::to_string);
                let resume_ref = written_path.or_else(|| {
                    input
                        .agent_session_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                });
                return Some(
                    crate::acp::spec::build_acp_host_launch_command_with_profile(
                        "pi",
                        Some(agent_command),
                        resume_ref.as_deref(),
                        input.acp_approval_level,
                        &[],
                        input.acp_model.as_deref(),
                        input.acp_effort.as_deref(),
                        false,
                        input.acp_read_only,
                        &input.acp_profile,
                    ),
                );
            }
            pi_reference.and_then(|_| build_pi_resume_command(agent_command, input))
        }
        "rovodev" => {
            exact_reference.map(|reference| build_rovodev_resume_command(agent_command, &reference))
        }
        _ => None,
    }
}

/// The `ghostex acp-host` line that resumes Native session `reference` of `family`.
fn native_acp_resume_command(
    family: &str,
    agent_command: &str,
    reference: &str,
    input: &AgentResumeInput,
) -> String {
    crate::acp::spec::build_acp_host_launch_command_with_profile(
        family,
        Some(agent_command),
        Some(reference),
        input.acp_approval_level,
        &[],
        input.acp_model.as_deref(),
        input.acp_effort.as_deref(),
        false,
        input.acp_read_only,
        &input.acp_profile,
    )
}

pub(crate) fn build_agent_resume_copy_command(input: &AgentResumeInput) -> Option<String> {
    let agent_id = restorable_agent_id(input.agent_id.as_deref())?;
    let agent_command = input.agent_command.as_deref()?;
    let exact_reference = get_exact_agent_session_reference(agent_id, input);
    match agent_id {
        "amp" => exact_reference.map(|reference| {
            format!(
                "{agent_command} threads continue {}",
                quote_shell_double_arg(&reference)
            )
        }),
        "antigravity" => exact_reference.map(|reference| {
            format!(
                "{agent_command} --conversation {}",
                quote_shell_double_arg(&reference)
            )
        }),
        "codebuddy" | "command-code" | "copilot" | "droid" | "dsh" | "hermes-agent" | "qoder"
        | "zcode" => exact_reference.map(|reference| {
            format!(
                "{agent_command} --resume {}",
                quote_shell_double_arg(&reference)
            )
        }),
        "grok" => exact_reference
            .map(|reference| format!("{agent_command} -r {}", quote_shell_double_arg(&reference))),
        "muse" => exact_reference.map(|reference| {
            format!(
                "{agent_command} resume {}",
                quote_shell_double_arg(&reference)
            )
        }),
        "freebuff" => exact_reference.map(|reference| {
            format!(
                "{agent_command} --continue {}",
                quote_shell_double_arg(&reference)
            )
        }),
        "kiro" => exact_reference.map(|reference| {
            format!(
                "{agent_command} --resume-id {}",
                quote_shell_double_arg(&reference)
            )
        }),
        "omp" | "empryo" => exact_reference.map(|reference| {
            format!(
                "{agent_command} --session {}",
                quote_shell_double_arg(&reference)
            )
        }),
        "codex" => get_codex_session_reference(input).map(|reference| {
            build_codex_resume_invocation(agent_command, &quote_shell_double_arg(&reference))
        }),
        "claude" => get_claude_session_reference(input).map(|reference| {
            build_claude_resume_invocation(agent_command, &quote_shell_double_arg(&reference))
        }),
        "opencode" => get_opencode_session_reference(input).map(|reference| {
            format!(
                "{agent_command} --session {}",
                quote_shell_double_arg(&reference)
            )
        }),
        "pi" => build_pi_resume_command(agent_command, input),
        "rovodev" => {
            exact_reference.map(|reference| build_rovodev_resume_command(agent_command, &reference))
        }
        _ => None,
    }
}

pub(crate) fn build_agent_resume_fallback_command(input: &AgentResumeInput) -> Option<String> {
    let agent_id = restorable_agent_id(input.agent_id.as_deref())?;
    let agent_command = input.agent_command.as_deref()?;
    let agent_lookup_command = input
        .agent_lookup_command
        .as_deref()
        .unwrap_or(agent_command);
    let resume_title = agent_resume_title(agent_id, input)?;
    match agent_id {
        "codex" => {
            let exact = get_codex_session_reference(input)?;
            // A failed Native restore must leave the saved conversation available
            // for retry, never fall through to a same-title CLI conversation.
            if input.acp_mode && input.codex_saved_history {
                return None;
            }
            // A fresh start (no saved thread) has no conversation to fall back to.
            let fresh = is_uuid(&exact) && !codex_rollout_written(input, &exact);
            (exact != resume_title && !fresh)
                .then(|| build_codex_resume_lookup_command(agent_command, &resume_title))
        }
        // CDXC:AgentProviders 2026-10-21 WHY:
        // The title lookup only helps when the saved reference is not a conversation id. A conversation id either resumes its written transcript or starts fresh under that id (see `build_agent_resume_command`), so when that fails (an account without a saved login: cswap's "Account-3 has no stored credentials") the lookup can only find the same conversation or a wrong one. It used to run anyway, scanned every transcript on the computer for minutes (session G2nir) and held the shell, so `ghostex agents switch-account` could not take over.
        "claude" => {
            let exact = get_claude_session_reference(input)?;
            if get_claude_session_id(Some(&exact)).is_some() {
                return None;
            }
            Some(build_claude_resume_lookup_command(
                agent_command,
                input,
                &resume_title,
            ))
        }
        "opencode" => {
            if input.acp_mode {
                return None;
            }
            let exact = get_opencode_session_reference(input)?;
            (exact != resume_title).then(|| {
                build_opencode_resume_command(agent_command, &resume_title, agent_lookup_command)
            })
        }
        _ => None,
    }
}

/// The CLI-family agent id resume planning keys off. A built-in id passes
/// through; Neon Hub is OpenCode; a `custom-…` configuration id resolves to the family its icon
/// declares (custom config icon first, then the session's launch icon), using
/// the same icon-to-id mapping as accept-all resolution. An unresolvable id is
/// returned unchanged so it still fails `restorable_agent_id` explicitly.
pub(crate) fn resume_agent_family_id(
    agent_id: Option<String>,
    agent_config: &Map<String, Value>,
    launch_settings: &Map<String, Value>,
) -> Option<String> {
    let configured = agent_id?;
    if let Some(family) = ghostex_gx_protocol::agent_presets::preset_agent_family(&configured) {
        return Some(family.to_string());
    }
    if !is_custom_agent_id(&configured) {
        return Some(configured);
    }
    /*
    CDXC:AgentProviders 2026-10-06 WHY:
    Before Empryo was a built-in agent it ran as a custom agent with no icon, so those rows named no CLI family and a row that had already run woke to nothing (a session that ran gets only a resume command). A custom agent whose command runs Empryo is the Empryo family, the spec's "old Empryo rows keep opening"; other custom wrappers keep the icon rule.
    */
    let runs_empryo = [
        read_text_from_map(agent_config, "command"),
        read_text_from_map(agent_config, "agentCommand"),
        read_text_from_map(launch_settings, "agentCommand"),
    ]
    .iter()
    .any(|command| command_runs_empryo(command.as_deref()));
    let icon = read_text_from_map(agent_config, "icon")
        .or_else(|| read_text_from_map(launch_settings, "icon"));
    if icon.as_deref() == Some("acp") {
        // "Works like: Any ACP agent" (acp/local_command.rs).
        if let Some(family) = crate::acp::local_command::family_for_custom_agent(&configured) {
            return Some(family);
        }
    }
    icon.and_then(|icon| agent_icon_family(&icon))
        .or_else(|| runs_empryo.then(|| "empryo".to_string()))
        .or(Some(configured))
}

fn is_custom_agent_id(agent_id: &str) -> bool {
    agent_id.trim().to_ascii_lowercase().starts_with("custom-")
}

fn command_runs_empryo(command: Option<&str>) -> bool {
    command.and_then(infer_agent_id_from_command).as_deref() == Some("empryo")
}

pub(crate) fn restorable_agent_id(value: Option<&str>) -> Option<&str> {
    let value = value?.trim();
    match value {
        "amp" | "antigravity" | "claude" | "codebuddy" | "codex" | "command-code" | "copilot"
        | "devin" | "droid" | "dsh" | "empryo" | "freebuff" | "grok" | "hermes-agent" | "kimi"
        | "kiro" | "muse" | "omp" | "openclaude" | "opencode" | "pi" | "qoder" | "rovodev"
        | "zcode" | "fx" => Some(value),
        _ if crate::acp::local_command::is_local_family(value) => Some(value),
        _ => None,
    }
}

pub(crate) fn get_exact_agent_session_reference(
    agent_id: &str,
    input: &AgentResumeInput,
) -> Option<String> {
    match agent_id {
        "codex" => get_codex_session_reference(input),
        "cursor" => get_cursor_session_reference(input),
        "omp" => get_omp_session_reference(input),
        "pi" => get_pi_session_reference(input),
        "empryo" => get_empryo_session_reference(input),
        "dsh" => input
            .agent_session_id
            .clone()
            .filter(|id| crate::session_chat_dsh::is_safe_dsh_session_id(id)),
        "muse" => input
            .agent_session_id
            .clone()
            .filter(|id| crate::acp::driver_muse::mirror::is_safe_session_id(id)),
        "command-code" => input
            .agent_session_id
            .clone()
            .filter(|id| crate::session_chat_commandcode::is_safe_commandcode_session_id(id)),
        _ => input.agent_session_id.clone(),
    }
}

/// CDXC:SessionIdentity 2026-10-06 WHY:
/// Empryo reports its session id when it mounts but writes `.empryo/sessions/<id>/` only with the first prompt, so waking a session that slept before its first message ran `empryo --session <id>` for a folder that never existed and Empryo printed "Session not found" (seen live 2026-10-06). Only a written session folder resumes; a session without one is seeded a fresh folder before it wakes (`seed_empryo_wake_session`), and a plan built without that seeding runs a fresh `empryo` (a missing resume command would leave the pane unstarted).
fn get_empryo_session_reference(input: &AgentResumeInput) -> Option<String> {
    let session_id = input.agent_session_id.as_deref()?.trim();
    if !crate::session_chat_empryo_mirror::is_safe_empryo_session_id(session_id) {
        return None;
    }
    let written = |folder: &std::path::Path| {
        folder.join("meta.json").is_file() || folder.join("session.jsonl").is_file()
    };
    let hook_folder = input
        .agent_session_path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(crate::resume_lookup::expand_home)
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf));
    let mut candidates = hook_folder.into_iter().chain(
        [
            input.project_path.as_deref().map(std::path::PathBuf::from),
            Some(crate::resume_lookup::home_dir()),
        ]
        .into_iter()
        .flatten()
        .map(|root| root.join(".empryo").join("sessions").join(session_id)),
    );
    candidates
        .any(|folder| written(&folder))
        .then(|| session_id.to_string())
}

pub(crate) fn get_codex_session_reference(input: &AgentResumeInput) -> Option<String> {
    let session_id = input.agent_session_id.as_deref()?.trim();
    if session_id.is_empty() {
        return None;
    }
    get_uuid_from_text(session_id).or_else(|| Some(session_id.to_string()))
}

pub(crate) fn get_claude_session_reference(input: &AgentResumeInput) -> Option<String> {
    input
        .agent_session_id
        .clone()
        .or_else(|| get_claude_session_id(input.agent_session_path.as_deref()))
        .or_else(|| get_claude_session_id_from_stored_commands(&input.stored_command_candidates))
}

pub(crate) fn get_opencode_session_reference(input: &AgentResumeInput) -> Option<String> {
    input.agent_session_id.clone()
}

pub(crate) fn get_pi_session_reference(input: &AgentResumeInput) -> Option<String> {
    input
        .agent_session_path
        .clone()
        .or_else(|| input.agent_session_id.clone())
}

/// CDXC:SessionIdentity 2026-10-06 WHY:
/// Pi writes its session file only once the first message exists, while Ghostex knows the session's id from launch (`--session-id`, see agents/pi_session_id.rs) and its future path from the SessionStart hook. Waking a session that slept before its first message with `--session <path>` asked Pi for a file that was never written, so a written file resumes by path and anything else reopens the same id with `--session-id`, which Pi creates when it is missing.
fn build_pi_resume_command(agent_command: &str, input: &AgentResumeInput) -> Option<String> {
    let written = |path: &str| crate::resume_lookup::expand_home(path).is_file();
    if let Some(path) = input
        .agent_session_path
        .as_deref()
        .map(str::trim)
        .filter(|path| written(path))
    {
        return Some(format!(
            "{agent_command} --session {}",
            quote_shell_double_arg(path)
        ));
    }
    let id = input
        .agent_session_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty());
    match id {
        Some(id) if super::pi_session_id::is_pi_session_id(id) => {
            match crate::session_chat::resolve_session_chat_transcript_path(
                crate::session_chat::SessionChatTranscriptAgent::Pi,
                Some(id),
                None,
            ) {
                Some(path) => Some(format!(
                    "{agent_command} --session {}",
                    quote_shell_double_arg(&path.to_string_lossy())
                )),
                None => Some(format!("{agent_command} --session-id {id}")),
            }
        }
        _ => get_pi_session_reference(input).map(|reference| {
            format!(
                "{agent_command} --session {}",
                quote_shell_double_arg(&reference)
            )
        }),
    }
}

enum OmpWakeReference {
    Resume(String),
    /// Every reference this session had was refused by the agent: start it fresh.
    Fresh,
    None,
}

/// What an OMP or Empryo wake resumes. A reference the agent already answered with `Session
/// "<ref>" not found.` is never run again (GitHub #456, session_chat_queue_runtime/resume_missing.rs):
/// the saved conversation file is tried by path when the id was refused, and once nothing is left
/// the agent starts fresh in the same session.
fn omp_wake_reference(input: &AgentResumeInput, exact: Option<String>) -> OmpWakeReference {
    let refused = |reference: &str| {
        input
            .rejected_references
            .iter()
            .any(|seen| seen == reference)
    };
    match exact {
        Some(reference) if !refused(&reference) => OmpWakeReference::Resume(reference),
        Some(_) => input
            .agent_session_path
            .as_deref()
            .map(str::trim)
            .filter(|path| !path.is_empty() && !refused(path))
            .filter(|path| crate::resume_lookup::expand_home(path).is_file())
            .map_or(OmpWakeReference::Fresh, |path| {
                OmpWakeReference::Resume(path.to_string())
            }),
        // A session whose only reference was refused (its saved file was gone, so the id no
        // longer passes `get_omp_session_reference`) has nothing left to reopen either.
        None if input
            .agent_session_id
            .as_deref()
            .is_some_and(|id| refused(id)) =>
        {
            OmpWakeReference::Fresh
        }
        None => OmpWakeReference::None,
    }
}

/// CDXC:SessionIdentity 2026-09-14 WHY:
/// Older live scans could stamp a recycled TTY's foreign OMP transcript into a new session. Refuse that stored identity at wake time so restarting does not turn the bad observation into a real cross-project resume.
fn get_omp_session_reference(input: &AgentResumeInput) -> Option<String> {
    let id = input.agent_session_id.as_deref()?;
    if let Some(path) = input.agent_session_path.as_deref() {
        let path = crate::resume_lookup::expand_home(path);
        let head =
            crate::session_chat_paths::read_transcript_head_complete_lines(&path, 64 * 1024)?;
        let mut lines = head.lines();
        let mut header: Value = serde_json::from_str(lines.next()?).ok()?;
        // OMP can reserve its first row for an auto-generated title before the session header.
        if header.get("type").and_then(Value::as_str) == Some("title") {
            header = serde_json::from_str(lines.next()?).ok()?;
        }
        if header.get("type")?.as_str()? != "session" || header.get("id")?.as_str()? != id {
            return None;
        }
        let cwd = std::path::Path::new(header.get("cwd")?.as_str()?);
        let project = std::path::Path::new(input.project_path.as_deref()?);
        if cwd != project
            && std::fs::canonicalize(cwd).ok()? != std::fs::canonicalize(project).ok()?
        {
            return None;
        }
    }
    Some(id.to_string())
}

#[cfg(test)]
mod account_switch_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_grok_in_the_terminal_switches_with_line_breaks_in_its_command() {
        let project = json!({"path": "/tmp/p", "customAgents": [], "launchSettings": {}});
        let resume = |agent: &str, note: &str| {
            let session = json!({"agentId": agent, "runtimeSettings": {
                "agentCommand": format!("{agent} --rules '{note}'"),
                "agentSessionId": "3b3ced0c-fc12-49be-a39d-ddbeef9feabd",
            }});
            account_switch_resume_command(&project, &session, &normalize_agent_settings(None))
        };
        assert!(resume("grok", "one\ntwo").is_some_and(|command| command.contains("'one\ntwo'")));
        assert_eq!(resume("grok", "one\rtwo"), None);
        assert_eq!(resume("claude", "one\ntwo"), None);
        assert!(resume("claude", "one two").is_some());
    }
}

#[cfg(test)]
mod omp_resume_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn omp_resume_rejects_foreign_cwd_and_mismatched_id() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("session.jsonl");
        let project = json!({"path": temp.path(), "customAgents": [], "launchSettings": {}});
        let session = json!({"agentId": "omp", "runtimeSettings": {
            "agentCommand": "omp", "agentSessionId": "omp-id", "agentSessionPath": path,
        }});
        let settings = normalize_agent_settings(None);
        for (id, cwd, valid) in [
            ("omp-id", "/another-project", false),
            ("another-id", temp.path().to_str().unwrap(), false),
            ("omp-id", temp.path().to_str().unwrap(), true),
        ] {
            std::fs::write(
                &path,
                format!(
                    "{{\"type\":\"title\",\"title\":\"OMP test\"}}\n{}\n",
                    json!({"type": "session", "id": id, "cwd": cwd})
                ),
            )
            .unwrap();
            let plan = build_agent_resume_plan(&project, &session, &settings);
            assert_eq!(plan.get("primaryCommand").is_some(), valid);
            assert_eq!(plan.get("copyCommand").is_some(), valid);
            if valid {
                assert_eq!(plan["primaryCommand"], "omp --session \"omp-id\"");
            } else {
                assert_eq!(plan["startupTextDisposition"], "none");
            }
        }
    }

    /// GitHub #456: a reference OMP answered with "Session not found" is never resumed again.
    #[test]
    fn omp_wake_skips_refused_references_then_starts_fresh() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("session.jsonl");
        std::fs::write(
            &path,
            format!(
                "{}\n",
                json!({"type": "session", "id": "omp-id", "cwd": temp.path()})
            ),
        )
        .unwrap();
        let path = path.to_str().unwrap().to_string();
        let project = json!({"path": temp.path(), "customAgents": [], "launchSettings": {}});
        let settings = normalize_agent_settings(None);
        let plan_for = |runtime: serde_json::Value| {
            let session = json!({"agentId": "omp", "runtimeSettings": runtime});
            build_agent_resume_plan(&project, &session, &settings)["primaryCommand"].clone()
        };
        let with_path = |rejected: serde_json::Value| {
            json!({"agentCommand": "omp", "agentSessionId": "omp-id",
                "agentSessionPath": path, "agentResumeRejected": rejected})
        };
        assert_eq!(plan_for(with_path(json!([]))), "omp --session \"omp-id\"");
        // The id was refused: the saved file is tried by path.
        assert_eq!(
            plan_for(with_path(json!(["omp-id"]))),
            format!("omp --session \"{path}\"")
        );
        // The file was refused too: OMP starts fresh, with no `--session`.
        assert_eq!(plan_for(with_path(json!(["omp-id", path]))), "omp");
        // Only an id, refused: fresh. An id nobody refused still resumes.
        assert_eq!(
            plan_for(json!({"agentCommand": "omp", "agentSessionId": "omp-id",
                "agentResumeRejected": ["omp-id"]})),
            "omp"
        );
        assert_eq!(
            plan_for(json!({"agentCommand": "omp", "agentSessionId": "new-id",
                "agentResumeRejected": ["omp-id"]})),
            "omp --session \"new-id\""
        );
    }
}

pub(crate) fn get_cursor_session_reference(input: &AgentResumeInput) -> Option<String> {
    get_cursor_chat_session_id(input.agent_session_id.as_deref())
        .or_else(|| get_cursor_chat_session_id(input.agent_session_path.as_deref()))
        .or_else(|| {
            get_cursor_chat_session_id_from_stored_commands(&input.stored_command_candidates)
        })
}

pub(crate) fn get_cursor_chat_session_id(value: Option<&str>) -> Option<String> {
    let normalized = value?.trim();
    if normalized.is_empty() {
        return None;
    }
    if is_uuid(normalized) {
        return Some(normalized.to_ascii_lowercase());
    }
    let normalized_path = normalized.replace('\\', "/");
    let marker = "/agent-transcripts/";
    let index = normalized_path.to_ascii_lowercase().find(marker)?;
    let tail = &normalized_path[index + marker.len()..];
    let segment = tail.split('/').next()?.trim();
    is_uuid(segment).then(|| segment.to_ascii_lowercase())
}

pub(crate) fn get_cursor_chat_session_id_from_stored_commands(
    candidates: &[String],
) -> Option<String> {
    candidates
        .iter()
        .filter_map(|candidate| get_resume_flag_value_from_stored_command(candidate, "--resume"))
        .find_map(|value| get_cursor_chat_session_id(Some(&value)))
}

pub(crate) fn get_claude_session_id_from_stored_commands(candidates: &[String]) -> Option<String> {
    candidates
        .iter()
        .filter_map(|candidate| get_resume_flag_value_from_stored_command(candidate, "--resume"))
        .find_map(|value| get_claude_session_id(Some(&value)))
}

pub(crate) fn get_claude_session_id(value: Option<&str>) -> Option<String> {
    let normalized = value?.trim();
    if normalized.is_empty() {
        return None;
    }
    if let Some(uuid) = get_uuid_from_text(normalized) {
        return Some(uuid);
    }
    let cleaned = normalized.trim_end_matches(".jsonl");
    if is_claude_ses_id(cleaned) {
        return Some(cleaned.to_string());
    }
    let normalized_path = normalized.replace('\\', "/");
    normalized_path
        .split('/')
        .filter_map(|part| {
            let candidate = part.trim_end_matches(".jsonl");
            is_claude_ses_id(candidate).then(|| candidate.to_string())
        })
        .next_back()
}

pub(crate) fn is_claude_ses_id(value: &str) -> bool {
    value.strip_prefix("ses_").is_some_and(|rest| {
        !rest.is_empty() && rest.chars().all(|char| char.is_ascii_alphanumeric())
    })
}

pub(crate) fn get_resume_flag_value_from_stored_command(
    command: &str,
    flag: &str,
) -> Option<String> {
    let bytes = command.as_bytes();
    let flag_bytes = flag.as_bytes();
    let mut index = 0;
    while index + flag_bytes.len() <= bytes.len() {
        if &bytes[index..index + flag_bytes.len()] != flag_bytes {
            index += 1;
            continue;
        }
        if index > 0 && !bytes[index - 1].is_ascii_whitespace() {
            index += 1;
            continue;
        }
        let mut cursor = index + flag_bytes.len();
        if bytes.get(cursor) == Some(&b'=') {
            cursor += 1;
        } else if bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
                cursor += 1;
            }
        } else {
            index += 1;
            continue;
        }
        if cursor >= bytes.len() {
            return None;
        }
        let quote = match bytes[cursor] {
            b'\'' | b'"' => {
                cursor += 1;
                Some(bytes[cursor - 1])
            }
            _ => None,
        };
        let start = cursor;
        while cursor < bytes.len() {
            let byte = bytes[cursor];
            if quote == Some(byte)
                || (quote.is_none()
                    && (byte.is_ascii_whitespace() || matches!(byte, b';' | b'&' | b'|')))
            {
                break;
            }
            cursor += 1;
        }
        let value = command[start..cursor].trim();
        if !value.is_empty() {
            return Some(value.to_string());
        }
        index = cursor.saturating_add(1);
    }
    None
}

pub(crate) fn collect_stored_agent_resume_command_candidates(session: &Value) -> Vec<String> {
    let runtime_settings = object_field(session, "runtimeSettings");
    let launch_settings = object_field(session, "launchSettings");
    let launch_plan = launch_settings
        .get("agentLaunchPlan")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let resume_plan = launch_settings
        .get("agentResumePlan")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let values = [
        read_text_from_map(&runtime_settings, "agentResumeCommand"),
        read_text_from_map(&runtime_settings, "resumeCommand"),
        read_text_from_map(&runtime_settings, "resumeFallbackCommand"),
        read_text_from_map(&runtime_settings, "copyCommand"),
        read_text_from_map(&runtime_settings, "startupText"),
        read_text_from_map(&launch_settings, "agentResumeCommand"),
        read_text_from_map(&launch_settings, "resumeCommand"),
        read_text_from_map(&launch_settings, "resumeFallbackCommand"),
        read_text_from_map(&launch_settings, "copyCommand"),
        read_text_from_map(&launch_settings, "startupText"),
        read_text_from_map(&launch_plan, "command"),
        read_text_from_map(&launch_plan, "startupText"),
        read_text_from_map(&resume_plan, "primaryCommand"),
        read_text_from_map(&resume_plan, "copyCommand"),
        read_text_from_map(&resume_plan, "displayCommand"),
        read_text_from_map(&resume_plan, "startupText"),
    ];
    let mut output = Vec::new();
    for value in values.into_iter().flatten() {
        if !output.iter().any(|candidate| candidate == &value) {
            output.push(value);
        }
    }
    output
}

/// The title a resume looks the conversation up by. Pi resumes by its session file, never by title; Codex rows stored before ingest dropped Codex's ` | <project>` title segment still carry it (see `strip_codex_project_title_suffix`).
fn agent_resume_title(agent_id: &str, input: &AgentResumeInput) -> Option<String> {
    match agent_id {
        "pi" => None,
        "codex" => trusted_resume_title_for_input(input).and_then(|title| {
            strip_codex_project_title_suffix(&title, input.project_path.as_deref())
        }),
        _ => trusted_resume_title_for_input(input),
    }
}

pub(crate) fn trusted_resume_title_for_input(input: &AgentResumeInput) -> Option<String> {
    let title = input.title.as_deref()?;
    let title_source = normalize_title_source(input.title_source.as_deref(), title);
    if title_source == "placeholder" {
        return None;
    }
    let visible = get_visible_terminal_title(title)?.trim().to_string();
    (!visible.is_empty() && !is_rejected_resume_title(&visible)).then_some(visible)
}

pub(crate) fn build_rovodev_resume_command(agent_command: &str, session_reference: &str) -> String {
    let quoted = quote_shell_double_arg(session_reference);
    let words: Vec<String> =
        std::iter::successors(command_word(agent_command, 0), |(_, end, _)| {
            command_word(agent_command, *end)
        })
        .map(|(_, _, word)| word)
        .collect();
    // Any word naming the Rovo CLI may be followed by `run`: a wrapper's argument, such as
    // `env -C /tmp/rovo rovo run`, can name it too.
    let runs_rovo_cli = words
        .windows(2)
        .any(|pair| is_rovo_cli_word(&pair[0]) && pair[1] == "run");
    if words.iter().any(|word| word == "rovodev") || runs_rovo_cli {
        format!("{agent_command} --restore {quoted}")
    } else if words.iter().any(|word| is_rovo_cli_word(word)) {
        format!("{agent_command} run --restore {quoted}")
    } else {
        format!("{agent_command} rovodev run --restore {quoted}")
    }
}

/// A command word that starts the Rovo CLI, which takes `run` directly where the Atlassian CLI
/// takes `rovodev run`: `rovo`, a path to it, or its Windows `rovo.cmd` launcher.
fn is_rovo_cli_word(word: &str) -> bool {
    let word = word.to_ascii_lowercase();
    let name = word.rsplit(['/', '\\']).next().unwrap_or(&word);
    matches!(name, "rovo" | "rovo.cmd" | "rovo.exe")
}

#[cfg(test)]
mod rovodev_resume_tests {
    use super::*;

    #[test]
    fn rovo_cli_restores_after_run_and_acli_after_rovodev_run() {
        let id = "019fd39d-a9c3-7000-b87f-5ac5c34a9778";
        let quoted = quote_shell_double_arg(id);
        for (command, base) in [
            ("rovo run", "rovo run"),
            ("rovo", "rovo run"),
            (
                "/Users/me/.local/bin/rovo run --yolo",
                "/Users/me/.local/bin/rovo run --yolo",
            ),
            ("acli rovodev run", "acli rovodev run"),
            ("acli", "acli rovodev run"),
            ("'rovo' 'run'", "'rovo' 'run'"),
            ("acli \"rovodev\" run", "acli \"rovodev\" run"),
            (
                "\"/opt/rovo tools/rovo\" run",
                "\"/opt/rovo tools/rovo\" run",
            ),
            ("'/opt/rovo tools/rovo'", "'/opt/rovo tools/rovo' run"),
            ("env -C /tmp/rovo rovo run", "env -C /tmp/rovo rovo run"),
            ("env -C /tmp/rovo rovo", "env -C /tmp/rovo rovo run"),
            ("env FOO=1 rovo run --yolo", "env FOO=1 rovo run --yolo"),
        ] {
            assert_eq!(
                build_rovodev_resume_command(command, id),
                format!("{base} --restore {quoted}"),
                "{command}"
            );
        }
    }

    // A backslash is a path separator on Windows and an escape everywhere else.
    #[cfg(windows)]
    #[test]
    fn rovo_cmd_launcher_restores_after_run() {
        let command = r"C:\Users\me\AppData\Local\Programs\rovo\bin\rovo.cmd run";
        assert_eq!(
            build_rovodev_resume_command(command, "abc"),
            format!("{command} --restore {}", quote_shell_double_arg("abc"))
        );
    }

    #[test]
    fn rovo_cli_commands_belong_to_rovo_dev() {
        for command in [
            "rovo run",
            "/Users/me/.local/bin/rovo run --yolo",
            "acli rovodev run",
        ] {
            assert_eq!(
                infer_agent_id_from_command(command).as_deref(),
                Some("rovodev"),
                "{command}"
            );
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn build_claude_resume_lookup_command(
    agent_command: &str,
    input: &AgentResumeInput,
    resume_title: &str,
) -> String {
    let args = [
        quote_shell_arg(input.project_path.as_deref().unwrap_or_default()),
        quote_shell_arg(resume_title),
        quote_shell_arg(input.first_user_message.as_deref().unwrap_or_default()),
    ]
    .join(" ");
    let resume_invocation =
        build_claude_resume_invocation(agent_command, "\"$CLAUDE_RESUME_SESSION_ID\"");
    [
        "CLAUDE_RESUME_SESSION_ID=\"$(".to_string(),
        format!("{} claude {args}", build_resume_lookup_command()),
        ")\"".to_string(),
        "&&".to_string(),
        "test -n \"$CLAUDE_RESUME_SESSION_ID\"".to_string(),
        "&&".to_string(),
        resume_invocation,
        "||".to_string(),
        format!(
            "{{ printf '%s\\n' {}; false; }}",
            quote_shell_arg(&format!(
                "Unable to find restorable Claude session id for \"{resume_title}\"."
            ))
        ),
    ]
    .join(" ")
}

pub(crate) fn build_opencode_resume_command(
    agent_command: &str,
    resume_title: &str,
    lookup_agent_command: &str,
) -> String {
    format!(
        "{agent_command} -s \"$({lookup_agent_command} session list --format json | {} opencode {})\"",
        build_resume_lookup_command(),
        quote_shell_arg(resume_title)
    )
}

#[cfg(not(windows))]
pub(crate) fn build_codex_validated_resume_command(
    agent_command: &str,
    session_reference: &str,
) -> String {
    [
        "CODEX_RESUME_SESSION_ID=\"$(".to_string(),
        format!(
            "{} codex --exact {}",
            build_resume_lookup_command(),
            quote_shell_arg(session_reference)
        ),
        ")\"".to_string(),
        "&&".to_string(),
        "test -n \"$CODEX_RESUME_SESSION_ID\"".to_string(),
        "&&".to_string(),
        build_codex_resume_invocation(agent_command, "\"$CODEX_RESUME_SESSION_ID\""),
        "||".to_string(),
        format!(
            "{{ printf '%s\\n' {}; false; }}",
            quote_shell_arg(&format!(
                "Unable to restore Codex session \"{session_reference}\"."
            ))
        ),
    ]
    .join(" ")
}

#[cfg(not(windows))]
pub(crate) fn build_codex_resume_lookup_command(agent_command: &str, resume_title: &str) -> String {
    [
        "CODEX_RESUME_SESSION_ID=\"$(".to_string(),
        format!(
            "{} codex --title {}",
            build_resume_lookup_command(),
            quote_shell_arg(resume_title)
        ),
        ")\"".to_string(),
        "&&".to_string(),
        "test -n \"$CODEX_RESUME_SESSION_ID\"".to_string(),
        "&&".to_string(),
        build_codex_resume_invocation(agent_command, "\"$CODEX_RESUME_SESSION_ID\""),
        "||".to_string(),
        format!(
            "{{ printf '%s\\n' {}; false; }}",
            quote_shell_arg(&format!(
                "Unable to find restorable Codex session id for \"{resume_title}\"."
            ))
        ),
    ]
    .join(" ")
}

pub(crate) fn build_resume_lookup_command() -> String {
    /*
    CDXC:RemotePairing 2026-07-13:
    Resume lookups used to run as `node -e <script>` against the bundled
    code-server Node, which forced every host (including remote Linux
    packages) to carry a Node runtime for session restore. The lookups are
    now `gxserver resume-lookup <provider> ...` subcommands of this binary,
    resolved the same way agent hooks resolve their notify executable.
    */
    let executable = std::env::current_exe()
        .ok()
        .map(|path| path.to_string_lossy().to_string())
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "gxserver".to_string());
    #[cfg(windows)]
    return format!("& {} resume-lookup", quote_shell_arg(&executable));
    #[cfg(not(windows))]
    format!("{} resume-lookup", quote_shell_arg(&executable))
}

pub(crate) fn get_uuid_from_text(value: &str) -> Option<String> {
    let text = value.as_bytes();
    for start in 0..text.len().saturating_sub(35) {
        let end = start + 36;
        // `None` where a character of the text (a title in an error line) spans either end.
        if let Some(candidate) = value.get(start..end).filter(|text| is_uuid(text)) {
            return Some(candidate.to_ascii_lowercase());
        }
    }
    None
}

#[cfg(test)]
mod model_follow_resume_tests {
    use super::*;
    use serde_json::json;

    /// A resumed conversation keeps the model it ran, even when a newer version of its family is
    /// listed (agent_model_follow.rs moves only new starts from a saved pick).
    #[test]
    fn a_resumed_chat_keeps_its_older_model() {
        let session = json!({ "projectId": "P1", "sessionId": "S1", "runtimeSettings": {} });
        let command = "claude --model claude-opus-5-5 --effort high".to_string();
        assert_eq!(
            with_resume_model_pin(Some("claude"), &json!({}), &session, command.clone(), false),
            command
        );
    }
}

#[cfg(test)]
mod codex_unwritten_identity_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn clears_unwritten_codex_id_on_fresh_wake() {
        let project = json!({ "projectId": "P1", "path": "/tmp" });
        let stale_uuid = "11111111-1111-4111-8111-111111111111";
        let session = json!({
            "projectId": "P1",
            "sessionId": "S1",
            "agentId": "codex",
            "runtimeSettings": {
                "agentSessionId": stale_uuid,
                "agentSessionPath": "/tmp/nonexistent-ghostex-codex-rollout.jsonl"
            }
        });
        assert!(codex_launch_discards_unwritten_identity(
            &project,
            &session,
            &Map::new(),
            "ghostex acp-host --family codex"
        ));
    }

    #[test]
    fn keeps_codex_id_when_launch_command_resumes_it() {
        let project = json!({ "projectId": "P1", "path": "/tmp" });
        let stale_uuid = "11111111-1111-4111-8111-111111111111";
        let session = json!({
            "projectId": "P1",
            "sessionId": "S1",
            "agentId": "codex",
            "runtimeSettings": {
                "agentSessionId": stale_uuid
            }
        });
        assert!(!codex_launch_discards_unwritten_identity(
            &project,
            &session,
            &Map::new(),
            &format!("ghostex acp-host --family codex --resume {stale_uuid}")
        ));
    }

    #[test]
    fn keeps_codex_id_when_saved_history_is_recorded() {
        let project = json!({ "projectId": "P1", "path": "/tmp" });
        let stale_uuid = "11111111-1111-4111-8111-111111111111";
        let session = json!({
            "projectId": "P1",
            "sessionId": "S1",
            "agentId": "codex",
            "runtimeSettings": {
                "agentSessionId": stale_uuid,
                "firstUserMessage": "hello"
            }
        });
        assert!(!codex_launch_discards_unwritten_identity(
            &project,
            &session,
            &Map::new(),
            "ghostex acp-host --family codex"
        ));
    }

    #[test]
    fn keeps_codex_id_when_rollout_file_exists() {
        let project = json!({ "projectId": "P1", "path": "/tmp" });
        let stale_uuid = "11111111-1111-4111-8111-111111111111";
        let dir =
            std::env::temp_dir().join(format!("ghostex-codex-rollout-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create test rollout dir");
        let rollout_path = dir.join(format!("rollout-2026-12-27T12-00-00-{stale_uuid}.jsonl"));
        std::fs::write(
            &rollout_path,
            format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{stale_uuid}\"}}}}\n"),
        )
        .expect("write test rollout");
        let session = json!({
            "projectId": "P1",
            "sessionId": "S1",
            "agentId": "codex",
            "runtimeSettings": {
                "agentSessionId": stale_uuid,
                "agentSessionPath": rollout_path.to_string_lossy()
            }
        });
        let discards = codex_launch_discards_unwritten_identity(
            &project,
            &session,
            &Map::new(),
            "ghostex acp-host --family codex",
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!discards);
    }
}
