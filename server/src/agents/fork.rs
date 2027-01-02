use std::path::Path;

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::*;
use crate::domain::{DomainRepository, DomainStateError};
use crate::presentation::project_session_title_projection;
use crate::zmx::dispatch_zmx_lifecycle_endpoint;
use crate::zmx::ZmxServerContext;

#[cfg(test)]
#[path = "fork_tests.rs"]
mod tests;

pub(crate) fn fork_session(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    db: &Connection,
    context: &ZmxServerContext,
) -> Result<AgentEndpointOutput, AgentEndpointError> {
    fork_session_as(repository, lifecycle, db, context, None)
}

/// A fork, or with `side_chat_question` a side chat of the session (server/src/side_chats/): the
/// same fork, hidden from the session lists, with the session's permissions and named after its
/// question.
pub(crate) fn fork_session_as(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    db: &Connection,
    context: &ZmxServerContext,
    side_chat_question: Option<&str>,
) -> Result<AgentEndpointOutput, AgentEndpointError> {
    fork_session_with(repository, lifecycle, db, context, side_chat_question, None)
}

/// Fork from a message (the chat message menu's Fork from here, #362 / Q5402):
/// Claude Code cuts its saved JSONL at `message_id` (`fork_claude_at.rs`); every other agent
/// starts a new session of the same agent in the same folder seeded with the handover export up
/// to `message_id` (`fork_handover.rs`), linked as a fork of the original session.
pub(crate) fn fork_session_at_message(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    db: &Connection,
    context: &ZmxServerContext,
    message_id: &str,
) -> Result<AgentEndpointOutput, AgentEndpointError> {
    fork_session_with(repository, lifecycle, db, context, None, Some(message_id))
}

