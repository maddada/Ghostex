//! Reads an agent CLI's own `/model` picker in a hidden terminal, for the CLIs whose list command
//! is missing or does not match what the picker shows (Claude Code).
//!
//! CDXC:AgentProviders 2026-11-27 DECISION:
//! User (Q5210, "Once per version"): Antigravity's `/model` picker is no longer read. The read
//! started a real agy session in a hidden terminal (and left a chat in the user's agy history);
//! Ghostex now runs agy outside ACP for its model list only as one `agy models` per new agy
//! version or Fetch latest models (agent_model_lineups.rs).
//!
//! CDXC:AgentProviders 2026-11-13 DECISION:
//! User (Q2981, Q2983, Q2985, Q2986 on the live model lists page): Claude Code's model list is read
//! from its `/model` picker; every installed, signed-in CLI is read; Antigravity lists Gemini
//! 4 Carbon, which its picker shows and `agy models` leaves out. A picker only changes with a new CLI
//! version (or a login), so it is read once per version and kept in gxserver's cache folder; a CLI
//! that is missing, signed out or does not reach its picker reads nothing, and the published catalog
//! (or the list command alone) stays in effect. The read starts the CLI in a scratch folder of
//! gxserver's own, opens `/model`, reads the rows and leaves with Escape, so nothing is selected or
//! saved; Claude runs with its hooks off so the read never reaches Ghostex as a session.
//! SEE-ALSO: server/src/agent_model_lineups.rs (the lineups these rows order and complete),
//! docs/important/agent-model-catalog.md (how the same pickers are read by hand).

use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, PtySize};
use serde_json::{json, Value};

use crate::accounts::setup_terminal::LoginTerminal;

const ROWS: u16 = 60;
const COLS: u16 = 160;
/// The longest a whole read may take, start to Escape.
const READ_LIMIT: Duration = Duration::from_secs(90);
const DOWN: &[u8] = b"\x1b[B";
const UP: &[u8] = b"\x1b[A";
pub(crate) const ENTER: &[u8] = b"\r";
pub(crate) const ESCAPE: &[u8] = b"\x1b";

/// One row of a picker, in the picker's order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PickerRow {
    /// The row's text as the picker draws it ("Opus 4.8", "Claude Opus 5.5").
    pub label: String,
    pub description: Option<String>,
    /// Listed under the picker's own "More models" (Claude Code).
    pub more: bool,
    /// `Some(false)` when the picker says the model takes no effort.
    pub effort: Option<bool>,
    /// The picker's default row points at this model.
    pub default: bool,
}

impl PickerRow {
    fn to_json(&self) -> Value {
        json!({
            "label": self.label,
            "description": self.description,
            "more": self.more,
            "effort": self.effort,
            "default": self.default,
        })
    }

    fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            label: value.get("label")?.as_str()?.to_string(),
            description: value
                .get("description")
                .and_then(Value::as_str)
                .map(str::to_string),
            more: value.get("more").and_then(Value::as_bool).unwrap_or(false),
            effort: value.get("effort").and_then(Value::as_bool),
            default: value
                .get("default")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    }
}

/// The CLI each picker read starts, by agent.
fn program_name(agent: &str) -> Option<&'static str> {
    match agent {
        "claude" => Some("claude"),
        _ => None,
    }
}

/// Why a CLI's picker could not be read, for the log (`agent_model_reads.rs`) and for a client that
/// asked for the read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PickerFailure {
    NotInstalled,
    VersionUnreadable,
    NoScratchFolder,
    CouldNotStart,
    /// The CLI ended before its picker opened.
    Exited,
    /// Still asking whether to trust the scratch folder when the time ran out.
    TrustPrompt,
    SignedOut,
    /// No input box within [`READ_LIMIT`].
    TimedOut,
    /// `/model` was typed and "Select model" never showed.
    NoSelectModel,
    /// The picker opened and no row in it could be read.
    NoRows,
}

impl PickerFailure {
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::NotInstalled => "notInstalled",
            Self::VersionUnreadable => "versionUnreadable",
            Self::NoScratchFolder => "noScratchFolder",
            Self::CouldNotStart => "couldNotStart",
            Self::Exited => "exited",
            Self::TrustPrompt => "trustPrompt",
            Self::SignedOut => "signedOut",
            Self::TimedOut => "timedOut",
            Self::NoSelectModel => "noSelectModel",
            Self::NoRows => "noRows",
        }
    }
}

/// An installed CLI and its `--version` line.
pub(crate) struct InstalledCli {
    program: String,
    pub(crate) version: String,
}

pub(crate) fn installed_cli(agent: &str, home: &Path) -> Result<InstalledCli, PickerFailure> {
    let program = program_name(agent)
        .and_then(|name| crate::agent_hooks::probing::resolve_probe_command(name, home))
        .ok_or(PickerFailure::NotInstalled)?;
    let version = cli_version(&program, home).ok_or(PickerFailure::VersionUnreadable)?;
    Ok(InstalledCli { program, version })
}

