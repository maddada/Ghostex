//! `POST /api/draftFeedback`, `POST /api/sendFeedback`, `POST /api/feedbackComment` and
//! `POST /api/feedbackWaiting`.

use std::path::PathBuf;

use axum::http::StatusCode;
use serde_json::{json, Map, Value};

use crate::{
    domain::read_domain_rpc_params,
    protocol::{rpc_error, rpc_success},
    server::{routed_json, RoutedResponse},
};

use super::draft::{draft_title, github_username, with_reporter, FeedbackClient};
use super::follow_up::FollowUp;
use super::outbox::{self, NewPost, Outcome};
use super::relay::FeedbackSubmission;

pub const FEEDBACK_COMMENT_ENDPOINT: &str = "/api/feedbackComment";
pub const FEEDBACK_WAITING_ENDPOINT: &str = "/api/feedbackWaiting";

/// Public entry point for integration tests driving `/api/draftFeedback`, `/api/sendFeedback` and
/// `/api/feedbackComment` directly through the real HTTP handler.
pub async fn handle_feedback_http_for_test(
    state_dir: PathBuf,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> (u16, Value) {
    let response = handle_feedback_http(state_dir, endpoint_path, request_id, body)
        .await
        .response;
    let status = response.status().as_u16();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("read feedback response body");
    let json = serde_json::from_slice(&bytes).expect("parse feedback response json");
    (status, json)
}

/// `draftFeedback { app, message, githubUsername? }` answers `{ title, body, footer }`: the issue
/// the message becomes (the reporter line on top when a username is given), which the client shows
/// for review and the user may edit, plus the line the relay adds under it.
/// `sendFeedback { app, title, body, images, attachments?, githubUsername?, collectedByAgent?, crash?,
/// dryRun? }` posts the reviewed issue and answers `{ issueNumber, issueUrl, followUpToken? }`
/// (the key is also saved on this computer); with `dryRun` it answers the request it would post
/// instead (`ghostex feedback send --dry-run`).
/// `feedbackComment { app, issue, body, images?, attachments?, githubUsername?, followUpToken?,
/// collectedByAgent?, dryRun? }` posts a follow-up on an issue sent earlier and answers
/// `{ issueNumber, issueUrl, commentUrl }` (`ghostex feedback comment`).
/// Either answers `{ waiting: true, waitingId, sendsAtMs?, message }` when the post can't go out now:
/// gxserver keeps it and sends it by itself (outbox.rs).
/// `feedbackWaiting { cancel?, dismiss? }` lists what waits and what waited (`ghostex feedback waiting`), or
/// takes the named report out and answers its text.
pub(crate) async fn handle_feedback_http(
    state_dir: PathBuf,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => {
            return feedback_error(
                endpoint_path,
                request_id,
                StatusCode::BAD_REQUEST,
                error.code,
                error.message,
            );
        }
    };
    let outcome = tokio::task::spawn_blocking({
        let endpoint_path = endpoint_path.clone();
        move || match endpoint_path.as_str() {
            "/api/draftFeedback" => draft_feedback(&params),
            FEEDBACK_COMMENT_ENDPOINT => comment_feedback(&params, &state_dir),
            FEEDBACK_WAITING_ENDPOINT => waiting_feedback(&params, &state_dir),
            _ => send_feedback(&params, &state_dir),
        }
    })
    .await;
    match outcome {
        Ok(Ok(result)) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Ok(Err((status, code, message))) => {
            feedback_error(endpoint_path, request_id, status, code, message)
        }
        Err(error) => feedback_error(
            endpoint_path,
            request_id,
            StatusCode::INTERNAL_SERVER_ERROR,
            "internalError",
            format!("Feedback request failed: {error}"),
        ),
    }
}