fn fork_session_with(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    db: &Connection,
    context: &ZmxServerContext,
    side_chat_question: Option<&str>,
    at_message: Option<&str>,
) -> Result<AgentEndpointOutput, AgentEndpointError> {
    let _identity_source =
        crate::session_identity_log::identity_write_source(if side_chat_question.is_some() {
            "sideChat"
        } else {
            "fork"
        });
    let project = require_project(repository, &lifecycle.project_id)?;
    let source_session = require_session(repository, lifecycle)?;
    /*
    CDXC:Drafts 2026-08-28:
    A draft has nothing to fork. Its CLI publishes an `agentSessionId` at
    startup, before any prompt, so `build_agent_fork_plan` below happily finds a
    restorable reference and passes the identity check — and the fork it builds
    would run `--resume <id> --fork-session` against a conversation that was
    never recorded, leaving the user with a junk non-draft session whose agent
    errors on launch. Refuse first, ahead of the plan build and every side
    effect after it. The chat menus already hide Fork for drafts; the native
    terminal action bar and the web terminal surface bar do not, so the daemon
    is the only place this can be enforced for all of them.
    */
    if session_is_draft(&source_session) {
        return Err(DomainStateError::bad_request(
            "Fork is only available after a session's first prompt. Send a prompt to this draft, then fork it.",
        )
        .into());
    }
    crate::agentbox::refuse_for_agentbox_session(&source_session, "Fork")?;
    // A fork runs On the source's hub (CDXC:AgentProviders 2026-11-27 in accounts/hub/mod.rs).
    if let Some(reason) = crate::accounts::test_server_home::session_start_refusal(
        &crate::paths::get_gxserver_paths(None),
        &source_session,
    ) {
        return Err(DomainStateError::bad_request(reason).into());
    }
    // The copy starts from the source's conversation, on the same account.
    let source_session = crate::accounts::apart::claimed(repository, source_session)?;
    crate::accounts::apart::before_start(repository, &source_session)?;
    if side_chat_question.is_some() && crate::side_chats::parent_of(&source_session).is_some() {
        return Err(DomainStateError::bad_request(
            "A side chat can't start another side chat. Start it from the main session.",
        )
        .into());
    }
    crate::accounts::launch::refuse_under_grok_sandbox(&source_session)?;
    let settings = read_agent_settings(db)?;
    // Non-Claude "Fork from here" (Q5402): start a fresh session of the same agent seeded with
    // the handover export up to `message_id`, linked as a fork of the source session.
    if let Some(message_id) = at_message {
        let is_claude =
            crate::session_chat_follower::session_chat_agent_for_session(&source_session)
                .as_deref()
                == Some("claude");
        // What another agent said before the chat came to Claude is not in Claude's conversation.
        if !is_claude || !crate::joined_chat::agent_has_message(&source_session, message_id) {
            return super::fork_handover::fork_session_at_message_via_handover(
                repository,
                lifecycle,
                db,
                context,
                &project,
                &source_session,
                &settings,
                message_id,
            );
        }
    }
    let joined = crate::joined_chat::record::JoinedChat::of_session(&source_session);
    // An agent that had the chat before can be forked from what it knows; a new one has nothing yet.
    if joined.as_ref().is_some_and(|joined| joined.start.is_none())
        && crate::joined_chat::current_part(&source_session).is_ok_and(|rows| rows.is_empty())
    {
        let agent = read_text_value(&source_session, "agentId")
            .map(|id| crate::joined_chat::switch::agent_name(&project, &id))
            .unwrap_or_else(|| "the agent".to_string());
        return Err(DomainStateError::bad_request(format!(
            "Send {agent} a message first, then fork."
        ))
        .into());
    }
    // A side chat runs the main session's own fork command and approval level (CDXC:SideChats
    // 2026-12-14 in server/src/side_chats/launch.rs).
    let mut plan = build_agent_fork_plan(&project, &source_session, &settings);
    // A side chat keeps Claude Code's own fork: its question goes out as it starts.
    let copies_claude = at_message.is_some()
        || (side_chat_question.is_none()
            && plan.get("agentId").and_then(Value::as_str) == Some("claude")
            && super::fork_claude_at::saved_conversation(&source_session).is_some());
    let claude_fork_id = copies_claude
        .then(|| claude_copy_plan(&mut plan))
        .transpose()?;
    if plan
        .get("startupText")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .is_none()
        || plan
            .get("primaryCommand")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .is_none()
    {
        return Err(DomainStateError::bad_request(
            "Fork is only available for Codex, Claude, Pi, Empryo, Copilot, and Grok Build sessions with a restorable identity.",
        )
        .into());
    }
    let mut fork_params = create_agent_fork_session_params(&project, &source_session, &plan);
    if let Some(question) = side_chat_question {
        crate::side_chats::mark_fork_params(&mut fork_params, &lifecycle.session_id, question);
    }
    if let (Some(joined), Some(runtime)) = (
        joined.as_ref(),
        fork_params
            .get_mut("runtimeSettings")
            .and_then(Value::as_object_mut),
    ) {
        joined.for_fork().write_to(runtime);
    }
    let empryo_fork = plan
        .get("empryoForkSessionId")
        .and_then(Value::as_str)
        .map(|fork_id| {
            super::fork_empryo::fork_empryo_session_folder(&project, &source_session, fork_id)
                .map(|folder| (fork_id.to_string(), folder))
        })
        .transpose()?;
    // CDXC:SessionFork 2026-10-07 WHY: the chat finds an Empryo log by the row's `agentSessionPath`, which otherwise arrives only with Empryo's first hook, and an Empryo hook reports nothing on native Windows (seen live 2026-10-07: a fork's chat stayed empty while its terminal showed the copied conversation). The fork wrote that folder itself, so its row records the id and log at once, as a create's seeded session does.
    if let (Some((fork_id, folder)), Some(runtime)) = (
        empryo_fork.as_ref(),
        fork_params
            .get_mut("runtimeSettings")
            .and_then(Value::as_object_mut),
    ) {
        runtime.insert("agentSessionId".to_string(), json!(fork_id));
        runtime.insert(
            "agentSessionPath".to_string(),
            json!(folder.session_log().to_string_lossy()),
        );
    }
    // Copilot's fork resumes a copy of the session folder (`fork_copilot.rs`), recorded on the row
    // at once for the same reason as Empryo's above.
    let copilot_fork = plan
        .get("copilotForkSessionId")
        .and_then(Value::as_str)
        .map(|fork_id| {
            super::fork_copilot::fork_copilot_session_folder(&source_session, fork_id)
                .map(|folder| (fork_id.to_string(), folder))
        })
        .transpose()?;
    if let (Some((fork_id, folder)), Some(runtime)) = (
        copilot_fork.as_ref(),
        fork_params
            .get_mut("runtimeSettings")
            .and_then(Value::as_object_mut),
    ) {
        runtime.insert("agentSessionId".to_string(), json!(fork_id));
        runtime.insert(
            "agentSessionPath".to_string(),
            json!(folder.session_log().to_string_lossy()),
        );
    }
    // Claude's conversation, all of it or up to the chosen message, copied under the fork's own id
    // and recorded on the row at once like Copilot's copy above.
    let claude_fork = claude_fork_id
        .as_deref()
        .map(|fork_id| {
            super::fork_claude_at::fork_claude_conversation(&source_session, at_message, fork_id)
        })
        .transpose()?;
    if let (Some(fork_id), Some(copy), Some(runtime)) = (
        claude_fork_id.as_deref(),
        claude_fork.as_ref(),
        fork_params
            .get_mut("runtimeSettings")
            .and_then(Value::as_object_mut),
    ) {
        runtime.insert("agentSessionId".to_string(), json!(fork_id));
        runtime.insert(
            "agentSessionPath".to_string(),
            json!(copy.session_log().to_string_lossy()),
        );
        if let Some(message_id) = at_message {
            runtime.insert("forkedAtMessageId".to_string(), json!(message_id));
        }
    }
    let fork_params = fork_params
        .as_object()
        .ok_or_else(|| DomainStateError::corrupt_state("Fork params must be an object."))?;
    let empryo_fork = empryo_fork.map(|(_, folder)| folder);
    let copilot_fork = copilot_fork.map(|(_, folder)| folder);
    let created_session = match repository.create_session(fork_params, false) {
        Ok(session) => session,
        Err(error) => {
            if let Some(folder) = empryo_fork {
                folder.discard();
            }
            if let Some(folder) = copilot_fork {
                folder.discard();
            }
            if let Some(copy) = claude_fork {
                copy.discard();
            }
            return Err(error.into());
        }
    };
    let project_id = read_text_value(&created_session, "projectId")
        .ok_or_else(|| DomainStateError::corrupt_state("Forked session is missing projectId."))?;
    let session_id = read_text_value(&created_session, "sessionId")
        .ok_or_else(|| DomainStateError::corrupt_state("Forked session is missing sessionId."))?;
    let start_params = json!({ "projectId": project_id, "sessionId": session_id });
    let provider = dispatch_zmx_lifecycle_endpoint(
        repository,
        "/api/startSessionProvider",
        start_params
            .as_object()
            .ok_or_else(|| DomainStateError::corrupt_state("Fork provider params missing."))?,
        context,
        &settings,
    )?;
    let session = provider
        .result
        .get("session")
        .cloned()
        .unwrap_or(created_session);
    Ok(AgentEndpointOutput {
        presentation_session: read_session_target(&session),
        result: json!({
            "fork": {
                "plan": plan,
                "provider": provider.result,
                "session": session,
                "sourceSession": source_session,
            }
        }),
    })
}