/// What [`picker_rows`] found.
pub(crate) struct PickerRead {
    /// The rows of the installed version, from this read or the cached one.
    pub(crate) rows: Option<Vec<PickerRow>>,
    /// Whether the CLI's picker was opened for them, rather than the cached read used.
    pub(crate) opened: bool,
    /// Why the picker could not be read; `rows` may still hold the cached read of this version.
    pub(crate) failure: Option<PickerFailure>,
}

/// The agent's picker rows for the installed CLI version: the cached read when the version is the
/// one it was read on, else a fresh read (cached on success). `fresh` reads the picker again even
/// when the cached read is of this version (the model picker opening, or its Fetch latest models),
/// keeping the cached read when the new one fails.
pub(crate) fn picker_rows(
    agent: &str,
    cli: &InstalledCli,
    cache_dir: &Path,
    fresh: bool,
) -> PickerRead {
    let cache_path = cache_dir.join("agent-model-pickers.json");
    let mut cache: BTreeMap<String, Value> = std::fs::read_to_string(&cache_path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let cached: Option<Vec<PickerRow>> = cache
        .get(agent)
        .filter(|saved| saved.get("version").and_then(Value::as_str) == Some(cli.version.as_str()))
        .map(|saved| {
            saved
                .get("rows")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(PickerRow::from_json)
                .collect::<Vec<_>>()
        })
        .filter(|rows| !rows.is_empty());
    if !fresh && cached.is_some() {
        return PickerRead {
            rows: cached,
            opened: false,
            failure: None,
        };
    }
    let scratch = cache_dir.join("model-picker-scratch");
    let read = std::fs::create_dir_all(&scratch)
        .map_err(|_| PickerFailure::NoScratchFolder)
        .and_then(|()| read_picker(agent, &cli.program, &scratch));
    let rows = match read {
        Ok(rows) => rows,
        Err(failure) => {
            return PickerRead {
                rows: cached,
                opened: true,
                failure: Some(failure),
            }
        }
    };
    cache.insert(
        agent.to_string(),
        json!({
            "version": cli.version,
            "readAt": chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            "rows": rows.iter().map(PickerRow::to_json).collect::<Vec<_>>(),
        }),
    );
    if let Ok(text) = serde_json::to_string_pretty(&cache) {
        let staged = cache_path.with_extension("json.tmp");
        if std::fs::write(&staged, text).is_ok() {
            let _ = std::fs::rename(&staged, &cache_path);
        }
    }
    PickerRead {
        rows: Some(rows),
        opened: true,
        failure: None,
    }
}

/// The CLI's `--version` line, which keys the cached read.
fn cli_version(program: &str, home: &Path) -> Option<String> {
    let mut command = Command::new(program);
    command
        .arg("--version")
        .current_dir(home)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env("NO_COLOR", "1");
    let mut child = command.spawn().ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < Duration::from_secs(20) => {
                std::thread::sleep(Duration::from_millis(50))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut text = String::new();
    child.stdout.take()?.read_to_string(&mut text).ok()?;
    let line = text.lines().find(|line| !line.trim().is_empty())?.trim();
    Some(line.to_string())
}

fn read_picker(
    agent: &str,
    program: &str,
    scratch: &Path,
) -> Result<Vec<PickerRow>, PickerFailure> {
    match agent {
        "claude" => read_claude(program, scratch),
        _ => Err(PickerFailure::NotInstalled),
    }
}

/// A CLI running in a hidden terminal, killed when dropped. Also reads Claude Code's `/usage`
/// screen (accounts/usage_screen.rs).
pub(crate) struct Hidden {
    terminal: Arc<Mutex<LoginTerminal>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    started: Instant,
    exited: Arc<std::sync::atomic::AtomicBool>,
}

impl Hidden {
    fn spawn(program: &str, args: &[&str], cwd: &Path, env: &[(&str, &str)]) -> Option<Self> {
        let mut command = CommandBuilder::new(program);
        command.args(args);
        command.cwd(cwd);
        for (key, value) in env {
            command.env(key, value);
        }
        Self::spawn_command(command)
    }

    pub(crate) fn spawn_command(mut command: CommandBuilder) -> Option<Self> {
        command.env("TERM", "xterm-256color");
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: ROWS,
                cols: COLS,
                pixel_width: 0,
                pixel_height: 0,
            })
            .ok()?;
        let mut reader = pair.master.try_clone_reader().ok()?;
        let writer: Arc<Mutex<Box<dyn Write + Send>>> =
            Arc::new(Mutex::new(pair.master.take_writer().ok()?));
        let mut child = pair.slave.spawn_command(command).ok()?;
        drop(pair.slave);
        let killer = child.clone_killer();
        let terminal = Arc::new(Mutex::new(LoginTerminal::sized(ROWS, COLS)));
        let (screen, replies_to) = (terminal.clone(), writer.clone());
        std::thread::spawn(move || {
            let mut bytes = [0; 8192];
            while let Ok(n) = reader.read(&mut bytes) {
                if n == 0 {
                    break;
                }
                let replies = match screen.lock() {
                    Ok(mut terminal) => terminal.process(&bytes[..n]),
                    Err(_) => break,
                };
                if !replies.is_empty() {
                    if let Ok(mut writer) = replies_to.lock() {
                        let _ = writer.write_all(&replies);
                    }
                }
            }
        });
        let master = pair.master;
        let exited = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let marks_exit = exited.clone();
        std::thread::spawn(move || {
            let _ = child.wait();
            marks_exit.store(true, std::sync::atomic::Ordering::Relaxed);
            drop(master);
        });
        Some(Self {
            terminal,
            writer,
            killer,
            started: Instant::now(),
            exited,
        })
    }

    pub(crate) fn text(&self) -> String {
        self.terminal
            .lock()
            .map(|terminal| terminal.text())
            .unwrap_or_default()
    }

    fn send(&self, bytes: &[u8]) {
        if let Ok(mut writer) = self.writer.lock() {
            let _ = writer.write_all(bytes);
            let _ = writer.flush();
        }
    }

    /// Sends `bytes` and waits `pause` for the CLI to redraw.
    pub(crate) fn press(&self, bytes: &[u8], pause_ms: u64) {
        self.send(bytes);
        std::thread::sleep(Duration::from_millis(pause_ms));
    }

    /// Whether the CLI has exited (its screen keeps what it printed).
    pub(crate) fn exited(&self) -> bool {
        self.exited.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn out_of_time(&self) -> bool {
        self.started.elapsed() > READ_LIMIT
    }

    /// Polls the screen until `done` holds, for at most `limit`.
    pub(crate) fn wait_for(&self, limit: Duration, done: impl Fn(&str) -> bool) -> Option<String> {
        let started = Instant::now();
        while started.elapsed() < limit && !self.out_of_time() {
            let text = self.text();
            if done(&text) {
                return Some(text);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        None
    }
}

impl Drop for Hidden {
    fn drop(&mut self) {
        // Once the wait thread has reaped the child its pid can be reused, so no signal then.
        if !self.exited() {
            let _ = self.killer.kill();
        }
    }
}

/// The text after the last line containing `marker`, or the whole screen.
fn after<'a>(text: &'a str, marker: &str) -> &'a str {
    text.rfind(marker).map_or(text, |at| &text[at..])
}

/// Splits a picker row into its label and the description after a run of two or more spaces.
fn split_columns(rest: &str) -> (String, Option<String>) {
    let rest = rest.trim();
    match rest.find("  ") {
        Some(at) => {
            let description = rest[at..].trim();
            (
                rest[..at].trim().to_string(),
                (!description.is_empty()).then(|| description.to_string()),
            )
        }
        None => (rest.to_string(), None),
    }
}

// ---------------------------------------------------------------------------
// Claude Code: "Select model", numbered rows, an unnumbered "More models" row that expands the older
// ones, and an effort line under the list for the focused row.
// ---------------------------------------------------------------------------

/// Waits until Claude Code in `cli` takes input, trusting its scratch folder on the way. `Err`
/// says what it was stuck on: signed out, ended, or not there in time.
pub(crate) fn wait_for_claude_prompt(cli: &Hidden) -> Result<(), PickerFailure> {
    loop {
        let text = cli.text();
        if cli.exited() {
            return Err(PickerFailure::Exited);
        }
        if cli.out_of_time() {
            return Err(if text.contains("trust this folder") {
                PickerFailure::TrustPrompt
            } else {
                PickerFailure::TimedOut
            });
        }
        if text.contains("Yes, I trust this folder") {
            // "No, exit" is focused first, and a key sent before the prompt listens is lost, so
            // Enter waits until the focus is on "Yes".
            std::thread::sleep(Duration::from_millis(800));
            let focused_yes = cli
                .text()
                .lines()
                .any(|line| line.trim_start().starts_with('❯') && line.contains("Yes, I trust"));
            if focused_yes {
                cli.press(ENTER, 1500);
            } else {
                cli.press(DOWN, 300);
            }
            continue;
        }
        if text.contains("Select login method")
            || (text.contains("/login") && text.contains("Not logged in"))
        {
            return Err(PickerFailure::SignedOut);
        }
        if text.contains("Claude Code v") && !text.contains("trust this folder") {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

fn read_claude(program: &str, scratch: &Path) -> Result<Vec<PickerRow>, PickerFailure> {
    let cli = Hidden::spawn(
        program,
        &["--settings", r#"{"disableAllHooks":true}"#],
        scratch,
        &[],
    )
    .ok_or(PickerFailure::CouldNotStart)?;
    wait_for_claude_prompt(&cli)?;
    std::thread::sleep(Duration::from_millis(2000));
    cli.press(b"/model", 700);
    cli.press(ENTER, 300);
    cli.wait_for(Duration::from_secs(10), |text| {
        text.contains("Select model")
    })
    .ok_or(PickerFailure::NoSelectModel)?;
    let focused = |cli: &Hidden| -> String {
        after(&cli.text(), "Select model")
            .lines()
            .find(|line| line.trim_start().starts_with('❯'))
            .unwrap_or_default()
            .to_string()
    };
    // Expand More models.
    for _ in 0..30 {
        if focused(&cli).contains("More models") {
            break;
        }
        cli.press(DOWN, 150);
    }
    if focused(&cli).contains("More models") && focused(&cli).contains('▸') {
        cli.press(ENTER, 900);
    }
    // Walk every row from the top to read which take an effort.
    for _ in 0..30 {
        cli.press(UP, 60);
    }
    std::thread::sleep(Duration::from_millis(400));
    let mut no_effort: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for _ in 0..40 {
        let text = cli.text();
        let picker = after(&text, "Select model");
        let line = picker
            .lines()
            .find(|line| line.trim_start().starts_with('❯'))
            .unwrap_or_default()
            .to_string();
        if seen.contains(&line) {
            break;
        }
        seen.push(line.clone());
        if let Some((_, label, _)) = claude_numbered_row(&line) {
            if picker.contains("Effort not supported") {
                no_effort.push(label);
            }
        }
        cli.press(DOWN, 220);
    }
    let text = cli.text();
    cli.press(ESCAPE, 300);
    cli.press(ESCAPE, 300);
    let rows = parse_claude_picker(after(&text, "Select model"), &no_effort);
    if rows.is_empty() {
        return Err(PickerFailure::NoRows);
    }
    Ok(rows)
}

/// `  6.  Fable 5.1   Most capable …` (focused rows start with `❯`): number, label, description.
fn claude_numbered_row(line: &str) -> Option<(u32, String, Option<String>)> {
    let line = line.trim_start().trim_start_matches('❯').trim_start();
    let (number, rest) = line.split_once('.')?;
    let number: u32 = number.trim().parse().ok()?;
    let (label, description) = split_columns(rest);
    let label = label.replace('✔', "").trim().to_string();
    (!label.is_empty()).then_some((number, label, description))
}

fn parse_claude_picker(picker: &str, no_effort: &[String]) -> Vec<PickerRow> {
    let mut rows: Vec<PickerRow> = Vec::new();
    let mut default_label: Option<String> = None;
    let mut more = false;
    for line in picker.lines() {
        if line.contains("More models") && claude_numbered_row(line).is_none() {
            more = true;
            continue;
        }
        let Some((_, label, description)) = claude_numbered_row(line) else {
            continue;
        };
        if label.starts_with("Default") {
            // "Default (recommended)  Opus 5.5 · Best for …", or through a hub "Use the default
            // model (currently Opus 5.6) · $4/$20 per Mtok".
            default_label = description
                .as_deref()
                .and_then(|text| text.split(" · ").next())
                .map(|name| {
                    name.split_once("(currently ")
                        .and_then(|(_, rest)| rest.split_once(')'))
                        .map_or(name, |(current, _)| current)
                        .trim()
                        .to_string()
                });
            continue;
        }
        if rows.iter().any(|row| row.label == label) {
            continue;
        }
        rows.push(PickerRow {
            effort: no_effort.contains(&label).then_some(false),
            default: false,
            more,
            description,
            label,
        });
    }
    if let Some(default) = default_label {
        for row in rows.iter_mut() {
            row.default = row.label == default
                || bare_family_model(row).is_some_and(|named| named == default);
        }
    }
    rows
}

// ---------------------------------------------------------------------------
// Turning picker rows into catalog rows.
// ---------------------------------------------------------------------------

fn row_names<'a>(row: &'a Value) -> impl Iterator<Item = &'a str> {
    ["pickerLabel", "label"]
        .into_iter()
        .filter_map(|key| row.get(key).and_then(Value::as_str))
        .chain(
            row.get("terminalLabels")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str),
        )
}

fn find_row<'a>(rows: &'a [Value], label: &str) -> Option<&'a Value> {
    rows.iter()
        .find(|row| row.get("pickerLabel").and_then(Value::as_str) == Some(label))
        .or_else(|| {
            rows.iter()
                .find(|row| row_names(row).any(|name| name == label))
        })
}

