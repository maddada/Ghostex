//! `/api/mediaRemote`: peer-only endpoint answered by the main computer for Media Gen.
//! Sent only by gxserver itself, never relayed (`connected_computers/relay.rs`), and answered
//! only while this computer is itself the main computer for Media Gen (so loops are impossible).

use std::sync::Arc;

use axum::http::StatusCode;
use base64::Engine as _;
use serde_json::{json, Map, Value};

use crate::domain::DomainStateError;
use crate::protocol::rpc_success;
use crate::security::Principal;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};

use super::pick;
use crate::media::{catalog, runner, store, types};

pub(crate) const MEDIA_REMOTE_ENDPOINT: &str = "/api/mediaRemote";
/// `/api/readMediaGenShape` on the main computer.
pub(crate) const READ_SHAPE_OP: &str = "readShape";

fn bad(msg: impl Into<String>) -> DomainStateError {
    DomainStateError::bad_request(msg)
}

pub(crate) async fn handle_media_remote(
    state: Arc<AppState>,
    body_json: Value,
    request_id: String,
    caller: &Principal,
) -> RoutedResponse {
    if !matches!(caller, Principal::Peer { .. }) {
        return domain_error_response(
            MEDIA_REMOTE_ENDPOINT.to_string(),
            request_id,
            DomainStateError {
                code: "forbidden",
                message: "Only a connected Ghostex computer may call /api/mediaRemote.".to_string(),
            },
        );
    }
    let main = pick::main_computer(&state);
    if !main.this_computer {
        return domain_error_response(
            MEDIA_REMOTE_ENDPOINT.to_string(),
            request_id,
            DomainStateError {
                code: "badRequest",
                message: format!(
                    "{} is not the main computer for Media Gen (it points to {}).",
                    crate::connected_computers::this_computer_name(),
                    main.name
                ),
            },
        );
    }

    let params = body_json
        .get("params")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let op = params
        .get("op")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();

    let result = dispatch_op(state, &op, params).await;
    match result {
        Ok(value) => routed_json(
            Some(MEDIA_REMOTE_ENDPOINT.to_string()),
            StatusCode::OK,
            rpc_success(request_id, value),
        ),
        Err(err) => domain_error_response(MEDIA_REMOTE_ENDPOINT.to_string(), request_id, err),
    }
}

pub(in crate::media) async fn dispatch_op(
    state: Arc<AppState>,
    op: &str,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    match op {
        "readState" => {
            let paths = state.paths.clone();
            // An older Ghostex can't read a list that names a kind it doesn't know.
            let knows_audio = params.get("audio").and_then(Value::as_bool) == Some(true);
            tokio::task::spawn_blocking(move || {
                let mut state = runner::local_read_state_for(&paths, &params);
                if !knows_audio {
                    if let Some(models) = state["models"].as_array_mut() {
                        models.retain(|model| model.get("sound").is_none());
                    }
                }
                Ok(state)
            })
            .await
            .map_err(|_| bad("Media Gen state read failed."))?
        }
        READ_SHAPE_OP => {
            let paths = state.paths.clone();
            tokio::task::spawn_blocking(move || runner::local_read_shape(&paths))
                .await
                .map_err(|_| bad("Media Gen state read failed."))
        }
        "setKey" => {
            let paths = state.paths.clone();
            tokio::task::spawn_blocking(move || runner::local_set_key(&paths, &params, false))
                .await
                .map_err(|_| bad("Media Gen key update failed."))?
        }
        "setConfig" => {
            let paths = state.paths.clone();
            let event_hub = state.event_hub.clone();
            tokio::task::spawn_blocking(move || {
                let res = runner::local_set_config(&paths, &params)?;
                event_hub.broadcast(json!({ "type": "mediaGenChanged" }));
                Ok(res)
            })
            .await
            .map_err(|_| bad("Media Gen config update failed."))?
        }
        "listModels" => {
            let paths = state.paths.clone();
            tokio::task::spawn_blocking(move || {
                let cfg = store::load_config(&paths);
                let kind = params
                    .get("kind")
                    .and_then(Value::as_str)
                    .and_then(types::MediaKind::from_str_id);
                let provider = params
                    .get("provider")
                    .and_then(Value::as_str)
                    .and_then(types::MediaProviderId::from_str_id);
                let only_ready = params
                    .get("onlyReady")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let refresh = params
                    .get("refresh")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let models =
                    catalog::list_models(&paths, &cfg, kind, provider, only_ready, refresh);
                Ok(json!({ "models": models }))
            })
            .await
            .map_err(|_| bad("Media Gen model list failed."))?
        }
        "executeGeneration" => {
            // Executes an already-resolved (and card-approved on the calling computer) generation
            // here on the main computer, stores it in this gallery, and returns record + base64 file.
            runner::execute_resolved_on_main(&state, params).await
        }
        "listHistory" => {
            let paths = state.paths.clone();
            tokio::task::spawn_blocking(move || {
                let kind = params
                    .get("kind")
                    .and_then(Value::as_str)
                    .and_then(types::MediaKind::from_str_id);
                let search = params
                    .get("search")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(60) as usize;
                let offset = params.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
                let items = store::list_history(&paths, kind, search.as_deref(), limit, offset)
                    .map_err(bad)?;
                let total = store::total_count(&paths);
                let today_spend = store::today_spend_usd(&paths);
                Ok(json!({
                    "items": items,
                    "total": total,
                    "todaySpendUsd": today_spend,
                }))
            })
            .await
            .map_err(|_| bad("Media Gen history read failed."))?
        }
        "deleteItem" => {
            let paths = state.paths.clone();
            let event_hub = state.event_hub.clone();
            tokio::task::spawn_blocking(move || {
                let id = params
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| bad("Missing item id."))?;
                let deleted = store::delete_generation(&paths, id).map_err(bad)?;
                event_hub.broadcast(json!({ "type": "mediaGalleryChanged" }));
                Ok(json!({ "deleted": deleted, "id": id }))
            })
            .await
            .map_err(|_| bad("Media Gen delete failed."))?
        }
        "readFile" => {
            let paths = state.paths.clone();
            tokio::task::spawn_blocking(move || {
                let id = params
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| bad("Missing item id."))?;
                let thumb = params
                    .get("thumb")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let (bytes, mime_type, file_name) =
                    store::read_item_bytes(&paths, id, thumb).map_err(bad)?;
                let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
                Ok(json!({
                    "id": id,
                    "mimeType": mime_type,
                    "fileName": file_name,
                    "bytesLen": bytes.len(),
                    "dataBase64": encoded,
                }))
            })
            .await
            .map_err(|_| bad("Media Gen file read failed."))?
        }
        other => Err(bad(format!("Unknown Media Gen remote op: {other}"))),
    }
}
