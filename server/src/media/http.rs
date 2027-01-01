//! HTTP endpoints for Ghostex Media Gen (local + main-computer forwarding + binary file streaming).

use std::sync::Arc;
use std::time::Duration;

use axum::{
    body::Body,
    http::{header, HeaderValue, Response, StatusCode},
};
use base64::Engine as _;
use serde_json::{json, Map, Value};

use crate::domain::DomainStateError;
use crate::protocol::rpc_success;
use crate::security::{Capability, Principal};
use crate::server::own_call_card_gate::callers_session;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};

use super::catalog;
use super::main_computer::forward::{call_main_if_remote, ForwardTarget};
use super::main_computer::{pick, READ_SHAPE_OP};
use super::runner;
use super::store;
use super::types::{GenerateInput, MediaKind, MediaProviderId};

pub const READ_MEDIA_GEN_ENDPOINT: &str = "/api/readMediaGen";
/// How long Settings > Media Gen is, for the app to know before the page is opened: nobody asked for
/// anything yet, so no saved key is opened.
///
/// CDXC:MediaGen 2026-12-30 WHY: opening a key can bring up a Keychain question on a Mac. This is an endpoint of its own, and `READ_SHAPE_OP` an op of its own, not a flag on `/api/readMediaGen`: a gxserver that doesn't know the flag, here or on the main computer, would ignore it and open the keys. One it doesn't know is refused.
pub(crate) const READ_MEDIA_GEN_SHAPE_ENDPOINT: &str = "/api/readMediaGenShape";
pub(crate) const SET_MEDIA_GEN_KEY_ENDPOINT: &str = "/api/setMediaGenKey";
pub const SET_MEDIA_GEN_CONFIG_ENDPOINT: &str = "/api/setMediaGenConfig";
pub const LIST_MEDIA_MODELS_ENDPOINT: &str = "/api/listMediaModels";
pub const GENERATE_MEDIA_ENDPOINT: &str = "/api/generateMedia";
pub const LIST_MEDIA_HISTORY_ENDPOINT: &str = "/api/listMediaHistory";
pub(crate) const DELETE_MEDIA_ITEM_ENDPOINT: &str = "/api/deleteMediaItem";
pub(crate) const READ_MEDIA_FILE_ENDPOINT: &str = "/api/readMediaFile";
/// A short sample of a voice, `{ sample }` as a model's voices name it.
pub(crate) const READ_MEDIA_VOICE_SAMPLE_ENDPOINT: &str = "/api/readMediaVoiceSample";
pub(crate) const MEDIA_FILE_ROUTE_PREFIX: &str = "/api/media/file/";

const TIMEOUT_SHORT: Duration = Duration::from_secs(20);
/// The plans' own CLIs are started to ask whether they are signed in.
const TIMEOUT_SIGN_IN: Duration = Duration::from_secs(40);
const TIMEOUT_KEY: Duration = Duration::from_secs(90);
const TIMEOUT_FILE: Duration = Duration::from_secs(60);

fn bad(msg: impl Into<String>) -> DomainStateError {
    DomainStateError::bad_request(msg)
}

pub(crate) fn is_media_endpoint(path: &str) -> bool {
    matches!(
        path,
        READ_MEDIA_GEN_ENDPOINT
            | READ_MEDIA_GEN_SHAPE_ENDPOINT
            | SET_MEDIA_GEN_KEY_ENDPOINT
            | SET_MEDIA_GEN_CONFIG_ENDPOINT
            | LIST_MEDIA_MODELS_ENDPOINT
            | GENERATE_MEDIA_ENDPOINT
            | LIST_MEDIA_HISTORY_ENDPOINT
            | DELETE_MEDIA_ITEM_ENDPOINT
            | READ_MEDIA_FILE_ENDPOINT
            | READ_MEDIA_VOICE_SAMPLE_ENDPOINT
            | super::main_computer::SET_MEDIA_MAIN_COMPUTER_ENDPOINT
            | super::main_computer::MEDIA_REMOTE_ENDPOINT
    )
}

