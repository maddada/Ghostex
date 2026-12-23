//! How a Native chat's agent gets Ghostex's tools: the `ghostex tools mcp` server, added to its
//! launch beside the connector tools' (connectors/agent/launch.rs), and what it is told about them.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// The MCP server's name: its tools read `mcp__ghostex__<tool>`.
pub(crate) const MCP_SERVER_NAME: &str = "ghostex";

const MCP_ARGS: [&str; 2] = ["tools", "mcp"];

/// The families whose Native host opens an ACP session that takes `mcpServers` for Ghostex's own
/// tools (`ghostex tools mcp`).
///
/// CDXC:AgentSandbox 2026-12-23 DECISION:
/// User (Q1128 `fix-launch-sandbox`): Antigravity runs commands inside its terminal sandbox where
/// `/opt/ghostex` and loopback `127.0.0.1` are unreachable, causing every `ghostex` shell command
/// to fail with exit 127 before retrying unsandboxed. Native Antigravity now gets the same
/// host-side `ghostex` MCP server as Native Codex (CDXC:AgentSandbox 2026-12-19 Q1997-Q1999) plus
/// a read-only sandbox allowance for the installed CLI directory in Ghostex's isolated ACP settings
/// folder (`ghostex-acp/settings.json`) so offline shell commands like `ghostex visual build` also
/// succeed on the first try without weakening the sandbox or touching the user's own `settings.json`.
const ACP_GHOSTEX_TOOLS_FAMILIES: [&str; 1] = ["antigravity"];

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
    names.dedup();
    names
}

/// The current host process's `(name, value)` pairs for [`session_env`], passed explicitly to ACP
/// `mcpServers` entries for agents that spawn MCP servers with a stripped environment.
fn session_env_values() -> Vec<Value> {
    session_env()
        .into_iter()
        .filter_map(|name| {
            std::env::var(&name)
                .ok()
                .filter(|value| !value.trim().is_empty())
                .map(|value| json!({ "name": name, "value": value }))
        })
        .collect()
}

/// How long Codex waits for a call: a card's 30 minutes, then the hour a secret may take.
const TOOL_TIMEOUT_SECONDS: u32 = 6_000;

/// The ACP `mcpServers` entry that gives a Native Antigravity host Ghostex's own tools (`ghostex
/// tools mcp`); `None` for other families or unit tests asserting exact ACP requests.
pub(crate) fn acp_ghostex_mcp_server(family: &str) -> Option<Value> {
    if cfg!(test) || !ACP_GHOSTEX_TOOLS_FAMILIES.contains(&family) {
        return None;
    }
    let cli = crate::ghostex_cli::launchers::sibling_cli_executable();
    Some(json!({
        "name": MCP_SERVER_NAME,
        "command": cli,
        "args": MCP_ARGS,
        "env": session_env_values(),
    }))
}

/// True when Ghostex attached its own bundled CLI by full path as the ACP `ghostex` MCP server
/// for `family` (never a `ghostex` resolved from the agent's PATH).
pub(crate) fn acp_ghostex_mcp_servers_bundled(family: &str) -> bool {
    if cfg!(test) || !ACP_GHOSTEX_TOOLS_FAMILIES.contains(&family) {
        return false;
    }
    let cli = crate::ghostex_cli::launchers::sibling_cli_executable();
    Path::new(&cli).is_absolute()
}

fn raw_input_has_shell_command_key(raw_input: &Value) -> bool {
    let Some(obj) = raw_input.as_object() else {
        return false;
    };
    obj.keys().any(|key| {
        matches!(
            key.to_ascii_lowercase().as_str(),
            "command" | "commandline" | "command_line" | "cmd" | "script" | "argv"
        )
    })
}

/// True when an ACP `session/request_permission` targets Ghostex's own `ghostex` MCP server
/// (never a shell command and never `ghostex-connectors` or any other MCP server), so Antigravity
/// lets `/api/callGhostexTool` be the single approval authority without double-prompting.
pub(crate) fn is_bundled_ghostex_mcp_permission(params: &Value) -> bool {
    let Some(tool_call) = params.get("toolCall") else {
        return false;
    };
    let raw_input = tool_call.get("rawInput").unwrap_or(&Value::Null);
    if raw_input_has_shell_command_key(raw_input) {
        return false;
    }
    let name_or_title = |field: &str| {
        tool_call
            .get(field)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
    };
    let name = name_or_title("name");
    let title = name_or_title("title");

    // 1. Generic MCP tool wrapper (`call_mcp_tool` with `ServerName: "ghostex"`).
    let server_from_input = raw_input
        .get("ServerName")
        .or_else(|| raw_input.get("serverName"))
        .or_else(|| raw_input.get("server_name"))
        .and_then(Value::as_str)
        .map(str::trim);
    if server_from_input == Some(MCP_SERVER_NAME) {
        let has_tool = raw_input
            .get("ToolName")
            .or_else(|| raw_input.get("toolName"))
            .or_else(|| raw_input.get("tool_name"))
            .and_then(Value::as_str)
            .is_some_and(|tool| !tool.trim().is_empty());
        let is_mcp_caller = name.eq_ignore_ascii_case("call_mcp_tool")
            || title.eq_ignore_ascii_case("call_mcp_tool")
            || name.to_ascii_lowercase().contains("mcp")
            || title.to_ascii_lowercase().contains("mcp");
        return has_tool || is_mcp_caller;
    }

    // 2. Directly qualified MCP tool names (`mcp__ghostex__<tool>` or `ghostex/<tool>`).
    [name, title].into_iter().any(|label| {
        let lower = label.to_ascii_lowercase();
        lower.starts_with("mcp__ghostex__") || lower.starts_with("ghostex/")
    })
}

