//! Flow's chat changes nothing but the lanes on another computer either. What it asks of a connected
//! one passes this computer's gxserver, which refuses it (connected_computers/relay.rs); a request
//! sent straight there (`--server`) is asked about here before it leaves.

use serde_json::json;

use super::args::Flags;
use super::rpc::{
    caller_session_from_env, request_gxserver_rpc, resolve_local_gxserver_target, CliError,
    CliResult, Target,
};
use crate::flow_agent::{is_limited_elsewhere, FLOW_AGENT_ENDPOINT};

pub(super) fn refuse_for_flow_chat(target: &Target, pathname: &str) -> CliResult<()> {
    if target.kind == "computer"
        || !is_limited_elsewhere(pathname)
        || caller_session_from_env().is_none()
    {
        return Ok(());
    }
    // Without this computer's gxserver nobody can say, and Flow's chat doesn't run.
    let Ok(here) = resolve_local_gxserver_target() else {
        return Ok(());
    };
    if here.base_url == target.base_url {
        return Ok(());
    }
    let question = json!({ "op": "elsewhere", "path": pathname });
    let answer = request_gxserver_rpc(&here, FLOW_AGENT_ENDPOINT, &question, &Flags::default());
    match answer
        .ok()
        .as_ref()
        .and_then(|answer| answer["refused"].as_str())
    {
        Some(refusal) => Err(CliError::Other(refusal.to_string())),
        None => Ok(()),
    }
}
