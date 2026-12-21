//! The one HTTP read the presentation stream needs.

use std::io::Read;
use std::time::Duration;

use flate2::read::GzDecoder;
use ghostex_gx_protocol::{
    RpcRequest, RpcResponse, GXSERVER_PROTOCOL_VERSION, GXSERVER_PROTOCOL_VERSION_HEADER,
};
use serde_json::{json, Value};

use crate::socket::Endpoint;

/// A response larger than this is not a project list.
const MAX_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;
/// Opt-in header recognized by `server/src/server/link_compression.rs`.
const COMPRESS_HEADER: &str = "x-gxserver-compress";

pub(crate) fn agent(timeout: Duration) -> ureq::Agent {
    crate::ureq_loopback::loopback_safe_agent(
        ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            // The envelope's `ok` and `error` decide, not the status.
            .http_status_as_error(false)
            // A loopback request must never be sent to a proxy from the environment.
            .proxy(None)
            .build(),
    )
}

/// `POST /api/listProjects`: the full domain project rows, which carry the fields (recent, worktree,
/// icon) the presentation rows do not.
///
/// When `compress` is true (remote machines), sends `x-gxserver-compress: gzip` and
/// `Accept-Encoding: gzip`; older daemons ignore the headers and answer uncompressed.
pub(crate) fn list_projects(
    agent: &ureq::Agent,
    endpoint: &Endpoint,
    auth_token: &str,
    compress: bool,
    known: Option<&str>,
) -> Result<Option<(Vec<Value>, Option<String>)>, String> {
    let body = serde_json::to_string(&RpcRequest::new(
        json!({"omitHistory":true,"includeProjectsRevision":true,"knownProjectsRevision":known}),
    ))
    .map_err(|error| format!("could not encode the request: {error}"))?;
    // The token goes only to a listener of this account (ghostex_paths::loopback_owner).
    ghostex_paths::loopback_owner::check_host_port(&endpoint.host, endpoint.port)
        .map_err(|error| error.to_string())?;
    let mut request = agent
        .post(endpoint.http_url("/api/listProjects"))
        .header("Authorization", format!("Bearer {auth_token}"))
        .header(
            GXSERVER_PROTOCOL_VERSION_HEADER,
            GXSERVER_PROTOCOL_VERSION.to_string(),
        )
        .header("content-type", "application/json");
    if compress {
        request = request
            .header(COMPRESS_HEADER, "gzip")
            .header("Accept-Encoding", "gzip");
    }
    let mut response = request
        .send(body.as_str())
        .map_err(|error| format!("request failed: {error}"))?;
    let status = response.status().as_u16();
    let is_gzip = response
        .headers()
        .get("content-encoding")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case("gzip"))
        });
    let raw = response
        .body_mut()
        .with_config()
        .limit(MAX_RESPONSE_BYTES)
        .read_to_vec()
        .map_err(|error| format!("could not read the response (HTTP {status}): {error}"))?;
    let bytes = if is_gzip {
        let mut decoder = GzDecoder::new(raw.as_slice()).take(MAX_RESPONSE_BYTES + 1);
        let mut decoded = Vec::with_capacity(raw.len().saturating_mul(4).max(1024));
        decoder
            .read_to_end(&mut decoded)
            .map_err(|error| format!("could not gunzip the response (HTTP {status}): {error}"))?;
        if decoded.len() as u64 > MAX_RESPONSE_BYTES {
            return Err(format!(
                "gunzipped response exceeded size limit (HTTP {status})"
            ));
        }
        decoded
    } else {
        raw
    };
    let text = String::from_utf8(bytes)
        .map_err(|error| format!("response was not UTF-8 (HTTP {status}): {error}"))?;
    match RpcResponse::<Value>::parse(&text) {
        Ok(RpcResponse::Success(success)) if !success.protocol_version_matches() => Err(format!(
            "the daemon answered with protocol version {}",
            success.protocol_version
        )),
        // `get_mut`, never `result["projects"]`: indexing a result that is not an object panics.
        Ok(RpcResponse::Success(mut success)) => {
            let revision = success
                .result
                .get("projectsRevision")
                .and_then(Value::as_str)
                .map(str::to_owned);
            if known.is_some()
                && revision.as_deref() == known
                && success.result.get("projectsCurrent") == Some(&Value::Bool(true))
            {
                return Ok(None);
            }
            match success.result.get_mut("projects").map(Value::take) {
                Some(Value::Array(projects)) => Ok(Some((projects, revision))),
                Some(_) => Err("`projects` in the response is not a list".to_string()),
                None => Err("the response has no `projects` list".to_string()),
            }
        }
        // The code only: a daemon message can quote a path.
        Ok(RpcResponse::Failure(failure)) => Err(format!(
            "the daemon answered `{}` (HTTP {status})",
            failure.error.as_str()
        )),
        Err(_) => Err(format!(
            "the response is not an RPC envelope (HTTP {status})"
        )),
    }
}