/// `Opus 4.8` ⇒ `claude-opus-4-8`; `GLM 5.3 Flash` ⇒ `glm-5.3-flash` (a name the catalog never had).
///
/// CDXC:AgentProviders 2026-11-13 WHY: Claude Code 2.1.323's picker lists bare families ("Opus",
/// "Fable", the version only in the description), and `claude-opus` is no model Claude knows:
/// `/model claude-opus` answered "Model 'claude-opus' not found" in the user's session (G7zwb) on
/// every retry. A bare family is Claude's own alias (`opus`), which `/model` takes.
fn derived_value(agent: &str, label: &str) -> String {
    let slug = label.to_ascii_lowercase().replace(' ', "-");
    if agent == "claude" {
        if !slug.is_empty() && slug.chars().all(|c| c.is_ascii_alphabetic()) {
            return slug;
        }
        format!("claude-{}", slug.replace('.', "-"))
    } else {
        slug
    }
}

/// The model a Claude picker row names: its label ("Opus 5.5"), or for a bare family row
/// ("Opus") the description's first part ("Opus 5.5 · Best for everyday, complex tasks").
fn claude_row_names(row: &PickerRow) -> Vec<String> {
    let mut names = vec![row.label.clone()];
    if let Some(first) = row
        .description
        .as_deref()
        .and_then(|description| description.split(" \u{b7} ").next())
        .map(str::trim)
        .filter(|first| !first.is_empty() && *first != row.label)
    {
        names.push(first.to_string());
    }
    names
}

