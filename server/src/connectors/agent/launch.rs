//! How an agent session reaches its workspace's connector tools: the `ghostex connectors mcp`
//! server, added at launch while Connectors is on. Claude and Codex take it as launch flags (a
//! Terminal-based session's command and their Native hosts' argv), Native Antigravity and Grok
//! Build chats in the ACP session they open, and Native OpenCode 2 chats in their own `opencode
//! serve`'s `OPENCODE_CONFIG_CONTENT`.
//!
//! CDXC:Connectors 2026-12-11 DECISION:
//! The user (Connectors Hub, Q1096 A): "Ghostex is the hub". gxserver's `ghostex-connectors` tool server is the one gateway every agent reaches its workspace's connections through, so every agent that can take an MCP server for one launch gets it, not only Claude and Codex; each through its own per-launch way, never by editing the user's own agent settings. Terminal-based Antigravity, Grok Build and OpenCode 2 have no such way (agy reads MCP servers only from `~/.gemini/config/mcp_config.json` and the workspace's `.agents/`, and its `--settings` refuses MCP keys; Grok's `GROK_CONFIG` overlay can't add servers and `--plugin-dir` is ignored by the shared leader the TUI uses; the OpenCode 2 TUI talks to the computer's one shared background service), so they get the hub in Native chats only. Gemini CLI is not an agent Ghostex launches any more (storage migration 0078).
//!
//! CDXC:Connectors 2026-10-16 WHY:
//! The flags are added when the launch or resume command is resolved (like Marked handovers), not saved in the session's base command, so turning Connectors on or off reaches each session the next time it starts or resumes. Every Claude and Codex session gets the server whether or not its workspace has connectors yet, because the tool list is read live: connecting an app or turning Executor on reaches sessions already running. Claude's `--allowedTools` lets the tools run without Claude's own prompt, since Ghostex's card asks before anything changes; it and `--mcp-config` both take several values, so they go last, where only flags follow. Codex stops an MCP call after 60 seconds by default and a card may wait 30 minutes, so its server gets a longer `tool_timeout_sec`; Codex also starts MCP servers with a short environment allowlist, so the session variables are passed through with `env_vars` or the server never learns which session it serves.
//! SEE-ALSO: server/src/agents/launch_plan.rs (`resolve_agent_launch_command` calls this), server/src/agents/marked_handovers.rs (the same pattern).

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::agents::{
    default_agent_icon_to_id, default_agent_session_title_name,
    infer_agent_id_from_command_executable, quote_shell_arg,
};
use crate::paths::{get_gxserver_paths, GxserverPaths};
use ghostex_settings_catalog::permission_level::PermissionLevel;

/// The MCP server's name in Claude and Codex: its tools read `mcp__ghostex-connectors__<tool>`.
pub(crate) use ghostex_agent_tools::connectors::SERVER_NAME as CONNECTORS_MCP_SERVER_NAME;

/// CDXC:Connectors 2026-12-12 FIX:
/// GitHub #1597: Codex 0.177.3 refuses even tool discovery under `never` when the GBot's secret-folder profile limits disk writes. Only the bundled gateway in a Full GBot terminal gets this default. Its session token binds every call to the workspace and gxserver still enforces read-only GBots, Ask cards and Never. Native Codex already allows MCP prompts through its granular policy.
pub(crate) const CODEX_GBOT_CONNECTOR_APPROVAL: &str =
    r#"mcp_servers.ghostex-connectors.default_tools_approval_mode="approve""#;

/// The GBot must itself be set to Full, or follow a computer or project on Skip permissions
/// (gbots/level.rs). Neither a computer's default nor a command containing a bypass flag can opt
/// another chat in.
pub(crate) fn full_gbot_terminal(
    project: &Value,
    runtime: &Map<String, Value>,
    launch: &Map<String, Value>,
    agent_config: &Map<String, Value>,
    level: PermissionLevel,
) -> bool {
    let mode = |settings: &Map<String, Value>| {
        settings
            .get("acceptAllMode")
            .and_then(Value::as_str)
            .and_then(PermissionLevel::of_accept_all_mode)
    };
    let follows = crate::gbots::chat_follows(runtime);
    let full = if follows {
        mode(agent_config).or_else(|| mode(launch)).unwrap_or(level)
            == PermissionLevel::SkipPermissions
    } else {
        launch.get("acceptAllMode").and_then(Value::as_str) == Some("enabled")
    };
    if cfg!(windows)
        || !full
        || crate::agents::is_gbot_api_chat(Some(runtime))
        || runtime.contains_key(crate::side_chats::PARENT_KEY)
        || crate::coordinators::is_read_only_thread(Some(runtime))
    {
        return false;
    }
    if let Some(bot) = runtime.get(crate::gbots::CHAT_KEY) {
        return crate::gbots::gbots_project_bot_id(project)
            .is_some_and(|id| bot.get("botId").and_then(Value::as_str) == Some(id));
    }
    // A paired computer receives the home computer's approval level with the chat.
    follows
        || runtime
            .get("gbotHome")
            .and_then(|home| home.get("approval"))
            .and_then(Value::as_str)
            == Some("full")
}

