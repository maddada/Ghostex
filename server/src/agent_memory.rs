//! `POST /api/agentMemory`: Claude Code's auto memory and Codex's memories on the computer this
//! gxserver runs on, for the Memory group in Settings > Agents (Claude Code's and Codex's rows),
//! with this computer or a remote one picked.
//!
//! - `{action: "status"}`: `{agents: {claude, codex}}`, each `{on, warning, dismissed, folders:
//!   [{label, on, why}], projects: [{name, path}], errors}`.
//! - `{action: "set", agent, on}`: writes the agent's own setting into every config folder it has
//!   here, then answers the status.
//! - `{action: "dismiss", agent}`: hides that agent's notice on this computer for good.
//!
//! CDXC:AgentProviders 2026-12-03 DECISION:
//! User: "please add a toggle for claude memory for each machine in ghostex settings. i especailly care about claude because agent memory sucks IMO and should be turned off so we can have a yellow notice triangle i icon for this setting if ppl have it on in their settings". On the design page (claude-memory-toggle-1203): Q5806 "claude row" (a Memory group in Claude Code's open row on Settings > Agents, under the machine picker, so per machine); Q5807 "write settings" (Ghostex writes `"autoMemoryEnabled": false` into every Claude account's settings file on that machine, no launch variable); Q5808 the yellow triangle only on Claude Code's row ("Memory is on"); Q5809 "accounts and projects" (any account's settings or env entry, or a project settings file Ghostex knows that turns it back on, named in the notice). User notes: "Do same for codex also please / Also allow user to click dismiss so we don't show this notice again for them".
//! - Nothing is written until the user flips the switch: the switch shows what the files say.
//! - Turning Claude's on writes `true` rather than removing the key: Claude's own `/memory` writes
//!   the key too, an explicit value reads the same whatever Claude's default becomes, and the
//!   switch reads it back unambiguously. Codex's `[features] memories` is written the same way.
//! - Only that one key is touched. A file's `env` entry that sets `CLAUDE_CODE_DISABLE_AUTO_MEMORY`
//!   wins over the key in Claude, so it is reported (`why: "env"`), never edited.
//! - A dismissed notice stays hidden on this computer even if memory stays on or the switch is
//!   flipped again; it lives in gxserver's state folder here (`agent-memory.json`), so each computer
//!   keeps its own and Settings sync never carries it to another.
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/agents/memory.rs (the rows),
//! server/src/agent_folder_trust/stores.rs (the same config folders, for folder trust).

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde_json::{json, Map, Value};
use toml_edit::{DocumentMut, Item, Table};

use crate::agent_folder_trust::files::{
    env_folder_or, read_json_object, read_text, write_atomically, write_json_object, JsonFile,
};
use crate::domain::DomainStateError;
use crate::security::Principal;
use crate::server::AppState;

pub(crate) const AGENT_MEMORY_ENDPOINT: &str = "/api/agentMemory";

/// Claude's settings key, and the variable that overrides it.
const CLAUDE_KEY: &str = "autoMemoryEnabled";
const CLAUDE_ENV: &str = "CLAUDE_CODE_DISABLE_AUTO_MEMORY";
/// Codex's feature flag (`codex features list`, 0.173.0: `memories  stable  false`).
const CODEX_FEATURE: &str = "memories";
/// Where this computer's dismissed notices are kept, in gxserver's state folder.
const STATE_FILE: &str = "agent-memory.json";

const REFUSAL: &str =
    "Only your own Ghostex app can change agent memory, in Settings > Agents with this computer picked.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Agent {
    Claude,
    Codex,
}

impl Agent {
    fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        match id {
            "claude" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            _ => None,
        }
    }
}

/// One config folder of an agent: its name for the user (never the folder name, which holds the
/// account's email) and the file the agent reads its setting from.
#[derive(Clone, Debug)]
struct Folder {
    label: String,
    file: PathBuf,
}