/// Whether a picker row must run by its full id rather than the published row of its name.
///
/// CDXC:AgentProviders 2026-12-22 WHY: Claude Code 2.1.353 lists Opus 5.6 and Sonnet 5.6 as
/// "Not supported in this version of Claude Code" while its `opus` and `sonnet` aliases still run
/// Opus 5.5 and Sonnet 5.5. The published catalog names those aliases "Opus 5.6" and "Sonnet 5.6"
/// (2.1.354 moved them), so picking the row there would type `/model opus[1m]` and run Opus 5.5.
/// The full id (`claude-opus-5-6`) runs the named model on both versions.
fn needs_full_id(row: &PickerRow, published: &Value) -> bool {
    let unsupported = row.description.as_deref().is_some_and(|description| {
        let description = description.to_ascii_lowercase();
        description.contains("not supported in this version")
            || description.contains("update claude code")
    });
    unsupported
        && published
            .get("value")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.starts_with("claude-"))
}

/// On a Claude Code older than the published catalog, the alias rows (`opus[1m]`, `sonnet`) still
/// run the previous version: each such alias, paired with the picker label of the newest version
/// of its family the picker offers without a "Not supported" note ("Opus 5.5" on 2.1.353). A saved
/// `opus[1m]` pick then keeps its row, named for the model it really runs there.
fn aliases_behind<'a>(picker: &[PickerRow], published: &'a [Value]) -> Vec<(String, &'a Value)> {
    use ghostex_gx_chat_core::menus::catalog::family_and_version;
    let mut behind = Vec::new();
    for row in picker {
        let Some(alias) = claude_row_names(row)
            .iter()
            .find_map(|name| find_row(published, name))
            .filter(|found| needs_full_id(row, found))
        else {
            continue;
        };
        let Some((family, _)) = family_and_version(&row.label) else {
            continue;
        };
        let current = picker
            .iter()
            .filter(|candidate| {
                !candidate.description.as_deref().is_some_and(|description| {
                    let description = description.to_ascii_lowercase();
                    description.contains("not supported in this version")
                        || description.contains("update claude code")
                })
            })
            .filter_map(|candidate| {
                family_and_version(&candidate.label)
                    .filter(|(candidate_family, _)| *candidate_family == family)
                    .map(|(_, version)| (version, candidate.label.clone()))
            })
            .max_by(|left, right| left.0.cmp(&right.0));
        if let Some((_, label)) = current {
            behind.push((label, alias));
        }
    }
    behind
}