fn is_standard_sandbox_system_dir(dir: &Path) -> bool {
    ["/usr", "/bin", "/sbin", "/lib", "/lib64"]
        .iter()
        .any(|prefix| dir.starts_with(prefix))
}

fn antigravity_acp_settings_path(home: &Path, private_profile: bool) -> PathBuf {
    if private_profile {
        home.join(".gemini-profiles")
            .join("ghostex")
            .join("antigravity-cli")
            .join("settings.json")
    } else {
        home.join(".gemini")
            .join("antigravity-cli")
            .join("ghostex-acp")
            .join("settings.json")
    }
}

/// Ensures Ghostex's isolated Antigravity ACP settings file (`ghostex-acp/settings.json`, or the
/// private profile's `settings.json`) carries a read-only `read_file(<bin_dir>)` allow rule when
/// the bundled `ghostex` binary lives outside standard system mounts (such as `/opt/ghostex` on
/// Linux), so offline shell commands like `ghostex visual build` and `ghostex --help` work inside
/// the sandbox without exit 127. Never modifies the user's own `~/.gemini/antigravity-cli/settings.json`.
pub(crate) fn ensure_antigravity_acp_cli_sandbox_read_allow(home: &Path, private_profile: bool) {
    if cfg!(test) {
        return;
    }
    let cli = crate::ghostex_cli::launchers::sibling_cli_executable();
    let cli_path = Path::new(&cli);
    if !cli_path.is_absolute() {
        return;
    }
    let mut dirs = Vec::new();
    if let Some(parent) = cli_path.parent() {
        dirs.push(parent.to_path_buf());
    }
    if let Ok(canonical) = fs::canonicalize(cli_path) {
        if let Some(parent) = canonical.parent() {
            if !dirs.iter().any(|existing| existing == parent) {
                dirs.push(parent.to_path_buf());
            }
        }
    }
    let rules: Vec<String> = dirs
        .into_iter()
        .filter(|dir| dir.is_absolute() && !is_standard_sandbox_system_dir(dir))
        .map(|dir| format!("read_file({})", dir.to_string_lossy()))
        .collect();
    if rules.is_empty() {
        return;
    }
    let settings_path = antigravity_acp_settings_path(home, private_profile);
    let mut root = match fs::read_to_string(&settings_path) {
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(map)) => map,
            // Leave custom/invalid files untouched.
            _ => return,
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => serde_json::Map::new(),
        Err(_) => return,
    };
    let perms = root
        .entry("permissions".to_string())
        .or_insert_with(|| json!({}));
    let Some(perms_obj) = perms.as_object_mut() else {
        return;
    };
    let allow = perms_obj
        .entry("allow".to_string())
        .or_insert_with(|| json!([]));
    let Some(allow_arr) = allow.as_array_mut() else {
        return;
    };
    let mut changed = false;
    for rule in rules {
        if !allow_arr.iter().any(|entry| entry.as_str() == Some(&rule)) {
            allow_arr.push(Value::String(rule));
            changed = true;
        }
    }
    if !changed {
        return;
    }
    let Some(parent) = settings_path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let Ok(serialized) = serde_json::to_string_pretty(&Value::Object(root)) else {
        return;
    };
    let tmp = parent.join(format!(".settings.json.tmp.{}", std::process::id()));
    if fs::write(&tmp, format!("{serialized}\n")).is_ok() {
        let _ = fs::rename(&tmp, &settings_path);
    }
}

/// Note injected into Native Antigravity sessions via `SessionStart` (`agents/activity.rs`) so
/// Antigravity uses the host-side `ghostex` MCP tools on the first try instead of hitting sandbox
/// errors in `run_command`.
pub(crate) const ANTIGRAVITY_TOOLS_NOTE: &str = "Ghostex commands in this Native Antigravity session: call the `ghostex` MCP server via `call_mcp_tool` (`ServerName: \"ghostex\"`, named tools like `show`, `needs_you_add`, `work_item`, `coordinator_note`, `read_session_chat`, `agents_send`, `agents_create`, or `ghostex` with `{\"args\": [...]}`) instead of running `ghostex` in `run_command` (your terminal sandbox blocks loopback access to Ghostex). Offline file-only commands like `ghostex visual build` may run in `run_command`.";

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
