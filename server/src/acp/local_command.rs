//! Any ACP agent from a saved local command: each saved command is a Native-only agent with the
//! id `acp-<id>`, started by `ghostex acp-host --agent acp-<id>` through the generic ACP host.
//!
//! CDXC:AgentProviders 2026-11-29 DECISION:
//! User (agent GUI picks, item 11, and mockup Q5527): "Any ACP agent from a local command: a spec built from a saved command, plus a place in Settings to add one. The registry is later, not now." The Settings place is "Works like: Any ACP agent" in the existing Add custom agent form; `ghostex acp-agents add` saves one from a terminal. Either way the host reads the command by id from this computer's own state folder (a Settings agent's is copied there from its saved agent each time it starts or wakes), so a launch line or a session record never carries it. A Settings agent's command is also in the agent list, which Settings Sync copies to the user's other computers. This replaces the 2026-11-29 version that had no Settings place.
//! SEE-ALSO: server/src/ghostex_cli/acp_agents.rs (the verb), server/src/acp/spec.rs `spec_for_family`, packages/gx-protocol/src/session_chat_agents.rs `is_local_acp_agent_label`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use super::spec::AcpAgentSpec;
use crate::platform::kept_file::read_json_to_change;

/// One saved local ACP command.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LocalAcpCommand {
    pub id: String,
    pub name: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_at: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StoreFile {
    #[serde(default)]
    commands: Vec<LocalAcpCommand>,
}

/// The agent id (and Native family) of saved command `id`.
pub(crate) fn family_for_id(id: &str) -> String {
    format!("acp-{id}")
}

/// Whether `family` names a saved local ACP command (`acp-<id>`), saved or not.
pub(crate) fn is_local_family(family: &str) -> bool {
    ghostex_gx_protocol::session_chat_agents::is_local_acp_agent_label(family)
}

/// A valid saved-command id: lower-case letters, digits and dashes, at most 63 (a Settings
/// agent's id is its custom agent id without `custom-`).
pub(crate) fn is_valid_id(id: &str) -> bool {
    is_local_family(&family_for_id(id))
}

/// Turns a name into an id (`"My Agent"` -> `"my-agent"`).
pub(crate) fn id_from_name(name: &str) -> String {
    let mut id = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            id.push(c.to_ascii_lowercase());
        } else if !id.ends_with('-') && !id.is_empty() {
            id.push('-');
        }
        if id.len() >= 40 {
            break;
        }
    }
    id.trim_end_matches('-').to_string()
}

fn store_path() -> PathBuf {
    ghostex_paths::GhostexPaths::resolve()
        .gxserver_state_dir()
        .join("native-acp-commands.json")
}

/// Every saved command, in the order they were added.
pub(crate) fn list() -> Vec<LocalAcpCommand> {
    std::fs::read(store_path())
        .ok()
        .and_then(|raw| serde_json::from_slice::<StoreFile>(&raw).ok())
        .map(usable)
        .unwrap_or_default()
}

fn usable(store: StoreFile) -> Vec<LocalAcpCommand> {
    store
        .commands
        .into_iter()
        .filter(|c| is_valid_id(&c.id) && !c.command.trim().is_empty())
        .collect()
}

/// `list` for a change that writes the store back.
fn list_to_change() -> Result<Vec<LocalAcpCommand>, String> {
    read_json_to_change(&store_path()).map(usable)
}

/// The saved command behind `family` (`acp-<id>`).
pub(crate) fn find(family: &str) -> Option<LocalAcpCommand> {
    let id = family.trim().strip_prefix("acp-")?;
    list().into_iter().find(|c| c.id == id)
}

fn write_store(commands: Vec<LocalAcpCommand>) -> Result<(), String> {
    let path = store_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    }
    let body = serde_json::to_vec_pretty(&StoreFile { commands })
        .map_err(|e| format!("Could not save the command: {e}"))?;
    // A name of its own per write, so two saves at once never write the same file.
    let tmp = path.with_extension(format!(
        "json.{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default()
    ));
    std::fs::write(&tmp, body).map_err(|e| format!("Could not write {}: {e}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, &path).map_err(|e| format!("Could not save {}: {e}", path.display()))?;
    crate::platform::owner_only::restrict_file(&path);
    Ok(())
}

/// How many commands the store keeps.
const MAX_SAVED: usize = 200;

/// A name as one short line of plain text (it is printed into the host's terminal line).
fn plain_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    name.chars().take(80).collect()
}