pub(crate) async fn dispatch(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let home = crate::resume_lookup::home_dir();
    let projects = known_projects(state);
    let state_file = state.paths.app_state_dir.join(STATE_FILE);
    let action = params
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("status");
    let mut errors: Vec<String> = Vec::new();
    match action {
        "status" => {}
        "set" | "dismiss" => {
            if !crate::machine_extensions::may_set(caller) {
                return Err(DomainStateError {
                    code: "forbidden",
                    message: REFUSAL.to_string(),
                });
            }
            let agent = params
                .get("agent")
                .and_then(Value::as_str)
                .and_then(Agent::from_id)
                .ok_or_else(|| DomainStateError::bad_request("Name the agent: claude or codex."))?;
            if action == "set" {
                let on = params.get("on").and_then(Value::as_bool).ok_or_else(|| {
                    DomainStateError::bad_request("Say whether to turn memory on or off.")
                })?;
                errors = set_memory(agent, &home, on);
            } else {
                dismiss(&state_file, agent).map_err(|error| {
                    DomainStateError::bad_request(format!(
                        "Ghostex couldn't save that the notice is dismissed: {error}"
                    ))
                })?;
            }
        }
        _ => {
            return Err(DomainStateError::bad_request(
                "Unknown agent memory action.",
            ))
        }
    }
    let dismissed = read_dismissed(&state_file);
    let mut agents = Map::new();
    for agent in [Agent::Claude, Agent::Codex] {
        let mut answer = agent_status(agent, &home, &projects);
        answer["dismissed"] = json!(dismissed.contains(&agent.id().to_string()));
        if action == "set"
            && params.get("agent").and_then(Value::as_str) == Some(agent.id())
            && !errors.is_empty()
        {
            answer["errors"] = json!(errors);
        }
        agents.insert(agent.id().to_string(), answer);
    }
    Ok(json!({ "agents": agents }))
}

/// The visible projects Ghostex has here, by folder.
fn known_projects(state: &AppState) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = crate::server::registered_project_paths(state)
        .into_keys()
        .map(PathBuf::from)
        .collect();
    paths.sort();
    paths
}

// ---------- Which folders ----------

/// A label for a folder under an account root: cswap's `sessions/<slot>-<email>` is "account ST",
/// by the account's short name in Settings > Accounts, else "account <email>" (never its slot
/// number, CDXC:AgentProviders 2026-12-03 on `SavedAccount::display_name`); anything else is
/// numbered in order.
fn account_label(
    kind: &str,
    provider: crate::accounts::model::Provider,
    name: &str,
    index: usize,
) -> String {
    let slot: String = name.chars().take_while(char::is_ascii_digit).collect();
    if slot.is_empty() {
        return format!("{kind} {}", index + 1);
    }
    let email = name[slot.len()..].trim_start_matches('-');
    let label = crate::accounts::store::saved_name(provider, &slot)
        .filter(|name| !name.trim().is_empty())
        .or_else(|| email.contains('@').then(|| email.to_string()));
    match label {
        Some(label) if kind == "account" => format!(
            "{kind} {}",
            crate::session_chat_notice::card_account_name(&slot, Some(&label), None)
        ),
        _ => format!("{kind} {slot}"),
    }
}

fn subfolders(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut folders: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    folders.sort();
    folders
}

/// Every Claude Code config folder here: the default one (`CLAUDE_CONFIG_DIR` or `~/.claude`),
/// each Claude Swap account and each `~/.claude-profiles` profile. Each reads its own
/// `settings.json` (Claude Swap links them to the default one on some computers).
fn claude_folders(home: &Path) -> Vec<Folder> {
    let mut folders = Vec::new();
    let default_root = env_folder_or(
        "CLAUDE_CONFIG_DIR",
        ghostex_paths::agent_homes::claude_default_home(home),
    );
    if default_root.is_dir() {
        folders.push(Folder {
            label: "your Claude folder".to_string(),
            file: default_root.join("settings.json"),
        });
    }
    for (kind, root) in [
        (
            "account",
            crate::accounts::claude_resets::swap_root(home).join("sessions"),
        ),
        ("profile", home.join(".claude-profiles")),
    ] {
        for (index, folder) in subfolders(&root).into_iter().enumerate() {
            if folder == default_root {
                continue;
            }
            let name = folder
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            folders.push(Folder {
                label: account_label(kind, crate::accounts::model::Provider::Claude, &name, index),
                file: folder.join("settings.json"),
            });
        }
    }
    folders
}

