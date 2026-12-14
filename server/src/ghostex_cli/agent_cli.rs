//! `ghostex agent-cli`: see, install, and update the agent CLIs on this computer.
//! The work happens in gxserver (`agent_cli::endpoint`), the same jobs Settings > Agents and onboarding run.

use crate::ghostex_cli::{
    args::parse_args,
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

const HELP: &str = "Install, update, and check the agent CLIs Ghostex runs.

USAGE
  ghostex agent-cli status [agent-id] [--json]
  ghostex agent-cli install <agent-id> [--method <id>] [--no-wait] [--json]
  ghostex agent-cli update <agent-id> [--no-wait] [--json]
  ghostex agent-cli add-to-path <agent-id> [--json]
  ghostex agent-cli switch-install <agent-id>

  status lists every agent CLI Ghostex knows (installed version, latest version,
  path), or one agent in detail with its install methods. install uses the
  official installer by default (PowerShell on Windows); --method picks another
  listed method such as npm, brew, winget, or mise. update uses the method that
  installed the CLI, or the CLI's own updater (such as copilot update) when
  Ghostex cannot tell. Both wait and print the installer's output unless --no-wait.
  On Linux, update of a CLI the system's package manager installed (pacman, apt,
  dnf) asks for your password with sudo right in this terminal.
  switch-install moves such a CLI to its own installer in your home folder, so
  later updates need no password: it installs the new copy, then removes the
  package with sudo, which asks for your password one last time.
  add-to-path puts an installed CLI's folder on your PATH when its installer did
  not, so new terminals find it.

EXAMPLES
  ghostex agent-cli status
  ghostex agent-cli install claude
  ghostex agent-cli install codex --method npm
  ghostex agent-cli update grok
";

