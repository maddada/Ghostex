//! The model lineups gxserver reads from the Antigravity, Codex and Grok CLIs themselves, which
//! take those agents' place in the catalog it serves (`agent_model_catalog.rs`).
//!
//! CDXC:AgentProviders 2026-10-17 WHY:
//! Each CLI prints its own lineup in its own shape. `agy models` prints `<id>\t<label>` with the
//! effort flattened into both (`gemini-4-argon-medium`, `Gemini 4 Argon (Medium)`); a model
//! listed once is a whole id with no effort slider (`gpt-oss-120b-medium`). `codex debug models`
//! prints its built-in catalog as JSON, where `visibility: "hide"` marks internal models its
//! `/model` never lists. Grok's is below
//! `grok_lineup`. Every lineup is keyed by
//! the model part and carries the picker row text Ghostex types, so screen detection and the
//! picker drivers read it exactly as they read the published file.
//! SEE-ALSO: packages/gx-chat-core/src/menus/catalog.rs (the `legacyRule` these lineups set).

use std::{
    io::Read,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::{json, Value};

/// The agents whose lineup comes from their CLI. Claude Code also reads the CLI's
/// `/model` picker (`agent_model_pickers.rs`).
pub(crate) const RUNTIME_AGENTS: [&str; 5] = ["antigravity", "claude", "codex", "grok", "opencode"];

/// The agents whose lineup gxserver's background pass reads again on a timer.
///
/// CDXC:AgentProviders 2026-11-27 DECISION:
/// User (Q5210, "Once per version"): Antigravity is not on the timer. `agy models` asks Google on
/// the user's account, and the pass ran it at boot, every 10 minutes and every 2 minutes while it
/// failed (Fable review, finding 1). It is read once per new agy version and when the user clicks
/// Fetch latest models; a read that fails waits for the next version or a Fetch
/// (`agent_model_catalog::read_antigravity_lineup_once_per_version`).
pub(crate) const TIMED_AGENTS: [&str; 4] = ["claude", "codex", "grok", "opencode"];
const READ_TIMEOUT: Duration = Duration::from_secs(45);
/// Every effort the three CLIs name, lowest first.
const EFFORT_RANK: [&str; 8] = [
    "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];

/// CDXC:AgentProviders 2026-11-13 DECISION:
/// User (Q2984): GPT-5.6 Terra (Codex) and Opus 5 and Sonnet 5 (Cursor), kept out since 2026-10-17, are listed again, under Legacy models, so the menu matches the CLI's own /model row for row. Nothing is excluded any more.

fn rank(effort: &str) -> usize {
    EFFORT_RANK
        .iter()
        .position(|known| *known == effort)
        .unwrap_or(EFFORT_RANK.len())
}

fn ranked(mut efforts: Vec<String>) -> Vec<String> {
    efforts.sort_by_key(|effort| rank(effort));
    efforts.dedup();
    efforts
}

/// What one read of a CLI's lineup answered.
pub(crate) struct LineupRead {
    /// The lineup as a catalog agent entry; `None` while the CLI is missing, logged out, or prints
    /// no model.
    pub(crate) entry: Option<Value>,
    /// Whether the CLI was asked for its list, rather than its cached picker read used.
    pub(crate) asked: bool,
    /// Why Claude Code's picker could not be read.
    pub(crate) failure: Option<crate::agent_model_pickers::PickerFailure>,
}

/// Claude Code's lineup from the picker of the installed `cli`. `cache_dir` keeps the picker reads
/// (one per CLI version); `fresh` reads the picker again even so (the model picker opening, or its
/// Fetch latest models).
pub(crate) fn read_claude_lineup(
    cli: &crate::agent_model_pickers::InstalledCli,
    cache_dir: &std::path::Path,
    fresh: bool,
) -> LineupRead {
    let read = crate::agent_model_pickers::picker_rows("claude", cli, cache_dir, fresh);
    LineupRead {
        entry: read.rows.and_then(|rows| {
            let published = crate::agent_model_catalog::published_agent("claude")?;
            crate::agent_model_pickers::claude_lineup(&rows, &published)
        }),
        asked: read.opened,
        failure: read.failure,
    }
}

/// Asks an agent's CLI for its lineup with its own list command (every agent but Claude Code).
pub(crate) fn read_lineup(agent: &str) -> LineupRead {
    LineupRead {
        entry: printed_lineup(agent),
        asked: true,
        failure: None,
    }
}

fn printed_lineup(agent: &str) -> Option<Value> {
    if agent == "opencode" {
        return opencode_lineup();
    }
    let home = crate::resume_lookup::home_dir();
    let (command, args): (&str, &[&str]) = match agent {
        "antigravity" => ("agy", &["models"]),
        "codex" => ("codex", &["debug", "models"]),
        "grok" => ("grok", &["models"]),
        _ => return None,
    };
    let program = crate::agent_hooks::probing::resolve_probe_command(command, &home)?;
    let process = lineup_command(agent, program, args, &home);
    let output = run_to_end(process)?;
    let entry = match agent {
        "antigravity" => antigravity_lineup(&output),
        "codex" => codex_lineup(&output),
        "grok" => grok_lineup(&output, &home),
        _ => return None,
    }?;
    entry
        .get("models")
        .and_then(Value::as_array)
        .is_some_and(|models| !models.is_empty())
        .then_some(entry)
}

/// What `agy --version` prints on this computer (the switch that keeps agy from spawning its
/// updater on), `None` when agy is missing or doesn't answer within 5 s. A local read: it asks no
/// server.
pub(crate) fn agy_version(home: &std::path::Path) -> Option<String> {
    let executable = crate::accounts::helpers::probe_executable(home, "agy")?;
    let mut command = crate::platform::process::background_command(executable);
    command.arg("--version").current_dir(home);
    let (key, value) = crate::agent_hooks::probing::AGY_BACKGROUND_AUTO_UPDATE_OFF;
    command.env(key, value);
    crate::agent_hooks::probing::run_command_stdout_with_timeout(command, Duration::from_secs(5))
}

/// The lineup read's command. `agy` also gets the switch that keeps it from spawning its updater
/// (see `AGY_BACKGROUND_AUTO_UPDATE_OFF`).
fn lineup_command(
    agent: &str,
    program: impl AsRef<std::ffi::OsStr>,
    args: &[&str],
    home: &std::path::Path,
) -> Command {
    let mut process = Command::new(program);
    process
        .args(args)
        .current_dir(home)
        .env(
            "PATH",
            crate::agent_hooks::probing::normalize_gxserver_process_path(
                std::env::var("PATH").ok().as_deref(),
                home,
            ),
        )
        .env("NO_COLOR", "1");
    if agent == "antigravity" {
        let (key, value) = crate::agent_hooks::probing::AGY_BACKGROUND_AUTO_UPDATE_OFF;
        process.env(key, value);
    }
    process
}

/// CDXC:AgentProviders 2026-11-02 WHY:
/// The model pill's OpenCode tab lists what OpenCode itself lists (issue #390), which depends on the providers and keys set up on that computer (about 400 models with OpenRouter). OpenCode 2's `/api/model` answers it; its background service is asked when it is running, so nothing starts. Otherwise `opencode api --standalone` answers from a private server that exits with the command, so reading the lineup never leaves an OpenCode service running, and no OpenCode 2 installed means no read at all. Both read the home folder's configuration; a thread running OpenCode replaces it with its own folder's lineup (`session_chat_opencode::model_catalog`).
fn opencode_lineup() -> Option<Value> {
    let home = crate::resume_lookup::home_dir();
    let response = opencode_get(&home, "/api/model")?;
    // The model OpenCode starts a session on, so a new chat starts there too (issue #1165).
    let default = opencode_get(&home, "/api/model/default");
    // Provider names are only read when two providers list a model under one name (issue #482).
    crate::session_chat_opencode::lineup_entry(&response, default.as_ref(), || {
        opencode_get(&home, "/api/provider")
    })
    .filter(|entry| {
        entry["models"]
            .as_array()
            .is_some_and(|models| !models.is_empty())
    })
}

/// One `GET` of OpenCode 2's API for the home folder: its running service, else a standalone one.
fn opencode_get(home: &std::path::Path, path: &str) -> Option<Value> {
    opencode_service_get(home, path).or_else(|| {
        let program = crate::agent_cli::opencode::opencode2_program(home)?;
        let mut process = Command::new(program);
        process
            .args(["api", "--standalone", "GET", path])
            .current_dir(home)
            .env(
                "PATH",
                crate::agent_hooks::probing::normalize_gxserver_process_path(
                    std::env::var("PATH").ok().as_deref(),
                    home,
                ),
            )
            // The Ghostex plugin only reports for a terminal Ghostex started.
            .env_remove("GHOSTEX_SESSION_ID")
            .env("NO_COLOR", "1");
        serde_json::from_str(&run_to_end(process)?).ok()
    })
}

fn opencode_service_get(home: &std::path::Path, path: &str) -> Option<Value> {
    let client = crate::session_chat_opencode::Client::discover().ok()?;
    let encoded: String =
        url::form_urlencoded::byte_serialize(home.to_string_lossy().as_bytes()).collect();
    client
        .request("GET", &format!("{path}?directory={encoded}"), None)
        .ok()
}

/// Runs a command to its end and returns its stdout. Codex prints about half a megabyte, so the
/// output is drained while the process runs rather than after it exits.
fn run_to_end(mut command: Command) -> Option<String> {
    crate::platform::process::NoConsoleWindow::no_console_window(&mut command)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        text
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < READ_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(50))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let text = reader.join().ok()?;
    status.success().then_some(text)
}

fn agent_entry(name: &str, fast_mode: Value, models: Vec<Value>) -> Value {
    let efforts = ranked(
        models
            .iter()
            .filter_map(|model| model.get("efforts").and_then(Value::as_array))
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
    );
    json!({
        "name": name,
        "efforts": efforts,
        "fastMode": fast_mode,
        "legacyRule": "newestPerFamily",
        "models": models,
    })
}

/// `agy models`. Antigravity's `/model` picker preselects Medium on every effort slider.
fn antigravity_lineup(output: &str) -> Option<Value> {
    // (model id, label without the effort, [(effort, whole id, whole label)])
    let mut models: Vec<(String, String, Vec<(Option<&str>, String, String)>)> = Vec::new();
    for line in output.lines() {
        let Some((id, label)) = line.split_once('\t') else {
            continue;
        };
        let (id, label) = (id.trim(), label.trim());
        if id.is_empty() || label.is_empty() {
            continue;
        }
        // Gemini 4 Hydrogen adds `-xhigh`, labelled "(XHigh)" (Antigravity 1.5.6).
        let split = ["low", "medium", "high", "xhigh"]
            .into_iter()
            .find_map(|effort| {
                let base = id.strip_suffix(&format!("-{effort}"))?;
                let title = if effort == "xhigh" {
                    "XHigh".to_string()
                } else {
                    format!("{}{}", effort[..1].to_uppercase(), &effort[1..])
                };
                let name = label.strip_suffix(&format!(" ({title})"))?;
                Some((base, name, effort))
            });
        let (base, name, effort) = split.map_or((id, label, None), |(base, name, effort)| {
            (base, name, Some(effort))
        });
        let variant = (effort, id.to_string(), label.to_string());
        match models.iter_mut().find(|(model, _, _)| *model == base) {
            Some((_, _, variants)) => variants.push(variant),
            None => models.push((base.to_string(), name.to_string(), vec![variant])),
        }
    }
    let rows = models
        .into_iter()
        .map(|(base, name, variants)| match variants.as_slice() {
            [(effort, id, label)] => {
                let mut row = json!({
                    "value": id,
                    "label": name,
                    "pickerLabel": label,
                    "efforts": [],
                    "fastMode": false,
                });
                if let Some(effort) = effort {
                    row["description"] = json!(format!(
                        "{}{} reasoning",
                        effort[..1].to_uppercase(),
                        &effort[1..]
                    ));
                }
                row
            }
            _ => {
                let efforts = ranked(
                    variants
                        .iter()
                        .filter_map(|(effort, _, _)| effort.map(str::to_string))
                        .collect(),
                );
                let mut row = json!({
                    "value": base,
                    "label": name,
                    "pickerLabel": name,
                    "efforts": efforts,
                    "fastMode": false,
                });
                if efforts.iter().any(|effort| effort == "medium") {
                    row["defaultEffort"] = json!("medium");
                }
                row
            }
        })
        .collect();
    Some(agent_entry(
        "Antigravity",
        json!({ "available": false }),
        rows,
    ))
}

/// `codex debug models`: the models its `/model` lists, in its own order.
fn codex_lineup(output: &str) -> Option<Value> {
    let document: Value = serde_json::from_str(output.get(output.find('{')?..)?).ok()?;
    let mut listed: Vec<&Value> = document
        .get("models")?
        .as_array()?
        .iter()
        .filter(|model| model.get("visibility").and_then(Value::as_str) == Some("list"))
        .collect();
    listed.sort_by_key(|model| {
        model
            .get("priority")
            .and_then(Value::as_i64)
            .unwrap_or(i64::MAX)
    });
    let mut rows: Vec<Value> = listed
        .into_iter()
        .filter_map(|model| {
            let value = model.get("slug")?.as_str()?;
            let efforts: Vec<String> = model
                .get("supported_reasoning_levels")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|level| level.get("effort").and_then(Value::as_str))
                .map(str::to_string)
                .collect();
            let fast = model
                .get("additional_speed_tiers")
                .and_then(Value::as_array)
                .is_some_and(|tiers| tiers.iter().any(|tier| tier.as_str() == Some("fast")));
            let mut row = json!({
                "value": value,
                "label": model
                    .get("display_name")
                    .and_then(Value::as_str)
                    .unwrap_or(value)
                    .replace('-', " "),
                "efforts": efforts,
                "fastMode": fast,
            });
            if let Some(description) = model.get("description").and_then(Value::as_str) {
                row["description"] = json!(description);
            }
            if let Some(effort) = model
                .get("default_reasoning_level")
                .and_then(Value::as_str)
                .filter(|effort| efforts.iter().any(|known| known == effort))
            {
                row["defaultEffort"] = json!(effort);
            }
            Some(row)
        })
        .collect();
    // Codex starts on the first model its picker lists.
    if let Some(first) = rows.first_mut() {
        first["default"] = json!(true);
    }
    Some(agent_entry(
        "Codex",
        json!({ "available": true, "command": "/fast", "scope": "default" }),
        rows,
    ))
}

