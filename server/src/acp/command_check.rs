//! `/api/checkAcpCommand`: the Check button of an "Any ACP agent" in Settings' Add custom agent
//! form. It starts the command, asks it to `initialize` and open a session in an empty temporary
//! folder, and says in one plain line what it answered (its name, models and modes) or why it did
//! not.
//!
//! CDXC:AgentProviders 2026-11-29 DECISION:
//! User (mockup Q5528): the ACP agent form gets "the Check button only" as its extra. The check runs the command the owner typed on this computer and ends it as soon as it has answered (or after 20 seconds), so nothing is left running.
//!
//! CDXC:AgentProviders 2026-11-30 WHY: Only the user's own devices on this computer (the app's owner token and the terminal's token file) may ask, never an agent's session token: the check starts any program as a child of gxserver, outside the session's sandbox and sidebar, and hands its output back. The program runs with a clean environment (no API keys or Ghostex tokens from gxserver's own), in its own process group that is ended as a whole (an `npx`/`uvx`/`sh -c` wrapper's agent too), and every read is bounded: a line over 1 MB or 4 MB in all ends the check, stderr is drained alongside and only its last 4 KB kept, and names are cut to plain text (security review of PR #891, findings 2 and 3).

use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use crate::domain::DomainStateError;
use crate::security::Principal;

const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
/// A longer stdout line ends the check (no `initialize` or `session/new` answer is this big).
const MAX_LINE_BYTES: usize = 1024 * 1024;
/// What the check reads from stdout in all before it gives up.
const MAX_STDOUT_BYTES: usize = 4 * 1024 * 1024;
/// The tail of stderr kept for the "It said:" line.
const STDERR_TAIL_BYTES: usize = 4096;
const MAX_NAME_CHARS: usize = 80;
const MAX_LISTED: usize = 20;

/// The variables a checked program gets from gxserver's environment: enough to find its own
/// config and login (home, XDG folders, the desktop keyring's bus), no API keys or tokens.
const KEPT_ENV: &[&str] = &[
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TMPDIR",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "XDG_CACHE_HOME",
    "XDG_RUNTIME_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "TEMP",
    "TMP",
];

pub(crate) const CHECK_ENDPOINT: &str = "/api/checkAcpCommand";

fn require_own_device(caller: &Principal) -> Result<(), DomainStateError> {
    match caller {
        Principal::Owner { .. } | Principal::LocalAgent => Ok(()),
        _ => Err(DomainStateError {
            code: "forbidden",
            message:
                "Only the Ghostex app or a terminal on this computer can check an ACP command."
                    .to_string(),
        }),
    }
}

fn caller_kind(caller: &Principal) -> &'static str {
    match caller {
        Principal::Owner { .. } => "owner",
        Principal::LocalAgent => "localAgent",
        Principal::Session { .. } => "session",
        Principal::Device { .. } => "device",
        Principal::Peer { .. } => "peer",
        Principal::Guest { .. } => "guest",
        Principal::Extension { .. } => "extension",
        _ => "other",
    }
}

static LOGGER: std::sync::OnceLock<crate::logging::GxserverLogger> = std::sync::OnceLock::new();

/// One `acpCommandCheck` line per check (refused ones too): who asked, which program, and the
/// outcome (`refused`, `works` or `failed`). The arguments, leading variables and the message
/// are left out: a key can be in the command, and the message can quote the program's stderr.
fn log_check(caller: &Principal, program: &str, started: Instant, outcome: &str) {
    let logger = LOGGER.get_or_init(|| {
        crate::logging::GxserverLogger::new(crate::paths::get_gxserver_paths(None))
    });
    let _ = logger.log(crate::logging::GxserverLogInput {
        // Every check starts a program outside any session, so it is always written (not a
        // routine line behind a diagnostic area).
        level: crate::logging::LogLevel::Warn,
        event: "acpCommandCheck".to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: Some(started.elapsed().as_millis()),
        error: None,
        details: Some(json!({
            "caller": caller_kind(caller),
            "program": program,
            "outcome": outcome,
        })),
    });
}

/// Runs the check. The answer is always `{ ok, message }` (plus `models`, `modes` and `name` when
/// it answered): a command that fails is a result to show, not a request error.
pub(crate) async fn check(caller: &Principal, params: &Value) -> Result<Value, DomainStateError> {
    if let Err(error) = require_own_device(caller) {
        log_check(caller, "", Instant::now(), "refused");
        return Err(error);
    }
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
    let started = Instant::now();
    let result = run(program, args, envs).await;
    let outcome = if result.get("ok").and_then(Value::as_bool) == Some(true) {
        "works"
    } else {
        "failed"
    };
    log_check(caller, &cut_plain(program), started, outcome);
    Ok(result)
}

