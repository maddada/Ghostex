//! `gx_rpc` for the GPUI web build: the desktop's signature (`apps/desktop/src/app/gx_store/rpc.rs`),
//! performed with `fetch` against the daemon `ghostex web` handed the page.
//!
//! CDXC:WebGpui 2026-09-25 WHY:
//! Executor files ported out of the desktop's QuickJS runtime call gxserver only through this
//! function, so they are symlinked here unchanged (docs/2026-09-25/app-runtime-port/PLAN.md). The
//! fetch runs as a page-local task and only its plain JSON result crosses back through a channel,
//! because a JavaScript promise is not `Send` and callers await this inside executors that demand
//! a `Send` future (the reason `native_chat/rpc.rs` gives). The web build has no remote machines
//! yet, so a remote target is refused with a message rather than sent to the local daemon.
use futures::channel::oneshot;
use serde_json::Value;

use super::rpc_types::GxRpcError;
use crate::app::model::GpuiRemoteGxserverRequestTarget;

/// Apply the caller's deadline inside the page task so an expired fetch is aborted.
#[allow(dead_code)]
pub(crate) async fn gx_rpc_with_timeout(
    remote: Option<GpuiRemoteGxserverRequestTarget>,
    path: &str,
    params: Value,
    timeout: std::time::Duration,
) -> Result<Value, GxRpcError> {
    gx_rpc_inner(remote, path, params, Some(timeout)).await
}

/// Matches desktop `GX_RPC_TIMEOUT` (`apps/desktop/src/app/gx_store/rpc.rs`) so web/Collab
/// fetches never hang indefinitely on a dropped proxy or tunnel.
const GX_RPC_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

#[allow(dead_code)] // the first callers arrive with the runtime port's family commits
pub(crate) async fn gx_rpc(
    remote: Option<GpuiRemoteGxserverRequestTarget>,
    path: &str,
    params: Value,
) -> Result<Value, GxRpcError> {
    gx_rpc_inner(remote, path, params, Some(GX_RPC_TIMEOUT)).await
}

async fn gx_rpc_inner(
    remote: Option<GpuiRemoteGxserverRequestTarget>,
    path: &str,
    params: Value,
    timeout: Option<std::time::Duration>,
) -> Result<Value, GxRpcError> {
    if remote.is_some() {
        return Err(GxRpcError::transport(
            path,
            "Remote machines are not available in the web build yet.",
        ));
    }
    let (sender, receiver) = oneshot::channel();
    let owned_path = path.to_string();
    wasm_bindgen_futures::spawn_local(async move {
        let result = match super::web_transport::current_endpoint() {
            Some(endpoint) => {
                let answer = match timeout {
                    Some(timeout) => {
                        super::web_transport::rpc_envelope_with_timeout(
                            &endpoint,
                            &owned_path,
                            params,
                            timeout,
                        )
                        .await
                    }
                    None => {
                        super::web_transport::rpc_envelope(&endpoint, &owned_path, params).await
                    }
                };
                match answer {
                    Ok(result) => Ok(result),
                    Err(error) => Err(GxRpcError {
                        code: error["code"].as_str().map(str::to_string),
                        message: error["message"]
                            .as_str()
                            .unwrap_or("gxserver rejected the request.")
                            .to_string(),
                        path: owned_path,
                        // The page's own words for a fetch that reached nobody. An answer that
                        // was cut off or can't be read says so itself, and what was asked may
                        // have happened.
                        unanswered: error.get("code").is_none()
                            && error["message"]
                                == ghostex_gx_chat_core::session::reads::UNREACHABLE_MESSAGE,
                        approval: error
                            .get("approval")
                            .filter(|value| value.is_object())
                            .cloned(),
                    }),
                }
            }
            None => Err(GxRpcError::unanswered(
                &owned_path,
                "Ghostex is not connected yet.",
            )),
        };
        let _ = sender.send(result);
    });
    receiver
        .await
        .unwrap_or_else(|_| Err(GxRpcError::transport(path, "The request was dropped.")))
}

/// The desktop's `gxserver_rpc_result_task` (the sidebar action files' call): the same call with `fetch`, its failure as the message a toast shows.
pub(crate) fn gxserver_rpc_result_task(
    background: &gpui::BackgroundExecutor,
    path: &str,
    params: Value,
    timeout: std::time::Duration,
) -> gpui::Task<Result<Value, String>> {
    let path = path.to_string();
    background.spawn(async move {
        gx_rpc_with_timeout(None, &path, params, timeout)
            .await
            .map_err(|error| error.message)
    })
}

/// The desktop's `agent_accounts_local_task` (the account pages' local call in `sidebar_accounts.rs`): `/api/agentAccounts` with `fetch`, its failure as the daemon's own sentence.
pub(crate) fn agent_accounts_local_task(
    background: &gpui::BackgroundExecutor,
    params: Value,
    timeout: std::time::Duration,
) -> gpui::Task<Result<Value, String>> {
    background.spawn(async move {
        gx_rpc_with_timeout(None, ghostex_gx_core::AGENT_ACCOUNTS_PATH, params, timeout)
            .await
            .map_err(|error| error.message)
    })
}
