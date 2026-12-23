//! `ghostex tools mcp`: the stdio MCP server that gives a Native chat's agent Ghostex's own tools
//! (crate::ghostex_tools). Every call goes to gxserver (`/api/callGhostexTool`) with the session's
//! own token; gxserver answers with the command to run, after asking the user when it must, or with
//! why not. This process then runs exactly that command, as the same CLI it is, in the agent's
//! folder, and answers with what the command printed.
//!
//! CDXC:AgentSandbox 2026-12-19 WHY:
//! It decides nothing and reads nothing in a call's arguments. It runs the command itself, not gxserver, so a tool and the command a terminal types are one code path with one answer: the same files relative to the agent's folder, the same session variables, the same approvals for what needs the owner.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{json, Value};

use super::args::Flags;
use super::connectors_mcp::{session_from_env, target_from_env};
use super::launchers::{cli_command, running_program};
use super::mcp_stdio::McpStdio;
use super::rpc::{request_gxserver_envelope, CliResult, Target, GXSERVER_PROTOCOL_VERSION};

/// Longer than the 30 minutes a card may wait.
const CALL_TIMEOUT_MS: u64 = 35 * 60 * 1000;
const CANCEL_TIMEOUT_MS: u64 = 10_000;
const EXIT_POLL: Duration = Duration::from_millis(20);
/// How long the output is still read after the command ended, for one that left a helper behind
/// holding its output open (a tunnel).
const OUTPUT_AFTER_EXIT: Duration = Duration::from_millis(500);

/// A call the agent waits on.
struct Call {
    /// The id gxserver knows its card by.
    id: String,
    cancelled: bool,
    /// The running command, until it was waited for.
    pid: Option<u32>,
}

struct Server {
    /// Resolved at the start, so a call after an update runs the new CLI at the same path.
    cli: PathBuf,
    project_id: Option<String>,
    session_id: Option<String>,
    target: Target,
    stdio: McpStdio,
    /// By the JSON-RPC request's id.
    calls: Mutex<HashMap<String, Call>>,
    /// The client is not Claude Code or Codex (from `initialize`'s `clientInfo`), so tool schemas
    /// omit `additionalProperties` and union `type` arrays (matching `connectors_mcp.rs`).
    portable_schemas: AtomicBool,
}

/// Ends a command and everything it started.
fn end(pid: u32) {
    #[cfg(unix)]
    // SAFETY: `pid` leads a group of its own (`setsid` in `run_command`) and was not waited for.
    unsafe {
        libc::kill(-(pid as i32), libc::SIGTERM);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(crate::platform::process::CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

fn said(text: &str, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
}

/// Reads `from` to its end into a buffer others can read meanwhile; `done` hears the end.
fn collect(mut from: impl Read + Send + 'static, done: mpsc::Sender<()>) -> Arc<Mutex<Vec<u8>>> {
    let read = Arc::new(Mutex::new(Vec::new()));
    let into = read.clone();
    std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        while let Ok(count) = from.read(&mut chunk) {
            if count == 0 {
                break;
            }
            into.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend_from_slice(&chunk[..count]);
        }
        let _ = done.send(());
    });
    read
}

impl Server {
    fn calls(&self) -> MutexGuard<'_, HashMap<String, Call>> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn post(&self, path: &str, mut params: Value, timeout_ms: u64) -> CliResult<Value> {
        params["projectId"] = json!(self.project_id);
        params["sessionId"] = json!(self.session_id);
        let mut flags = Flags::default();
        flags.insert_text("timeout", &timeout_ms.to_string());
        let body = json!({ "params": params, "protocolVersion": GXSERVER_PROTOCOL_VERSION });
        let envelope = request_gxserver_envelope(&self.target, path, &body, &flags)?;
        Ok(envelope.get("result").cloned().unwrap_or(Value::Null))
    }

    /// Takes note of a call, before its thread starts, so a cancellation right behind it finds it.
    fn register(&self, request_key: &str) -> String {
        let call_id = uuid::Uuid::new_v4().to_string();
        self.calls().insert(
            request_key.to_string(),
            Call {
                id: call_id.clone(),
                cancelled: false,
                pid: None,
            },
        );
        call_id
    }

    fn call_tool(&self, request_key: &str, call_id: &str, params: &Value) -> Value {
        let answer = self.post(
            "/api/callGhostexTool",
            json!({
                "tool": params.get("name"),
                "arguments": params.get("arguments").filter(|arguments| arguments.is_object()),
                "callId": call_id,
            }),
            CALL_TIMEOUT_MS,
        );
        let result = match answer {
            Ok(answer) => match (&answer["run"]["args"], answer["refused"].as_str()) {
                (Value::Array(args), _) => {
                    let args: Vec<&str> = args.iter().filter_map(Value::as_str).collect();
                    self.run_command(request_key, &args, answer["run"]["stdin"].as_str())
                }
                (_, Some(refused)) => said(refused, true),
                _ => said("Ghostex gave no answer.", true),
            },
            Err(error) => said(&format!("Ghostex couldn't run this: {error}"), true),
        };
        self.calls().remove(request_key);
        result
    }

    fn run_command(&self, request_key: &str, args: &[&str], stdin: Option<&str>) -> Value {
        let mut command = cli_command(&self.cli);
        command
            .args(args)
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // SAFETY: `setsid` is async-signal-safe, and a freshly forked child leads no group.
            unsafe {
                command.pre_exec(|| {
                    libc::setsid();
                    Ok(())
                });
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(crate::platform::process::CREATE_NO_WINDOW);
        }
        let mut child = {
            // Under the lock, so a cancellation either stops it here or finds its pid.
            let mut calls = self.calls();
            let Some(call) = calls.get_mut(request_key).filter(|call| !call.cancelled) else {
                return said("The call was cancelled, so the command didn't run.", true);
            };
            match command.spawn() {
                Ok(child) => {
                    call.pid = Some(child.id());
                    child
                }
                Err(error) => {
                    return said(
                        &format!("Ghostex couldn't start {}: {error}", self.cli.display()),
                        true,
                    )
                }
            }
        };
        if let (Some(text), Some(mut input)) = (stdin.map(str::to_string), child.stdin.take()) {
            std::thread::spawn(move || {
                let _ = input.write_all(text.as_bytes());
            });
        }
        let (done, ended) = mpsc::channel();
        let outputs = [
            child.stdout.take().map(|pipe| collect(pipe, done.clone())),
            child.stderr.take().map(|pipe| collect(pipe, done)),
        ];
        let status = loop {
            {
                let mut calls = self.calls();
                if let Ok(Some(status)) = child.try_wait() {
                    if let Some(call) = calls.get_mut(request_key) {
                        call.pid = None;
                    }
                    break status;
                }
            }
            std::thread::sleep(EXIT_POLL);
        };
        for _ in &outputs {
            if ended.recv_timeout(OUTPUT_AFTER_EXIT).is_err() {
                break;
            }
        }
        let mut text = outputs
            .into_iter()
            .flatten()
            .map(|output| {
                let bytes = output.lock().unwrap_or_else(PoisonError::into_inner);
                String::from_utf8_lossy(&bytes).trim_end().to_string()
            })
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if !status.success() {
            text = format!("{text}\n({status})").trim_start().to_string();
        }
        said(&text, !status.success())
    }

    fn cancel(&self, request_key: &str) {
        let waiting = {
            let mut calls = self.calls();
            let Some(call) = calls.get_mut(request_key) else {
                return;
            };
            call.cancelled = true;
            if let Some(pid) = call.pid {
                end(pid);
                return;
            }
            call.id.clone()
        };
        let _ = self.post(
            "/api/cancelGhostexToolCall",
            json!({ "callId": waiting }),
            CANCEL_TIMEOUT_MS,
        );
    }

    /// The agent is gone: nothing reads these commands' answers any more. A card still waiting
    /// goes away with this process's request.
    fn end_all(&self) {
        for call in self.calls().values_mut() {
            call.cancelled = true;
            if let Some(pid) = call.pid {
                end(pid);
            }
        }
    }
}