/// Dispatches all POST `/api/*Media*` endpoints.
pub(crate) async fn handle_media_http(
    state: Arc<AppState>,
    path: &str,
    body_json: Value,
    request_id: String,
    caller: &Principal,
) -> RoutedResponse {
    if path == super::main_computer::MEDIA_REMOTE_ENDPOINT {
        return super::main_computer::handle_media_remote(state, body_json, request_id, caller)
            .await;
    }

    let params = body_json
        .get("params")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let result = match path {
        READ_MEDIA_GEN_ENDPOINT => handle_read(&state, params).await,
        READ_MEDIA_GEN_SHAPE_ENDPOINT => handle_read_shape(&state).await,
        SET_MEDIA_GEN_KEY_ENDPOINT => handle_set_key(&state, params, caller).await,
        SET_MEDIA_GEN_CONFIG_ENDPOINT => handle_set_config(&state, params, caller).await,
        super::main_computer::SET_MEDIA_MAIN_COMPUTER_ENDPOINT => {
            if !caller.is_users_own_caller() {
                Err(DomainStateError {
                    code: "forbidden",
                    message: "Only the user can change the main computer for Media Gen."
                        .to_string(),
                })
            } else {
                pick::set_media_main_computer(&state, &params)
            }
        }
        LIST_MEDIA_MODELS_ENDPOINT => handle_list_models(&state, params).await,
        GENERATE_MEDIA_ENDPOINT => handle_generate(&state, params, caller).await,
        LIST_MEDIA_HISTORY_ENDPOINT => handle_list_history(&state, params).await,
        DELETE_MEDIA_ITEM_ENDPOINT => handle_delete_item(&state, params, caller).await,
        READ_MEDIA_FILE_ENDPOINT => handle_read_file(&state, params).await,
        READ_MEDIA_VOICE_SAMPLE_ENDPOINT => handle_voice_sample(&state, params).await,
        _ => Err(bad("Unknown Media Gen endpoint.")),
    };

    match result {
        Ok(value) => routed_json(
            Some(path.to_string()),
            StatusCode::OK,
            rpc_success(request_id, value),
        ),
        Err(err) => domain_error_response(path.to_string(), request_id, err),
    }
}

async fn handle_read(
    state: &AppState,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let media_main = pick::status_json(state);
    let mut asked = params.clone();
    asked.insert("audio".into(), json!(true));
    let asked = Value::Object(asked);
    let timeout = if asked["checkSignIn"] == true {
        TIMEOUT_SIGN_IN
    } else {
        TIMEOUT_SHORT
    };
    let mut payload = match call_main_if_remote(state, "readState", asked, timeout).await {
        Ok(ForwardTarget::Remote(val)) => val,
        Ok(ForwardTarget::Local) => {
            let paths = state.paths.clone();
            tokio::task::spawn_blocking(move || runner::local_read_state_for(&paths, &params))
                .await
                .map_err(|_| bad("Failed reading Media Gen state."))?
        }
        Err(err) => {
            // Even while main computer is paused/offline, return mediaMain so Settings lets the
            // user see why and switch back to "This computer" or another computer!
            return Ok(json!({
                "mediaMain": media_main,
                "paused": true,
                "pauseMessage": err.message,
                "config": super::types::MediaConfig::default(),
                "providers": [],
                "models": catalog::curated_models(),
                "todaySpendUsd": 0.0,
                "totalCount": 0,
            }));
        }
    };
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("mediaMain".into(), media_main);
    }
    Ok(payload)
}

async fn handle_read_shape(state: &AppState) -> Result<Value, DomainStateError> {
    let asked = json!({});
    let mut shape = match call_main_if_remote(state, READ_SHAPE_OP, asked, TIMEOUT_SHORT).await? {
        ForwardTarget::Remote(shape) => shape,
        ForwardTarget::Local => {
            let paths = state.paths.clone();
            tokio::task::spawn_blocking(move || runner::local_read_shape(&paths))
                .await
                .map_err(|_| bad("Failed reading Media Gen state."))?
        }
    };
    if let Some(shape) = shape.as_object_mut() {
        shape.insert("mediaMain".into(), pick::status_json(state));
    }
    Ok(shape)
}