/// The model a bare family row runs, as the picker's description names it: "Opus" described
/// "Opus 5.6 · For complex work and everyday tasks · $4/$20 per Mtok" is "Opus 5.6". `None` for a
/// row whose label has its version, or whose description names none.
///
/// CDXC:AgentProviders 2026-12-22 WHY: Claude Code signed in through a CLIProxyAPI hub (an API key
/// and the hub's address) lists its aliases as bare families ("Opus", "Sonnet") and names the model
/// each one runs only in the description; Claude resolves the alias itself, so the hub receives the
/// model named there (`claude-opus-5-6` on 2.1.354, `claude-opus-5-5` on 2.1.353, read through a
/// fake hub on 2026-12-22). Without a published row of that name (a catalog older than the model)
/// the row kept the bare family name, and the menu and pill read "Opus" with no version.
fn bare_family_model(row: &PickerRow) -> Option<String> {
    use ghostex_gx_chat_core::menus::catalog::family_and_version;
    let family = row.label.trim();
    if family.is_empty() || !family.chars().all(|ch| ch.is_ascii_alphabetic()) {
        return None;
    }
    let named = row.description.as_deref()?.split(" \u{b7} ").next()?.trim();
    let (named_family, _) = family_and_version(named)?;
    (named_family == family.to_ascii_lowercase()).then(|| named.to_string())
}

