//! `POST /api/startFeedbackAgent`: the "Collect details with AI to help the developer" half of
//! Send Bug /
//! Feedback. gxserver saves the pasted screenshots, writes the agent's instructions, creates the
//! agent session in the Ghostex config folder's project and starts it, so every client gets the
//! same flow and only has to open the session it answers with.

use std::path::{Path, PathBuf};

use axum::http::StatusCode;
use serde_json::{json, Map, Value};

use crate::agents::{
    read_agent_settings,
    started_chat::{local_agents, start_chat, NewChat},
};
use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::protocol::rpc_success;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};
use crate::storage::open_gxserver_database;

use super::agent_choice::{requested_feedback_model, resolve_feedback_agent};
use super::brief::{new_report_folder, report_steps, save_screenshots, screenshot_lines};
use super::brief_wait::wait_for_feedback_agent_brief;
use super::draft::github_username;
use super::relay::FeedbackImage;

/// The new session's title in the sidebar.
const FEEDBACK_AGENT_SESSION_TITLE: &str = "Bug / Feedback";

/// `startFeedbackAgent { message, githubUsername, images: [{ name, dataBase64 }], agentId?, model? }`
/// (no `agentId` runs Default Prompt Agent; `model` is one of the agent's `feedbackAgentOptions`)
/// answers `{ projectId, sessionId, agentId, agentName, providerStarted }` once the agent has
/// taken its brief, or `feedbackAgentNotReady` saying why it could not (brief_wait.rs).
pub(crate) async fn handle_start_feedback_agent_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let worker_state = state.clone();
    let outcome =
        tokio::task::spawn_blocking(move || start_feedback_agent(&worker_state, &params)).await;
    match outcome {
        Ok(Ok(result)) => {
            let agent_name = result["agentName"]
                .as_str()
                .unwrap_or("The agent")
                .to_string();
            match wait_for_feedback_agent_brief(state, &result, &agent_name).await {
                Ok(()) => routed_json(
                    Some(endpoint_path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                ),
                Err(error) => domain_error_response(endpoint_path, request_id, error),
            }
        }
        Ok(Err(error)) => domain_error_response(endpoint_path, request_id, error),
        Err(error) => domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "internalError",
                message: format!("The feedback agent could not start: {error}"),
            },
        ),
    }
}

fn start_feedback_agent(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    };
    let message = text("message");
    if message.is_empty() {
        return Err(DomainStateError::bad_request("Write your feedback first."));
    }
    let username = github_username(&text("githubUsername"))
        .map_err(DomainStateError::bad_request)?
        .ok_or_else(|| DomainStateError::bad_request("Add your GitHub username."))?;
    let images = FeedbackImage::from_params(params).map_err(DomainStateError::bad_request)?;

    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let projects = repository.list_projects()?;
    let agents = local_agents(&projects);
    let settings = read_agent_settings(&db)?;
    let agent = resolve_feedback_agent(&agents, &settings, &text("agentId"))
        .cloned()
        .ok_or_else(|| {
            DomainStateError::bad_request("No agent is set up to start. Add one in the Agents Hub.")
        })?;
    let model = requested_feedback_model(&agent, &text("model"));
    let report = start_report_folder(state, &repository, &db, params)?;
    let image_paths = save_screenshots(&report.folder, &images)?;
    let prompt = feedback_agent_prompt(&message, &username, &report.folder, &image_paths);
    start_chat(
        state,
        &db,
        &repository,
        &NewChat {
            project: &report.project,
            agent: &agent,
            title: FEEDBACK_AGENT_SESSION_TITLE,
            model,
            prompt: &prompt,
        },
    )
}

/// The project the feedback agent runs in and this report's own folder inside it.
struct ReportFolder {
    project: Value,
    folder: PathBuf,
}

/// CDXC:Feedback 2026-10-16 DECISION:
/// User: "when sending the agent report from an agent let's please send it fron the .config/ghostex folder instead of creating a new folder. also please auto-trust that folder when we run from it". The agent runs in the Ghostex config folder's project (the one already registered for that path, brought back from Recent Projects, or registered as "Ghostex config"), not in a new Quick chat workspace per report, so reports leave no new folders or sidebar projects behind. Each report's screenshots, notes and draft go in `feedback/<timestamp>/` inside it, and the agent is told to write only there. The folder's trust prompt is answered by Ghostex (`ghostex_config_folder_trusted` in session_chat_trust_memory.rs).
fn start_report_folder(
    state: &AppState,
    repository: &DomainRepository<'_>,
    db: &rusqlite::Connection,
    params: &Map<String, Value>,
) -> Result<ReportFolder, DomainStateError> {
    let folder = new_report_folder(&state.paths.app_config_dir)?;
    let project = crate::workspaces::config_folder_project(state, repository, db, params)?;
    Ok(ReportFolder { project, folder })
}

/// The agent's first message: what the user wrote, their screenshots, and how to turn it into an
/// issue (the steps are brief.rs's, shared with Ask Ghostex AI).
pub(super) fn feedback_agent_prompt(
    message: &str,
    username: &str,
    report_folder: &Path,
    images: &[PathBuf],
) -> String {
    format!(
        r#"A Ghostex user is reporting a bug or giving feedback with Send Bug / Feedback, and asked you to collect the details that help the Ghostex team fix it, then file it as a GitHub issue on the Ghostex repository.

Their GitHub username: @{username}

What they wrote:
"""
{message}
"""

{}

{}"#,
        screenshot_lines(images),
        report_steps(username, report_folder, images)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_chat_queue_runtime::ghostex_mark_check::shows;

    #[test]
    fn a_chat_shows_what_the_user_wrote_and_their_pictures() {
        let folder = Path::new("/tmp/report");
        shows(
            &feedback_agent_prompt("The sidebar jumps.\n\nEvery time.", "octo", folder, &[]),
            "The sidebar jumps.\n\nEvery time.",
        );
        let pictures = [PathBuf::from("/tmp/report/1.png")];
        shows(
            &feedback_agent_prompt("The sidebar jumps.", "octo", folder, &pictures),
            "The sidebar jumps.\n\nTheir screenshots:\n[Image #1](/tmp/report/1.png)",
        );
    }
}
