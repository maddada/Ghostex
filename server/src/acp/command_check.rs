//! `/api/checkAcpCommand`: the Check button of an "Any ACP agent" in Settings' Add custom agent
//! form. It starts the command, asks it to `initialize` and open a session in the home folder,
//! and says in one plain line what it answered (its name, models and modes) or why it did not.
//!
//! CDXC:AgentProviders 2026-11-29 DECISION:
//! User (mockup Q5528): the ACP agent form gets "the Check button only" as its extra. The check runs the command the owner typed on this computer and ends it as soon as it has answered (or after 20 seconds), so nothing is left running; only this computer's own apps, terminal and agents may ask.

use std::process::Stdio;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};

use crate::domain::DomainStateError;
use crate::security::Principal;

const CHECK_TIMEOUT: Duration = Duration::from_secs(20);

pub(crate) const CHECK_ENDPOINT: &str = "/api/checkAcpCommand";

fn require_this_computer(caller: &Principal) -> Result<(), DomainStateError> {
    match caller {
        Principal::Owner { .. } | Principal::LocalAgent | Principal::Session { .. } => Ok(()),
        _ => Err(DomainStateError {
            code: "forbidden",
            message: "Only this computer's own apps, terminal and agents can check an ACP command."
                .to_string(),
        }),
    }
}

/// Runs the check. The answer is always `{ ok, message }` (plus `models`, `modes` and `name` when
/// it answered): a command that fails is a result to show, not a request error.
pub(crate) async fn check(caller: &Principal, params: &Value) -> Result<Value, DomainStateError> {
    require_this_computer(caller)?;
    let command = params
        .get("command")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if command.is_empty() || command.contains(['\n', '\r']) {
        return Err(DomainStateError::bad_request(
            "Type the command on one line first.",
        ));
    }
    let tokens = super::spec::tokenize_cli_command(command);
    let (envs, rest) = super::spec::split_leading_env_assignments(tokens);
    let Some((program, args)) = rest.split_first() else {
        return Err(DomainStateError::bad_request("The command is empty."));
    };
    let resolved = crate::platform::live_path::find(program, &[])
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| program.clone());
    let cwd = dirs_home();
    let mut cmd = tokio::process::Command::new(&resolved);
    cmd.envs(envs)
        .env("PATH", crate::platform::live_path::value())
        .env_remove(super::channel::ACP_CHANNEL_SECRET_ENV)
        .args(args)
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(error) => {
            return Ok(failed(if error.kind() == std::io::ErrorKind::NotFound {
                format!("{program} isn't installed on this computer, or isn't on its PATH.")
            } else {
                format!("{program} didn't start: {error}.")
            }));
        }
    };
    let (Some(mut stdin), Some(stdout), Some(mut stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Ok(failed("The command didn't start.".to_string()));
    };
    let talk = async {
        let mut lines = BufReader::new(stdout).lines();
        send(
            &mut stdin,
            1,
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": { "readTextFile": false, "writeTextFile": false },
                    "terminal": false,
                },
                "clientInfo": crate::acp::client_info(),
            }),
        )
        .await?;
        let init = reply(&mut lines, 1).await?;
        send(
            &mut stdin,
            2,
            "session/new",
            json!({ "cwd": cwd.to_string_lossy(), "mcpServers": [] }),
        )
        .await?;
        let session = reply(&mut lines, 2).await;
        Ok::<_, String>((init, session))
    };
    let outcome = tokio::time::timeout(CHECK_TIMEOUT, talk).await;
    let _ = child.start_kill();
    let mut stderr_text = String::new();
    let _ = tokio::time::timeout(
        Duration::from_millis(300),
        (&mut stderr).take(4096).read_to_string(&mut stderr_text),
    )
    .await;
    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
    let stderr_line = stderr_text
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .map(|line| line.chars().take(200).collect::<String>());
    Ok(match outcome {
        Err(_) => failed(
            "It didn't answer within 20 seconds. Check the command starts the agent in ACP mode (often an `acp` argument or an `--acp` flag).".to_string(),
        ),
        Ok(Err(error)) => failed(match stderr_line {
            Some(line) => format!("{error} It said: {line}"),
            None => error,
        }),
        Ok(Ok((init, session))) => summary(&init, session),
    })
}

