//! Fork from a message for every agent other than Claude Code (Q5402):
//! exports the conversation up to `message_id` using the existing handover selection and limits
//! (`prompts_and_answers`, last N user messages + agent turn-ending messages), starts a new
//! session of the same agent in the same folder (and same model where possible), and links it as a
//! fork of the original session so it appears in the Branches list and supports Bring back to
//! parent. The new chat shows the conversation up to that message (joined_chat/fork_at.rs), and
//! its agent gets the export with the user's first message; a Terminal-based fork has it waiting
//! in its box instead.

use std::path::PathBuf;

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::*;
use crate::domain::{DomainRepository, DomainStateError};
use crate::session_chat_follower::session_chat_agent_for_session;
use crate::session_handovers::{record_handover, HandoverRecordInput};
use crate::session_transcript_export::{
    export_session_transcript, SessionTranscriptExportRequest, SessionTranscriptExportSelection,
};
use crate::zmx::{dispatch_zmx_lifecycle_endpoint, ZmxServerContext};

/// Runtime key storing how many leading turns a fork started with. Read by `/api/bringBackFork` so
/// only the fork's own turns are sent back to the parent.
pub(crate) const FORK_BASE_TURN_COUNT_KEY: &str = "forkBaseTurnCount";
/// Runtime key pointing at the markdown handover file that seeded a handover-based fork.
pub(crate) const FORK_SEED_EXPORT_PATH_KEY: &str = "forkSeedExportPath";

/// What the fork starts with.
struct Seed {
    /// The message staged in its box.
    draft: Option<String>,
    export_path: Option<String>,
    model: Option<String>,
    /// The turns it shows that are not its own.
    base_turns: usize,
    turns: usize,
    kept_turns: usize,
}

impl Seed {
    fn write_to(&self, runtime: &mut Map<String, Value>) {
        if let Some(path) = &self.export_path {
            runtime.insert(FORK_SEED_EXPORT_PATH_KEY.to_string(), json!(path));
        }
        runtime.insert(FORK_BASE_TURN_COUNT_KEY.to_string(), json!(self.base_turns));
    }
}

/// Starts a handover-seeded fork at `message_id` for any non-Claude agent.
pub(crate) fn fork_session_at_message_via_handover(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    db: &Connection,
    context: &ZmxServerContext,
    project: &Value,
    source_session: &Value,
    settings: &Map<String, Value>,
    message_id: &str,
) -> Result<AgentEndpointOutput, AgentEndpointError> {
    let paths = crate::paths::get_gxserver_paths(None);
    let exports_dir = paths.app_data_dir.join("exports");
    let project_path = read_text_value(project, "path").map(PathBuf::from);
    let transcript_agent = session_chat_agent_for_session(source_session);
    let agent_session_id = read_runtime_text(source_session, "agentSessionId");
    let agent_session_path = read_runtime_text(source_session, "agentSessionPath");
    let source_title = chat_title(source_session);
    let project_title = read_text_value(project, "name").unwrap_or_default();

    let mut joined = crate::joined_chat::fork_at::seed(
        &paths.app_data_dir,
        source_session,
        message_id,
        project_path.as_deref(),
    )?;
    let seed = match &joined {
        Some(seed) => Seed {
            draft: None,
            export_path: seed
                .handover
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned()),
            model: None,
            base_turns: seed.joined.turns,
            turns: seed.joined.turns,
            kept_turns: seed.joined.turns,
        },
        None => {
            // Reuse the existing handover preset and default turn limit: last N user messages plus the
            // agent's turn-ending messages up to `message_id`.
            let selection = SessionTranscriptExportSelection::prompts_and_answers()
                .with_last_turns(Some(
                    ghostex_gx_core::handoff_prefs::HANDOFF_HISTORY_DEFAULT_TURNS,
                ))
                .with_up_to_message_id(Some(message_id.to_string()));
            let outcome = export_session_transcript(&SessionTranscriptExportRequest {
                agent: transcript_agent.as_deref(),
                agent_session_id: agent_session_id.as_deref(),
                agent_session_path: agent_session_path.as_deref(),
                session_id: &lifecycle.session_id,
                session_title: Some(&source_title),
                exports_dir: &exports_dir,
                selection: Some(&selection),
                data_dir: Some(&paths.app_data_dir),
                project_path: project_path.as_deref(),
            })
            .map_err(|error| DomainStateError {
                code: error.code(),
                message: error.to_string(),
            })?;

            let export_path_str = outcome.path.to_string_lossy().to_string();
            let in_box = !crate::acp::session_is_acp(source_session);
            joined = Some(crate::joined_chat::fork_at::seed_from_handover(
                &paths.app_data_dir,
                source_session,
                message_id,
                &outcome.path,
                outcome.turns,
                in_box,
            )?);
            let draft = in_box.then(|| {
                ghostex_gx_core::session_handoff::handoff_draft(
                    &export_path_str,
                    &source_title,
                    &project_title,
                )
            });
            Seed {
                draft,
                export_path: Some(export_path_str),
                model: outcome.model,
                base_turns: outcome.turns,
                turns: outcome.turns,
                kept_turns: outcome.kept_turns,
            }
        }
    };
    start_linked_chat(
        repository,
        lifecycle,
        db,
        context,
        project,
        source_session,
        settings,
        Some(message_id),
        seed,
        joined,
    )
}

