//! `/api/updates`: `action` is `list` (`fresh` reads every source again), `install` (`ids`, or
//! `all` for every item with an update Ghostex can run), `setAuto` (`id`, `enabled`) or `dismiss`
//! (`id`, `error`: hides that failure until the item's next update runs). Every
//! answer is `{ items, running, auto, checkedAt, unchecked }`, `auto` being the ids whose switch is
//! on (items.rs `checks` for the last two).
use axum::http::StatusCode;
use serde_json::{json, Map, Value};

use super::{install, items, store, system_packages};
use crate::agent_cli::system_package;
use crate::domain::read_domain_rpc_params;
use crate::protocol::{rpc_error, rpc_success};
use crate::server::{routed_json, AppState, RoutedResponse};

pub(crate) async fn handle_updates_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let result = match read_domain_rpc_params(body) {
        Ok(params) => dispatch(state, &params).await,
        Err(error) => Err(error.message),
    };
    match result {
        Ok(answer) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, answer),
        ),
        Err(message) => routed_json(
            Some(endpoint_path),
            StatusCode::BAD_REQUEST,
            rpc_error("badRequest", message, Some(request_id)),
        ),
    }
}

async fn dispatch(state: &AppState, params: &Map<String, Value>) -> Result<Value, String> {
    let fresh = params.get("fresh").and_then(Value::as_bool) == Some(true);
    let port = state.config.listeners.local.port;
    // Whether this request may open the password prompt here (agent_cli/system_package/origin.rs),
    // traced only when a system-package update is in play.
    let mut grant = None;
    let mut traced = false;
    match params
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("list")
    {
        "list" => {}
        "install" => {
            grant = system_package::request_grant(port).await;
            traced = true;
            let ids: Vec<String> = if params.get("all").and_then(Value::as_bool) == Some(true) {
                let mut items = items::list(state, false).await;
                system_packages::present(&mut items, grant);
                update_all_ids(&items)
            } else {
                params
                    .get("ids")
                    .and_then(Value::as_array)
                    .ok_or("ids is required.")?
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            };
            install::start(state, ids, "request", grant);
        }
        "setAuto" => {
            let id = params
                .get("id")
                .and_then(Value::as_str)
                .ok_or("id is required.")?;
            let enabled = params
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or("enabled must be true or false.")?;
            if id == "app" {
                // Ghostex's row is read on every list.
                crate::app_update::set_app_auto_update(state, enabled).await?;
            } else {
                store::set_auto(&state.paths, id, enabled)?;
            }
        }
        "dismiss" => {
            let id = params
                .get("id")
                .and_then(Value::as_str)
                .ok_or("id is required.")?;
            let message = params
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or_default();
            store::dismiss(id, message);
            crate::notification_feed::standing_still::update_settled(state, id);
        }
        _ => return Err("Unknown updates action.".to_string()),
    }
    let mut items = items::list(state, fresh).await;
    if !traced && system_packages::wants_grant(&items) {
        grant = system_package::request_grant(port).await;
    }
    system_packages::present(&mut items, grant);
    // A row its own Settings page is updating (an agent job queued behind another install) runs
    // too, so the desktop keeps reading the list until it ends, and once more for a row that
    // ended while this list was being read (Update all's last agent).
    let running = store::any_running()
        || items.iter().any(|item| item["state"] == "updating")
        || items::rows_pending();
    let (checked_at, unchecked) = items::checks();
    Ok(json!({
        "items": items,
        "running": running,
        // When the last check ran (ms since 1970), and the groups (`agents`, `tools`,
        // `extensions`) not checked yet: set to Only on Check now since Ghostex started.
        "checkedAt": checked_at,
        "unchecked": unchecked,
        // Every switch that is on, also for the items only the desktop lists (updates/ there).
        "auto": store::auto_ids(&state.paths),
    }))
}

/// What Update all runs: every update Ghostex can run here. Never an Install of something this
/// computer doesn't have (`notInstalled`, missing.rs): those run only on their own click.
fn update_all_ids(items: &[Value]) -> Vec<String> {
    items
        .iter()
        .filter(|item| {
            matches!(item["state"].as_str(), Some("available" | "failed"))
                && item["canUpdate"] == true
        })
        .filter_map(|item| item["id"].as_str().map(str::to_string))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{endpoint_for, is_remote_endpoint_allowed, ApiPermission, ListenerKind};

    #[test]
    fn update_all_runs_updates_and_never_installs() {
        let items = vec![
            json!({ "id": "agent:claude", "state": "available", "canUpdate": true }),
            json!({ "id": "agent:gemini", "state": "failed", "canUpdate": true }),
            json!({ "id": "agent:codex", "state": "notInstalled", "canInstall": true, "canUpdate": false }),
            json!({ "id": "tool:uv", "state": "notInstalled", "canInstall": true, "canUpdate": false, "error": "boom" }),
            json!({ "id": "agent:pi", "state": "upToDate", "canUpdate": true }),
            json!({ "id": "agent:cursor", "state": "available", "canUpdate": false }),
        ];
        assert_eq!(update_all_ids(&items), ["agent:claude", "agent:gemini"]);
    }

    /// Another computer's desktop reads and runs this list through its SSH tunnel, which lands on
    /// the local listener; agents on other computers (the peer relay) never may.
    #[test]
    fn a_connected_desktop_reaches_updates_through_its_tunnel_but_peers_do_not() {
        let endpoint = endpoint_for("/api/updates").expect("an endpoint");
        assert_eq!(endpoint.permission, ApiPermission::FullLocal);
        assert!(endpoint.requires_auth);
        assert!(is_remote_endpoint_allowed(
            ListenerKind::Local,
            endpoint.permission
        ));
        assert!(!is_remote_endpoint_allowed(
            ListenerKind::Remote,
            endpoint.permission
        ));
        assert!(!crate::connected_computers::is_peer_allowed("/api/updates"));
    }
}