/// The published row of a family's own alias (`opus[1m]` for Opus, `sonnet`, `haiku`, `fable`),
/// the long-context one first.
fn published_alias<'a>(published: &'a [Value], family: &str) -> Option<&'a Value> {
    let alias = family.trim().to_ascii_lowercase();
    let long = format!("{alias}[1m]");
    let with_value = |wanted: &str| {
        published
            .iter()
            .find(|row| row.get("value").and_then(Value::as_str) == Some(wanted))
    };
    with_value(&long).or_else(|| with_value(&alias))
}

/// A bare family row as the model it runs: the published row of that name when it is a current
/// one, else the family's alias named for it (with the model's own efforts and Fast when the
/// catalog has its row under Legacy), else the alias the picker row picks.
fn bare_family_row(row: &PickerRow, published: &[Value]) -> Option<Value> {
    let named = bare_family_model(row)?;
    let own = find_row(published, &named);
    if let Some(current) = own.filter(|own| own.get("group").is_none_or(Value::is_null)) {
        return Some(current.clone());
    }
    let alias = published_alias(published, &row.label);
    let mut model = own
        .or(alias)
        .cloned()
        .unwrap_or_else(|| json!({ "fastMode": false }));
    let object = model.as_object_mut()?;
    let value = alias
        .and_then(|alias| alias.get("value").cloned())
        .unwrap_or_else(|| json!(derived_value("claude", &row.label)));
    object.insert("value".to_string(), value);
    object.insert("label".to_string(), json!(named));
    object.remove("pickerLabel");
    object.remove("notes");
    Some(model)
}

/// Claude Code's lineup from its picker: each row keeps the published catalog's value, efforts and
/// Fast when the catalog names it, takes the picker's description, and the rows under More models
/// are its Legacy models.
pub(crate) fn claude_lineup(picker: &[PickerRow], published: &Value) -> Option<Value> {
    let published_rows: Vec<Value> = published
        .get("models")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let behind = aliases_behind(picker, &published_rows);
    let mut models: Vec<Value> = Vec::new();
    for row in picker {
        let mut model = behind
            .iter()
            .find(|(label, _)| *label == row.label)
            .map(|(label, alias)| {
                // The model's own row (efforts, Fast) under the alias's value.
                let mut model = find_row(&published_rows, label)
                    .cloned()
                    .unwrap_or_else(|| (*alias).clone());
                if let Some(object) = model.as_object_mut() {
                    object.insert("label".to_string(), json!(label));
                    if let Some(value) = alias.get("value") {
                        object.insert("value".to_string(), value.clone());
                    }
                    object.remove("notes");
                }
                model
            })
            .or_else(|| bare_family_row(row, &published_rows))
            .or_else(|| {
                claude_row_names(row)
                    .iter()
                    .find_map(|name| find_row(&published_rows, name))
                    .filter(|found| !needs_full_id(row, found))
                    .cloned()
            })
            .unwrap_or_else(|| {
                json!({
                    "value": derived_value("claude", &row.label),
                    "label": row.label,
                    "fastMode": false,
                })
            });
        let object = model.as_object_mut()?;
        object.remove("group");
        object.remove("default");
        if let Some(description) = &row.description {
            object.insert("description".to_string(), json!(description));
        }
        if row.effort == Some(false) {
            object.insert("efforts".to_string(), json!([]));
        }
        if row.default {
            object.insert("default".to_string(), json!(true));
        }
        if row.more {
            object.insert(
                "group".to_string(),
                json!(ghostex_gx_chat_core::menus::catalog::LEGACY_GROUP_ID),
            );
        }
        let value = object.get("value").cloned();
        if !models
            .iter()
            .any(|known| known.get("value") == value.as_ref())
        {
            models.push(model);
        }
    }
    if models.is_empty() {
        return None;
    }
    // A current catalog model the picker read did not show stays offered: the read runs Claude
    // signed in as the computer's own login, which may not list a model the user's accounts run
    // (Claude Code 2.1.323 listed Fable 5.1 alone while the user's sessions ran Fable 5.2). One the
    // picker showed under another value (a full id in place of the alias) is not offered twice. A
    // family's alias is not offered beside its bare row, which already names what it runs here.
    let bare_aliases: Vec<String> = picker
        .iter()
        .filter(|row| bare_family_model(row).is_some())
        .map(|row| row.label.trim().to_ascii_lowercase())
        .collect();
    for row in &published_rows {
        let value = row.get("value");
        let label = row.get("label");
        let bare_alias = value.and_then(Value::as_str).is_some_and(|value| {
            bare_aliases
                .iter()
                .any(|alias| value.strip_suffix("[1m]").unwrap_or(value) == alias)
        });
        if row.get("group").is_none()
            && !bare_alias
            && !models
                .iter()
                .any(|known| known.get("value") == value || known.get("label") == label)
        {
            models.push(row.clone());
        }
    }
    let mut entry = published.clone();
    let object = entry.as_object_mut()?;
    object.insert("models".to_string(), json!(models));
    object.insert("legacyRule".to_string(), json!("newestPerFamily"));
    if picker.iter().any(|row| row.more) {
        let groups = object.entry("groups").or_insert_with(|| json!([]));
        if let Some(groups) = groups.as_array_mut() {
            let legacy = ghostex_gx_chat_core::menus::catalog::LEGACY_GROUP_ID;
            if !groups
                .iter()
                .any(|group| group.get("id").and_then(Value::as_str) == Some(legacy))
            {
                groups.push(json!({
                    "id": legacy,
                    "label": ghostex_gx_chat_core::menus::catalog::LEGACY_GROUP_LABEL,
                }));
            }
        }
    }
    Some(entry)
}