/// The variables the `ghostex connectors mcp` process reads to learn its session and reach
/// gxserver.
const MCP_SESSION_ENV: [&str; 6] = [
    "GHOSTEX_SESSION_ID",
    "GHOSTEX_GLOBAL_SESSION_REF",
    "GHOSTEX_GXSERVER_BASE_URL",
    "GHOSTEX_GXSERVER_AUTH_TOKEN_FILE",
    // The session's own token, with which gxserver knows the session the calls come from: its file,
    // and the value in a session an older gxserver started.
    "GHOSTEX_SESSION_TOKEN_FILE",
    "GHOSTEX_SESSION_TOKEN",
];

/// The `ghostex` CLI shipped beside this gxserver, else `ghostex` on PATH.
pub(super) fn cli_executable() -> String {
    crate::ghostex_cli::launchers::sibling_cli_executable()
}

const MCP_ARGS: [&str; 2] = ["connectors", "mcp"];

fn mcp_config_file(paths: &GxserverPaths) -> PathBuf {
    paths.root_dir.join("connectors").join("mcp.json")
}

/// Writes Claude's `--mcp-config` file when it is missing or out of date.
fn write_mcp_config(path: &Path) -> std::io::Result<()> {
    let config = json!({
        "mcpServers": {
            CONNECTORS_MCP_SERVER_NAME: { "command": cli_executable(), "args": MCP_ARGS },
        }
    });
    write_if_changed(path, &config)
}

/// Writes a `--mcp-config` file, unless it says the same already; then its date is made new. An
/// agent that starts meanwhile reads all of it or the one before.
pub(super) fn write_if_changed(path: &Path, config: &Value) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(config).unwrap_or_default();
    if fs::read_to_string(path).ok().as_deref() == Some(text.as_str()) {
        if let Ok(file) = fs::OpenOptions::new().append(true).open(path) {
            let _ = file.set_modified(std::time::SystemTime::now());
        }
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    crate::accounts::hub::launch::write_private(path, text.as_bytes())
}

fn family_of(agent_id: &str, icon: Option<&str>, command: &str) -> Option<String> {
    default_agent_session_title_name(agent_id)
        .map(|_| agent_id.to_string())
        .or_else(|| icon.and_then(default_agent_icon_to_id).map(str::to_string))
        .or_else(|| infer_agent_id_from_command_executable(command))
}