/// Every Codex home here: `CODEX_HOME` (else `~/.codex`), each xswap account and each
/// `~/.codex-profiles` profile that has its own `config.toml` (xswap links them to the default).
fn codex_folders(home: &Path) -> Vec<Folder> {
    let mut folders = Vec::new();
    let default_home = env_folder_or(
        "CODEX_HOME",
        ghostex_paths::agent_homes::codex_default_home(home),
    );
    if default_home.is_dir() {
        folders.push(Folder {
            label: "your Codex folder".to_string(),
            file: default_home.join("config.toml"),
        });
    }
    for (kind, root) in [
        (
            "account",
            crate::accounts::launch::xswap_root(home).join("accounts"),
        ),
        ("profile", home.join(".codex-profiles")),
    ] {
        for (index, folder) in subfolders(&root).into_iter().enumerate() {
            if !folder.join("config.toml").is_file() || folder == default_home {
                continue;
            }
            let name = folder
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            folders.push(Folder {
                label: account_label(kind, crate::accounts::model::Provider::Codex, &name, index),
                file: folder.join("config.toml"),
            });
        }
    }
    folders
}

fn folders_of(agent: Agent, home: &Path) -> Vec<Folder> {
    match agent {
        Agent::Claude => claude_folders(home),
        Agent::Codex => codex_folders(home),
    }
}

/// The folders' files once each, a symlinked file counted at its target.
fn unique_files(folders: &[Folder]) -> Vec<PathBuf> {
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut files = Vec::new();
    for folder in folders {
        let identity = fs::canonicalize(&folder.file).unwrap_or_else(|_| folder.file.clone());
        if !seen.contains(&identity) {
            seen.push(identity);
            files.push(folder.file.clone());
        }
    }
    files
}

// ---------- Reading ----------

/// What one Claude settings object says about memory: `Some((on, why))` when it decides,
/// `None` when it says nothing. The `env` entry wins over the key, as it does in Claude.
fn claude_decision(object: &Map<String, Value>) -> Option<(bool, &'static str)> {
    let env = object
        .get("env")
        .and_then(Value::as_object)
        .and_then(|env| env.get(CLAUDE_ENV));
    let env = match env {
        Some(Value::String(text)) => Some(text.trim().to_ascii_lowercase()),
        Some(Value::Number(number)) => Some(number.to_string()),
        Some(Value::Bool(value)) => Some(value.to_string()),
        _ => None,
    };
    match env.as_deref() {
        Some("1" | "true" | "yes" | "on") => return Some((false, "env")),
        Some("0" | "false" | "no" | "off") => return Some((true, "env")),
        _ => {}
    }
    object
        .get(CLAUDE_KEY)
        .and_then(Value::as_bool)
        .map(|on| (on, "setting"))
}