async fn handle_set_key(
    state: &AppState,
    params: Map<String, Value>,
    caller: &Principal,
) -> Result<Value, DomainStateError> {
    // Agents can never save or delete provider API keys.
    if !caller.is_users_own_caller() {
        return Err(DomainStateError {
            code: "forbidden",
            message: "Agents can't change Media Gen API keys. Add keys in Settings > Media Gen."
                .to_string(),
        });
    }
    let has_reference = params
        .get("apiKey")
        .or_else(|| params.get("key"))
        .and_then(Value::as_str)
        .is_some_and(|s| s.trim().starts_with("op://"));
    if has_reference && !caller.has(Capability::OwnerSecrets) {
        return Err(DomainStateError {
            code: "forbidden",
            message: "1Password references require an owner device.".to_string(),
        });
    }

    let result =
        match call_main_if_remote(state, "setKey", Value::Object(params.clone()), TIMEOUT_KEY)
            .await?
        {
            ForwardTarget::Remote(val) => val,
            ForwardTarget::Local => {
                let paths = state.paths.clone();
                let allow_ref = caller.has(Capability::OwnerSecrets);
                tokio::task::spawn_blocking(move || {
                    runner::local_set_key(&paths, &params, allow_ref)
                })
                .await
                .map_err(|_| bad("Key save task failed."))??
            }
        };
    state
        .event_hub
        .broadcast(json!({ "type": "mediaGenChanged" }));
    Ok(result)
}

async fn handle_set_config(
    state: &AppState,
    params: Map<String, Value>,
    caller: &Principal,
) -> Result<Value, DomainStateError> {
    if !caller.is_users_own_caller() {
        return Err(DomainStateError {
            code: "forbidden",
            message: "Agents can't change Media Gen settings. The user changes models and limits in Settings > Media Gen."
                .to_string(),
        });
    }
    let result = match call_main_if_remote(
        state,
        "setConfig",
        Value::Object(params.clone()),
        TIMEOUT_SHORT,
    )
    .await?
    {
        ForwardTarget::Remote(val) => val,
        ForwardTarget::Local => {
            let paths = state.paths.clone();
            tokio::task::spawn_blocking(move || runner::local_set_config(&paths, &params))
                .await
                .map_err(|_| bad("Config save task failed."))??
        }
    };
    state
        .event_hub
        .broadcast(json!({ "type": "mediaGenChanged" }));
    Ok(result)
}

