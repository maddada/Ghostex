use std::path::Path;

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::{
    domain::{DomainRepository, DomainStateError},
    zmx::{ZmxEndpointError, ZmxServerContext},
};

use super::*;

#[derive(Debug)]
pub enum AgentEndpointError {
    DependencyUnavailable(String),
    Domain(DomainStateError),
}

impl From<DomainStateError> for AgentEndpointError {
    fn from(error: DomainStateError) -> Self {
        Self::Domain(error)
    }
}

impl From<ZmxEndpointError> for AgentEndpointError {
    fn from(error: ZmxEndpointError) -> Self {
        match error {
            ZmxEndpointError::DependencyUnavailable(message) => {
                Self::DependencyUnavailable(message)
            }
            ZmxEndpointError::Domain(error) => Self::Domain(error),
        }
    }
}

pub struct AgentEndpointOutput {
    pub presentation_session: Option<(String, String)>,
    pub result: Value,
}

/*
CDXC:RepoStructure 2026-06-16-10:00:
Phase 6 moves agent policy, launch/resume planning, passive title/status ingestion, and fork planning into Rust while keeping the TypeScript RPC shape. These handlers mutate only durable session metadata and never log raw titles, prompts, hook payloads, or command output.

CDXC:AgentProviders 2026-06-19-13:59:
Agent settings parity uses the TypeScript metadata key `agents.settings.v1` and stores Default Prompt Agent beside global Accept All. Normalize the prompt-agent id at the daemon boundary by trimming whitespace, falling back to `codex`, and capping it to 120 chars without validating against a client-local agent registry.

CDXC:AgentProviders 2026-06-22-07:33:
Agent settings persistence must match TypeScript gxserver exactly: read and write only `agents.settings.v1`. Legacy or sidebar-local keys are not daemon settings and must not make `/api/readAgentSettings` report persisted values.
*/
pub fn dispatch_agent_endpoint(
    repository: &DomainRepository<'_>,
    db: &Connection,
    home_dir: &Path,
    endpoint_path: &str,
    params: &Map<String, Value>,
    zmx_context: Option<&ZmxServerContext>,
) -> Result<AgentEndpointOutput, AgentEndpointError> {
    dispatch_agent_endpoint_with_presence(
        repository,
        db,
        home_dir,
        endpoint_path,
        params,
        zmx_context,
        None,
    )
}