/// A new chat right below `lifecycle`'s chat, with `draft` waiting in its box (empty: nothing):
/// same project, account, model, effort and approval level, and linked to it. What Continue in a
/// new chat opens after a safety check stopped Claude (model_switch_question/handover.rs).
pub(crate) fn continue_in_new_chat(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    db: &Connection,
    context: &ZmxServerContext,
    draft: &str,
) -> Result<AgentEndpointOutput, AgentEndpointError> {
    let project = require_project(repository, &lifecycle.project_id)?;
    let source_session = require_session(repository, lifecycle)?;
    if let Some(reason) = crate::accounts::test_server_home::session_start_refusal(
        &crate::paths::get_gxserver_paths(None),
        &source_session,
    ) {
        return Err(DomainStateError::bad_request(reason).into());
    }
    let settings = read_agent_settings(db)?;
    let seed = Seed {
        draft: (!draft.trim().is_empty()).then(|| draft.to_string()),
        export_path: None,
        model: None,
        base_turns: 0,
        turns: 0,
        kept_turns: 0,
    };
    start_linked_chat(
        repository,
        lifecycle,
        db,
        context,
        &project,
        &source_session,
        &settings,
        None,
        seed,
        None,
    )
}

fn chat_title(session: &Value) -> String {
    read_text_value(session, "title")
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "Terminal Session".to_string())
}

/// `<name> (2)`, or the next number of a name that has one.
fn next_title(title: &str) -> String {
    let numbered = title
        .trim_end()
        .strip_suffix(')')
        .and_then(|rest| rest.rsplit_once(" ("))
        .and_then(|(name, number)| Some((name, number.parse::<u32>().ok()?)));
    match numbered {
        Some((name, number)) => format!("{name} ({})", number.saturating_add(1)),
        None => format!("{} (2)", title.trim_end()),
    }
}

/// What a chat opened by [`continue_in_new_chat`] has that a fork from a message has not.
///
/// CDXC:Sidebar 2026-12-24 DECISION:
/// User (safety check card, model-handover page): "this case we do new thread next to the one that got blocked"; the approved page shows it right below the old chat, as `<name> (2)`. So it takes the old chat's place in the Manual order, a moment older, and `sidebarOrderAt` keeps its first message from lifting it to the top (an exception to CDXC:Sidebar 2026-12-22 in domain/repository/session_manual_order.rs).
fn place_below(normalized: &mut Map<String, Value>, source_session: &Value) {
    use crate::domain::repository::SIDEBAR_ORDER_AT_KEY;
    normalized.insert(
        "title".to_string(),
        json!(next_title(&chat_title(source_session))),
    );
    let source_runtime = source_session.get("runtimeSettings");
    let source_at = source_runtime
        .and_then(|runtime| runtime.get(SIDEBAR_ORDER_AT_KEY))
        .or_else(|| source_session.get("createdAt"))
        .and_then(Value::as_str)
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok());
    let pinned = source_session.get("isPinned").and_then(Value::as_bool) == Some(true);
    if let Some(order) = source_session.get("sidebarOrder").filter(|_| !pinned) {
        normalized.insert("sidebarOrder".to_string(), order.clone());
    }
    let Some(runtime) = normalized
        .get_mut("runtimeSettings")
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    if let Some(at) = source_at.filter(|_| !pinned) {
        let below = at.with_timezone(&chrono::Utc) - chrono::Duration::milliseconds(1);
        runtime.insert(
            SIDEBAR_ORDER_AT_KEY.to_string(),
            json!(below.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
        );
    }
    runtime.remove("forkFirstPromptAutoTitlePending");
    runtime.insert("titleSource".to_string(), json!("user"));
    for key in [
        crate::acp::SESSION_ACP_APPROVAL_LEVEL_KEY,
        crate::acp::approval::SESSION_ACP_APPROVAL_LEVEL_PICKED_KEY,
        crate::acp::approval::SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY,
    ] {
        if let Some(value) = source_runtime.and_then(|source| source.get(key)) {
            runtime.insert(key.to_string(), value.clone());
        }
    }
}