async fn handle_list_models(
    state: &AppState,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    match call_main_if_remote(
        state,
        "listModels",
        Value::Object(params.clone()),
        TIMEOUT_SHORT,
    )
    .await?
    {
        ForwardTarget::Remote(val) => Ok(val),
        ForwardTarget::Local => {
            let paths = state.paths.clone();
            tokio::task::spawn_blocking(move || {
                let cfg = store::load_config(&paths);
                let kind = params
                    .get("kind")
                    .and_then(Value::as_str)
                    .and_then(MediaKind::from_str_id);
                let provider = params
                    .get("provider")
                    .and_then(Value::as_str)
                    .and_then(MediaProviderId::from_str_id);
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
            .map_err(|_| bad("Model list task failed."))?
        }
    }
}

async fn handle_generate(
    state: &Arc<AppState>,
    params: Map<String, Value>,
    caller: &Principal,
) -> Result<Value, DomainStateError> {
    let mut input: GenerateInput = serde_json::from_value(Value::Object(params))
        .map_err(|e| bad(format!("Invalid Media Gen parameters: {e}")))?;

    // Bind session identity when called from inside a session (cannot spoof another session).
    if let Some((project_id, session_id)) = callers_session(caller) {
        input.project_id = Some(project_id);
        input.session_id = Some(session_id);
    }
    // Agents can never bypass spend approval cards with `spendApproved: true`.
    input.spend_approved &= caller.is_users_own_caller();

    runner::run_generate(state, input).await
}

async fn handle_list_history(
    state: &AppState,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let media_main = pick::status_json(state);
    let mut payload = match call_main_if_remote(
        state,
        "listHistory",
        Value::Object(params.clone()),
        TIMEOUT_SHORT,
    )
    .await?
    {
        ForwardTarget::Remote(val) => val,
        ForwardTarget::Local => {
            let paths = state.paths.clone();
            tokio::task::spawn_blocking(move || {
                let kind = params
                    .get("kind")
                    .and_then(Value::as_str)
                    .and_then(MediaKind::from_str_id);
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
            .map_err(|_| bad("History read task failed."))??
        }
    };
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("mediaMain".into(), media_main);
    }
    Ok(payload)
}

async fn handle_delete_item(
    state: &AppState,
    params: Map<String, Value>,
    caller: &Principal,
) -> Result<Value, DomainStateError> {
    if !caller.is_users_own_caller() {
        return Err(DomainStateError {
            code: "forbidden",
            message: "Agents can't delete items from your Media Gen gallery.".to_string(),
        });
    }
    let result = match call_main_if_remote(
        state,
        "deleteItem",
        Value::Object(params.clone()),
        TIMEOUT_SHORT,
    )
    .await?
    {
        ForwardTarget::Remote(val) => val,
        ForwardTarget::Local => {
            let paths = state.paths.clone();
            tokio::task::spawn_blocking(move || {
                let id = params
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| bad("Missing item id."))?;
                let deleted = store::delete_generation(&paths, id).map_err(bad)?;
                Ok(json!({ "deleted": deleted, "id": id }))
            })
            .await
            .map_err(|_| bad("Delete task failed."))??
        }
    };
    state
        .event_hub
        .broadcast(json!({ "type": "mediaGalleryChanged" }));
    Ok(result)
}

/// Any computer answers this itself: a sample needs none of the main computer's keys.
async fn handle_voice_sample(
    state: &AppState,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let sample = params
        .get("sample")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || super::sound::samples::read(&paths, &sample))
        .await
        .map_err(|_| bad("Reading the sample stopped unexpectedly."))?
        .map_err(bad)
}

async fn handle_read_file(
    state: &AppState,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    match call_main_if_remote(
        state,
        "readFile",
        Value::Object(params.clone()),
        TIMEOUT_FILE,
    )
    .await?
    {
        ForwardTarget::Remote(val) => Ok(val),
        ForwardTarget::Local => {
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
            .map_err(|_| bad("File read task failed."))?
        }
    }
}

/// Authenticated binary GET `/api/media/file/<id>[?thumb=1]` for direct image/video streaming.
pub(crate) async fn serve_media_file(
    state: Arc<AppState>,
    path: &str,
    query: Option<&str>,
) -> RoutedResponse {
    let id = path
        .strip_prefix(MEDIA_FILE_ROUTE_PREFIX)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    if id.is_empty() || id.contains('/') || id.contains("..") {
        return RoutedResponse {
            endpoint_path: Some(MEDIA_FILE_ROUTE_PREFIX.to_string()),
            response: Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .body(Body::from("Invalid media id"))
                .unwrap(),
        };
    }
    let thumb = query
        .map(|q| {
            q.split('&')
                .any(|pair| pair == "thumb=1" || pair == "thumb=true")
        })
        .unwrap_or(false);

    let result: Result<(Vec<u8>, String), DomainStateError> = match call_main_if_remote(
        &state,
        "readFile",
        json!({ "id": id, "thumb": thumb }),
        TIMEOUT_FILE,
    )
    .await
    {
        Ok(ForwardTarget::Remote(val)) => {
            let mime = val
                .get("mimeType")
                .and_then(Value::as_str)
                .unwrap_or("application/octet-stream")
                .to_string();
            let b64 = val
                .get("dataBase64")
                .and_then(Value::as_str)
                .unwrap_or_default();
            base64::engine::general_purpose::STANDARD
                .decode(b64)
                .map(|bytes| (bytes, mime))
                .map_err(|e| bad(format!("Couldn't decode remote media file: {e}")))
        }
        Ok(ForwardTarget::Local) => {
            let paths = state.paths.clone();
            match tokio::task::spawn_blocking(move || store::read_item_bytes(&paths, &id, thumb))
                .await
            {
                Ok(Ok((bytes, mime, _))) => Ok((bytes, mime)),
                Ok(Err(err)) => Err(bad(err)),
                Err(_) => Err(bad("File read task failed.")),
            }
        }
        Err(err) => Err(err),
    };

    match result {
        Ok((bytes, mime)) => {
            let mut builder = Response::builder().status(StatusCode::OK);
            if let Ok(ct) = HeaderValue::from_str(&mime) {
                builder = builder.header(header::CONTENT_TYPE, ct);
            }
            builder = builder.header(header::CACHE_CONTROL, "private, max-age=3600");
            RoutedResponse {
                endpoint_path: Some(MEDIA_FILE_ROUTE_PREFIX.to_string()),
                response: builder.body(Body::from(bytes)).unwrap(),
            }
        }
        Err(err) => RoutedResponse {
            endpoint_path: Some(MEDIA_FILE_ROUTE_PREFIX.to_string()),
            response: Response::builder()
                .status(StatusCode::NOT_FOUND)
                .body(Body::from(err.message))
                .unwrap(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{with_caller, Caller};

    #[tokio::test]
    async fn only_the_user_changes_the_limits() {
        let temp = tempfile::tempdir().expect("temp dir");
        let state = crate::server::tests::helpers::test_app_state(
            crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf())),
        );
        let raise = |claimed_session: Option<&str>| {
            let caller = Caller::SharedToken {
                claimed_session: claimed_session.map(str::to_string),
            };
            let state = state.clone();
            async move {
                with_caller(
                    caller,
                    handle_media_http(
                        state,
                        SET_MEDIA_GEN_CONFIG_ENDPOINT,
                        json!({ "params": { "dailyCapUsd": 80.0 } }),
                        "raise".to_string(),
                        &Principal::LocalAgent,
                    ),
                )
                .await
                .response
                .status()
            }
        };
        let limit = || store::load_config(&state.paths).daily_cap_usd;
        let before = limit();
        assert_eq!(raise(Some("S7k:P1:G1")).await, StatusCode::FORBIDDEN);
        assert_eq!(limit(), before);
        assert_eq!(raise(None).await, StatusCode::OK);
        assert_eq!(limit(), 80.0);
    }

    /// The app reads the page's shape by itself, so it must never be what opens a key. The first one
    /// that is opened makes the vault's key file, here as in a real install without a Keychain.
    #[tokio::test]
    async fn the_shape_of_the_page_opens_no_key() {
        use crate::media::keys;
        let temp = tempfile::tempdir().expect("temp dir");
        let state = crate::server::tests::helpers::test_app_state(
            crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf())),
        );
        let saved = state.paths.auth_dir.join("media");
        std::fs::create_dir_all(&saved).expect("folder");
        let sealed = "AAAAAAAAAAAAAAAA.AAAAAAAAAAAAAAAAAAAAAA==.AAAA";
        std::fs::write(saved.join("openrouter.sealed"), sealed).expect("a sealed key");
        std::fs::write(saved.join("gemini.ref.json"), "{}").expect("a reference");
        let opened = || state.paths.auth_dir.join("vault.key").is_file();
        assert!(!opened());

        let path = READ_MEDIA_GEN_SHAPE_ENDPOINT;
        assert!(is_media_endpoint(path) && crate::protocol::endpoint_for(path).is_some());
        let caller = Principal::LocalAgent;
        let id = "shape".to_string();
        let answer = handle_media_http(state.clone(), path, json!({}), id, &caller).await;
        assert_eq!(answer.response.status(), StatusCode::OK);
        let answer = crate::server::tests::helpers::response_json(answer.response).await;
        let here = &answer["result"];
        assert_eq!(here["mediaMain"]["thisComputer"], true);
        // The same for another computer, whose main computer this one is.
        let there = super::super::main_computer::peer::dispatch_op(
            state.clone(),
            READ_SHAPE_OP,
            Map::new(),
        );
        for shape in [here, &there.await.expect("a shape")] {
            let with_a_key: Vec<&str> = (shape["providers"].as_array().expect("providers").iter())
                .filter(|known| known["mode"] == "api" && known["configured"] == true)
                .filter_map(|known| known["id"].as_str())
                .collect();
            assert_eq!(with_a_key, ["openrouter", "gemini"]);
            assert_eq!(shape["madeCount"], 0);
        }
        assert!(!opened());

        // One that is opened is seen by that file.
        assert!(keys::read_key(&state.paths, MediaProviderId::Openrouter).is_err());
        assert!(opened());
    }

    /// The card of a request shows in the chat that made it, whatever chat the request names.
    #[tokio::test]
    async fn a_request_belongs_to_the_session_it_comes_from() {
        let from = |claimed_session: Option<&str>| {
            let claimed_session = claimed_session.map(str::to_string);
            with_caller(Caller::SharedToken { claimed_session }, async {
                callers_session(&Principal::LocalAgent)
            })
        };
        let own = Some(("P1".to_string(), "G1".to_string()));
        assert_eq!(from(Some("S7k:P1:G1")).await, own);
        assert_eq!(from(Some("S7k-P1-G1")).await, own);
        assert_eq!(from(None).await, None);
    }
}
