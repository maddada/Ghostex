//! `/api/copyCoordinatorSettings` (coordinators/copy_from.rs): the setup changes are saved in the
//! database, then the Playbook switches through `save_settings_patch`, the path every settings
//! write takes, so the running app sees them as it sees its own changes.
use axum::http::StatusCode;
use serde_json::{Map, Value};

use super::http_dispatch::blocking_section;
use super::http_endpoints::domain_error_response;
use super::http_infra::routed_json;
use super::zmx_http::save_settings_patch;
use super::{AppState, RoutedResponse};
use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::protocol::rpc_success_of;
use crate::storage::open_gxserver_database;

pub(crate) async fn handle_copy_coordinator_settings_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let copy_paths = state.paths.clone();
    let copy_server_id = state.metadata.server_id.clone();
    let copy_body = body.clone();
    let outcome = blocking_section(move || {
        let params = read_domain_rpc_params(&copy_body)?;
        let db = open_gxserver_database(&copy_paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
        let repository = DomainRepository::new(&db, copy_server_id.as_str());
        let settings = crate::shared_settings_file::read_shared_settings(&copy_paths);
        crate::coordinators::handle_copy_coordinator_settings(
            &db,
            &repository,
            &params,
            settings.as_ref(),
        )
    })
    .await;
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    if let Some(patch) = outcome.settings_patch {
        let mut payload = Map::new();
        payload.insert("patch".into(), Value::Object(patch));
        payload.insert(
            "source".into(),
            Value::String("settings:copyFromMain".into()),
        );
        if let Err(error) = save_settings_patch(state, payload, 10_000).await {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "dependencyUnavailable",
                    message: format!(
                        "The Thread models and usage rules were copied, but the Playbook switches weren't saved: {}",
                        error.message
                    ),
                },
            );
        }
    }
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success_of(request_id, outcome.answer),
    )
}
