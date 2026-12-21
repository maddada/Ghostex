//! Disconnecting one app from a workspace's Composio account without signing the workspace out:
//! `COMPOSIO_MANAGE_CONNECTIONS` lists the app's accounts and removes each one.
//!
//! CDXC:Connectors 2026-12-09 DECISION:
//! User chose to fix both parts of issue #1509: a connected app gets a Disconnect action in Settings > Connectors and `ghostex connectors disconnect <app>`, which removes only that app's Composio connection (every account Composio holds for it), never the workspace's whole sign-in.

use serde_json::{json, Value};

use crate::paths::GxserverPaths;

use super::account::{self, with_live};
use super::connections::{list_connected, MANAGE_CONNECTIONS};
use super::http::clip;
use super::names::pretty_name;
use super::tools::call_tool;

/// A finished disconnect: the app's name, and whether Composio had any account for it.
#[derive(Clone, Debug)]
pub(crate) struct ComposioDisconnect {
    pub(crate) name: String,
    pub(crate) was_connected: bool,
}

/// The tool output as JSON, or what went wrong, for `what` ("list" or "remove").
fn parse_answer(output: &str, name: &str, what: &str) -> Result<Value, String> {
    let failed = || format!("Composio couldn't {what} {name}: {}", clip(output, 300));
    if output.starts_with("Error: ") {
        return Err(failed());
    }
    let parsed: Value = serde_json::from_str(output).map_err(|_| failed())?;
    let refused = parsed.get("successful").and_then(Value::as_bool) == Some(false)
        || parsed
            .get("error")
            .is_some_and(|error| !error.is_null() && error != "");
    if refused {
        return Err(failed());
    }
    Ok(parsed)
}

/// The ids of every account Composio holds for `toolkit` (`data.results.<slug>.accounts[].id`).
fn account_ids(parsed: &Value, toolkit: &str) -> Vec<String> {
    parsed
        .pointer(&format!("/data/results/{toolkit}/accounts"))
        .and_then(Value::as_array)
        .map(|accounts| {
            accounts
                .iter()
                .filter_map(|account| account.get("id").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Removes every Composio account of `toolkit` in the workspace, checks that Composio no longer
/// lists it as connected, and updates the app list.
pub(crate) fn disconnect(
    paths: &GxserverPaths,
    workspace: &str,
    toolkit: &str,
) -> Result<ComposioDisconnect, String> {
    let toolkit = toolkit.trim().to_lowercase();
    if toolkit.is_empty() || toolkit.contains('/') {
        return Err("Name the app to disconnect, like gmail or slack.".to_string());
    }
    let name = pretty_name(&toolkit);
    let listed = call_tool(
        paths,
        workspace,
        MANAGE_CONNECTIONS,
        &json!({ "toolkits": [{ "name": toolkit, "action": "list" }] }),
    )?;
    let ids = account_ids(
        &parse_answer(&listed, &name, "list the accounts of")?,
        &toolkit,
    );
    if !ids.is_empty() {
        let removals = ids
            .iter()
            .map(|id| json!({ "name": toolkit, "action": "remove", "account_id": id }))
            .collect::<Vec<_>>();
        let removed = call_tool(
            paths,
            workspace,
            MANAGE_CONNECTIONS,
            &json!({ "toolkits": removals }),
        )?;
        parse_answer(&removed, &name, "disconnect")?;
    }
    if !list_connected(paths, workspace, std::slice::from_ref(&toolkit))?.is_empty() {
        return Err(format!(
            "Composio still lists {name} as connected. Try again, or disconnect it on Composio's dashboard."
        ));
    }
    let remaining = with_live(paths, workspace, |live| {
        live.connected.retain(|slug| slug != &toolkit);
        live.connected.clone()
    });
    // Before this process asked Composio, the list shown also holds the remembered apps.
    let remembered = account::remembered_apps(paths, workspace)
        .into_iter()
        .filter(|slug| slug != &toolkit)
        .collect::<Vec<_>>();
    let known = with_live(paths, workspace, |live| {
        live.listed || live.connections_known
    });
    account::remember_apps(
        paths,
        workspace,
        if known { &remaining } else { &remembered },
    );
    account::notify_changed(workspace);
    Ok(ComposioDisconnect {
        name,
        was_connected: !ids.is_empty(),
    })
}
