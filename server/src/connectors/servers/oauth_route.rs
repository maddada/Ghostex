//! `GET /connectors/servers/oauth`: where a remote MCP server's sign-in sends the user's browser
//! back. It finishes the sign-in of the connection whose `state` came back and shows a small page;
//! Settings updates through `connectorsChanged`. As with Composio's redirect, the browser has no
//! gxserver token, so only the OAuth `state` a sign-in issued (for 10 minutes) is trusted.

use std::sync::Arc;

use axum::http::StatusCode;

use crate::server::{AppState, RoutedResponse};

use super::super::composio::oauth_route::{html_response, result_page};
use super::super::workspace::connector_workspaces;
use super::signin::{cancel_pending, connection_for_state, finish};

pub(crate) async fn serve_server_oauth_redirect(
    state: Arc<AppState>,
    query: Option<String>,
) -> RoutedResponse {
    let mut code = None;
    let mut oauth_state = None;
    let mut issuer = None;
    let mut error = None;
    let mut error_description = None;
    for (key, value) in url::form_urlencoded::parse(query.unwrap_or_default().as_bytes()) {
        match key.as_ref() {
            "code" => code = Some(value.into_owned()),
            "state" => oauth_state = Some(value.into_owned()),
            "iss" => issuer = Some(value.into_owned()),
            "error" => error = Some(value.into_owned()),
            "error_description" => error_description = Some(value.into_owned()),
            _ => {}
        }
    }
    let given_state = oauth_state.unwrap_or_default();
    let check_paths = state.paths.clone();
    let check_state = given_state.clone();
    let found = tokio::task::spawn_blocking(move || {
        let workspaces: Vec<String> = connector_workspaces(&check_paths)
            .map(|workspaces| {
                workspaces
                    .into_iter()
                    .map(|workspace| workspace.id)
                    .collect()
            })
            .unwrap_or_default();
        connection_for_state(&check_paths, &workspaces, &check_state)
    })
    .await
    .ok()
    .flatten();
    let Some((workspace, connection)) = found else {
        return html_response(
            StatusCode::BAD_REQUEST,
            result_page(
                "Couldn't connect",
                "This sign-in link is out of date. Start a new one in Ghostex.",
            ),
        );
    };
    let name = connection.display_name();
    let mut failure = error_description.or(error);
    if failure.is_some() {
        let paths = state.paths.clone();
        let (declined_workspace, id) = (workspace.clone(), connection.id.clone());
        let _ = tokio::task::spawn_blocking(move || {
            cancel_pending(&paths, &declined_workspace, &id, &given_state)
        })
        .await;
    } else {
        match code {
            Some(code) => {
                let paths = state.paths.clone();
                let (finished_workspace, id) = (workspace.clone(), connection.id.clone());
                let finished = tokio::task::spawn_blocking(move || {
                    finish(
                        &paths,
                        &finished_workspace,
                        &id,
                        &code,
                        &given_state,
                        issuer.as_deref(),
                    )
                })
                .await
                .unwrap_or_else(|_| Err("The sign-in didn't complete. Try again.".to_string()));
                if let Err(message) = finished {
                    failure = Some(message);
                }
            }
            None => failure = Some(format!("{name} didn't send a sign-in code. Try again.")),
        }
    }
    super::super::broadcast_connectors_changed(&state, &workspace);
    match failure {
        Some(message) => html_response(
            StatusCode::BAD_REQUEST,
            result_page(&format!("Couldn't connect {name}"), &message),
        ),
        None => html_response(
            StatusCode::OK,
            result_page(
                &format!("{name} is connected"),
                &format!("{name} is connected. You can close this tab and go back to Ghostex."),
            ),
        ),
    }
}