async fn run(program: &str, args: &[String], envs: Vec<(String, String)>) -> Value {
    let resolved = crate::platform::live_path::find(program, &[])
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| program.to_string());
    // An empty folder of its own: the agent opens its chat there, so nothing per-folder it writes
    // (trust entries, state) lands in the home folder, and no project's files or MCP settings are
    // read. Removed when the check ends.
    let Ok(cwd) = tempfile::Builder::new()
        .prefix("ghostex-acp-check-")
        .tempdir()
    else {
        return failed("Couldn't make a folder to run the check in.".to_string());
    };
    let mut cmd = tokio::process::Command::new(&resolved);
    cmd.env_clear();
    for key in KEPT_ENV {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd.envs(envs)
        .env("PATH", crate::platform::live_path::value())
        .args(args)
        .current_dir(cwd.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(error) => {
            let program = cut_plain(program);
            return failed(if error.kind() == std::io::ErrorKind::NotFound {
                format!("{program} isn't installed on this computer, or isn't on its PATH.")
            } else {
                format!("{program} didn't start: {error}.")
            });
        }
    };
    let (Some(mut stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        end_group(&mut child).await;
        return failed("The command didn't start.".to_string());
    };
    let stderr_tail = Arc::new(Mutex::new(Vec::<u8>::new()));
    let stderr_task = tokio::spawn(drain_stderr(stderr, stderr_tail.clone()));
    let session_cwd = cwd.path().to_string_lossy().into_owned();
    let talk = async {
        let mut lines = BoundedLines::new(stdout);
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
            json!({ "cwd": session_cwd, "mcpServers": [] }),
        )
        .await?;
        let session = reply(&mut lines, 2).await;
        Ok::<_, String>((init, session))
    };
    let outcome = tokio::time::timeout(CHECK_TIMEOUT, talk).await;
    drop(stdin);
    end_group(&mut child).await;
    // The group is gone, so its pipe closes; a grandchild that left the group keeps it open, so
    // don't wait for it long.
    let _ = tokio::time::timeout(Duration::from_millis(300), stderr_task).await;
    let stderr_text = {
        let tail = stderr_tail.lock().unwrap_or_else(|p| p.into_inner());
        String::from_utf8_lossy(&tail).into_owned()
    };
    let stderr_line = stderr_text
        .lines()
        .map(super::claude_flagged::plain_text)
        .rfind(|line| !line.is_empty())
        .map(|line| cut(&line, 200));
    drop(cwd);
    match outcome {
        Err(_) => failed(
            "It didn't answer within 20 seconds. Check the command starts the agent in ACP mode (often an `acp` argument or an `--acp` flag).".to_string(),
        ),
        Ok(Err(error)) => failed(match stderr_line {
            Some(line) => format!("{error} It said: {line}"),
            None => error,
        }),
        Ok(Ok((init, session))) => summary(&init, session),
    }
}

/// Ends the checked program and everything in its process group (Unix), then reaps it.
async fn end_group(child: &mut tokio::process::Child) {
    #[cfg(unix)]
    if let Some(pid) = child
        .id()
        .map(|pid| pid as libc::pid_t)
        .filter(|pid| *pid > 1)
    {
        // SAFETY: the child was spawned with `process_group(0)` and is not reaped yet, so `-pid`
        // is its own group.
        unsafe {
            let _ = libc::kill(-pid, libc::SIGKILL);
        }
    }
    let _ = child.start_kill();
    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
}

/// Reads stderr to its end, keeping only the last `STDERR_TAIL_BYTES`, so a chatty agent never
/// fills its pipe and stalls before answering.
async fn drain_stderr(mut stderr: tokio::process::ChildStderr, tail: Arc<Mutex<Vec<u8>>>) {
    let mut chunk = [0u8; 8192];
    loop {
        match stderr.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                let mut tail = tail.lock().unwrap_or_else(|p| p.into_inner());
                tail.extend_from_slice(&chunk[..n]);
                if tail.len() > STDERR_TAIL_BYTES {
                    let excess = tail.len() - STDERR_TAIL_BYTES;
                    tail.drain(..excess);
                }
            }
        }
    }
}

/// Stdout split into lines with a cap per line and in all.
struct BoundedLines {
    stdout: tokio::process::ChildStdout,
    buffer: Vec<u8>,
    total: usize,
    done: bool,
}

impl BoundedLines {
    fn new(stdout: tokio::process::ChildStdout) -> Self {
        Self {
            stdout,
            buffer: Vec::new(),
            total: 0,
            done: false,
        }
    }