fn read_claude_file(file: &Path) -> Result<Option<(bool, &'static str)>, String> {
    match read_json_object(file) {
        Ok(Some(document)) => Ok(claude_decision(&document.object)),
        Ok(None) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

/// What one Codex config says: `Some(on)` when `[features] memories` is set.
fn codex_decision(text: &str) -> Result<Option<bool>, String> {
    let document = text
        .parse::<DocumentMut>()
        .map_err(|error| format!("it is not valid TOML ({error})"))?;
    Ok(document
        .get("features")
        .and_then(|features| features.get(CODEX_FEATURE))
        .and_then(|value| value.as_bool()))
}

fn read_codex_file(file: &Path) -> Result<Option<bool>, String> {
    match read_text(file) {
        Ok(Some(text)) => codex_decision(&text),
        Ok(None) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

/// Whether a project's own settings turn the agent's memory on there.
fn project_turns_on(agent: Agent, project: &Path) -> bool {
    match agent {
        Agent::Claude => {
            let folder = project.join(".claude");
            // settings.local.json is read over settings.json.
            let local = read_claude_file(&folder.join("settings.local.json"))
                .ok()
                .flatten();
            let shared = read_claude_file(&folder.join("settings.json"))
                .ok()
                .flatten();
            local.or(shared).map(|(on, _)| on) == Some(true)
        }
        Agent::Codex => {
            read_codex_file(&project.join(".codex").join("config.toml"))
                .ok()
                .flatten()
                == Some(true)
        }
    }
}

fn agent_status(agent: Agent, home: &Path, projects: &[PathBuf]) -> Value {
    let mut errors = Vec::new();
    let folders: Vec<Value> = folders_of(agent, home)
        .iter()
        .map(|folder| {
            let (on, why) = match agent {
                Agent::Claude => match read_claude_file(&folder.file) {
                    Ok(Some((on, why))) => (on, why),
                    // Claude's own default: on.
                    Ok(None) => (true, "default"),
                    Err(error) => {
                        errors.push(format!("{}: {error}", folder.label));
                        (true, "default")
                    }
                },
                Agent::Codex => match read_codex_file(&folder.file) {
                    Ok(Some(on)) => (on, "setting"),
                    // Codex 0.173.0's default: off.
                    Ok(None) => (false, "default"),
                    Err(error) => {
                        errors.push(format!("{}: {error}", folder.label));
                        (false, "default")
                    }
                },
            };
            json!({ "label": folder.label, "on": on, "why": why })
        })
        .collect();
    let on = folders
        .iter()
        .any(|folder| folder.get("on").and_then(Value::as_bool) == Some(true));
    let turned_on: Vec<Value> = projects
        .iter()
        .filter(|project| project_turns_on(agent, project))
        .map(|project| {
            json!({
                "name": project
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| project.display().to_string()),
                "path": project.display().to_string(),
            })
        })
        .collect();
    json!({
        "found": !folders.is_empty(),
        "on": on,
        "warning": on || !turned_on.is_empty(),
        "folders": folders,
        "projects": turned_on,
        "errors": errors,
    })
}

// ---------- Writing ----------

/// Writes the agent's setting into every config folder here; answers one line per file that could
/// not be written.
fn set_memory(agent: Agent, home: &Path, on: bool) -> Vec<String> {
    let folders = folders_of(agent, home);
    let mut errors = Vec::new();
    for file in unique_files(&folders) {
        let result = match agent {
            Agent::Claude => write_claude_setting(&file, on),
            Agent::Codex => write_codex_feature(&file, on),
        };
        if let Err(error) = result {
            let label = folders
                .iter()
                .find(|folder| folder.file == file)
                .map(|folder| folder.label.clone())
                .unwrap_or_default();
            errors.push(format!("Couldn't change {label}: {error}"));
        }
    }
    errors
}

/// Sets `"autoMemoryEnabled": on` in a Claude settings file, changing only that value's text (or
/// adding the one line) so the rest of the file keeps its order and spacing. A missing file is
/// made with just that key.
fn write_claude_setting(file: &Path, on: bool) -> io::Result<()> {
    let text = read_text(file)?.unwrap_or_default();
    let document = read_json_object(file)?;
    if let Some(document) = &document {
        if document.object.get(CLAUDE_KEY) == Some(&Value::Bool(on)) {
            return Ok(());
        }
    }
    let edited = document
        .as_ref()
        .and_then(|document| edit_json_bool_text(&text, document, CLAUDE_KEY, on));
    let edited = match edited {
        Some(text) => text,
        None => {
            // A file the text edit can't place the key in safely (or a new one) is written whole.
            let mut whole = document.unwrap_or_else(JsonFile::default);
            whole.object.insert(CLAUDE_KEY.to_string(), Value::Bool(on));
            let mut text = whole.header.clone();
            text.push_str(&serde_json::to_string_pretty(&whole.object).map_err(io::Error::other)?);
            text.push('\n');
            text
        }
    };
    write_atomically(file, &edited)
}

/// `text` with the top-level `key` set to `value`, editing only that spot: the value's own text
/// when the key is there once, else a new first line in the object, indented like the next one.
/// `None` when that can't be done safely; the caller then writes the file whole.
fn edit_json_bool_text(text: &str, document: &JsonFile, key: &str, value: bool) -> Option<String> {
    let header_len = document.header.len();
    let body = &text[header_len..];
    let quoted = format!("\"{key}\"");
    let edited_body = if document.object.contains_key(key) {
        if !document.object.get(key)?.is_boolean() || body.matches(&quoted).count() != 1 {
            return None;
        }
        let at = body.find(&quoted)? + quoted.len();
        let rest = &body[at..];
        let colon = rest.find(':')?;
        if !rest[..colon].trim().is_empty() {
            return None;
        }
        let after_colon = &rest[colon + 1..];
        let spaces = after_colon.len() - after_colon.trim_start().len();
        let value_start = at + colon + 1 + spaces;
        let old = if body[value_start..].starts_with("true") {
            "true"
        } else if body[value_start..].starts_with("false") {
            "false"
        } else {
            return None;
        };
        format!(
            "{}{}{}",
            &body[..value_start],
            value,
            &body[value_start + old.len()..]
        )
    } else {
        let open = body.find('{')?;
        let after = &body[open + 1..];
        if after.trim_start().starts_with('}') {
            return None;
        }
        let newline_indent = after
            .strip_prefix("\r\n")
            .map(|rest| ("\r\n", rest))
            .or_else(|| after.strip_prefix('\n').map(|rest| ("\n", rest)));
        let insert = match newline_indent {
            Some((newline, rest)) => {
                let indent: String = rest
                    .chars()
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .collect();
                format!("{newline}{indent}{quoted}: {value},")
            }
            None => format!(" {quoted}: {value},"),
        };
        format!("{}{}{}", &body[..open + 1], insert, after)
    };
    let result = format!("{}{}", document.header, edited_body);
    // Only an edit that reads back as the same object with the key set is kept.
    match serde_json::from_str::<Value>(&result[header_len..]) {
        Ok(Value::Object(object)) => {
            let mut expected = document.object.clone();
            expected.insert(key.to_string(), Value::Bool(value));
            (object == expected).then_some(result)
        }
        _ => None,
    }
}

/// Sets `[features] memories = on` in a Codex config, with `toml_edit` so every other line and
/// comment stays as it was. A missing file is made with just that table.
fn write_codex_feature(file: &Path, on: bool) -> io::Result<()> {
    let text = read_text(file)?.unwrap_or_default();
    let mut document = text
        .parse::<DocumentMut>()
        .map_err(|error| io::Error::other(format!("it is not valid TOML ({error})")))?;
    if document
        .get("features")
        .and_then(|features| features.get(CODEX_FEATURE))
        .and_then(|value| value.as_bool())
        == Some(on)
    {
        return Ok(());
    }
    let features = document
        .entry("features")
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or_else(|| io::Error::other("its `features` entry is not a table"))?;
    features.insert(CODEX_FEATURE, toml_edit::value(on));
    write_atomically(file, &document.to_string())
}

// ---------- Dismissed notices ----------

fn read_dismissed(state_file: &Path) -> Vec<String> {
    read_json_object(state_file)
        .ok()
        .flatten()
        .and_then(|document| document.object.get("dismissed").cloned())
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|value| value.as_str().map(str::to_string))
        .collect()
}

fn dismiss(state_file: &Path, agent: Agent) -> io::Result<()> {
    let mut document = read_json_object(state_file)?.unwrap_or_default();
    let list = document
        .object
        .entry("dismissed".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    if !list.is_array() {
        *list = Value::Array(Vec::new());
    }
    let list = list.as_array_mut().expect("list was just made an array");
    if !list.iter().any(|value| value.as_str() == Some(agent.id())) {
        list.push(json!(agent.id()));
    }
    write_json_object(state_file, &document)
}
