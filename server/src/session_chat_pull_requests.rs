//! `/api/readSessionChatPullRequests`: the chat box's `#` list, the session project's open pull
//! requests and its most recently closed ones, read with `gh` on the machine that runs the session.
//!
//! CDXC:SessionChat 2026-12-03 DECISION:
//! User (Q5366 note): "Show only open ones and ones closed recently (75 most recent closed for
//! example)". The list is the open pull requests (up to 100) and the 75 closed or merged ones
//! `gh` lists first, newest first; the chat core writes the user's note under it
//! (`packages/gx-chat-core/src/composer/pull_requests.rs`). A project that is not on GitHub, or a
//! machine without a signed-in `gh`, answers an empty list, so `#` stays plain typing there.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use axum::http::StatusCode;
use serde_json::{json, Value};

use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::protocol::rpc_success;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};
use crate::session_git_status::run_gh_command;
use crate::storage::open_gxserver_database;

const OPEN_LIMIT: &str = "100";
/// Must match `CLOSED_PULL_REQUEST_LIMIT` in the chat core, whose note names it.
const CLOSED_LIMIT: &str = "75";
/// Opening the list again within a minute reuses the last read.
const CACHE_TTL: Duration = Duration::from_secs(60);

fn cache() -> &'static Mutex<HashMap<PathBuf, (Instant, Value)>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (Instant, Value)>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// The two `gh pr list` reads in `project`, as the chat core's `PullRequestChoice` rows.
pub fn read_session_chat_pull_requests(project: &PathBuf) -> Value {
    if let Some((_, cached)) = cache()
        .lock()
        .ok()
        .and_then(|cache| cache.get(project).cloned())
        .filter(|(at, _)| at.elapsed() < CACHE_TTL)
    {
        return cached;
    }
    let cwd = project.to_string_lossy().to_string();
    let list = |state: &str, limit: &str, fields: &str| -> Vec<Value> {
        run_gh_command(
            Some(&cwd),
            &[
                "pr", "list", "--state", state, "--limit", limit, "--json", fields,
            ],
        )
        .and_then(|output| serde_json::from_str::<Vec<Value>>(output.trim()).ok())
        .unwrap_or_default()
    };
    let open = list(
        "open",
        OPEN_LIMIT,
        "number,title,url,state,isDraft,headRefName,statusCheckRollup,latestReviews",
    );
    let mut closed = list(
        "closed",
        CLOSED_LIMIT,
        "number,title,url,state,headRefName,closedAt",
    );
    // Newest closed first, whichever was opened first.
    closed.sort_by(|left, right| {
        let at = |value: &Value| value["closedAt"].as_str().unwrap_or_default().to_string();
        at(right).cmp(&at(left))
    });
    let pull_requests: Vec<Value> = open
        .iter()
        .chain(closed.iter())
        .filter_map(choice)
        .collect();
    let result = json!({ "pullRequests": pull_requests });
    if let Ok(mut cache) = cache().lock() {
        cache.insert(project.clone(), (Instant::now(), result.clone()));
    }
    result
}

/// One `gh pr list` row as the chat core reads it.
fn choice(value: &Value) -> Option<Value> {
    let number = value["number"].as_u64()?;
    let url = value["url"].as_str()?;
    let state = match value["state"].as_str()? {
        "OPEN" if value["isDraft"].as_bool() == Some(true) => "draft",
        "OPEN" => "open",
        "MERGED" => "merged",
        _ => "closed",
    };
    let mut row = json!({
        "number": number,
        "title": value["title"].as_str().unwrap_or_default().trim(),
        "url": url,
        "state": state,
        "reviews": value["latestReviews"].as_array().map_or(0, Vec::len),
    });
    if let Some(branch) = value["headRefName"]
        .as_str()
        .filter(|branch| !branch.is_empty())
    {
        row["branch"] = json!(branch);
    }
    if let Some(checks) = crate::work_mode::checks_state(&value["statusCheckRollup"]) {
        row["checks"] = json!(checks);
    }
    Some(row)
}

pub(crate) async fn handle_read_session_chat_pull_requests_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    };
    let (project_id, session_id) = (text("projectId"), text("sessionId"));
    if project_id.is_empty() || session_id.is_empty() {
        return domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "invalidParams",
                message: "readSessionChatPullRequests requires projectId and sessionId."
                    .to_string(),
            },
        );
    }
    let resolved = (|| {
        let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        repository
            .get_session(&project_id, &session_id)?
            .ok_or_else(|| DomainStateError {
                code: "notFound",
                message: "The session no longer exists.".to_string(),
            })?;
        let project = repository
            .get_project(&project_id)?
            .ok_or_else(|| DomainStateError {
                code: "notFound",
                message: "The project no longer exists.".to_string(),
            })?;
        Ok::<_, DomainStateError>(
            project
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(PathBuf::from),
        )
    })();
    let project = match resolved {
        Ok(project) => project,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let result = match project {
        Some(project) => {
            tokio::task::spawn_blocking(move || read_session_chat_pull_requests(&project))
                .await
                .unwrap_or_else(|_| json!({ "pullRequests": [] }))
        }
        None => json!({ "pullRequests": [] }),
    };
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(request_id, result),
    )
}