fn dirs_home() -> std::path::PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

fn failed(message: String) -> Value {
    json!({ "ok": false, "message": message })
}

async fn send(
    stdin: &mut tokio::process::ChildStdin,
    id: u64,
    method: &str,
    params: Value,
) -> Result<(), String> {
    let mut line =
        json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string();
    line.push('\n');
    stdin
        .write_all(line.as_bytes())
        .await
        .map_err(|_| "It stopped before answering.".to_string())?;
    stdin
        .flush()
        .await
        .map_err(|_| "It stopped before answering.".to_string())
}

/// The reply to request `id`, skipping notifications and anything that isn't JSON (some agents
/// print a banner first). A request the agent sends us gets no answer: the check ends right after.
async fn reply(
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    id: u64,
) -> Result<Value, String> {
    loop {
        let Some(line) = lines
            .next_line()
            .await
            .map_err(|_| "It stopped before answering.".to_string())?
        else {
            return Err("It stopped before answering.".to_string());
        };
        let Ok(message) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if message.get("id").and_then(Value::as_u64) != Some(id) || message.get("method").is_some()
        {
            continue;
        }
        if let Some(error) = message.get("error") {
            let text = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("an error");
            return Err(format!("It answered with an error: {text}."));
        }
        return Ok(message.get("result").cloned().unwrap_or(Value::Null));
    }
}

fn summary(init: &Value, session: Result<Value, String>) -> Value {
    let name = init
        .pointer("/agentInfo/title")
        .or_else(|| init.pointer("/agentInfo/name"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let version = init.pointer("/agentInfo/version").and_then(Value::as_str);
    let who = match (&name, version) {
        (Some(name), Some(version)) => format!("{name} {version}"),
        (Some(name), None) => name.clone(),
        _ => "The agent".to_string(),
    };
    let session = match session {
        Ok(session) => session,
        Err(error) => {
            let needs_sign_in = init
                .get("authMethods")
                .and_then(Value::as_array)
                .is_some_and(|methods| !methods.is_empty());
            return json!({
                "ok": false,
                "name": name,
                "message": if needs_sign_in {
                    format!("{who} answered but couldn't open a chat; it may need you to sign in first. {error}")
                } else {
                    format!("{who} answered but couldn't open a chat. {error}")
                },
            });
        }
    };
    let mut models: Vec<String> = session
        .pointer("/models/availableModels")
        .and_then(Value::as_array)
        .map(|models| {
            models
                .iter()
                .filter_map(|m| m.get("name").or_else(|| m.get("modelId")))
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let mut modes: Vec<String> = session
        .pointer("/modes/availableModes")
        .and_then(Value::as_array)
        .map(|modes| {
            modes
                .iter()
                .filter_map(|m| m.get("name").or_else(|| m.get("id")))
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    // Agents that list their choices as config options instead (`configOptions`).
    for option in session
        .get("configOptions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let values = option
            .get("options")
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(|v| v.get("name").or_else(|| v.get("value")))
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        match option.get("category").and_then(Value::as_str) {
            Some("model") if models.is_empty() => models = values,
            Some("mode") if modes.is_empty() => modes = values,
            _ => {}
        }
    }
    let mut parts = Vec::new();
    match models.len() {
        0 => {}
        1 => parts.push("1 model".to_string()),
        n => parts.push(format!("{n} models")),
    }
    if !modes.is_empty() {
        parts.push(format!("modes {}", modes.join(", ")));
    }
    let message = if parts.is_empty() {
        format!("{who} works. It answered and opened a chat.")
    } else {
        format!("{who} works: {}.", parts.join(", "))
    };
    json!({
        "ok": true,
        "name": name,
        "models": models.len(),
        "modes": modes,
        "message": message,
    })
}