pub(crate) fn run(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let flags = &parsed.flags;
    if flags.contains("help") || flags.contains("h") || parsed.rest.is_empty() {
        print!("{HELP}");
        return Ok(());
    }
    let json_output = flags.contains("json");
    let command = parsed.rest[0].as_str();
    let agent_id = parsed.rest.get(1).map(String::as_str);
    let request = |params: Value| call_gxserver_rpc("/api/agentCliMaintenance", &params, flags);
    if command == "password-update" {
        // Typed by Ghostex into the terminal it opens for an update that needs the password
        // (server/src/agent_cli/password_runs.rs); also takes agent ids.
        return password_update(flags, flags.text("run"), parsed.rest[1..].to_vec());
    }
    if command == "switch-install" {
        // Typed by Ghostex into the terminal Switch opens (server/src/agent_cli/switch_runs.rs),
        // or by hand with an agent id.
        let run = flags.text("run");
        if run.is_none() && agent_id.is_none() {
            return Err(CliError::Other(
                "Usage: ghostex agent-cli switch-install <agent-id>".to_string(),
            ));
        }
        return switch_install(flags, run, agent_id.unwrap_or_default().to_string());
    }
    match (command, agent_id) {
        ("status", None) => {
            let result = request(json!({"action": "list"}))?;
            if json_output {
                print_json(&result);
                return Ok(());
            }
            println!("AGENT\tVERSION\tLATEST\tPATH");
            for state in result["agents"].as_array().into_iter().flatten() {
                let installed = state["executablePath"].as_str();
                let version = match installed {
                    Some(_) => text(state, "version", "installed"),
                    None => "not installed".to_string(),
                };
                let latest = latest_column(state);
                println!(
                    "{}\t{version}\t{latest}\t{}",
                    text(state, "agentId", ""),
                    installed.unwrap_or("-")
                );
            }
        }
        ("status", Some(agent_id)) => {
            let mut state = request(json!({"action": "read", "agentId": agent_id}))?;
            // The CLI's own update check runs in gxserver's background (Hermes's takes about 30 s).
            let deadline = Instant::now() + Duration::from_secs(150);
            while state["updateChecking"] == true && Instant::now() < deadline {
                std::thread::sleep(Duration::from_secs(2));
                state = request(json!({"action": "read", "agentId": agent_id}))?;
            }
            if json_output {
                print_json(&state);
            } else {
                print_state(&state);
            }
        }
        ("install" | "update", Some(agent_id)) => {
            let state = request(json!({"action": "read", "agentId": agent_id}))?;
            let installed = state["executablePath"].is_string();
            if command == "install" && installed {
                return Err(CliError::Other(format!(
                    "{agent_id} is already installed at {}. Use `ghostex agent-cli update {agent_id}`.",
                    text(&state, "executablePath", "")
                )));
            }
            if command == "update" && !installed {
                return Err(CliError::Other(format!(
                    "{agent_id} is not installed. Use `ghostex agent-cli install {agent_id}`."
                )));
            }
            // A CLI the system's package manager installed: the password goes to sudo here.
            if command == "update"
                && flags.text("method").is_none()
                && std::io::IsTerminal::is_terminal(&std::io::stdin())
                && state["systemPackage"]["candidate"].is_string()
                && state["systemPackage"]["refusal"].is_null()
            {
                return password_update(flags, None, vec![agent_id.to_string()]);
            }
            let method_id = match flags.text("method") {
                Some(method) => method,
                None if installed => state["detectedMethodId"]
                    .as_str()
                    .map(str::to_string)
                    .ok_or_else(|| {
                        CliError::Other(format!(
                            "Ghostex cannot tell how {agent_id} at {} was installed, and it has no updater of its own. Update it the way you installed it:\n{}\nOr pass --method <id> and Ghostex runs that command.",
                            text(&state, "executablePath", ""),
                            method_commands(&state)
                        ))
                    })?,
                None => state["methods"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|method| {
                        method["unavailableReason"].is_null()
                            && method["command"]
                                .as_str()
                                .is_some_and(|command| !command.trim().is_empty())
                    })
                    .and_then(|method| method["id"].as_str())
                    .map(str::to_string)
                    .ok_or_else(|| {
                        CliError::Other(format!(
                            "No install method for {agent_id} works on this computer yet ({}).",
                            unavailable_reasons(&state)
                        ))
                    })?,
            };
            let started = request(json!({
                "action": "start",
                "agentId": agent_id,
                "operation": command,
                "methodId": method_id,
            }))?;
            if flags.contains("no-wait") {
                if json_output {
                    print_json(&started);
                } else {
                    println!("Started: {}", text(&started["job"], "command", ""));
                }
                return Ok(());
            }
            let job_id = started["job"]["id"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            if !json_output {
                println!("> {}", text(&started["job"], "command", ""));
            }
            let mut printed = 0;
            let deadline = Instant::now() + Duration::from_secs(20 * 60);
            let finished = loop {
                std::thread::sleep(Duration::from_millis(1000));
                let state = request(json!({"action": "read", "agentId": agent_id}))?;
                let job = &state["job"];
                if job["id"].as_str() != Some(job_id.as_str()) {
                    return Err(CliError::Other(
                        "The install job disappeared; check `ghostex agent-cli status`.".into(),
                    ));
                }
                let output = job["output"].as_str().unwrap_or_default();
                if !json_output && output.len() > printed {
                    let start = (printed..=output.len())
                        .find(|index| output.is_char_boundary(*index))
                        .unwrap_or(output.len());
                    print!("{}", &output[start..]);
                    printed = output.len();
                }
                if matches!(job["status"].as_str(), Some("succeeded" | "failed"))
                    || Instant::now() > deadline
                {
                    break state;
                }
            };
            if json_output {
                print_json(&finished);
            } else {
                println!();
                print_state(&finished);
            }
            if let Some(notice) = finished["job"]["notice"].as_str() {
                if !json_output {
                    println!("Note: {notice}");
                }
            }
            if finished["job"]["status"] != "succeeded" {
                return Err(CliError::Other(text(
                    &finished["job"],
                    "error",
                    "The CLI operation did not finish.",
                )));
            }
        }
        ("add-to-path", Some(agent_id)) => {
            let state = request(json!({"action": "addToPath", "agentId": agent_id}))?;
            if json_output {
                print_json(&state);
            } else {
                print_state(&state);
            }
        }
        _ => {
            return Err(CliError::Other(format!(
                "Unknown agent-cli command.\n\n{HELP}"
            )));
        }
    }
    Ok(())
}

const GREEN: &str = "\x1b[32m";
const RED: &str = "\x1b[31m";
const DIM: &str = "\x1b[2m";
const BOLD: &str = "\x1b[1m";
const RESET: &str = "\x1b[0m";

/// Runs an agent update that needs the password in this terminal: gxserver gives the steps (read
/// again from the package manager now), `sudo -v` asks for the password, then the package manager
/// runs with sudo, and gxserver checks the versions. A failure waits for Enter to try again; Ctrl+C
/// or closing the terminal stops it, and the rows in Ghostex go back to Update.
fn password_update(
    flags: &crate::ghostex_cli::args::Flags,
    mut run: Option<String>,
    agent_ids: Vec<String>,
) -> CliResult<()> {
    let request = |params: Value| call_gxserver_rpc("/api/agentCliMaintenance", &params, flags);
    loop {
        println!("{DIM}Checking for the newest versions…{RESET}");
        let started = match request(json!({
            "action": "passwordRunStart",
            "run": run,
            "agentIds": agent_ids,
            "pid": std::process::id(),
        })) {
            Ok(started) => started,
            Err(error) => {
                println!("{RED}{}{RESET}", error);
                return Ok(());
            }
        };
        run = started["run"].as_str().map(str::to_string);
        let run_id = run.clone().unwrap_or_default();
        for line in started["lines"].as_array().into_iter().flatten() {
            println!("{}", line.as_str().unwrap_or_default());
        }
        if let Some(failed) = started["failed"].as_str() {
            println!("{RED}{failed}{RESET}");
            if !try_again() {
                return Ok(());
            }
            continue;
        }
        let steps = started["steps"].as_array().cloned().unwrap_or_default();
        if steps.is_empty() {
            println!("{GREEN}Nothing to install.{RESET}");
            return Ok(());
        }
        for step in &steps {
            println!("{}", step["summary"].as_str().unwrap_or_default());
            println!(
                "{DIM}${RESET} {}",
                step["shown"].as_str().unwrap_or_default()
            );
        }
        print_password_hint(&argv_of(&started["validate"]));
        let code = run_program(&argv_of(&started["validate"]), None);
        if code != 0 {
            let ended = request(json!({
                "action": "passwordRunEnded", "run": run_id, "step": "password", "code": code,
            }))?;
            println!(
                "{RED}{}{RESET}",
                ended["message"].as_str().unwrap_or_default()
            );
            if !try_again() {
                return Ok(());
            }
            continue;
        }
        request(json!({ "action": "passwordRunUpdating", "run": run_id }))?;
        let output = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let mut code = 0;
        for step in &steps {
            code = run_program(&argv_of(&step["argv"]), Some(output.clone()));
            if code != 0 {
                break;
            }
        }
        let output = output.lock().map(|text| text.clone()).unwrap_or_default();
        let ended = request(json!({
            "action": "passwordRunEnded",
            "run": run_id,
            "step": "install",
            "code": code,
            "output": output,
        }))?;
        let message = ended["message"].as_str().unwrap_or_default();
        if ended["ok"] == true {
            println!("{GREEN}{message}{RESET}");
            if ended["closing"] == true {
                println!("{DIM}Closing in 3 seconds…{RESET}");
            }
            return Ok(());
        }
        println!("{RED}{message}{RESET}");
        if !try_again() {
            return Ok(());
        }
    }
}

/// Switches an agent CLI the package manager installed to its own installer in this terminal:
/// gxserver gives the steps, the agent's installer puts the new copy in first (no password), then
/// `sudo -v` asks for the password and the package manager removes its copy. A failure waits for
/// Enter to try again; closing the terminal stops it, and the new copy stays.
fn switch_install(
    flags: &crate::ghostex_cli::args::Flags,
    mut run: Option<String>,
    agent_id: String,
) -> CliResult<()> {
    let request = |params: Value| call_gxserver_rpc("/api/agentCliMaintenance", &params, flags);
    loop {
        let started = match request(json!({
            "action": "switchRunStart",
            "run": run,
            "agentId": agent_id,
            "pid": std::process::id(),
        })) {
            Ok(started) => started,
            Err(error) => {
                println!("{RED}{}{RESET}", error);
                return Ok(());
            }
        };
        run = started["run"].as_str().map(str::to_string);
        let run_id = run.clone().unwrap_or_default();
        if let Some(done) = started["done"].as_str() {
            println!("{GREEN}{done}{RESET}");
            return Ok(());
        }
        if let Some(failed) = started["failed"].as_str() {
            println!("{RED}{failed}{RESET}");
            if !try_again() {
                return Ok(());
            }
            continue;
        }
        if let Some(install) = started["install"].as_object() {
            let command = install
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or_default();
            println!(
                "{}",
                install
                    .get("summary")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            );
            println!("{DIM}${RESET} {command}");
            let mut shell = std::process::Command::new("/bin/sh");
            shell.arg("-c").arg(command);
            for (key, value) in install
                .get("env")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
            {
                if let Some(value) = value.as_str() {
                    shell.env(key, value);
                }
            }
            let code = shell
                .status()
                .ok()
                .and_then(|status| status.code())
                .map_or(-1, i64::from);
            let installed = request(json!({
                "action": "switchRunInstalled", "run": run_id, "code": code,
            }))?;
            let message = installed["message"].as_str().unwrap_or_default();
            if installed["ok"] != true {
                println!("{RED}{message}{RESET}");
                if !try_again() {
                    return Ok(());
                }
                continue;
            }
            println!("{GREEN}{message}{RESET}");
        }
        let remove = &started["remove"];
        println!("{}", remove["summary"].as_str().unwrap_or_default());
        println!(
            "{DIM}${RESET} {}",
            remove["shown"].as_str().unwrap_or_default()
        );
        print_password_hint(&argv_of(&started["validate"]));
        let code = run_program(&argv_of(&started["validate"]), None);
        if code != 0 {
            let ended = request(json!({
                "action": "switchRunEnded", "run": run_id, "step": "password", "code": code,
            }))?;
            println!(
                "{RED}{}{RESET}",
                ended["message"].as_str().unwrap_or_default()
            );
            if !try_again() {
                return Ok(());
            }
            continue;
        }
        let output = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let code = run_program(&argv_of(&remove["argv"]), Some(output.clone()));
        let output = output.lock().map(|text| text.clone()).unwrap_or_default();
        let ended = request(json!({
            "action": "switchRunEnded",
            "run": run_id,
            "step": "remove",
            "code": code,
            "output": output,
        }))?;
        let message = ended["message"].as_str().unwrap_or_default();
        if ended["ok"] == true {
            println!("{GREEN}{message}{RESET}");
            if ended["closing"] == true {
                println!("{DIM}Closing in 3 seconds…{RESET}");
            }
            return Ok(());
        }
        println!("{RED}{message}{RESET}");
        if !try_again() {
            return Ok(());
        }
    }
}

fn argv_of(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// Said right before sudo asks: many people don't know a Linux password stays hidden as it is typed.
/// Nothing is said when sudo still remembers the password and won't ask.
fn print_password_hint(validate: &[String]) {
    let remembered = validate.first().is_some_and(|sudo| {
        std::process::Command::new(sudo)
            .args(["-n", "-v"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    });
    if remembered {
        return;
    }
    println!(
        "{BOLD}Type your computer password below and press Enter.{RESET} {DIM}Nothing shows while you type; that's normal.{RESET}"
    );
}

/// "Press Enter to try again."; `false` when the input ended.
fn try_again() -> bool {
    println!("{DIM}Press Enter to try again.{RESET}");
    let mut line = String::new();
    matches!(std::io::stdin().read_line(&mut line), Ok(read) if read > 0)
}

/// Runs `argv` in this terminal (sudo asks for the password on it) and returns its exit code;
/// with `keep`, its output is shown as it comes and its last part kept for gxserver's reason.
fn run_program(argv: &[String], keep: Option<std::sync::Arc<std::sync::Mutex<String>>>) -> i64 {
    use std::io::{Read as _, Write as _};
    let Some((program, args)) = argv.split_first() else {
        return -1;
    };
    let mut command = std::process::Command::new(program);
    command.args(args);
    let Some(keep) = keep else {
        return command
            .status()
            .ok()
            .and_then(|status| status.code())
            .map_or(-1, i64::from);
    };
    command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let Ok(mut child) = command.spawn() else {
        return -1;
    };
    let readers: Vec<_> = [
        child
            .stdout
            .take()
            .map(|out| (Box::new(out) as Box<dyn std::io::Read + Send>, false)),
        child
            .stderr
            .take()
            .map(|err| (Box::new(err) as Box<dyn std::io::Read + Send>, true)),
    ]
    .into_iter()
    .flatten()
    .map(|(mut stream, is_err)| {
        let keep = keep.clone();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            while let Ok(read) = stream.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                if is_err {
                    let _ = std::io::stderr().write_all(&buffer[..read]);
                } else {
                    let mut out = std::io::stdout();
                    let _ = out.write_all(&buffer[..read]);
                    let _ = out.flush();
                }
                let mut kept = keep.lock().unwrap_or_else(|e| e.into_inner());
                kept.push_str(&String::from_utf8_lossy(&buffer[..read]));
                if kept.len() > 16 * 1024 {
                    let mut start = kept.len() - 16 * 1024;
                    while !kept.is_char_boundary(start) {
                        start += 1;
                    }
                    kept.drain(..start);
                }
            }
        })
    })
    .collect();
    let code = child
        .wait()
        .ok()
        .and_then(|status| status.code())
        .map_or(-1, i64::from);
    for reader in readers {
        let _ = reader.join();
    }
    code
}

fn print_state(state: &Value) {
    println!("Agent: {}", text(state, "agentId", ""));
    match state["executablePath"].as_str() {
        Some(path) => {
            println!("Installed: {path}");
            println!("Version: {}", text(state, "version", "unknown"));
            if let Some(latest) = state["latestVersion"].as_str() {
                let note = if state["updateAvailable"] == true {
                    " (update available)"
                } else {
                    ""
                };
                println!("Latest: {latest}{note}");
            }
            if let Some(summary) = state["updateSummary"].as_str() {
                println!("Update check: {summary}");
            } else if state["updateChecking"] == true {
                println!("Update check: still running");
            } else if state["updateAvailable"] == false && state["latestVersion"].is_null() {
                println!("Update check: up to date");
            }
            if let Some(held) = state["updateHeldBack"].as_str() {
                println!("Held back: {held}");
            }
            if let Some(note) = state["updateNote"].as_str() {
                println!("Note: {note}");
            }
            match state["detectedMethodId"].as_str() {
                Some("self") => println!(
                    "Updates with: its own updater ({})",
                    state["methods"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|method| method["id"] == "self")
                        .and_then(|method| method["command"].as_str())
                        .unwrap_or_default()
                ),
                Some(method) => println!("Installed with: {method}"),
                None => {}
            }
            if let Some(directory) = state["pathDirectory"].as_str() {
                println!(
                    "Not on PATH: {directory} (run `ghostex agent-cli add-to-path {}`)",
                    text(state, "agentId", "")
                );
            }
            if let Some(error) = state["versionError"].as_str() {
                println!("Version check failed: {error}");
            }
        }
        None => println!("Installed: no"),
    }
    for method in state["methods"].as_array().into_iter().flatten() {
        let reason = method["unavailableReason"]
            .as_str()
            .map(|reason| format!("  [{reason}]"))
            .unwrap_or_default();
        println!(
            "Method {}: {}{reason}",
            text(method, "id", ""),
            text(method, "command", "")
        );
    }
}

fn method_commands(state: &Value) -> String {
    state["methods"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|method| {
            Some(format!(
                "  {}: {}",
                method["id"].as_str()?,
                method["command"].as_str()?
            ))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn latest_column(state: &Value) -> String {
    if state["updateHeldBack"].is_string() {
        return format!(
            "{} (held back by mise)",
            text(state, "latestVersion", "newer")
        );
    }
    if state["updateChecking"] == true {
        return "checking".into();
    }
    match state["updateAvailable"].as_bool() {
        Some(true) => match state["latestVersion"].as_str() {
            Some(latest) if state["updateInstallable"].is_string() => format!(
                "{latest} (mise installs {} now)",
                text(state, "updateInstallable", "")
            ),
            Some(latest) => format!("{latest} (update available)"),
            None => "update available".into(),
        },
        Some(false) if state["latestVersion"].is_null() => "up to date".into(),
        _ => text(state, "latestVersion", "-"),
    }
}

fn unavailable_reasons(state: &Value) -> String {
    state["methods"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|method| method["unavailableReason"].as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

fn text(value: &Value, key: &str, fallback: &str) -> String {
    value[key]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| fallback.to_string())
}