/// CDXC:AgentProviders 2026-10-17 WHY:
/// `grok models` (1.0.62) prints only the ids its `/model` offers, in its order, and marks the default (`* grok-4.6 (default)`). The names, descriptions and reasoning levels of those ids are in `~/.grok/models_cache.json`, which that command refreshes from the server first; only each model's `info` is read from it (the file also holds credentials). An id the file does not describe is named from the id and offered Grok's four levels.
fn grok_lineup(output: &str, home: &std::path::Path) -> Option<Value> {
    let cache: Value = std::fs::read_to_string(home.join(".grok/models_cache.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    let info = |id: &str| -> Option<&Value> {
        let models = cache.get("models")?;
        models
            .get(id)
            .or_else(|| {
                models
                    .as_object()?
                    .values()
                    .find(|model| model.pointer("/info/id").and_then(Value::as_str) == Some(id))
            })?
            .get("info")
    };
    let rows = output
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let rest = line
                .strip_prefix("- ")
                .or_else(|| line.strip_prefix("* "))?;
            let (id, default) = match rest.strip_suffix("(default)") {
                Some(id) => (id.trim(), true),
                None => (rest.trim(), false),
            };
            if id.is_empty() || id.contains(char::is_whitespace) {
                return None;
            }
            let info = info(id);
            if info
                .and_then(|info| info.get("hidden"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                return None;
            }
            let label = info
                .and_then(|info| info.get("name"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| {
                    let (base, fast) = id
                        .strip_suffix("-build-fast")
                        .map_or((id, ""), |base| (base, " Fast"));
                    let mut name = base.replace('-', " ");
                    if let Some(first) = name.get_mut(..1) {
                        first.make_ascii_uppercase();
                    }
                    format!("{name}{fast}")
                });
            let levels = info
                .and_then(|info| info.get("reasoning_efforts"))
                .and_then(Value::as_array);
            let efforts = match levels {
                Some(levels) => ranked(
                    levels
                        .iter()
                        .filter_map(|level| level.get("value").and_then(Value::as_str))
                        .map(str::to_string)
                        .collect(),
                ),
                None => ["low", "medium", "high", "xhigh"]
                    .map(str::to_string)
                    .to_vec(),
            };
            let default_effort = levels
                .into_iter()
                .flatten()
                .find(|level| level.get("default").and_then(Value::as_bool) == Some(true))
                .and_then(|level| level.get("value").and_then(Value::as_str))
                .or_else(|| {
                    info.and_then(|info| info.get("reasoning_effort"))
                        .and_then(Value::as_str)
                })
                .filter(|effort| efforts.iter().any(|known| known == effort));
            let mut row = json!({
                "value": id,
                "label": label,
                "pickerLabel": label,
                "efforts": efforts,
                "fastMode": false,
            });
            if let Some(description) = info
                .and_then(|info| info.get("description"))
                .and_then(Value::as_str)
            {
                row["description"] = json!(description);
            }
            if let Some(effort) = default_effort {
                row["defaultEffort"] = json!(effort);
            }
            if default {
                row["default"] = json!(true);
            }
            Some(row)
        })
        .collect();
    Some(agent_entry(
        "Grok Build",
        json!({ "available": false }),
        rows,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_of(command: &Command, key: &str) -> Option<String> {
        command
            .get_envs()
            .find(|(name, _)| *name == key)
            .and_then(|(_, value)| value)
            .map(|value| value.to_string_lossy().into_owned())
    }

    #[test]
    fn the_antigravity_lineup_probe_turns_agy_auto_update_off() {
        let home = std::env::temp_dir();
        let agy = lineup_command("antigravity", "agy", &["models"], &home);
        assert_eq!(
            env_of(&agy, "AGY_CLI_DISABLE_AUTO_UPDATE").as_deref(),
            Some("true")
        );
        let codex = lineup_command("codex", "codex", &["debug", "models"], &home);
        assert_eq!(env_of(&codex, "AGY_CLI_DISABLE_AUTO_UPDATE"), None);
    }
}
