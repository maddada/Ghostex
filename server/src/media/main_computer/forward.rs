//! Transparent local-or-main-computer forwarding helper for Media Gen operations.

use std::time::Duration;

use serde_json::Value;

use crate::domain::DomainStateError;
use crate::server::AppState;

use super::link::{self, Failed};
use super::pick::{self, Route};

pub(crate) enum ForwardTarget {
    Local,
    Remote(Value),
}

/// Calls `op` on the main computer if another computer is main, or returns `ForwardTarget::Local`
/// when this computer should handle it locally (including graceful fallback if main runs older Ghostex).
pub(crate) async fn call_main_if_remote(
    state: &AppState,
    op: &'static str,
    params: Value,
    timeout: Duration,
) -> Result<ForwardTarget, DomainStateError> {
    match pick::route(state) {
        Route::Here => Ok(ForwardTarget::Local),
        Route::Paused(msg, _) => Err(DomainStateError {
            code: "computerUnreachable",
            message: msg,
        }),
        Route::There(computer, main) => {
            let name = main.name.clone();
            let res =
                tokio::task::spawn_blocking(move || link::call(&computer, op, params, timeout))
                    .await
                    .map_err(|_| DomainStateError {
                        code: "internalError",
                        message: format!("Failed calling Media Gen on {name}."),
                    })?;
            match res {
                Ok(val) => Ok(ForwardTarget::Remote(val)),
                Err(Failed::Older) => Ok(ForwardTarget::Local),
                Err(other) => Err(DomainStateError {
                    code: "computerUnreachable",
                    message: other.message(&name),
                }),
            }
        }
    }
}
