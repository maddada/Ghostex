//! What a starting Claude chat gets: its workspace's Slack server, as one more `--mcp-config`.
//! The chat's account needs its own sign-in; without one Claude lists Slack as needing it.

use std::path::PathBuf;

use serde_json::json;

use crate::paths::{get_gxserver_paths, GxserverPaths};

use super::store;

/// Carries the chat's workspace from the launch plan to a Native Claude's host. Never reaches the
/// agent: it only picks the flag below.
pub(crate) const CLAUDE_SLACK_ENV: &str = "GHOSTEX_CLAUDE_SLACK_WORKSPACE";

/// The mark for a chat in `workspace`; none while no account uses Slack there.
pub(crate) fn workspace_mark(paths: &GxserverPaths, workspace: &str) -> Option<(String, String)> {
    store::in_use(paths, workspace).then(|| (CLAUDE_SLACK_ENV.to_string(), workspace.to_string()))
}

fn config_file(paths: &GxserverPaths, name: &str) -> std::io::Result<PathBuf> {
    let path = paths
        .root_dir
        .join("connectors")
        .join("claude-slack")
        .join(format!("{name}.json"));
    let text = json!({ "mcpServers": { name: store::server_config() } }).to_string();
    if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, text)?;
    }
    Ok(path)
}

/// The flags that give a Claude chat the Slack of `workspace`. They go after every flag that isn't
/// a list, like the connector tools' own; Claude adds the two `--mcp-config` lists together.
pub(crate) fn claude_slack_args(workspace: &str) -> Vec<String> {
    let paths = get_gxserver_paths(None);
    if !super::super::connectors_enabled(&paths) || !store::in_use(&paths, workspace) {
        return Vec::new();
    }
    let Some(name) = store::server_name(&paths, workspace) else {
        return Vec::new();
    };
    match config_file(&paths, &name) {
        Ok(path) => vec![
            "--mcp-config".to_string(),
            path.to_string_lossy().into_owned(),
        ],
        Err(error) => {
            eprintln!("Slack was left out of a Claude chat: {error}");
            Vec::new()
        }
    }
}
