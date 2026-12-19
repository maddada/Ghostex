//! How a Native chat's agent gets Ghostex's tools: the `ghostex tools mcp` server, added to its
//! launch beside the connector tools' (connectors/agent/launch.rs), and what it is told about them.

use std::path::Path;

use serde_json::{json, Value};

/// The MCP server's name: its tools read `mcp__ghostex__<tool>`.
pub(crate) const MCP_SERVER_NAME: &str = "ghostex";

const MCP_ARGS: [&str; 2] = ["tools", "mcp"];

/// The variables the server, and the commands it runs, get from the session besides Ghostex's own:
/// what the CLI reads to find the screen, the keys for another computer and the agent's home.
const SESSION_ENV: &[&str] = &[
    "CODEX_HOME",
    "DBUS_SESSION_BUS_ADDRESS",
    "DISPLAY",
    "SSH_AUTH_SOCK",
    "WAYLAND_DISPLAY",
];

/// The names Codex passes on to the server: it starts one with few variables besides these.
/// Every variable of Ghostex's in this host, so a command run as a tool finds what the same
/// command finds in the session's terminal; only the host's own secret for its channel to
/// gxserver stays here.
fn session_env() -> Vec<String> {
    let mut names: Vec<String> = std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .filter(|name| {
            ["GHOSTEX_", "ZMX_", "XDG_"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
                && name != crate::acp::channel::ACP_CHANNEL_SECRET_ENV
        })
        .chain(SESSION_ENV.iter().map(|name| name.to_string()))
        .collect();
    names.sort();
    names
}

/// How long Codex waits for a call: a card's 30 minutes, then the hour a secret may take.
const TOOL_TIMEOUT_SECONDS: u32 = 6_000;

/// The arguments that give a Native host's `codex` Ghostex's tools, put last like the connector
/// tools'; none for another agent.
///
/// CDXC:AgentSandbox 2026-12-19 WHY:
/// Every Native Codex gets the server, whatever it may do at launch, because the user can change that while the chat runs. Codex itself never asks about these tools (`default_tools_approval_mode`): gxserver asks, with a card that says what the command does, and Codex would otherwise ask a second time, send the call to its own reviewer in Auto, and refuse it under `never`. That holds only for the bundled CLI by its full path, never a `ghostex` found on the agent's PATH.
pub(crate) fn native_tool_args(family: &str) -> Vec<String> {
    // Unit tests assert exact argv.
    if cfg!(test) || family != "codex" {
        return Vec::new();
    }
    let cli = crate::ghostex_cli::launchers::sibling_cli_executable();
    let text = |value: Value| serde_json::to_string(&value).unwrap_or_default();
    let mut settings = vec![
        ("command", text(json!(cli))),
        ("args", text(json!(MCP_ARGS))),
        ("env_vars", text(json!(session_env()))),
        ("tool_timeout_sec", TOOL_TIMEOUT_SECONDS.to_string()),
    ];
    if Path::new(&cli).is_absolute() {
        settings.push(("default_tools_approval_mode", text(json!("approve"))));
    }
    settings
        .into_iter()
        .flat_map(|(key, value)| {
            [
                "-c".to_string(),
                format!("mcp_servers.{MCP_SERVER_NAME}.{key}={value}"),
            ]
        })
        .collect()
}

/// What the server says it is for. An agent reads it beside the tools, so it also carries the rule
/// for using them.
///
/// CDXC:AgentSandbox 2026-12-19 DECISION:
/// User (Q1997 to Q1999): Native chats have the tools and Terminal-based ones the command, and an agent is told which it has.
///
/// CDXC:AgentSandbox 2026-12-19 WHY:
/// The rule is here and not in the Ghostex note: Codex keeps the developer instructions a conversation started with, so a chat switched between Native and Terminal-based, or started before it had the tools, would go on with the wrong ones. It does announce this text when the server comes, and says the server went, on every resume; it shows only the first 250 characters there, so the rule comes first (measured on 0.179.0).
pub(crate) const SERVER_ABOUT: &str = "Ghostex's commands as tools: call them instead of running `ghostex` in the shell. Words join with underscores and flags keep their names (`ghostex needs-you add` is needs_you_add); the tool `ghostex` runs any other command. Your sandbox may cut a `ghostex` run in the shell off from Ghostex, so wherever you are told to run one, call its tool: `ghostex needs-you add \"Pick a color\" --answer Red --answer Blue` is needs_you_add with {\"title\": \"Pick a color\", \"answer\": [\"Red\", \"Blue\"]}, and `ghostex agents close <ref>` is ghostex with {\"args\": [\"agents\", \"close\", \"<ref>\"]}. They show the user a Live page, ask them something or add a to-do, request a secret, report a work item, read other chats, and message or start agents. The user is asked before a call messages or starts an agent or changes something else. Only `ghostex visual build` is for the shell: it just writes a file.";