type FeedbackFailure = (StatusCode, &'static str, String);

fn client_for(params: &Map<String, Value>) -> Result<FeedbackClient, FeedbackFailure> {
    FeedbackClient::for_app(params.get("app").and_then(Value::as_str))
        .map_err(|message| (StatusCode::BAD_REQUEST, "badRequest", message))
}

fn draft_feedback(params: &Map<String, Value>) -> Result<Value, FeedbackFailure> {
    let client = client_for(params)?;
    let message = params
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if message.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "badRequest",
            "Write your feedback first.".to_string(),
        ));
    }
    let reporter = github_username(
        params
            .get("githubUsername")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    )
    .map_err(|message| (StatusCode::BAD_REQUEST, "badRequest", message))?;
    Ok(json!({
        "title": draft_title(message),
        "body": with_reporter(message, reporter.as_deref()),
        "footer": client.footer(),
    }))
}

fn send_feedback(
    params: &Map<String, Value>,
    state_dir: &std::path::Path,
) -> Result<Value, FeedbackFailure> {
    let client = client_for(params)?;
    let submission = FeedbackSubmission::from_params(params, client)
        .map_err(|message| (StatusCode::BAD_REQUEST, "badRequest", message))?;
    if params.get("dryRun").and_then(Value::as_bool) == Some(true) {
        return Ok(submission.dry_run());
    }
    if let Some(reason) = super::relay::feedback_send_blocked_reason() {
        return Err((
            StatusCode::FORBIDDEN,
            super::relay::TEST_COPY_FEEDBACK_BLOCKED_CODE,
            reason,
        ));
    }
    send_or_keep(
        state_dir,
        NewPost {
            follow_up_on: None,
            title: submission.title().to_string(),
            payload: submission.payload(),
        },
    )
}

fn send_or_keep(state_dir: &std::path::Path, post: NewPost) -> Result<Value, FeedbackFailure> {
    match outbox::send_or_keep(state_dir, post) {
        Outcome::Sent(answer) | Outcome::Waiting(answer) => Ok(answer),
        Outcome::Refused(message) => Err((StatusCode::BAD_GATEWAY, "feedbackRelay", message)),
    }
}

fn waiting_feedback(
    params: &Map<String, Value>,
    state_dir: &std::path::Path,
) -> Result<Value, FeedbackFailure> {
    if let Some(id) = params.get("dismiss").and_then(Value::as_str) {
        outbox::dismiss(state_dir, id);
        return Ok(outbox::list(state_dir));
    }
    match params.get("cancel").and_then(Value::as_str) {
        Some(id) => outbox::cancel(state_dir, id)
            .map_err(|message| (StatusCode::CONFLICT, "notWaiting", message)),
        None => Ok(outbox::list(state_dir)),
    }
}

fn comment_feedback(
    params: &Map<String, Value>,
    state_dir: &std::path::Path,
) -> Result<Value, FeedbackFailure> {
    let client = client_for(params)?;
    let follow_up = FollowUp::from_params(params, client, state_dir)
        .map_err(|message| (StatusCode::BAD_REQUEST, "badRequest", message))?;
    if params.get("dryRun").and_then(Value::as_bool) == Some(true) {
        return Ok(follow_up.dry_run());
    }
    if let Some(reason) = super::relay::feedback_send_blocked_reason() {
        return Err((
            StatusCode::FORBIDDEN,
            super::relay::TEST_COPY_FEEDBACK_BLOCKED_CODE,
            reason,
        ));
    }
    send_or_keep(
        state_dir,
        NewPost {
            follow_up_on: Some(follow_up.issue()),
            title: format!("Follow-up on issue #{}", follow_up.issue()),
            payload: follow_up.payload(),
        },
    )
}

fn feedback_error(
    endpoint_path: String,
    request_id: String,
    status: StatusCode,
    code: &'static str,
    message: impl Into<String>,
) -> RoutedResponse {
    routed_json(
        Some(endpoint_path),
        status,
        rpc_error(code, message.into(), Some(request_id)),
    )
}