pub(crate) fn dispatch_agent_endpoint_with_presence(
    repository: &DomainRepository<'_>,
    db: &Connection,
    home_dir: &Path,
    endpoint_path: &str,
    params: &Map<String, Value>,
    zmx_context: Option<&ZmxServerContext>,
    client_presence: Option<&crate::client_presence::ClientPresence>,
) -> Result<AgentEndpointOutput, AgentEndpointError> {
    let _identity_source =
        crate::session_identity_log::identity_write_source(format!("endpoint:{endpoint_path}"));
    // CDXC:SessionTitles 2026-09-10 WHY:
    // Hooks and terminal observations replace runtime settings as a whole. Their reads must share a write transaction with their updates, or they can resurrect a title worker's completed running flag. Provider lifecycle operations keep their separate process-owning path.
    let updates_session_metadata = matches!(
        endpoint_path,
        "/api/requestSessionRename"
            | "/api/cancelFirstPromptAutoTitle"
            | "/api/ingestTerminalTitleEvent"
            | "/api/updateAgentActivity"
            | "/api/ingestAgentHookEvent"
    );
    // CDXC:SessionTitles 2026-11-29 WHY: These handlers check the agent's own title inside the write transaction below, and for a Native session that title comes from its host over the chat channel (up to 3 s when the host is slow to pick the question up). Asked inside the transaction, every hook and terminal-title event from a Native session held the database's write lock for that round trip; with about 20 busy Native sessions on one computer, other writers waited past SQLite's 5 s and failed with "database is locked" (remote opens, kills, chat sends, settings sync). Warm the host's title here, before the transaction, so the check inside it reads the cache.
    if updates_session_metadata && db.is_autocommit() {
        if let (Some(project_id), Some(session_id)) = (
            read_text(params, "projectId"),
            read_text(params, "sessionId"),
        ) {
            let _ = crate::acp::channel::session_title(&project_id, &session_id);
        }
    }
    let transaction = (updates_session_metadata && db.is_autocommit())
        .then(|| rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate))
        .transpose()
        .map_err(sql_error)?;
    let output = match endpoint_path {
        "/api/readAgentSettings" => {
            let mut result = read_agent_settings_with_metadata(db)?;
            // The desktop app asks at its start whether the one-time "Cursor CLI is now Grok
            // Build" notice is due (agents/retired.rs); other readers never pay for the check.
            if params.get("cursorRetiredNotice").and_then(Value::as_bool) == Some(true) {
                let due = super::retired::notice_due(repository, db)?;
                if let Some(result) = result.as_object_mut() {
                    result.insert("cursorRetiredNotice".to_string(), Value::Bool(due));
                }
            }
            AgentEndpointOutput {
                presentation_session: None,
                result,
            }
        }
        // The notice was shown: only that is recorded, never the agent settings, so an app that
        // has not stored them yet keeps its own (agents/retired.rs).
        "/api/updateAgentSettings"
            if params
                .get("cursorRetiredNoticeShown")
                .and_then(Value::as_bool)
                == Some(true) =>
        {
            super::retired::mark_notice_shown(db)?;
            AgentEndpointOutput {
                presentation_session: None,
                result: json!({ "cursorRetiredNoticeShown": true }),
            }
        }
        "/api/updateAgentSettings" => AgentEndpointOutput {
            presentation_session: None,
            result: json!({ "settings": update_agent_settings(db, params)? }),
        },
        "/api/readAgentResumePlan" => {
            let lifecycle = read_lifecycle(params)?;
            let project = require_project(repository, &lifecycle.project_id)?;
            let session = require_session(repository, &lifecycle)?;
            let settings = read_agent_settings(db)?;
            AgentEndpointOutput {
                presentation_session: None,
                result: json!({
                    "plan": build_agent_resume_plan(&project, &session, &settings),
                    "session": session,
                }),
            }
        }
        "/api/forkSession" => {
            let context = zmx_context.ok_or_else(|| {
                AgentEndpointError::DependencyUnavailable(
                    "Cannot fork session without gxserver zmx context.".to_string(),
                )
            })?;
            let lifecycle = read_lifecycle(params)?;
            // Fork from here on a chat message (#362): the fork's conversation ends at it.
            match read_text(params, "messageId") {
                Some(message_id) => {
                    fork_session_at_message(repository, &lifecycle, db, context, &message_id)?
                }
                None => fork_session(repository, &lifecycle, db, context)?,
            }
        }
        // A side chat (server/src/side_chats/): the fork above, marked, with its question sent by
        // server/src/server/side_chat_http.rs once it has started.
        "/api/startSideChat" => {
            let context = zmx_context.ok_or_else(|| {
                AgentEndpointError::DependencyUnavailable(
                    "Cannot start a side chat without gxserver zmx context.".to_string(),
                )
            })?;
            let lifecycle = read_lifecycle(params)?;
            let question = read_text(params, "question").ok_or_else(|| {
                DomainStateError::bad_request("A side chat starts with a question.")
            })?;
            fork_session_as(repository, &lifecycle, db, context, Some(&question))?
        }
        /*
        CDXC:Drafts 2026-08-28:
        Drafts-only agent switching. Grouped with fork above because it has the
        same shape: an agent-policy decision that has to reach into zmx to kill
        and restart a provider, so it needs the same zmx context.
        */
        "/api/switchDraftAgent" => {
            let context = zmx_context.ok_or_else(|| {
                AgentEndpointError::DependencyUnavailable(
                    "Cannot switch a draft's agent without gxserver zmx context.".to_string(),
                )
            })?;
            switch_draft_agent(repository, db, params, context)?
        }
        "/api/moveDraftSession" => {
            let context = zmx_context.ok_or_else(|| {
                AgentEndpointError::DependencyUnavailable(
                    "Cannot move a draft without gxserver zmx context.".to_string(),
                )
            })?;
            move_draft_session(repository, db, params, context)?
        }
        // Where a draft runs (this computer or an agentbox box): the chat composer's Run on row.
        "/api/draftRunLocation" => {
            let context = zmx_context.ok_or_else(|| {
                AgentEndpointError::DependencyUnavailable(
                    "Cannot move a draft without gxserver zmx context.".to_string(),
                )
            })?;
            draft_run_location(repository, db, home_dir, params, context)?
        }
        /*
        CDXC:AgentProviders 2026-09-03:
        Prompted-session account switching. Only a row rewrite: the client's
        Full Reload cycles the provider afterwards. A session with no
        conversation yet switches in place instead (`inPlace`), which needs the
        zmx context the draft switch uses.
        */
        "/api/switchSessionAgent" => switch_session_agent(repository, db, params, zmx_context)?,
        "/api/requestSessionRename" => {
            let lifecycle = read_lifecycle(params)?;
            let result = request_session_rename(repository, &lifecycle, params, home_dir)?;
            AgentEndpointOutput {
                presentation_session: Some((lifecycle.project_id, lifecycle.session_id)),
                result,
            }
        }
        "/api/cancelFirstPromptAutoTitle" => {
            let lifecycle = read_lifecycle(params)?;
            let result = cancel_first_prompt_auto_title(repository, &lifecycle, params)?;
            AgentEndpointOutput {
                presentation_session: Some((lifecycle.project_id, lifecycle.session_id)),
                result,
            }
        }
        "/api/ingestTerminalTitleEvent" => {
            let lifecycle = read_lifecycle(params)?;
            let output = ingest_terminal_title_event_with_home_and_presence(
                repository,
                &lifecycle,
                params,
                home_dir,
                client_presence,
            )?;
            AgentEndpointOutput {
                presentation_session: output
                    .schedule_presentation_delta
                    .then_some((lifecycle.project_id, lifecycle.session_id)),
                result: output.result,
            }
        }
        "/api/updateAgentActivity" => {
            let lifecycle = read_lifecycle(params)?;
            let result = update_agent_activity_endpoint_with_presence(
                repository,
                &lifecycle,
                params,
                client_presence,
            )?;
            AgentEndpointOutput {
                presentation_session: Some((lifecycle.project_id, lifecycle.session_id)),
                result,
            }
        }
        // Owns its write transaction, taken before the gone record's lock (agents/gone_activity.rs).
        SETTLE_GONE_AGENT_ACTIVITY_ENDPOINT => {
            let lifecycle = read_lifecycle(params)?;
            let result = settle_gone_agent_activity(repository, &lifecycle, params)?;
            let changed = result.get("changed").and_then(Value::as_bool) == Some(true);
            AgentEndpointOutput {
                presentation_session: changed
                    .then_some((lifecycle.project_id, lifecycle.session_id)),
                result,
            }
        }
        "/api/ingestAgentHookEvent" => {
            let lifecycle = read_lifecycle(params)?;
            let result = ingest_agent_hook_event_with_presence(
                repository,
                &lifecycle,
                params,
                home_dir,
                client_presence,
            )?;
            let rejected = matches!(
                result.get("reason").and_then(Value::as_str),
                Some("agent-hook-agent-mismatch" | "passive-session-identity-conflict")
            );
            AgentEndpointOutput {
                presentation_session: (!rejected)
                    .then_some((lifecycle.project_id, lifecycle.session_id)),
                result,
            }
        }
        _ => {
            return Err(DomainStateError::not_found(format!(
                "{endpoint_path} is not a gxserver agent endpoint."
            ))
            .into());
        }
    };
    if let Some(transaction) = transaction {
        transaction.commit().map_err(sql_error)?;
    }
    Ok(output)
}
