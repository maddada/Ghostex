//! What a chat's row becomes when the chat goes to another project on the same computer
//! (no_project/move_chat.rs re-keys the row; this says what is in it).
//!
//! CDXC:SessionChat 2026-12-23 WHY:
//! Claude Code and Codex resume a conversation by its id from any folder, so they keep theirs and
//! only the line marks the move. No other agent is known to, so theirs starts new under the line
//! and reads the conversation from the handover, as an agent that takes over a chat does.

use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::leave::{self, Change};
use super::record::{JoinedChat, LeadIn, PartStart};
use super::{lead_in, switch};
use crate::agents::{object_field, read_text_from_map};
use crate::domain::DomainStateError;
use crate::server::{read_runtime_text, read_session_text, AppState};

/// The row's settings in the new place.
pub(crate) struct Placed {
    pub(crate) runtime: Map<String, Value>,
    pub(crate) launch: Map<String, Value>,
    /// The agent starts a new conversation instead of resuming its own.
    pub(crate) fresh: bool,
}

/// Whether an agent of this family resumes its conversation from another folder.
pub(crate) fn follows(family: Option<&str>) -> bool {
    matches!(family, Some("claude" | "codex"))
}

/// The account a chat's agent runs on, kept when its conversation starts new.
pub(super) const ACCOUNT_KEYS: [&str; 10] = [
    "accountId",
    "accountName",
    "accountColor",
    "accountSlot",
    "accountProvider",
    "accountBaseCommand",
    "accountCommand",
    "accountPolicyDefault",
    "accountPolicyOverride",
    crate::accounts::hub::launch::RUNTIME_KEY,
];

pub(crate) fn name_of(project: &Value) -> String {
    read_session_text(project, "name")
        .or_else(|| {
            read_session_text(project, "path").and_then(|path| {
                Path::new(&path)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
        })
        .unwrap_or_else(|| "another project".to_string())
}

/// The model and effort the chat's agent resumes with.
pub(super) fn model_of(
    db: &Connection,
    project: &Value,
    session: &Value,
) -> Result<(Option<String>, Option<String>), DomainStateError> {
    let settings = crate::agents::read_agent_settings(db)?;
    let plan = crate::agents::build_agent_resume_plan(project, session, &settings);
    let text = |key: &str| {
        plan.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    Ok((text("acpModel"), text("acpEffort")))
}

/// `fresh_row` with the model and effort when the agent takes them: a model it no longer has never
/// keeps a chat from moving.
fn fresh_with_model(
    db: &Connection,
    project: &Value,
    session: &Value,
    agent_id: &str,
    model: (Option<String>, Option<String>),
) -> Result<(Map<String, Value>, Map<String, Value>), DomainStateError> {
    let runtime = object_field(session, "runtimeSettings");
    let account: Map<String, Value> = runtime
        .into_iter()
        .filter(|(key, value)| ACCOUNT_KEYS.contains(&key.as_str()) && !value.is_null())
        .collect();
    let mut params = Map::new();
    params.insert("runtimeSettings".into(), Value::Object(account));
    let (model, effort) = model;
    if let Some(model) = model {
        params.insert("agentModel".into(), json!(model));
        if let Some(effort) = effort {
            let mut both = params.clone();
            both.insert("agentEffort".into(), json!(effort));
            if let Ok(row) = switch::fresh_row(db, project, session, agent_id, &both) {
                return Ok(row);
            }
        }
        if let Ok(row) = switch::fresh_row(db, project, session, agent_id, &params) {
            return Ok(row);
        }
        params.remove("agentModel");
    }
    switch::fresh_row(db, project, session, agent_id, &params)
}

/// `session`'s settings once it belongs to `target`, its part so far saved and the line drawn.
/// `None` when nothing was said in it yet, so nothing has to go along.
pub(crate) fn on_project(
    state: &AppState,
    db: &Connection,
    session: &Value,
    from: &Value,
    target: &Value,
    undo: bool,
) -> Result<Option<Placed>, DomainStateError> {
    let transcript = super::current_transcript(session);
    if transcript.is_none() && JoinedChat::of_session(session).is_none() {
        return Ok(None);
    }
    let agent_id = read_session_text(session, "agentId")
        .or_else(|| read_runtime_text(session, "launchAgentId"))
        .unwrap_or_default();
    let (from_name, to_name) = (name_of(from), name_of(target));
    let folder = read_session_text(target, "path").unwrap_or_default();
    let title = read_session_text(session, "title").unwrap_or_default();
    let mut joined = leave::save(
        state,
        session,
        &agent_id,
        Change::Place {
            from: &from_name,
            to: &to_name,
            folder: true,
            undo,
        },
    )?;
    // The earlier agents that can't resume from another folder read the whole chat again instead.
    joined.parts.retain(|part| {
        let config = crate::agents::resolve_project_agent_config(from, &part.agent_id, None);
        follows(
            crate::agents::resume_agent_family_id(
                Some(part.agent_id.clone()),
                &config,
                &Map::new(),
            )
            .map(|family| family.to_ascii_lowercase())
            .as_deref(),
        )
    });
    let own_file = transcript
        .map(|(_, path)| path)
        .filter(|path| path.is_file() && !super::history::is_history_file(path))
        .filter(|_| read_runtime_text(session, "agentSessionId").is_some());
    let family = crate::agents::session_agent_family_id(from, session);
    if let Some(path) = own_file.filter(|_| follows(family.as_deref())) {
        joined.start = Some(PartStart {
            offset: std::fs::metadata(&path)
                .map(|meta| meta.len())
                .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?,
            path: path.to_string_lossy().into_owned(),
        });
        joined.lead_in = Some(LeadIn {
            text: lead_in::for_moved_folder(&title, &from_name, &to_name, &folder),
            sent_at: None,
        });
        let mut runtime = object_field(session, "runtimeSettings");
        joined.write_to(&mut runtime);
        return Ok(Some(Placed {
            runtime,
            launch: object_field(session, "launchSettings"),
            fresh: false,
        }));
    }
    let handover = leave::write_handover(
        &state.paths.app_data_dir,
        session,
        &mut joined,
        Some(&PathBuf::from(&folder)),
        None,
    )?;
    joined.lead_in = handover.map(|handover| LeadIn {
        text: lead_in::for_moved_chat(
            &title,
            &format!("the project {from_name}"),
            &handover.recent,
            handover.whole.as_deref(),
        ),
        sent_at: None,
    });
    let model = model_of(db, from, session)?;
    let (mut runtime, launch) = fresh_with_model(db, target, session, &agent_id, model)?;
    joined.write_to(&mut runtime);
    Ok(Some(Placed {
        runtime,
        launch,
        fresh: true,
    }))
}

/// `agentModel` out of a create's params, for callers that pass one on.
pub(super) fn text_of(params: &Map<String, Value>, key: &str) -> Option<String> {
    read_text_from_map(params, key)
}