#[cfg(test)]
mod claude_lineup_tests {
    use super::{claude_lineup, PickerRow};
    use serde_json::Value;

    fn row(label: &str, description: &str, more: bool, default: bool) -> PickerRow {
        PickerRow {
            label: label.to_string(),
            description: Some(description.to_string()),
            more,
            effort: None,
            default,
        }
    }

    fn published() -> Value {
        let catalog: Value =
            serde_json::from_str(include_str!("../../agent-model-catalog.json")).unwrap();
        catalog["agents"]["claude"].clone()
    }

    fn values(lineup: &Value) -> Vec<(String, String)> {
        lineup["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|model| {
                (
                    model["label"].as_str().unwrap().to_string(),
                    model["value"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    }

    fn value_of(lineup: &[(String, String)], label: &str) -> String {
        let found: Vec<&String> = lineup
            .iter()
            .filter(|(name, _)| name == label)
            .map(|(_, value)| value)
            .collect();
        assert_eq!(found.len(), 1, "{label} once in {lineup:?}");
        found[0].clone()
    }

    /// Claude Code 2.1.353's picker, read on 2026-12-21: its aliases still run 5.5 and it lists
    /// 5.6 as not supported. Each row runs the model it names.
    #[test]
    fn an_older_claude_code_keeps_its_aliases_on_the_model_they_run() {
        let unsupported = "Not supported in this version of Claude Code";
        let picker = [
            row(
                "Opus 5.5",
                "For complex work and everyday tasks",
                false,
                true,
            ),
            row("Fable 5.2", "For your toughest challenges", false, false),
            row(
                "Sonnet 5.5",
                "Most efficient for simpler tasks",
                false,
                false,
            ),
            row("Haiku 5.5", "Fastest for quick answers", false, false),
            row("Opus 5.6", unsupported, false, false),
            row("Sonnet 5.6", unsupported, false, false),
            row("Fable 5.1", "For your toughest challenges", true, false),
            row("Opus 5", "For complex work and everyday tasks", true, false),
        ];
        let lineup = claude_lineup(&picker, &published()).unwrap();
        let models = values(&lineup);
        assert_eq!(value_of(&models, "Opus 5.5"), "opus[1m]");
        assert_eq!(value_of(&models, "Opus 5.6"), "claude-opus-5-6");
        assert_eq!(value_of(&models, "Sonnet 5.5"), "sonnet");
        assert_eq!(value_of(&models, "Sonnet 5.6"), "claude-sonnet-5-6");
        let opus_55 = &lineup["models"][0];
        assert_eq!(opus_55["fastMode"], true, "Opus 5.5 keeps its Fast");
        assert_eq!(opus_55["default"], true);
    }

    /// Claude Code 2.1.354 and later: the aliases run 5.6 and 5.5 is typed by its full id.
    #[test]
    fn a_current_claude_code_runs_5_6_on_its_aliases() {
        let picker = [
            row(
                "Opus 5.6",
                "For complex work and everyday tasks",
                false,
                true,
            ),
            row("Fable 5.2", "For your toughest challenges", false, false),
            row(
                "Sonnet 5.6",
                "Most efficient for simpler tasks",
                false,
                false,
            ),
            row("Haiku 5.5", "Fastest for quick answers", false, false),
            row(
                "Opus 5.5",
                "For complex work and everyday tasks",
                true,
                false,
            ),
            row(
                "Sonnet 5.5",
                "Most efficient for simpler tasks",
                true,
                false,
            ),
        ];
        let lineup = claude_lineup(&picker, &published()).unwrap();
        let models = values(&lineup);
        assert_eq!(value_of(&models, "Opus 5.6"), "opus[1m]");
        assert_eq!(value_of(&models, "Sonnet 5.6"), "sonnet");
        assert_eq!(value_of(&models, "Opus 5.5"), "claude-opus-5-5");
        assert_eq!(value_of(&models, "Sonnet 5.5"), "claude-sonnet-5-5");
    }

    /// The `/model` picker as Claude Code printed it signed in through a fake CLIProxyAPI hub (an
    /// API key and the hub's address) on 2026-12-22, whose `/v1/models` listed Fable 5.2, Opus 5.6
    /// and 5.5, Sonnet 5.6 and 5.5 and Haiku 5.5. `opus` is the model the hub was then asked for.
    fn hub_picker(opus: &str, sonnet: &str) -> Vec<PickerRow> {
        let screen = format!(
            "Select model\n\
             Your pick is the default for new sessions. For other models, use --model.\n\
             \u{276f} 1. Default (recommended) \u{2714}  Use the default model (currently {opus}) \u{b7} $4/$20 per Mtok\n\
             \x20 2. Opus                     {opus} \u{b7} For complex work and everyday tasks \u{b7} $4/$20 per Mtok\n\
             \x20 3. Fable                    Fable 5.2 \u{b7} For your toughest challenges \u{b7} $8/$40 per Mtok\n\
             \x20 4. Sonnet                   {sonnet} \u{b7} Most efficient for simpler tasks \u{b7} $2/$10 per Mtok\n\
             \x20 5. Haiku                    Haiku 5.5 \u{b7} Fastest for quick answers \u{b7} $0.10/$0.50 per Mtok\n"
        );
        super::parse_claude_picker(&screen, &[])
    }

    fn labels(lineup: &[(String, String)]) -> Vec<&str> {
        lineup.iter().map(|(label, _)| label.as_str()).collect()
    }

    /// Claude Code 2.1.354 through a hub: Opus and Sonnet are listed by family only, and the menu
    /// names the 5.6 their aliases run there.
    #[test]
    fn a_hub_lists_each_family_by_the_model_it_runs() {
        let lineup = claude_lineup(&hub_picker("Opus 5.6", "Sonnet 5.6"), &published()).unwrap();
        let models = values(&lineup);
        assert_eq!(value_of(&models, "Opus 5.6"), "opus[1m]");
        assert_eq!(value_of(&models, "Sonnet 5.6"), "sonnet");
        assert_eq!(value_of(&models, "Fable 5.2"), "claude-fable-5-2");
        assert_eq!(value_of(&models, "Haiku 5.5"), "haiku");
        for bare in ["Opus", "Sonnet", "Fable", "Haiku"] {
            assert!(!labels(&models).contains(&bare), "{bare} has its version");
        }
        let opus = lineup["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|model| model["label"] == "Opus 5.6")
            .unwrap();
        assert_eq!(opus["default"], true, "the hub's default is Opus 5.6");
    }

    /// Claude Code 2.1.353 through a hub: its aliases still run 5.5, so the menu says 5.5 and
    /// offers no 5.6 the hub would not be asked for.
    #[test]
    fn a_hub_on_an_older_claude_code_names_the_5_5_its_aliases_run() {
        let lineup = claude_lineup(&hub_picker("Opus 5.5", "Sonnet 5.5"), &published()).unwrap();
        let models = values(&lineup);
        assert_eq!(value_of(&models, "Opus 5.5"), "opus[1m]");
        assert_eq!(value_of(&models, "Sonnet 5.5"), "sonnet");
        for absent in ["Opus 5.6", "Sonnet 5.6", "Opus", "Sonnet"] {
            assert!(
                !labels(&models).contains(&absent),
                "no {absent} in {models:?}"
            );
        }
        let opus = lineup["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|model| model["label"] == "Opus 5.5")
            .unwrap();
        assert_eq!(opus["fastMode"], true, "Opus 5.5 keeps its Fast");
        assert!(opus.get("group").is_none(), "Opus 5.5 is current here");
    }

    /// A catalog from before 5.6 (its `opus[1m]` still "Opus 5.5", no 5.6 row) with Claude Code
    /// 2.1.354 through a hub: the state the user's menu showed as "Opus" and "Sonnet".
    #[test]
    fn a_catalog_older_than_the_model_still_names_its_version() {
        let mut old = published();
        let rows = old["models"].as_array_mut().unwrap();
        rows.retain(|row| {
            !matches!(
                row["value"].as_str(),
                Some("claude-opus-5-5" | "claude-sonnet-5-5")
            )
        });
        for row in rows.iter_mut() {
            match row["value"].as_str() {
                Some("opus[1m]") => row["label"] = "Opus 5.5".into(),
                Some("sonnet") => row["label"] = "Sonnet 5.5".into(),
                _ => {}
            }
        }
        let lineup = claude_lineup(&hub_picker("Opus 5.6", "Sonnet 5.6"), &old).unwrap();
        let models = values(&lineup);
        assert_eq!(value_of(&models, "Opus 5.6"), "opus[1m]");
        assert_eq!(value_of(&models, "Sonnet 5.6"), "sonnet");
        for absent in ["Opus", "Sonnet", "Opus 5.5", "Sonnet 5.5"] {
            assert!(
                !labels(&models).contains(&absent),
                "no {absent} in {models:?}"
            );
        }
    }

    /// A family row whose description names no model keeps the family's name: Ghostex does not
    /// guess which version an alias runs.
    #[test]
    fn a_family_row_without_a_version_is_not_given_one() {
        let picker = [row("Opus", "Custom Opus model", false, false)];
        let lineup = claude_lineup(&picker, &published()).unwrap();
        let models = values(&lineup);
        assert_eq!(value_of(&models, "Opus"), "opus");
    }
}