/// Starts a new chat with the agent of `source_session`, linked to it and holding `seed`:
/// a fork from `message_id`, or without one a fresh chat placed right below it.
#[allow(clippy::too_many_arguments)]
fn start_linked_chat(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    db: &Connection,
    context: &ZmxServerContext,
    project: &Value,
    source_session: &Value,
    settings: &Map<String, Value>,
    message_id: Option<&str>,
    seed: Seed,
    joined: Option<crate::joined_chat::fork_at::ForkSeed>,
) -> Result<AgentEndpointOutput, AgentEndpointError> {
    let transcript_agent = session_chat_agent_for_session(source_session);
    let source_title = chat_title(source_session);
    let resume_plan = build_agent_resume_plan(project, source_session, settings);
    let agent_id = read_text_value(source_session, "agentId")
        .or_else(|| read_runtime_text(source_session, "launchAgentId"))
        .or_else(|| {
            resume_plan
                .get("agentId")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| DEFAULT_PROMPT_AGENT_ID.to_string());
    let cwd = read_text_value(source_session, "cwd").or_else(|| read_text_value(project, "path"));
    let source_runtime = source_session
        .get("runtimeSettings")
        .and_then(Value::as_object);
    let is_acp_source = crate::acp::session_is_acp(source_session);

    // Carry the source session's model and effort where the agent's launch supports them.
    let model = resume_plan
        .get("acpModel")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| seed.model.clone());
    let effort = resume_plan
        .get("acpEffort")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);

    let base_create_params = build_handover_fork_create_params(
        project,
        source_session,
        &lifecycle.session_id,
        &agent_id,
        cwd.as_deref(),
        &source_title,
        message_id,
        &seed,
        source_runtime,
        is_acp_source,
    );

    // Try with model + effort, then model only, then agent default, so an unsupported or legacy
    // model flag never blocks Fork from here ("same model where possible").
    let normalized = build_normalized_fork_params(
        db,
        project,
        &base_create_params,
        model.as_deref(),
        effort.as_deref(),
    )?;

    let mut normalized = normalized;
    if let Some(launch) = normalized
        .get_mut("launchSettings")
        .and_then(Value::as_object_mut)
    {
        launch.insert(
            "forkedFromSessionId".to_string(),
            json!(lifecycle.session_id),
        );
    }
    normalized.insert(
        "restoredFromSessionId".to_string(),
        json!(lifecycle.session_id),
    );
    if let Some(surface) = source_session.get("surface").cloned() {
        normalized.insert("surface".to_string(), surface);
    }
    if let Some(runtime) = normalized
        .get_mut("runtimeSettings")
        .and_then(Value::as_object_mut)
    {
        runtime.insert("autoTitleFromFirstPrompt".to_string(), json!(false));
        runtime.insert("forkFirstPromptAutoTitlePending".to_string(), json!(true));
        runtime.insert(
            "forkedFromSessionId".to_string(),
            json!(lifecycle.session_id),
        );
        if let Some(message_id) = message_id {
            runtime.insert("forkedAtMessageId".to_string(), json!(message_id));
        }
        seed.write_to(runtime);
        if let Some(joined) = &joined {
            joined.joined.write_to(runtime);
        }
        runtime.insert("titleSource".to_string(), json!("placeholder"));
        runtime.insert(
            "gxserverForkInitialRenameStatus".to_string(),
            json!("applied"),
        );
    }

    if message_id.is_none() {
        place_below(&mut normalized, source_session);
    }

    let created_session = repository.create_session(&normalized, false)?;
    let project_id = read_text_value(&created_session, "projectId")
        .ok_or_else(|| DomainStateError::corrupt_state("Forked session is missing projectId."))?;
    let session_id = read_text_value(&created_session, "sessionId")
        .ok_or_else(|| DomainStateError::corrupt_state("Forked session is missing sessionId."))?;

    let agent_label = transcript_agent.as_deref().unwrap_or(&agent_id);
    let _ = record_handover(
        db,
        &HandoverRecordInput {
            from_project_id: &lifecycle.project_id,
            from_session_id: &lifecycle.session_id,
            to_project_id: &project_id,
            to_session_id: &session_id,
            from_agent: agent_label,
            to_agent: agent_label,
            mode: if message_id.is_some() {
                "fork_at_message"
            } else {
                "safety_stop"
            },
            preset: if message_id.is_some() {
                "prompts_and_answers"
            } else {
                "summary"
            },
            from_turn_count: seed.turns,
            exported_turns: seed.kept_turns,
            export_path: seed.export_path.as_deref(),
        },
    );

    let start_params = json!({ "projectId": project_id, "sessionId": session_id });
    let provider = dispatch_zmx_lifecycle_endpoint(
        repository,
        "/api/startSessionProvider",
        start_params
            .as_object()
            .ok_or_else(|| DomainStateError::corrupt_state("Fork provider params missing."))?,
        context,
        settings,
    )?;
    crate::session_chat_opencode::queue_start_model(db, project, &created_session);
    let session = provider
        .result
        .get("session")
        .cloned()
        .unwrap_or(created_session);
    let plan = session
        .pointer("/launchSettings/agentLaunchPlan")
        .cloned()
        .unwrap_or_else(|| json!({ "agentId": agent_id }));

    Ok(AgentEndpointOutput {
        presentation_session: read_session_target(&session),
        result: json!({
            "fork": {
                "plan": plan,
                "provider": provider.result,
                "session": session,
                "sourceSession": source_session,
                "handoverPath": seed.export_path,
            }
        }),
    })
}