/// Saves (or replaces, by id) a command. Returns the saved entry.
pub(crate) fn save(id: &str, name: &str, command: &str) -> Result<LocalAcpCommand, String> {
    let id = id.trim();
    if !is_valid_id(id) {
        return Err(format!(
            "\"{id}\" is not a valid id: use lower-case letters, digits and dashes (at most 63)."
        ));
    }
    let name = plain_name(name);
    if name.is_empty() {
        return Err("Give the agent a name.".to_string());
    }
    let command = command.trim();
    if command.is_empty() || command.chars().any(|c| c == '\n' || c == '\r') {
        return Err("Give the command on one line.".to_string());
    }
    if super::spec::tokenize_cli_command(command).is_empty() {
        return Err("The command is empty.".to_string());
    }
    let entry = LocalAcpCommand {
        id: id.to_string(),
        name: name.to_string(),
        command: command.to_string(),
        added_at: Some(crate::presentation::now_iso()),
    };
    let mut commands = list_to_change()?;
    if let Some(existing) = commands.iter_mut().find(|c| c.id == entry.id) {
        *existing = entry.clone();
    } else if commands.len() >= MAX_SAVED {
        return Err(format!(
            "{MAX_SAVED} ACP agents are saved already. Remove one with `ghostex acp-agents remove <id>` first."
        ));
    } else {
        commands.push(entry.clone());
    }
    write_store(commands)?;
    Ok(entry)
}

/// The local family of a custom agent that works like "Any ACP agent" (icon `acp`):
/// `custom-<rest>` becomes `acp-<rest>`.
pub(crate) fn family_for_custom_agent(agent_id: &str) -> Option<String> {
    let rest = agent_id.trim().to_ascii_lowercase();
    let rest = rest.strip_prefix("custom-")?;
    let family = family_for_id(rest);
    is_local_family(&family).then_some(family)
}

/// The saved name of the Any ACP agent `family` (`acp-<id>`: one added with `ghostex acp-agents
/// add`, or a Settings agent with icon `acp` as its host runs it), as its chat shows it. A
/// `custom-<id>` is not taken: only the session says whether that agent is an Any ACP agent.
pub(crate) fn saved_name_for_agent(family: &str) -> Option<String> {
    let family = family.trim();
    if !is_local_family(family) {
        return None;
    }
    let name = plain_name(&find(family)?.name);
    (!name.is_empty()).then_some(name)
}

/// Saves the command of a Settings "Any ACP agent" under its family before it starts, so the host
/// finds it by id like a command saved with `ghostex acp-agents add`. Unchanged entries are left
/// as they are.
pub(crate) fn sync_custom_agent(family: &str, name: &str, command: &str) -> Result<(), String> {
    let id = family
        .strip_prefix("acp-")
        .ok_or_else(|| "Not an ACP agent.".to_string())?;
    if find(family)
        .is_some_and(|saved| saved.name == plain_name(name) && saved.command == command.trim())
    {
        return Ok(());
    }
    save(id, name, command).map(|_| ())
}

/// Removes a saved command. `Ok(false)` when there was none with that id.
pub(crate) fn remove(id: &str) -> Result<bool, String> {
    let mut commands = list_to_change()?;
    let before = commands.len();
    commands.retain(|c| c.id != id.trim());
    if commands.len() == before {
        return Ok(false);
    }
    write_store(commands)?;
    Ok(true)
}

/// The spec of saved command `family`. Specs are `'static`, so each distinct (family, name) is
/// leaked once; there are only as many as the user saved.
pub(crate) fn spec_for(family: &str) -> Option<&'static AcpAgentSpec> {
    static SPECS: OnceLock<Mutex<HashMap<(String, String), &'static AcpAgentSpec>>> =
        OnceLock::new();
    let entry = find(family)?;
    let family = family_for_id(&entry.id);
    let key = (family.clone(), entry.name.clone());
    let mut specs = SPECS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Some(spec) = specs.get(&key) {
        return Some(spec);
    }
    let spec: &'static AcpAgentSpec = Box::leak(Box::new(AcpAgentSpec {
        family: Box::leak(family.into_boxed_str()),
        display_name: Box::leak(plain_name(&entry.name).into_boxed_str()),
        // Resolved from the store at launch (`argv_for`), never from a launch line.
        acp_argv: &[],
        default_cli_bin: "",
        cli_resume_flag: "",
        cli_accept_all_flag: None,
        supports_mid_turn_prompt: false,
    }));
    specs.insert(key, spec);
    Some(spec)
}

/// `(envs, program, args)` of saved command `family`: its own leading `KEY=value` assignments,
/// program and arguments, exactly as the owner saved them.
pub(crate) fn argv_for(family: &str) -> Option<(Vec<(String, String)>, String, Vec<String>)> {
    let entry = find(family)?;
    let tokens = super::spec::tokenize_cli_command(&entry.command);
    let (envs, rest) = super::spec::split_leading_env_assignments(tokens);
    let (program, args) = rest.split_first()?;
    Some((envs, program.clone(), args.to_vec()))
}