/// `command` with the connector tools' flags for Claude and Codex while Connectors is on; every
/// other command unchanged.
pub(crate) fn with_connector_tools(
    agent_id: &str,
    icon: Option<&str>,
    command: &str,
    full_gbot: bool,
) -> String {
    // Unit tests assert exact commands, which must not depend on the user's settings.
    if cfg!(test) || command.trim().is_empty() || command.contains(CONNECTORS_MCP_SERVER_NAME) {
        return command.to_string();
    }
    let Some(family) = family_of(agent_id, icon, command) else {
        return command.to_string();
    };
    if !matches!(family.as_str(), "claude" | "codex") {
        return command.to_string();
    }
    match connector_tool_args(&family, full_gbot) {
        Some(args) => format!(
            "{} {}",
            command.trim_end(),
            args.iter()
                .map(|arg| {
                    let plain = arg
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
                    if plain {
                        arg.clone()
                    } else {
                        quote_shell_arg(arg)
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        ),
        None => command.to_string(),
    }
}

/// The connector tools' arguments for the `claude` or `codex` (`family`) a Native host starts,
/// empty for any other family or while Connectors is off. The caller puts them last, after every other flag.
///
/// CDXC:Connectors 2026-11-26 FIX:
/// Native chats (coordinators and their threads among them) lost the connector tools on 2026-11-23, when the Native host stopped forwarding flags from the session's terminal command (where [`with_connector_tools`] puts them) and built its agent's argv from Ghostex's own structured profile only; on 2026-11-24 it stopped receiving that command at all. The host adds the same server-generated flags itself, read when the agent starts, so start, resume, rewind, fork and account switch all get them and turning Connectors on or off reaches a Native session at its next start, as it does a Terminal-based one. Lean workers keep them: Lean Codex workers only turns off Codex's own features (agents/codex_lean.rs), and a coordinator's thread is meant to post when its brief asks.
pub(crate) fn native_connector_tool_args(family: &str) -> Vec<String> {
    cli_connector_tool_args(family, false)
}

pub(crate) fn cli_connector_tool_args(family: &str, full_gbot_terminal: bool) -> Vec<String> {
    // Unit tests assert exact argv, which must not depend on the user's settings.
    if cfg!(test) {
        return Vec::new();
    }
    connector_tool_args(family, full_gbot_terminal).unwrap_or_default()
}

/// The arguments that give a `claude` or `codex` (`family`) the connector tools while Connectors
/// is on, one argument per item; `None` for any other family, while Connectors is off, or when
/// Claude's config file can't be written; sessions get them through [`with_connector_tools`].
fn connector_tool_args(family: &str, full_gbot_terminal: bool) -> Option<Vec<String>> {
    if !matches!(family, "claude" | "codex") {
        return None;
    }
    let paths = get_gxserver_paths(None);
    if !super::super::connectors_enabled(&paths) {
        return None;
    }
    match family {
        "claude" => {
            let config = mcp_config_file(&paths);
            write_mcp_config(&config).ok()?;
            Some(vec![
                "--mcp-config".to_string(),
                config.to_string_lossy().into_owned(),
                "--allowedTools".to_string(),
                format!("mcp__{CONNECTORS_MCP_SERVER_NAME}"),
            ])
        }
        _ => {
            let json_text = |value: Value| serde_json::to_string(&value).unwrap_or_default();
            let cli = cli_executable();
            let mut args = Vec::new();
            for (key, value) in [
                ("command", json_text(json!(cli))),
                ("args", json_text(json!(MCP_ARGS))),
                ("env_vars", json_text(json!(MCP_SESSION_ENV))),
                ("tool_timeout_sec", "1900".to_string()),
            ] {
                args.push("-c".to_string());
                args.push(format!(
                    "mcp_servers.{CONNECTORS_MCP_SERVER_NAME}.{key}={value}"
                ));
            }
            // Never pre-authorize a command resolved from the agent's PATH.
            if full_gbot_terminal && Path::new(&cli).is_absolute() {
                args.extend(["-c".to_string(), CODEX_GBOT_CONNECTOR_APPROVAL.to_string()]);
            }
            Some(args)
        }
    }
}

/// The families whose Native host opens an ACP session that takes `mcpServers`.
const ACP_HUB_FAMILIES: [&str; 2] = ["antigravity", "grok"];

/// The session variables the MCP server needs, with this process's values (a Native host runs
/// with the session's environment), for agents that start MCP servers with only the variables
/// they are given.
fn session_env_values() -> Vec<(&'static str, String)> {
    MCP_SESSION_ENV
        .iter()
        .filter_map(|key| {
            std::env::var(key)
                .ok()
                .filter(|value| !value.trim().is_empty())
                .map(|value| (*key, value))
        })
        .collect()
}

/// The ACP `mcpServers` a Native Antigravity or Grok Build host passes on `session/new`,
/// `session/load` and `session/resume`: the connector tools' server while Connectors is on, else
/// none.
pub(crate) fn acp_connector_mcp_servers(family: &str) -> Value {
    // Unit tests assert exact requests, which must not depend on the user's settings.
    if cfg!(test) || !ACP_HUB_FAMILIES.contains(&family) {
        return json!([]);
    }
    if !super::super::connectors_enabled(&get_gxserver_paths(None)) {
        return json!([]);
    }
    let env: Vec<Value> = session_env_values()
        .into_iter()
        .map(|(name, value)| json!({ "name": name, "value": value }))
        .collect();
    json!([{
        "name": CONNECTORS_MCP_SERVER_NAME,
        "command": cli_executable(),
        "args": MCP_ARGS,
        "env": env,
    }])
}

/// The `OPENCODE_CONFIG_CONTENT` a Native OpenCode 2 chat's own `opencode serve` starts with:
/// `existing` (the variable the host inherited, kept when it is a JSON object) with the connector
/// tools' server added while Connectors is on; `None` to leave the variable as it is.
///
/// CDXC:Connectors 2026-12-11 WHY:
/// OpenCode merges this inline config over the user's own files, so nothing is written to them. The server is given the session variables explicitly because the OpenCode driver takes `GHOSTEX_SESSION_ID` out of the serve's environment. Its catalog timeout is raised because the first tool list may start the workspace's Executor (up to two minutes); a call's own limit is OpenCode's 12 hours, past the 30 minutes a card may wait.
pub(crate) fn opencode_connector_config_content(existing: Option<&str>) -> Option<String> {
    if cfg!(test) || !super::super::connectors_enabled(&get_gxserver_paths(None)) {
        return None;
    }
    let mut config = match existing.map(str::trim).filter(|text| !text.is_empty()) {
        Some(text) => match serde_json::from_str::<Value>(text) {
            Ok(value) if value.is_object() => value,
            // Not ours to rewrite: OpenCode reports a broken value itself.
            _ => return None,
        },
        None => json!({}),
    };
    let mut command = vec![cli_executable()];
    command.extend(MCP_ARGS.iter().map(|arg| arg.to_string()));
    let environment: serde_json::Map<String, Value> = session_env_values()
        .into_iter()
        .map(|(name, value)| (name.to_string(), json!(value)))
        .collect();
    let server = json!({
        "type": "local",
        "command": command,
        "environment": environment,
        "timeout": { "catalog": 130_000 },
    });
    let root = config.as_object_mut()?;
    let mcp = root.entry("mcp").or_insert_with(|| json!({}));
    let servers = mcp
        .as_object_mut()?
        .entry("servers")
        .or_insert_with(|| json!({}));
    servers
        .as_object_mut()?
        .insert(CONNECTORS_MCP_SERVER_NAME.to_string(), server);
    serde_json::to_string(&config).ok()
}
