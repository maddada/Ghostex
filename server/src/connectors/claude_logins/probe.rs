//! Asks a saved Claude login which MCP servers it has: its Claude started headless through the
//! login's own wrapper (`cswap run <slot> --share-history --`), asked `initialize` and
//! `mcp_status`, then ended. No model is called and nothing is written to a conversation
//! (`--no-session-persistence`), the way Session details' probe reads a chat
//! (server/src/session_details/probe.rs).

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::accounts::model::SavedAccount;

/// claude.ai connectors and servers start inside this, as in Session details' probe.
const PROBE_TIMEOUT: Duration = Duration::from_secs(45);

/// One MCP server of the login, as `mcp_status` names it.
#[derive(Clone, Debug)]
pub(super) struct LoginServer {
    pub(super) name: String,
    pub(super) status: String,
}

/// The login's servers: `(claude.ai connectors by display name, every other server)`.
pub(super) struct LoginMcp {
    pub(super) claude_ai: Vec<String>,
    pub(super) servers: Vec<LoginServer>,
}

/// Runs the login's Claude headless and reads its `mcp_status`. Blocking, up to 45 seconds.
pub(super) fn probe_login(account: &SavedAccount) -> Result<LoginMcp, String> {
    let home = crate::accounts::launch::home().map_err(|error| error.message)?;
    let argv =
        crate::accounts::launch::claude_argv(&home, account).map_err(|error| error.message)?;
    let (program, rest) = argv
        .split_first()
        .ok_or_else(|| "Claude Swap isn't set up on this computer.".to_string())?;
    let mut command = Command::new(program);
    command.args(rest).args([
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--no-session-persistence",
        "--settings",
        r#"{"disableAllHooks":true}"#,
    ]);
    // The wrapper picks the login's folder; gxserver's own session variables belong to nobody here.
    command.env_remove("CLAUDE_CONFIG_DIR");
    for key in crate::zmx::agent_cli_session_identity_environment_keys() {
        command.env_remove(key);
    }
    command
        .current_dir(&home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::platform::process::NoConsoleWindow::no_console_window(&mut command);
    let mut child = command
        .spawn()
        .map_err(|error| format!("Claude didn't start: {error}"))?;
    let outcome = (|| {
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| "Claude couldn't be asked.".to_string())?;
        for (id, subtype) in [("init", "initialize"), ("mcp", "mcp_status")] {
            let request = json!({"type": "control_request", "request_id": id, "request": {"subtype": subtype}});
            writeln!(stdin, "{request}")
                .map_err(|error| format!("Claude couldn't be asked: {error}"))?;
        }
        stdin.flush().ok();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Claude gave no answer.".to_string())?;
        let (sender, receiver) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        let deadline = Instant::now() + PROBE_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = match receiver.recv_timeout(left) {
                Ok(line) => line,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err(format!(
                        "Claude took longer than {} seconds to list its connectors.",
                        PROBE_TIMEOUT.as_secs()
                    ))
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("Claude stopped before it listed its connectors. Check that this login is signed in (Settings > Accounts).".to_string())
                }
            };
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if message["type"] != "control_response" || message["response"]["request_id"] != "mcp" {
                continue;
            }
            let response = &message["response"];
            if response["subtype"] != "success" {
                return Err(response["error"]
                    .as_str()
                    .map(|error| format!("Claude couldn't list its connectors: {error}"))
                    .unwrap_or_else(|| "Claude couldn't list its connectors.".to_string()));
            }
            return Ok(read_status(&response["response"]));
        }
    })();
    let _ = child.kill();
    let _ = child.wait();
    outcome
}

/// `mcp_status`'s `mcpServers`, split into claude.ai connectors and the rest.
fn read_status(answer: &Value) -> LoginMcp {
    let mut claude_ai = Vec::new();
    let mut servers = Vec::new();
    for server in answer["mcpServers"].as_array().into_iter().flatten() {
        let name = server["name"].as_str().unwrap_or_default().trim();
        if name.is_empty() {
            continue;
        }
        let status = server["status"].as_str().unwrap_or_default().to_string();
        let claude_ai_name = name
            .strip_prefix("claude.ai ")
            .or_else(|| (server["scope"] == "claudeai").then_some(name));
        match claude_ai_name {
            Some(app) => {
                let app = app.trim().to_string();
                if !app.is_empty() && !claude_ai.contains(&app) {
                    claude_ai.push(app);
                }
            }
            None => servers.push(LoginServer {
                name: name.to_string(),
                status,
            }),
        }
    }
    LoginMcp { claude_ai, servers }
}