#[allow(clippy::too_many_arguments)]
fn build_handover_fork_create_params(
    project: &Value,
    source_session: &Value,
    source_session_id: &str,
    agent_id: &str,
    cwd: Option<&str>,
    source_title: &str,
    message_id: Option<&str>,
    seed: &Seed,
    source_runtime: Option<&Map<String, Value>>,
    is_acp_source: bool,
) -> Map<String, Value> {
    let mut runtime = Map::new();
    if let Some(draft) = &seed.draft {
        runtime.insert(FIRST_USER_INPUT_DRAFT_KEY.to_string(), json!(draft));
    }
    runtime.insert("forkedFromSessionId".to_string(), json!(source_session_id));
    if let Some(message_id) = message_id {
        runtime.insert("forkedAtMessageId".to_string(), json!(message_id));
    }
    seed.write_to(&mut runtime);
    runtime.insert("forkFirstPromptAutoTitlePending".to_string(), json!(true));
    runtime.insert("titleSource".to_string(), json!("placeholder"));
    if let Some(source_rt) = source_runtime {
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
            crate::coordinators::READ_ONLY_THREAD_KEY,
        ] {
            if let Some(value) = source_rt.get(key).filter(|value| !value.is_null()) {
                runtime.insert(key.to_string(), value.clone());
            }
        }
    }

    let mut params = Map::new();
    if let Some(project_id) = project.get("projectId").cloned() {
        params.insert("projectId".to_string(), project_id);
    }
    params.insert("agentId".to_string(), json!(agent_id));
    if let Some(cwd) = cwd {
        params.insert("cwd".to_string(), json!(cwd));
    }
    params.insert(
        "title".to_string(),
        json!(super::fork::fork_title(source_title)),
    );
    params.insert(
        crate::acp::SESSION_NON_CLI_ACTIVE_KEY.to_string(),
        json!(is_acp_source),
    );
    if let Some(surface) = source_session.get("surface").cloned() {
        params.insert("surface".to_string(), surface);
    }
    params.insert("runtimeSettings".to_string(), Value::Object(runtime));
    params
}

fn build_normalized_fork_params(
    db: &Connection,
    project: &Value,
    base: &Map<String, Value>,
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<Map<String, Value>, DomainStateError> {
    if let Some(model) = model {
        if let Some(effort) = effort {
            let mut attempt = base.clone();
            attempt.insert("agentModel".to_string(), json!(model));
            attempt.insert("agentEffort".to_string(), json!(effort));
            if let Ok(normalized) = create_agent_session_params_for_project(db, project, &attempt) {
                return Ok(normalized);
            }
        }
        let mut attempt = base.clone();
        attempt.insert("agentModel".to_string(), json!(model));
        if let Ok(normalized) = create_agent_session_params_for_project(db, project, &attempt) {
            return Ok(normalized);
        }
    }
    create_agent_session_params_for_project(db, project, base)
}

fn read_runtime_text(session: &Value, key: &str) -> Option<String> {
    session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .and_then(|runtime| runtime.get(key))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}
