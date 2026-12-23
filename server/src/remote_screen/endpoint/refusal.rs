use axum::http::StatusCode;
use ghostex_gx_protocol::remote_screen::RemoteScreenAccessLevel;
use serde_json::{json, Map, Value};

use crate::{
    protocol::rpc_error,
    remote_screen::{approvals as screen_approvals, diagnose, state_machine},
    server::{routed_json, AppState, RoutedResponse},
};

/// Uniform error answer for Remote screen HTTP handlers, converted once at the router boundary.
pub(super) struct Refusal {
    status: StatusCode,
    code: &'static str,
    message: String,
    extra: Option<Map<String, Value>>,
}

impl Refusal {
    pub(super) fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            extra: None,
        }
    }

    pub(super) fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "badRequest", message)
    }

    pub(super) fn forbidden(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, code, message)
    }

    pub(super) fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "notFound", message)
    }

    pub(super) fn screen_off() -> Self {
        Self::forbidden("remoteScreenOff", "Remote screen is off on this computer.")
    }

    pub(super) fn internal(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, code, message)
    }

    pub(super) fn with_field(mut self, key: &'static str, value: Value) -> Self {
        self.extra
            .get_or_insert_with(Map::new)
            .insert(key.into(), value);
        self
    }

    pub(super) fn from_problem(status: StatusCode, problem: &diagnose::Problem) -> Self {
        let mut extra = Map::new();
        if let Value::Object(fields) = problem.json() {
            for (key, value) in fields {
                if key != "code" {
                    extra.insert(key, value);
                }
            }
        }
        Self {
            status,
            code: problem.code,
            message: problem.message(),
            extra: Some(extra),
        }
    }

    pub(super) fn message_text(self) -> String {
        self.message
    }

    pub(super) fn into_response(self, endpoint_path: String, request_id: String) -> RoutedResponse {
        let mut body = serde_json::to_value(rpc_error(self.code, self.message, Some(request_id)))
            .unwrap_or_else(|_| json!({}));
        if let (Some(obj), Some(extra)) = (body.as_object_mut(), self.extra) {
            obj.extend(extra);
        }
        routed_json(Some(endpoint_path), self.status, body)
    }
}

impl From<(StatusCode, &'static str, String)> for Refusal {
    fn from((status, code, message): (StatusCode, &'static str, String)) -> Self {
        Self::new(status, code, message)
    }
}

pub(super) enum EndpointReply {
    Ok(Value),
    Accepted(Value),
    Raw(RoutedResponse),
}

pub(super) type EndpointResult = Result<Value, Refusal>;

pub(super) fn non_empty_str<'a>(params: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(super) fn parse_epoch(params: &Map<String, Value>) -> Result<Option<u64>, Refusal> {
    state_machine::parse_expected_epoch(params.get("sharingEpoch")).map_err(Refusal::bad_request)
}

pub(super) fn require_sharing_strict(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<u64, Refusal> {
    let expected = parse_epoch(params)?;
    screen_approvals::check_sharing_strict(&state.paths, expected).map_err(Refusal::from)
}

pub(super) fn parse_optional_access_level(
    params: &Map<String, Value>,
) -> Result<Option<RemoteScreenAccessLevel>, Refusal> {
    match params.get("accessLevel") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => RemoteScreenAccessLevel::parse(raw)
            .map(Some)
            .ok_or_else(|| Refusal::bad_request("accessLevel must be view or control.")),
        Some(_) => Err(Refusal::bad_request("accessLevel must be view or control.")),
    }
}