fn handle(server: &Arc<Server>, message: &Value) {
    let method = message["method"].as_str().unwrap_or_default();
    let params = message["params"].clone();
    if method == "notifications/cancelled" {
        let (server, key) = (server.clone(), params["requestId"].to_string());
        std::thread::spawn(move || server.cancel(&key));
        return;
    }
    let Some(id) = message.get("id").filter(|id| !id.is_null()).cloned() else {
        return;
    };
    let result = match method {
        "initialize" => {
            let client = params
                .pointer("/clientInfo/name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_ascii_lowercase();
            server.portable_schemas.store(
                !(client.contains("claude") || client.contains("codex")),
                Ordering::SeqCst,
            );
            json!({
                "capabilities": { "tools": {} },
                "instructions": crate::ghostex_tools::SERVER_ABOUT,
                "protocolVersion": params
                    .get("protocolVersion")
                    .filter(|version| version.is_string())
                    .cloned()
                    .unwrap_or_else(|| json!("2024-11-05")),
                "serverInfo": {
                    "name": crate::ghostex_tools::MCP_SERVER_NAME,
                    "version": env!("CARGO_PKG_VERSION"),
                },
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({
            "tools": crate::ghostex_tools::tool_list_for(
                server.portable_schemas.load(Ordering::SeqCst),
            ),
        }),
        "resources/list" => json!({ "resources": [] }),
        "prompts/list" => json!({ "prompts": [] }),
        "tools/call" => {
            let server = server.clone();
            let key = id.to_string();
            let call_id = server.register(&key);
            std::thread::spawn(move || {
                let result = server.call_tool(&key, &call_id, &params);
                server
                    .stdio
                    .send(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
            });
            return;
        }
        _ => {
            server.stdio.send(&json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Unknown MCP method: {method}") },
            }));
            return;
        }
    };
    server
        .stdio
        .send(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
}

pub(super) fn run() -> CliResult<()> {
    // A command that ends before it read its input must not end this server with it.
    #[cfg(unix)]
    // SAFETY: it only changes what this process does when a pipe it writes to is closed.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
    let (project_id, session_id) = session_from_env();
    let server = Arc::new(Server {
        cli: running_program()?,
        project_id,
        session_id,
        target: target_from_env()?,
        stdio: McpStdio::new(),
        calls: Mutex::new(HashMap::new()),
        portable_schemas: AtomicBool::new(false),
    });
    let mut buffer: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut stdin = std::io::stdin().lock();
    loop {
        let count = match stdin.read(&mut chunk) {
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        if count == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..count]);
        for message in server.stdio.take_messages(&mut buffer) {
            handle(&server, &message);
        }
    }
    server.end_all();
    Ok(())
}
