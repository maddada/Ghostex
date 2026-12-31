//! `/api/phoneNetLog`: a paired phone hands in the timings of its connections to this computer.

use axum::http::StatusCode;
use serde_json::{json, Value};

use super::store::{clean_words, keep_records, MAX_RECORDS};
use crate::{
    domain::read_domain_rpc_params,
    protocol::{rpc_error, rpc_success},
    security::Principal,
    server::{routed_json, AppState, RoutedResponse},
};

pub(crate) const ENDPOINT: &str = "/api/phoneNetLog";
pub(crate) const BODY_LIMIT_BYTES: usize = 1024 * 1024;

pub(crate) async fn handle_phone_net_log_http(
    state: &AppState,
    caller: &Principal,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let refuse = |status, code: &str, message: String| {
        let id = Some(request_id.clone());
        routed_json(Some(ENDPOINT.into()), status, rpc_error(code, message, id))
    };
    // Only the phone's own token, which names it: not the token file, an agent or a guest.
    let device = match caller {
        Principal::Device { device_id } if !device_id.is_empty() => device_id.clone(),
        _ => {
            let message = "Only a paired phone can hand in its connection timings.".to_string();
            return refuse(StatusCode::FORBIDDEN, "forbidden", message);
        }
    };
    let params = match read_domain_rpc_params(body) {
        Ok(params) => Value::Object(params),
        Err(error) => return refuse(StatusCode::BAD_REQUEST, "badRequest", error.message),
    };
    let run = clean_words(&params["run"]);
    let records = params["records"].as_array().cloned().unwrap_or_default();
    if params["version"] != 1 || !run.contains_key("id") || records.len() > MAX_RECORDS {
        let message = "These connection timings can't be read here.".to_string();
        return refuse(StatusCode::BAD_REQUEST, "badRequest", message);
    }
    let clock = Value::Object(clean_words(&params["clock"]));
    let paths = state.paths.clone();
    let now_ms = crate::security::now_ms();
    let kept = tokio::task::spawn_blocking(move || {
        keep_records(&paths, &device, &run, clock, &records, now_ms)
    })
    .await;
    match kept {
        Ok(Ok(last_seq)) => routed_json(
            Some(ENDPOINT.into()),
            StatusCode::OK,
            // `serverNow` lets the phone line its clock up with this computer's.
            rpc_success(
                request_id,
                json!({ "lastSeq": last_seq, "serverNow": crate::security::now_ms() }),
            ),
        ),
        _ => {
            let message = "Couldn't keep the connection timings.".to_string();
            refuse(StatusCode::INTERNAL_SERVER_ERROR, "internalError", message)
        }
    }
}
