//! A workspace's rules as people think of them: one entry per app, with whether everything in it is
//! allowed and the tools that have a rule of their own.

use serde::Serialize;

use crate::paths::GxserverPaths;

use super::super::{executor, servers};
use super::rules::{Rule, WorkspaceRules};
use super::whole_app::{composio_app_of, AppRef};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ToolRule {
    /// The rule's key, for `/api/setConnectorRule`.
    key: String,
    name: String,
    rule: Rule,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AppRules {
    #[serde(flatten)]
    pub(super) app: AppRef,
    /// What brings the app: "Executor", "Composio" or "its MCP server".
    through: &'static str,
    /// Allowed as a whole.
    everything: bool,
    /// Whether it can be allowed as a whole: Ghostex knows which app this is.
    can_allow: bool,
    tools: Vec<ToolRule>,
}

fn through(key: &str) -> &'static str {
    match key.split(':').next() {
        Some("executor") => "Executor",
        Some("mcp") => "its MCP server",
        _ => "Composio",
    }
}

/// The app of the tool `key`, and whether Ghostex knows it.
fn app_of(key: &str, known: &[AppRef]) -> (AppRef, bool) {
    if let Some(app) = known.iter().find(|app| key.starts_with(&app.prefix)) {
        return (app.clone(), true);
    }
    if let Some(app) = key.strip_prefix("composio:").and_then(composio_app_of) {
        return (app, true);
    }
    let (prefix, name) = match key.split_once(':') {
        Some(("executor" | "mcp", rest)) => {
            let address = rest.split('.').next().unwrap_or(rest);
            let kind = &key[..key.len() - rest.len()];
            let name = if kind == "mcp:" {
                "A removed connection"
            } else {
                address
            };
            (format!("{kind}{address}."), name)
        }
        _ => (key.to_string(), "Composio"),
    };
    (
        AppRef {
            key: prefix.trim_end_matches('.').to_string(),
            name: name.to_string(),
            prefix,
        },
        false,
    )
}

/// Every app with a rule, by name.
pub(super) fn list(
    paths: &GxserverPaths,
    workspace: &str,
    rules: &WorkspaceRules,
) -> Vec<AppRules> {
    let mut found: Vec<AppRules> = Vec::new();
    if rules.apps.is_empty() && rules.tools.is_empty() {
        return found;
    }
    // Names as they are now; an app allowed as a whole keeps the one it had when it isn't known.
    let mut known: Vec<AppRef> = executor::known_executor_apps();
    known.extend(servers::apps(paths, workspace));
    for allowed in rules.apps.values() {
        let app = known
            .iter()
            .find(|app| app.key == allowed.key)
            .cloned()
            .unwrap_or_else(|| {
                known.push(allowed.clone());
                allowed.clone()
            });
        found.push(AppRules {
            through: through(&app.key),
            app,
            everything: true,
            can_allow: true,
            tools: Vec::new(),
        });
    }
    for (key, rule) in &rules.tools {
        let (app, can_allow) = app_of(key, &known);
        let tool = ToolRule {
            key: key.clone(),
            name: key
                .strip_prefix(&app.prefix)
                .filter(|name| !name.is_empty())
                .unwrap_or(key)
                .to_string(),
            rule: *rule,
        };
        match found.iter_mut().find(|entry| entry.app.key == app.key) {
            Some(entry) => entry.tools.push(tool),
            None => found.push(AppRules {
                through: through(&app.key),
                app,
                everything: false,
                can_allow,
                tools: vec![tool],
            }),
        }
    }
    found.sort_by_key(|entry| entry.app.name.to_lowercase());
    found
}
