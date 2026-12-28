//! The connected apps a Space can hold, as Settings > Connectors has them, and the id one app has
//! on every computer.

use serde_json::Value;

use super::holds::FlowHeld;

/// The sources that reach a service with the one sign-in the workspace has there, which the map
/// (server/src/connectors/map/build.rs) names by the source; every other source is a named
/// connection to the service's own server.
const ONE_SIGN_IN: [&str; 4] = ["Composio", "Executor", "gh", "gws"];

/// A connected app by its service, and the user's name for the connection when it has one: two of
/// one service ("Slack · acme", "Slack · home") are two apps.
pub fn flow_app_id(service: &str, label: &str) -> String {
    match label.trim() {
        "" => service.to_string(),
        label => format!("{service}/{}", label.to_lowercase()),
    }
}

/// The apps connected in any workspace, by name: `map` is `/api/readConnectorsMap`'s answer.
pub fn flow_connected_apps(map: &Value) -> Vec<FlowHeld> {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let mut apps: Vec<FlowHeld> = Vec::new();
    let workspaces = list(&map["workspaces"]);
    let rows = workspaces
        .iter()
        .flat_map(|workspace| list(&workspace["rows"]));
    for row in rows {
        let text = |key: &str| row[key].as_str().unwrap_or_default().to_string();
        let (service, name) = (text("service"), text("name"));
        // An app the workspace's Claude accounts are signed in to themselves (Slack).
        let on_accounts = row["cells"].as_object().is_some_and(|cells| {
            cells
                .values()
                .any(|cell| list(&cell["ways"]).iter().any(|way| way == "signedIn"))
        });
        if on_accounts && !service.is_empty() && apps.iter().all(|known| known.id != service) {
            apps.push(FlowHeld {
                id: service.clone(),
                name: name.clone(),
                also: None,
            });
        }
        if row["inHub"] != true {
            continue;
        }
        for source in list(&row["sources"]) {
            let source = source.as_str().unwrap_or_default();
            let label = source.split_once(" \u{b7} ").map(|(_, label)| label);
            let label = label.filter(|_| !ONE_SIGN_IN.contains(&source));
            let app = FlowHeld {
                id: flow_app_id(&service, label.unwrap_or_default()),
                name: label.map_or_else(|| name.clone(), |_| source.to_string()),
                also: None,
            };
            if !service.is_empty() && apps.iter().all(|known| known.id != app.id) {
                apps.push(app);
            }
        }
    }
    apps.sort_by_cached_key(|app| app.name.to_lowercase());
    apps
}
