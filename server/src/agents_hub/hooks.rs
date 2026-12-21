//! Hooks and agent settings files: the hooks you added to an agent's settings, Ghostex's own hooks
//! per agent (from the same status read Settings › Agents uses), and the settings files each agent
//! keeps, with the files an agent writes for itself (accounts, caches) folded away.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::model::{HubAgent, HubGhostexHooks, HubHook, HubSettingsFile};
use crate::agent_hooks::resolution::text_contains_ghostex_owned_hook_command;
use crate::paths::GxserverPaths;

/// The JSON files each agent keeps its hooks in (`<event>: [{command} | {hooks: [{command}]}]`
/// under a `hooks` key, the shape Claude, Codex, Cursor and Antigravity share).
fn hook_files(home: &Path, agent_id: &str, project: Option<&Path>) -> Vec<PathBuf> {
    let claude = ghostex_paths::agent_homes::claude_default_home(home);
    let codex = ghostex_paths::agent_homes::codex_default_home(home);
    let mut files = match agent_id {
        "claude" => vec![
            claude.join("settings.json"),
            claude.join("settings.local.json"),
        ],
        "codex" => vec![codex.join("hooks.json")],
        "cursor" => vec![home.join(".cursor").join("hooks.json")],
        "antigravity" => vec![home.join(".gemini").join("config").join("hooks.json")],
        _ => Vec::new(),
    };
    if let (Some(project), "claude") = (project, agent_id) {
        files.push(project.join(".claude").join("settings.json"));
        files.push(project.join(".claude").join("settings.local.json"));
    }
    files.into_iter().filter(|file| file.is_file()).collect()
}

fn commands_in(value: &Value, into: &mut Vec<String>) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| commands_in(item, into)),
        Value::Object(object) => {
            if let Some(command) = object.get("command").and_then(Value::as_str) {
                into.push(command.to_string());
            }
            if let Some(hooks) = object.get("hooks") {
                commands_in(hooks, into);
            }
        }
        _ => {}
    }
}

/// The hooks you added (not Ghostex's) in every agent's hook files.
pub(crate) fn your_hooks(home: &Path, agents: &[HubAgent], project: Option<&Path>) -> Vec<HubHook> {
    let mut hooks = Vec::new();
    for agent in agents {
        for file in hook_files(home, &agent.id, project) {
            let Some(events) = fs::read(&file)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .and_then(|value| value.get("hooks").and_then(Value::as_object).cloned())
            else {
                continue;
            };
            for (event, entries) in events {
                let mut commands = Vec::new();
                commands_in(&entries, &mut commands);
                for command in commands {
                    if text_contains_ghostex_owned_hook_command(&command) {
                        continue;
                    }
                    hooks.push(HubHook {
                        agent_id: agent.id.clone(),
                        event: event.clone(),
                        command,
                        path: file.to_string_lossy().into_owned(),
                    });
                }
            }
        }
    }
    hooks
}

/// The hook status ids Ghostex uses for a Hub agent id.
fn hook_status_id(agent_id: &str) -> &str {
    match agent_id {
        "hermes" => "hermes-agent",
        other => other,
    }
}

/// Ghostex's own hooks in each installed agent that takes them, read without repairing anything.
pub(crate) fn ghostex_hooks(paths: &GxserverPaths, agents: &[HubAgent]) -> Vec<HubGhostexHooks> {
    let ids: Vec<Value> = agents
        .iter()
        .map(|agent| Value::String(hook_status_id(&agent.id).to_string()))
        .collect();
    let mut params = Map::new();
    params.insert("agentIds".into(), Value::Array(ids));
    params.insert("autoUpgradeInstalled".into(), json!(false));
    let Ok(status) = crate::agent_hooks::read_agent_hook_status(paths, &params) else {
        return Vec::new();
    };
    let rows = status
        .get("agents")
        .or_else(|| status.get("rows"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    rows.iter()
        .filter_map(|row| {
            let status_id = row.get("agentId")?.as_str()?;
            let agent = agents
                .iter()
                .find(|agent| hook_status_id(&agent.id) == status_id)?;
            let state = match row.get("status")?.as_str()? {
                "installed" => "installed",
                "updateRequired" => "outdated",
                "missing" => "missing",
                _ => return None,
            };
            let paths = row
                .get("paths")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            Some(HubGhostexHooks {
                agent_id: agent.id.clone(),
                state,
                paths,
            })
        })
        .collect()
}

fn language(path: &Path) -> &'static str {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("json") => "json",
        Some("toml") => "toml",
        Some("yaml" | "yml") => "yaml",
        Some("ts") => "typescript",
        Some("js") => "javascript",
        Some("md") => "markdown",
        _ => "text",
    }
}

/// Each agent's settings files that exist; `internal` marks files the agent writes for itself.
pub(crate) fn settings_files(home: &Path, agents: &[HubAgent]) -> Vec<HubSettingsFile> {
    let claude = ghostex_paths::agent_homes::claude_default_home(home);
    let codex = ghostex_paths::agent_homes::codex_default_home(home);
    let xdg = home.join(".config");
    let mut files = Vec::new();
    for agent in agents {
        let candidates: Vec<(PathBuf, bool)> = match agent.id.as_str() {
            "claude" => vec![
                (claude.join("settings.json"), false),
                (claude.join("settings.local.json"), false),
                (ghostex_paths::agent_homes::claude_json_path(home), true),
                (claude.join("plugins").join("installed_plugins.json"), true),
            ],
            "codex" => vec![
                (codex.join("config.toml"), false),
                (codex.join("hooks.json"), false),
            ],
            "opencode" => vec![
                (xdg.join("opencode").join("opencode.json"), false),
                (xdg.join("opencode").join("tui.json"), false),
            ],
            "pi" => vec![(home.join(".pi").join("agent").join("settings.json"), false)],
            "cursor" => vec![
                (home.join(".cursor").join("cli-config.json"), false),
                (home.join(".cursor").join("hooks.json"), false),
                (home.join(".cursor").join("mcp.json"), false),
            ],
            "antigravity" => vec![
                (home.join(".gemini").join("settings.json"), false),
                (
                    home.join(".gemini").join("config").join("hooks.json"),
                    false,
                ),
            ],
            "grok" => vec![(home.join(".grok").join("config.toml"), false)],
            "hermes" => vec![(home.join(".hermes").join("config.yaml"), false)],
            "copilot" => vec![(home.join(".copilot").join("config.json"), false)],
            "droid" => vec![(home.join(".factory").join("settings.json"), false)],
            _ => Vec::new(),
        };
        for (path, internal) in candidates {
            if path.is_file() {
                files.push(HubSettingsFile {
                    agent_id: agent.id.clone(),
                    name: path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    language: language(&path),
                    path: path.to_string_lossy().into_owned(),
                    internal,
                });
            }
        }
    }
    files
}