fn acp_profile_from_plan(plan: &Value, fam: &str) -> crate::acp::spec::AcpLaunchProfile {
    let account_wrapper = plan
        .get("acpAccountSlot")
        .and_then(Value::as_str)
        .filter(|slot| crate::acp::spec::is_valid_account_wrapper_slot(slot))
        .and_then(|slot| {
            let bin = crate::acp::spec::resolve_account_wrapper_executable(fam)?;
            Some(crate::acp::spec::AcpAccountWrapper {
                bin,
                slot: slot.to_string(),
                require_session: fam == "claude"
                    && plan.get("acpRequireSession").and_then(Value::as_bool) == Some(true),
            })
        });
    let hub_id = plan
        .get("acpHubId")
        .and_then(Value::as_str)
        .map(str::to_string);
    let connector_envs = plan
        .get("acpConnectorEnvs")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|pair| {
                    let a = pair.as_array()?;
                    Some((
                        a.first()?.as_str()?.to_string(),
                        a.get(1)?.as_str()?.to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let append_system_prompt_file = plan
        .get("acpAppendSystemPromptFile")
        .and_then(Value::as_str)
        .map(str::to_string);
    let developer_instructions = plan
        .get("acpDeveloperInstructions")
        .and_then(Value::as_str)
        .map(str::to_string);
    crate::acp::spec::AcpLaunchProfile {
        account_wrapper,
        hub_id,
        connector_envs,
        append_system_prompt_file,
        developer_instructions,
        full_gbot_connectors: false,
        gbot_chat: plan.get("acpGbotChat").and_then(Value::as_bool) == Some(true),
        gbot_api_chat: plan.get("acpGbotApiChat").and_then(Value::as_bool) == Some(true),
        gbot_computer_use_off: plan.get("acpGbotComputerUseOff").and_then(Value::as_bool)
            == Some(true),
        lean_worker: plan.get("acpLeanWorker").and_then(Value::as_bool) == Some(true),
        claude_chrome: fam == "claude"
            && plan.get("acpClaudeChrome").and_then(Value::as_bool) == Some(true),
        claude_chrome_off: fam == "claude"
            && plan.get("acpClaudeChromeOff").and_then(Value::as_bool) == Some(true),
        hermes_profile: None,
        kiro_agent: None,
        claude_add_dirs: plan
            .get("acpClaudeAddDirs")
            .and_then(Value::as_array)
            .map(|folders| {
                folders
                    .iter()
                    .filter_map(|folder| folder.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        project_extra_folders: plan
            .get("acpProjectExtraFolders")
            .and_then(Value::as_array)
            .map(|folders| {
                folders
                    .iter()
                    .filter_map(|folder| folder.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        claude_config_dir: (fam == "claude")
            .then(|| plan.get("acpClaudeConfigDir").and_then(Value::as_str))
            .flatten()
            .map(str::to_string),
        custom_agent: plan
            .get("acpCustomAgent")
            .and_then(Value::as_str)
            .filter(|id| crate::acp::custom_command::is_valid_custom_agent_id(id))
            .map(str::to_string),
        custom_agent_asks: plan
            .get("acpCustomAgentAsks")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        chat_asks: false,
    }
}

/// A Claude Code fork resumes its own copy of the conversation (`fork_claude_at.rs`). Returns the
/// copy's id.
fn claude_copy_plan(plan: &mut Value) -> Result<String, DomainStateError> {
    let (Some("claude"), Some(command)) = (
        plan.get("agentId").and_then(Value::as_str),
        plan.get("runtimeCommand").and_then(Value::as_str),
    ) else {
        return Err(DomainStateError::bad_request(
            "Fork from here works with Claude Code only. Use Fork in the session's menu to copy the whole conversation.",
        ));
    };
    let fork_id = uuid::Uuid::new_v4().to_string();
    let command = if plan.get("acpFork").and_then(Value::as_bool) == Some(true) {
        let fam = plan
            .get("acpFamily")
            .and_then(Value::as_str)
            .unwrap_or("claude");
        let level = plan
            .get("acpApprovalLevel")
            .and_then(Value::as_str)
            .and_then(crate::acp::AcpApprovalLevel::parse);
        let read_only = plan
            .get("acpReadOnly")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let acp_model = plan.get("acpModel").and_then(Value::as_str);
        let acp_effort = plan.get("acpEffort").and_then(Value::as_str);
        let profile = acp_profile_from_plan(plan, fam);
        crate::acp::spec::build_acp_host_launch_command_with_profile(
            fam,
            Some(command),
            Some(&fork_id),
            if read_only || profile.gbot_api_chat {
                Some(crate::acp::AcpApprovalLevel::Ask)
            } else {
                level
            },
            &[],
            acp_model,
            acp_effort,
            // `fork_claude_at.rs` writes the copy under `fork_id`.
            false,
            read_only,
            &profile,
        )
    } else {
        format!("{command} --resume {}", quote_shell_double_arg(&fork_id))
    };
    plan["primaryCommand"] = json!(command);
    plan["displayCommand"] = json!(command);
    plan["startupText"] = json!(as_atuin_ignored_shell_input(&command));
    plan["startupTextDisposition"] = json!("queueAfterTerminalReady");
    plan["claudeForkSessionId"] = json!(fork_id);
    Ok(fork_id)
}

/// A Native conversation id that is safe to put on the fork's host command line.
fn is_safe_native_fork_reference(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 200
        && !id.contains("..")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
}

pub(crate) fn build_agent_fork_plan(
    project: &Value,
    session: &Value,
    settings: &Map<String, Value>,
) -> Value {
    let resume_plan = super::resume_plan::resume_plan_for(
        project,
        session,
        settings,
        super::resume_plan::ResumeTarget::Fork,
    );
    let agent_id = resume_plan.get("agentId").and_then(Value::as_str);
    let runtime_command = resume_plan.get("runtimeCommand").and_then(Value::as_str);
    let exact_reference = object_field(session, "runtimeSettings")
        .get("agentSessionId")
        .and_then(Value::as_str)
        .map(str::to_string);
    let trusted_title = trusted_resume_title(session);
    let mut empryo_fork_id = None;
    let mut copilot_fork_id = None;
    let is_acp_source = crate::acp::session_is_acp(session);
    let source_read_only = crate::coordinators::is_read_only_thread(
        session.get("runtimeSettings").and_then(Value::as_object),
    );
    let source_acp_level = if source_read_only {
        Some(crate::acp::AcpApprovalLevel::Ask)
    } else {
        session
            .pointer("/runtimeSettings/acpApprovalLevel")
            .and_then(Value::as_str)
            .and_then(crate::acp::AcpApprovalLevel::parse)
    };
    let source_runtime = session.get("runtimeSettings").and_then(Value::as_object);
    let source_is_coordinator = source_runtime.is_some_and(session_is_coordinator);
    let acp_model = resume_plan
        .get("acpModel")
        .and_then(Value::as_str)
        .map(str::to_string);
    let acp_effort = resume_plan
        .get("acpEffort")
        .and_then(Value::as_str)
        .map(str::to_string);
    let fork_workspace_note = if cfg!(test)
        || crate::workspaces::session_skips_workspace_context(project, source_runtime)
    {
        None
    } else {
        crate::storage::open_gxserver_database(&crate::paths::get_gxserver_paths(None))
            .ok()
            .and_then(|db| {
                crate::workspaces::project_workspace_info(&db, project)
                    .ok()
                    .flatten()
            })
            .map(
                |(workspace_id, workspace_name)| super::WorkspaceNoteContext {
                    workspace_id,
                    workspace_name,
                },
            )
    };
    let build_fork_profile = |fam: &str| -> crate::acp::spec::AcpLaunchProfile {
        let source_account_cmd =
            source_runtime.and_then(|rt| read_text_from_map(rt, "accountCommand"));
        let account_wrapper = crate::acp::spec::account_wrapper_from_ghostex_account(
            fam,
            source_runtime,
            source_account_cmd.as_deref(),
        );
        let thread_marked_handovers = source_runtime
            .and_then(|rt| rt.get("markedHandovers"))
            .and_then(Value::as_bool)
            == Some(true)
            || super::is_lean_worker(source_runtime);
        let (append_system_prompt_file, developer_instructions) = super::acp_launch_note(
            fam,
            source_is_coordinator,
            thread_marked_handovers,
            source_acp_level,
            fork_workspace_note.as_ref(),
        );
        let (custom_agent, custom_agent_asks) = super::launch_plan::native_custom_agent(
            project,
            &read_text_value(session, "agentId").unwrap_or_default(),
            fam,
            &object_field(session, "launchSettings"),
        );
        crate::acp::spec::AcpLaunchProfile {
            account_wrapper,
            hub_id: source_runtime.and_then(crate::accounts::hub::launch::session_hub_id),
            connector_envs: crate::connectors::project_cli_env_for_acp_resume(project, session),
            append_system_prompt_file,
            developer_instructions,
            full_gbot_connectors: false,
            gbot_chat: is_gbot_chat(source_runtime),
            gbot_api_chat: is_gbot_api_chat(source_runtime),
            gbot_computer_use_off: super::gbot_computer_use(source_runtime) == Some(false),
            lean_worker: super::is_lean_worker(source_runtime),
            claude_chrome: fam == "claude"
                && crate::acp::claude_chrome::is_claude_chrome_session(source_runtime),
            claude_chrome_off: fam == "claude"
                && crate::acp::claude_chrome::is_claude_chrome_off(source_runtime),
            hermes_profile: None,
            kiro_agent: None,
            claude_add_dirs: super::resume_plan::session_claude_add_dirs(project, session, fam),
            project_extra_folders: super::extra_folders::launch_extra_folders_opening_db(project),
            claude_config_dir: super::resume_plan::session_claude_config_dir(project, session, fam),
            custom_agent,
            custom_agent_asks,
            chat_asks: false,
        }
    };
    let mut acp_fork_family: Option<String> = None;
    let mut acp_fork_reference: Option<String> = None;
    let primary_command = match (agent_id, runtime_command) {
        (Some("codex"), Some(command)) if is_acp_source => exact_reference
            .as_deref()
            .and_then(normalize_codex_session_id)
            .map(|reference| {
                acp_fork_family = Some("codex".to_string());
                acp_fork_reference = Some(reference.clone());
                let profile = build_fork_profile("codex");
                crate::acp::spec::build_acp_host_launch_command_with_profile(
                    "codex",
                    Some(command),
                    Some(&reference),
                    source_acp_level,
                    &[],
                    acp_model.as_deref(),
                    acp_effort.as_deref(),
                    true,
                    source_read_only,
                    &profile,
                )
            }),
        (Some("claude"), Some(command)) if is_acp_source => exact_reference
            .clone()
            .or_else(|| trusted_title.clone())
            .map(|reference| {
                acp_fork_family = Some("claude".to_string());
                acp_fork_reference = Some(reference.clone());
                let profile = build_fork_profile("claude");
                crate::acp::spec::build_acp_host_launch_command_with_profile(
                    "claude",
                    Some(command),
                    Some(&reference),
                    source_acp_level,
                    &[],
                    acp_model.as_deref(),
                    acp_effort.as_deref(),
                    true,
                    source_read_only,
                    &profile,
                )
            }),
        (Some("opencode"), Some(command)) if is_acp_source => exact_reference
            .clone()
            .filter(|id| crate::session_chat_opencode::safe_id(id))
            .map(|reference| {
                acp_fork_family = Some("opencode".to_string());
                acp_fork_reference = Some(reference.clone());
                let profile = build_fork_profile("opencode");
                crate::acp::spec::build_acp_host_launch_command_with_profile(
                    "opencode",
                    Some(command),
                    Some(&reference),
                    source_acp_level,
                    &[],
                    acp_model.as_deref(),
                    acp_effort.as_deref(),
                    true,
                    source_read_only,
                    &profile,
                )
            }),
        // Grok Build (`_x.ai/session/fork`, acp/driver_grok/process.rs), Antigravity (ACP
        // `session/fork`, acp/host/) and Pi (`pi --mode rpc --fork`, acp/driver_pi/transport.rs)
        // copy the conversation in their Native hosts. A Native Grok or Pi chat must not reach its
        // terminal arm below, which would start a Terminal fork.
        (Some(family @ ("grok" | "antigravity" | "pi")), Some(command)) if is_acp_source => {
            exact_reference
                .clone()
                .filter(|id| is_safe_native_fork_reference(id))
                .map(|reference| {
                    acp_fork_family = Some(family.to_string());
                    acp_fork_reference = Some(reference.clone());
                    let profile = build_fork_profile(family);
                    crate::acp::spec::build_acp_host_launch_command_with_profile(
                        family,
                        Some(command),
                        Some(&reference),
                        source_acp_level,
                        &[],
                        acp_model.as_deref(),
                        acp_effort.as_deref(),
                        true,
                        source_read_only,
                        &profile,
                    )
                })
        }
        // Muse Code copies the conversation itself (MSP `session/fork`, `driver_muse`).
        (Some("muse"), Some(command)) if is_acp_source => exact_reference
            .clone()
            .filter(|id| crate::acp::driver_muse::mirror::is_safe_session_id(id))
            .map(|reference| {
                acp_fork_family = Some("muse".to_string());
                acp_fork_reference = Some(reference.clone());
                let profile = build_fork_profile("muse");
                crate::acp::spec::build_acp_host_launch_command_with_profile(
                    "muse",
                    Some(command),
                    Some(&reference),
                    source_acp_level,
                    &[],
                    acp_model.as_deref(),
                    acp_effort.as_deref(),
                    true,
                    source_read_only,
                    &profile,
                )
            }),
        (Some("codex"), Some(command)) => exact_reference
            .as_deref()
            .and_then(normalize_codex_session_id)
            .map(|reference| {
                build_codex_fork_invocation(command, &quote_shell_double_arg(&reference))
            }),
        (Some("claude"), Some(command)) => exact_reference
            .clone()
            .or_else(|| trusted_title.clone())
            .map(|reference| {
                build_claude_fork_invocation(command, &quote_shell_double_arg(&reference))
            }),
        // Grok names the fork's own conversation at launch (`--session-id`, valid with a fork only),
        // and its hooks report that id like any other start.
        (Some("grok"), Some(command)) => exact_reference.map(|reference| {
            format!(
                "{command} --resume {} --fork-session --session-id {}",
                quote_shell_double_arg(&reference),
                uuid::Uuid::new_v4()
            )
        }),
        (Some("pi"), Some(command)) => exact_reference
            .or(trusted_title)
            .map(|reference| format!("{command} --fork {}", quote_shell_double_arg(&reference))),
        // Empryo has no fork flag: `fork_session` copies the conversation to this id first
        // (`fork_empryo.rs`), and the fork resumes the copy.
        (Some("empryo"), Some(command)) => exact_reference.map(|_| {
            let fork_id = uuid::Uuid::new_v4().to_string();
            let invocation = format!("{command} --session {}", quote_shell_double_arg(&fork_id));
            empryo_fork_id = Some(fork_id);
            invocation
        }),
        (Some("copilot"), Some(command)) => exact_reference.map(|_| {
            let fork_id = uuid::Uuid::new_v4().to_string();
            let invocation = format!("{command} --resume {}", quote_shell_double_arg(&fork_id));
            copilot_fork_id = Some(fork_id);
            invocation
        }),
        _ => None,
    };
    let mut plan = Map::new();
    insert_optional_string(&mut plan, "agentId", agent_id.map(str::to_string));
    insert_optional_string(
        &mut plan,
        "baseCommand",
        resume_plan
            .get("baseCommand")
            .and_then(Value::as_str)
            .map(str::to_string),
    );
    insert_optional_string(&mut plan, "displayCommand", primary_command.clone());
    insert_optional_string(&mut plan, "empryoForkSessionId", empryo_fork_id);
    insert_optional_string(&mut plan, "copilotForkSessionId", copilot_fork_id);
    insert_optional_string(&mut plan, "primaryCommand", primary_command.clone());
    insert_optional_string(
        &mut plan,
        "runtimeCommand",
        runtime_command.map(str::to_string),
    );
    if let Some(fam) = acp_fork_family {
        let profile = build_fork_profile(&fam);
        plan.insert("acpFork".to_string(), json!(true));
        plan.insert("acpFamily".to_string(), json!(fam));
        plan.insert("acpReadOnly".to_string(), json!(source_read_only));
        if let Some(level) = source_acp_level {
            plan.insert("acpApprovalLevel".to_string(), json!(level.as_str()));
        }
        insert_optional_string(&mut plan, "acpForkReference", acp_fork_reference);
        if profile
            .account_wrapper
            .as_ref()
            .is_some_and(|w| w.require_session)
        {
            plan.insert("acpRequireSession".into(), json!(true));
        }
        insert_optional_string(
            &mut plan,
            "acpAccountSlot",
            profile.account_wrapper.map(|w| w.slot),
        );
        insert_optional_string(&mut plan, "acpModel", acp_model);
        insert_optional_string(&mut plan, "acpEffort", acp_effort);
        insert_optional_string(&mut plan, "acpHubId", profile.hub_id);
        if !profile.connector_envs.is_empty() {
            plan.insert(
                "acpConnectorEnvs".to_string(),
                Value::Array(
                    profile
                        .connector_envs
                        .into_iter()
                        .map(|(k, v)| json!([k, v]))
                        .collect(),
                ),
            );
        }
        insert_optional_string(
            &mut plan,
            "acpAppendSystemPromptFile",
            profile.append_system_prompt_file,
        );
        insert_optional_string(
            &mut plan,
            "acpDeveloperInstructions",
            profile.developer_instructions,
        );
        if profile.gbot_chat {
            plan.insert("acpGbotChat".to_string(), json!(true));
        }
        if profile.gbot_api_chat {
            plan.insert("acpGbotApiChat".to_string(), json!(true));
        }
        if profile.gbot_computer_use_off {
            plan.insert("acpGbotComputerUseOff".to_string(), json!(true));
        }
        if profile.lean_worker {
            plan.insert("acpLeanWorker".to_string(), json!(true));
        }
        if profile.claude_chrome {
            plan.insert("acpClaudeChrome".to_string(), json!(true));
        }
        if profile.claude_chrome_off {
            plan.insert("acpClaudeChromeOff".to_string(), json!(true));
        }
        if !profile.claude_add_dirs.is_empty() {
            plan.insert(
                "acpClaudeAddDirs".to_string(),
                json!(profile.claude_add_dirs),
            );
        }
        if !profile.project_extra_folders.is_empty() {
            plan.insert(
                "acpProjectExtraFolders".to_string(),
                json!(profile.project_extra_folders),
            );
        }
        insert_optional_string(&mut plan, "acpClaudeConfigDir", profile.claude_config_dir);
        insert_optional_string(&mut plan, "acpCustomAgent", profile.custom_agent);
        if profile.custom_agent_asks {
            plan.insert("acpCustomAgentAsks".to_string(), json!(true));
        }
    }
    if let Some(command) = primary_command {
        plan.insert(
            "startupText".to_string(),
            Value::String(as_atuin_ignored_shell_input(&command)),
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

/// CDXC:SessionFork 2026-09-11 DECISION:
/// User: a newly forked session must show `Fork:` in its sidebar name.
/// Keep this provisional name through launch identity updates and inherited Codex metadata until the fork receives its own name.
pub(crate) fn provisional_fork_title(session: &Value) -> Option<String> {
    let runtime = object_field(session, "runtimeSettings");
    if runtime
        .get("forkFirstPromptAutoTitlePending")
        .and_then(Value::as_bool)
        != Some(true)
        || runtime.get("titleSource").and_then(Value::as_str) != Some("placeholder")
    {
        return None;
    }
    read_text_value(session, "title").filter(|title| title.starts_with("Fork: "))
}

/// `Fork: <name>`, the name a fork starts with (CDXC:SessionFork 2026-09-11 above).
pub(crate) fn fork_title(name: &str) -> String {
    format!("Fork: {name}")
}

pub(crate) fn create_agent_fork_session_params(
    project: &Value,
    source_session: &Value,
    plan: &Value,
) -> Value {
    let agent_id = source_session
        .get("agentId")
        .and_then(Value::as_str)
        // A plan names the CLI family; a fork of Neon Hub is Neon Hub's, not plain OpenCode's.
        .filter(|id| ghostex_gx_protocol::agent_presets::is_neon_hub(id))
        .or_else(|| plan.get("agentId").and_then(Value::as_str))
        .or_else(|| source_session.get("agentId").and_then(Value::as_str))
        // Unreached in practice: a fork plan always names its agent (`build_agent_fork_plan`
        // builds a command only for a known agent), so this is only the default-agent fallback.
        .unwrap_or(super::DEFAULT_PROMPT_AGENT_ID);
    let source_session_id = source_session
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let startup_text = plan
        .get("startupText")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|value| !value.trim().is_empty());
    let source_title = source_session
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("Terminal Session");
    let title = fork_title(source_title);
    let cwd = read_text_value(source_session, "cwd").or_else(|| read_text_value(project, "path"));
    let mut launch_plan = Map::new();
    insert_optional_string(
        &mut launch_plan,
        "agentCommand",
        plan.get("baseCommand")
            .and_then(Value::as_str)
            .map(str::to_string),
    );
    launch_plan.insert(
        "command".to_string(),
        Value::String(
            plan.get("primaryCommand")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        ),
    );
    launch_plan.insert(
        "startupText".to_string(),
        Value::String(startup_text.clone().unwrap_or_default()),
    );
    launch_plan.insert(
        "startupTextDisposition".to_string(),
        plan.get("startupTextDisposition")
            .cloned()
            .unwrap_or_else(|| json!("none")),
    );
    let mut params = Map::new();
    params.insert("agentId".to_string(), json!(agent_id));
    insert_optional_string(&mut params, "cwd", cwd);
    params.insert("kind".to_string(), json!("agent"));
    params.insert(
        "launchSettings".to_string(),
        json!({
            "agentLaunchPlan": launch_plan,
            "forkedFromSessionId": source_session_id,
            "runtimeRelevant": { "queueProviderStartupText": startup_text.is_some() },
        }),
    );
    params.insert("lifecycleState".to_string(), json!("running"));
    params.insert(
        "providerState".to_string(),
        json!({ "lifecycleState": "missing", "provider": "zmx" }),
    );
    params.insert(
        "projectId".to_string(),
        project.get("projectId").cloned().unwrap_or(Value::Null),
    );
    params.insert(
        "restoredFromSessionId".to_string(),
        json!(source_session_id),
    );
    params.insert(
        "runtimeSettings".to_string(),
        json!({
            "agentActivity": default_activity(Some(agent_id), startup_text.is_some().then_some("working")),
            "agentCommand": plan.get("baseCommand").and_then(Value::as_str),
            "launchAgentId": agent_id,
            "agentName": agent_id,
            "autoTitleFromFirstPrompt": false,
            "forkFirstPromptAutoTitlePending": true,
            "forkedFromSessionId": source_session_id,
            // Empryo's and Copilot's copies already carry the fork's name (`fork_empryo.rs`,
            // `fork_copilot.rs`).
            "gxserverForkInitialRenameStatus": if matches!(agent_id, "empryo" | "copilot") { "applied" } else { "pending" },
            "startupText": startup_text,
            "titleSource": "placeholder",
        }),
    );
    // CDXC:AgentProviders 2026-11-05 WHY: a fork runs its source's account command (`cswap run 2 … -- <args>`), so switching its account starts from the agent's own command the source kept, not from that wrapper (#415). Absent rather than null, since account assignment falls back to `agentCommand` only when the key is missing.
    // Carry over the source session's account, CLIProxyAPI hub, and marked-handovers runtime
    // settings so both CLI and Non-CLI forks/side chats keep the source's account across sleep/wake.
    if let (Some(source_runtime), Some(runtime)) = (
        source_session
            .get("runtimeSettings")
            .and_then(Value::as_object),
        params
            .get_mut("runtimeSettings")
            .and_then(Value::as_object_mut),
    ) {
        for key in [
            "accountBaseCommand",
            "accountId",
            "accountSlot",
            "accountCommand",
            "accountProvider",
            "accountName",
            "accountColor",
            crate::accounts::space_pool::PICK_KEY,
            crate::accounts::hub::launch::RUNTIME_KEY,
            "markedHandovers",
            crate::flow_agent::FLOW_CHAT_KEY,
        ] {
            if let Some(value) = source_runtime.get(key).filter(|v| !v.is_null()) {
                runtime.insert(key.to_string(), value.clone());
            }
        }
    }
    // A copy of a Terminal chat that names Ask starts in it (agents/resume_plan.rs) and stays there.
    if plan.get("acpFork").and_then(Value::as_bool) != Some(true)
        && crate::acp::approval::chat_names_ask(source_session)
    {
        if let Some(runtime) = params
            .get_mut("runtimeSettings")
            .and_then(Value::as_object_mut)
        {
            runtime.insert(
                crate::acp::SESSION_ACP_APPROVAL_LEVEL_KEY.to_string(),
                json!(crate::acp::AcpApprovalLevel::Ask.as_str()),
            );
            runtime.insert(
                crate::acp::approval::SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY.to_string(),
                json!(true),
            );
        }
    }
    if plan.get("acpFork").and_then(Value::as_bool) == Some(true) {
        if let Some(runtime) = params
            .get_mut("runtimeSettings")
            .and_then(Value::as_object_mut)
        {
            runtime.insert(
                crate::acp::SESSION_NON_CLI_ACTIVE_KEY.to_string(),
                json!(true),
            );
            runtime.insert(crate::acp::SESSION_ACP_ACTIVE_KEY.to_string(), json!(true));
            if let Some(fam) = plan.get("acpFamily").and_then(Value::as_str) {
                runtime.insert(crate::acp::SESSION_ACP_FAMILY_KEY.to_string(), json!(fam));
            }
            if let Some(level) = plan.get("acpApprovalLevel").and_then(Value::as_str) {
                runtime.insert(
                    crate::acp::SESSION_ACP_APPROVAL_LEVEL_KEY.to_string(),
                    json!(level),
                );
                // A copy keeps a level the source's own start would keep, and otherwise follows
                // the level settings as the source does (acp/approval/level.rs `saved_level_counts`).
                for key in [
                    crate::acp::approval::SESSION_ACP_APPROVAL_LEVEL_PICKED_KEY,
                    crate::acp::approval::SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY,
                ] {
                    if let Some(mark) = source_session.pointer(&format!("/runtimeSettings/{key}")) {
                        runtime.insert(key.to_string(), mark.clone());
                    }
                }
            }
            if plan.get("acpReadOnly").and_then(Value::as_bool) == Some(true)
                || crate::coordinators::is_read_only_thread(
                    source_session
                        .get("runtimeSettings")
                        .and_then(Value::as_object),
                )
            {
                runtime.insert(
                    crate::coordinators::READ_ONLY_THREAD_KEY.to_string(),
                    json!(true),
                );
            }
            runtime.insert(
                "gxserverForkInitialRenameStatus".to_string(),
                json!("applied"),
            );
        }
    }
    if let Some(surface) = source_session.get("surface").cloned() {
        params.insert("surface".to_string(), surface);
    }
    params.insert("title".to_string(), Value::String(title));
    Value::Object(params)
}

/// Set by the route, never by a client, on a rename a session's token asks for another session:
/// the rename gives that session a title and does not make a terminal an agent's session.
pub(crate) const RENAME_TITLE_ONLY_KEY: &str = "renameTitleOnly";

pub(crate) fn request_session_rename(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    params: &Map<String, Value>,
    home_dir: &Path,
) -> Result<Value, DomainStateError> {
    let _identity_source =
        crate::session_identity_log::identity_write_source("requestSessionRename");
    let session = require_session(repository, lifecycle)?;
    let requested_title = read_text(params, "title");
    let Some(title) = requested_title else {
        return Ok(json!({
            "changed": false,
            "pendingAgentMetadata": false,
            "projection": project_session_title_projection(&session),
            "reason": "empty-title",
            "session": session,
            "shouldSendAgentRenameCommand": false,
        }));
    };
    let identity = resolve_session_identity(&IdentityInput {
        agent_id: read_text_value(&session, "agentId"),
        agent_name: read_text(params, "agentName"),
        agent_session_id: read_text(params, "agentSessionId"),
        agent_session_path: read_text(params, "agentSessionPath"),
        runtime_settings: object_field(&session, "runtimeSettings"),
        startup_text: None,
    });
    if is_agent_associated(&session, &identity) {
        if crate::acp::session_is_acp(&session) {
            // Native (`acp-host`) sessions have no interactive CLI reading `/rename` from the
            // zmx PTY. Persist the title directly in Ghostex's session record so it takes effect
            // immediately and stays protected from agent-metadata overwrites in `title_reconcile`.
            let mut runtime_settings = object_field(&session, "runtimeSettings");
            runtime_settings.insert(
                "titleSource".to_string(),
                json!(read_text(params, "titleSource").unwrap_or_else(|| "user".to_string())),
            );
            runtime_settings.remove("pendingAgentTitleRequestRequestedAt");
            runtime_settings.remove("pendingAgentTitleRequestStatus");
            runtime_settings.remove("pendingAgentTitleRequestTitle");
            runtime_settings.remove("pendingAgentTitleRequestTitleSource");
            runtime_settings.remove("pendingAgentTitleRequestFailedAt");
            let mut update = lifecycle_update(lifecycle);
            update.insert(
                "runtimeSettings".to_string(),
                Value::Object(runtime_settings),
            );
            update.insert("title".to_string(), Value::String(title));
            let updated = repository.update_session(&update)?;
            return Ok(json!({
                "changed": true,
                "pendingAgentMetadata": false,
                "projection": project_session_title_projection(&updated),
                "reason": "acp-local-title-applied",
                "session": updated,
                "shouldSendAgentRenameCommand": false,
            }));
        }
        if identity
            .agent_id
            .as_deref()
            .is_some_and(|agent_id| agent_id.eq_ignore_ascii_case("zcode"))
        {
            return zcode_session_rename(
                repository,
                lifecycle,
                &session,
                identity.agent_session_id.as_deref(),
                params,
                &title,
                home_dir,
            );
        }
        let mut runtime_settings = object_field(&session, "runtimeSettings");
        if let Some(agent_id) = identity.agent_id.clone() {
            runtime_settings.insert("agentName".to_string(), json!(agent_id));
        }
        insert_optional_string(
            &mut runtime_settings,
            "agentSessionId",
            identity.agent_session_id,
        );
        insert_optional_string(
            &mut runtime_settings,
            "agentSessionPath",
            identity.agent_session_path,
        );
        runtime_settings.insert(
            "pendingAgentTitleRequestRequestedAt".to_string(),
            json!(now_iso()),
        );
        runtime_settings.insert(
            "pendingAgentTitleRequestStatus".to_string(),
            json!("pending"),
        );
        runtime_settings.insert("pendingAgentTitleRequestTitle".to_string(), json!(title));
        runtime_settings.remove("pendingAgentTitleRequestFailedAt");
        runtime_settings.insert(
            "pendingAgentTitleRequestTitleSource".to_string(),
            json!(read_text(params, "titleSource").unwrap_or_else(|| "user".to_string())),
        );
        let mut update = lifecycle_update(lifecycle);
        let title_only = params.get(RENAME_TITLE_ONLY_KEY) == Some(&Value::Bool(true));
        if !title_only {
            if session.get("kind").and_then(Value::as_str) == Some("terminal") {
                update.insert("kind".to_string(), json!("agent"));
            }
            if session.get("agentId").and_then(Value::as_str).is_none() {
                insert_optional_string(&mut update, "agentId", identity.agent_id);
            }
        }
        update.insert(
            "runtimeSettings".to_string(),
            Value::Object(runtime_settings),
        );
        let updated = repository.update_session(&update)?;
        let pending_changed = updated.get("updatedAt") != session.get("updatedAt");
        /*
        CDXC:Drafts 2026-08-28:
        Renaming is a supported action on a draft, and it must not promote one.
        This branch ends with `/rename <title>` being typed into the agent's
        input line — by the local GPUI's own surface, or by the remote submission
        in `agent_http.rs` — and the terminal churn that produces is
        indistinguishable from a user prompt to the title-derived half of draft
        promotion. Ghostex typed those bytes, not the user, so re-arm layer 1 of
        CDXC:AgentScreenDetection here, at the ONE point both submission
        paths pass through. Same carve-out the composer's option commands get,
        and a no-op on every session that is not a draft.
        */
        let updated = arm_draft_launch_activity_suppression(repository, &updated)?;
        /*
        CDXC:SessionTitles 2026-06-21-15:35:
        Rust requestSessionRename must mirror TypeScript gxserver for Agent CLI renames: the renderer command can ask the CLI to rename, but the app sidebar title must be reconciled from the agent's own structured session metadata before the RPC returns so clients receive the canonical session projection.
        */
        let reconciled =
            reconcile_agent_metadata_title(repository, lifecycle, home_dir, "pending")?;
        let _metadata_title_found = reconciled.metadata_title_found;
        let reconciled_changed = reconciled.changed;
        let reason = if reconciled_changed {
            reconciled.reason
        } else {
            "agent-rename-request-pending-metadata".to_string()
        };
        let final_session = reconciled.session.unwrap_or(updated);
        return Ok(json!({
            "changed": pending_changed || reconciled_changed,
            "pendingAgentMetadata": true,
            "projection": project_session_title_projection(&final_session),
            "reason": reason,
            "session": final_session,
            "shouldSendAgentRenameCommand": true,
        }));
    }
    let mut runtime_settings = object_field(&session, "runtimeSettings");
    runtime_settings.insert(
        "titleSource".to_string(),
        json!(read_text(params, "titleSource").unwrap_or_else(|| "user".to_string())),
    );
    let mut update = lifecycle_update(lifecycle);
    update.insert(
        "runtimeSettings".to_string(),
        Value::Object(runtime_settings),
    );
    update.insert("title".to_string(), Value::String(title));
    let updated = repository.update_session(&update)?;
    Ok(json!({
        "changed": true,
        "pendingAgentMetadata": false,
        "projection": project_session_title_projection(&updated),
        "reason": "non-agent-title-applied",
        "session": updated,
        "shouldSendAgentRenameCommand": false,
    }))
}