    /// The next whole line, `Ok(None)` at the end of the output.
    async fn next_line(&mut self) -> Result<Option<String>, String> {
        loop {
            if let Some(end) = self.buffer.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.buffer.drain(..=end).collect();
                return Ok(Some(String::from_utf8_lossy(&line).into_owned()));
            }
            // No ACP answer to `initialize` or `session/new` is this long.
            if self.buffer.len() > MAX_LINE_BYTES {
                return Err("It printed a line too long to read (over 1 MB).".to_string());
            }
            if self.done {
                return Ok(None);
            }
            let mut chunk = [0u8; 8192];
            let n = self
                .stdout
                .read(&mut chunk)
                .await
                .map_err(|_| "It stopped before answering.".to_string())?;
            if n == 0 {
                self.done = true;
                continue;
            }
            self.total += n;
            if self.total > MAX_STDOUT_BYTES {
                return Err("It printed a lot of output and no ACP answer.".to_string());
            }
            self.buffer.extend_from_slice(&chunk[..n]);
        }
    }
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
async fn reply(lines: &mut BoundedLines, id: u64) -> Result<Value, String> {
    loop {
        let Some(line) = lines.next_line().await? else {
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
                .map(|text| cut(&super::claude_flagged::plain_text(text), 200))
                .unwrap_or_else(|| "an error".to_string());
            return Err(format!("It answered with an error: {text}."));
        }
        return Ok(message.get("result").cloned().unwrap_or(Value::Null));
    }
}

/// At most `max` characters, with an ellipsis when cut.
fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let kept: String = text.chars().take(max).collect();
    format!("{}…", kept.trim_end())
}

/// An agent-supplied name as one short line of plain text: no control characters, escape
/// sequences or direction marks, at most `MAX_NAME_CHARS`.
fn cut_plain(raw: &str) -> String {
    let without_direction_marks: String = raw
        .chars()
        .filter(|ch| {
            !matches!(
                ch,
                '\u{200e}' | '\u{200f}' | '\u{061c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
            )
        })
        .collect();
    cut(
        &super::claude_flagged::plain_text(&without_direction_marks),
        MAX_NAME_CHARS,
    )
}

/// The plain names in a list of `{ name | key }` objects, at most `MAX_LISTED`, plus how many
/// there were in all.
fn names(values: Option<&Vec<Value>>, keys: [&str; 2]) -> (Vec<String>, usize) {
    let all: Vec<&str> = values
        .into_iter()
        .flatten()
        .filter_map(|v| v.get(keys[0]).or_else(|| v.get(keys[1])))
        .filter_map(Value::as_str)
        .collect();
    let shown = all
        .iter()
        .take(MAX_LISTED)
        .map(|name| cut_plain(name))
        .filter(|name| !name.is_empty())
        .collect();
    (shown, all.len())
}

fn summary(init: &Value, session: Result<Value, String>) -> Value {
    let name = init
        .pointer("/agentInfo/title")
        .or_else(|| init.pointer("/agentInfo/name"))
        .and_then(Value::as_str)
        .map(cut_plain)
        .filter(|name| !name.is_empty());
    let version = init
        .pointer("/agentInfo/version")
        .and_then(Value::as_str)
        .map(|version| cut(&cut_plain(version), 24))
        .filter(|version| !version.is_empty());
    let who = match (&name, &version) {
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
    let mut model_count = names(
        session
            .pointer("/models/availableModels")
            .and_then(Value::as_array),
        ["name", "modelId"],
    )
    .1;
    let (mut modes, mut mode_count) = names(
        session
            .pointer("/modes/availableModes")
            .and_then(Value::as_array),
        ["name", "id"],
    );
    // Agents that list their choices as config options instead (`configOptions`).
    for option in session
        .get("configOptions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_LISTED)
    {
        let values = names(
            option.get("options").and_then(Value::as_array),
            ["name", "value"],
        );
        match option.get("category").and_then(Value::as_str) {
            Some("model") if model_count == 0 => model_count = values.1,
            Some("mode") if mode_count == 0 => (modes, mode_count) = values,
            _ => {}
        }
    }
    let mut parts = Vec::new();
    match model_count {
        0 => {}
        1 => parts.push("1 model".to_string()),
        n => parts.push(format!("{n} models")),
    }
    if !modes.is_empty() {
        let more = mode_count.saturating_sub(modes.len());
        let mut listed = modes.join(", ");
        if more > 0 {
            listed.push_str(&format!(" and {more} more"));
        }
        parts.push(format!("modes {listed}"));
    }
    let message = if parts.is_empty() {
        format!("{who} works. It answered and opened a chat.")
    } else {
        format!("{who} works: {}.", parts.join(", "))
    };
    json!({
        "ok": true,
        "name": name,
        "models": model_count,
        "modes": modes,
        "message": message,
    })
}
