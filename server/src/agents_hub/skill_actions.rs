//! Changing one skill: how agents use it, removing it, comparing an agent's own copy with the
//! shared one, and giving an agent the shared copy. Anything removed or replaced is moved into
//! Agent Sync's backup folder, never deleted, so it can be put back.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::agents::installed_agents;
use super::files::skill_folder_files;
use super::frontmatter;
use super::model::{HubAgent, HubSkill};
use super::read::{build, project_param};
use super::skills::shared_skills_root;
use super::switches;
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;
use crate::platform::kept_file::read_text_if_there;

fn failed(message: impl Into<String>) -> DomainStateError {
    DomainStateError::bad_request(message.into())
}

fn name_param(params: &Map<String, Value>) -> Result<String, DomainStateError> {
    params
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| {
            !name.is_empty() && !name.contains(['/', '\\']) && *name != ".." && *name != "."
        })
        .map(str::to_string)
        .ok_or_else(|| failed("Which skill? The request named none."))
}

/// The skill named in `params`, as a fresh read of the Hub has it, with the installed agents.
fn find_skill(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<(HubSkill, Vec<HubAgent>, Option<PathBuf>), DomainStateError> {
    let name = name_param(params)?;
    let project = project_param(params)?;
    let (answer, _) = build(paths, project.as_deref());
    let skill = answer
        .skills
        .into_iter()
        .find(|skill| skill.name == name)
        .ok_or_else(|| failed(format!("No agent has a skill named {name} any more.")))?;
    Ok((skill, answer.agents, project))
}

fn backup_root() -> PathBuf {
    ghostex_agent_sync::fsx::default_backup_root()
}

/// Moves `path` (a folder, file or link) into the backup folder; returns where it went.
fn back_up(home: &Path, path: &Path, stamp: &str) -> Result<PathBuf, DomainStateError> {
    let target = ghostex_agent_sync::fsx::backup_path(path, home, &backup_root(), stamp);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| failed(format!("Couldn't make a backup: {error}")))?;
    }
    fs::rename(path, &target)
        .or_else(|_| copy_then_remove(path, &target))
        .map_err(|error| {
            failed(format!(
                "Couldn't move {} to the backup: {error}",
                path.display()
            ))
        })?;
    Ok(target)
}

fn copy_then_remove(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        copy_dir(from, to)?;
        fs::remove_dir_all(from)
    } else {
        fs::copy(from, to)?;
        fs::remove_file(from)
    }
}

pub(crate) fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// `/api/readAgentsHubSkill`: the skill's row, its files, and the agents that can't turn it off.
pub(crate) fn read_agents_hub_skill(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let (skill, agents, _) = find_skill(paths, params)?;
    let folder = Path::new(&skill.skill_file)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let cannot_turn_off: Vec<&str> = skill
        .agents
        .iter()
        .filter(|row| {
            !agents
                .iter()
                .any(|agent| agent.id == row.agent_id && agent.can_turn_off)
        })
        .map(|row| row.agent_id.as_str())
        .collect();
    Ok(json!({
        "skill": skill,
        "folder": folder.to_string_lossy(),
        "files": skill_folder_files(&folder),
        "cannotTurnOff": cannot_turn_off,
    }))
}

/// `/api/setAgentsHubSkillMode {name, mode: auto|typed|off, agentId?}`.
///
/// `auto` and `typed` are written into the skill's own files (`disable-model-invocation` in each
/// SKILL.md the agents use, `policy.allow_implicit_invocation` in `agents/openai.yaml`), so they
/// reach every agent that reads that copy, and any Off switch for the skill is cleared. `off` sets
/// Claude's and Codex's own switches; other agents have none and keep the skill.
pub(crate) fn set_agents_hub_skill_mode(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let (skill, agents, _) = find_skill(paths, params)?;
    let mode = params.get("mode").and_then(Value::as_str).unwrap_or("");
    let only = params.get("agentId").and_then(Value::as_str);
    let targets: Vec<&super::model::HubSkillAgent> = skill
        .agents
        .iter()
        .filter(|row| only.is_none_or(|only| only == row.agent_id))
        .collect();
    if targets.is_empty() {
        return Err(failed("That agent doesn't have this skill."));
    }
    let home = &paths.home_dir;
    let touches = |agent: &str| targets.iter().any(|row| row.agent_id == agent);
    let mut not_reached = Vec::new();
    match mode {
        "auto" | "typed" => {
            let manual = mode == "typed";
            // A per-agent change of a copy other agents share would change it for them too.
            let files: BTreeSet<PathBuf> = if only.is_some() {
                targets
                    .iter()
                    .map(|row| PathBuf::from(&row.skill_file))
                    .collect()
            } else {
                skill
                    .agents
                    .iter()
                    .map(|row| PathBuf::from(&row.skill_file))
                    .chain(std::iter::once(PathBuf::from(&skill.skill_file)))
                    .collect()
            };
            // Only Codex reads `agents/openai.yaml`: the copy Codex loads and the shared one.
            let shared_root = shared_skills_root(home);
            let codex_reads = |file: &Path| {
                file.starts_with(&shared_root)
                    || skill
                        .agents
                        .iter()
                        .any(|row| row.agent_id == "codex" && Path::new(&row.skill_file) == file)
            };
            for file in &files {
                let text = fs::read_to_string(file).map_err(|error| {
                    failed(format!("Couldn't open {}: {error}", file.display()))
                })?;
                let updated = frontmatter::with_manual_only(&text, manual);
                if updated != text {
                    fs::write(file, updated).map_err(|error| {
                        failed(format!("Couldn't save {}: {error}", file.display()))
                    })?;
                }
                let Some(dir) = file.parent().filter(|_| codex_reads(file)) else {
                    continue;
                };
                let yaml = dir.join("agents").join("openai.yaml");
                let existing = read_text_if_there(&yaml).map_err(|error| {
                    failed(format!("Couldn't read {}: {error}", yaml.display()))
                })?;
                let Some(text) =
                    frontmatter::openai_yaml_with_manual_only(existing.as_deref(), manual)
                else {
                    continue;
                };
                if existing.as_deref() == Some(text.as_str()) {
                    continue;
                }
                if text.trim().is_empty() {
                    // Nothing left in it: take the file (and an emptied `agents/`) away.
                    if existing.is_some() {
                        fs::remove_file(&yaml).map_err(|error| {
                            failed(format!("Couldn't save {}: {error}", yaml.display()))
                        })?;
                        let _ = fs::remove_dir(dir.join("agents"));
                    }
                    continue;
                }
                fs::create_dir_all(dir.join("agents"))
                    .and_then(|_| fs::write(&yaml, text))
                    .map_err(|error| {
                        failed(format!("Couldn't save {}: {error}", yaml.display()))
                    })?;
            }
            if touches("claude") {
                switches::set_claude_override(home, &skill.name, None).map_err(failed)?;
            }
            if touches("codex") {
                switches::set_codex_off(home, &skill.name, false).map_err(failed)?;
            }
        }
        "off" => {
            for row in &targets {
                match row.agent_id.as_str() {
                    "claude" => switches::set_claude_override(home, &skill.name, Some("off"))
                        .map_err(failed)?,
                    "codex" => switches::set_codex_off(home, &skill.name, true).map_err(failed)?,
                    other => not_reached.push(
                        agents
                            .iter()
                            .find(|agent| agent.id == other)
                            .map_or(other.to_string(), |agent| agent.name.clone()),
                    ),
                }
            }
        }
        _ => return Err(failed("Pick When it fits, Only when typed, or Off.")),
    }
    Ok(json!({ "ok": true, "notReached": not_reached }))
}

/// `/api/removeAgentsHubSkill {name}`: moves every copy the agents use into the backup folder and
/// takes away the links to them, and clears the skill's Off switches.
pub(crate) fn remove_agents_hub_skill(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let (skill, _, _) = find_skill(paths, params)?;
    let home = &paths.home_dir;
    let stamp = ghostex_agent_sync::now_backup_stamp();
    let mut folders: BTreeSet<PathBuf> = BTreeSet::new();
    for file in skill
        .agents
        .iter()
        .map(|row| row.skill_file.as_str())
        .chain(std::iter::once(skill.skill_file.as_str()))
    {
        if let Some(folder) = Path::new(file).parent() {
            folders.insert(folder.to_path_buf());
        }
    }
    // Links to the shared copy in every agent's skills folder.
    let shared = shared_skills_root(home).join(&skill.name);
    let shared_real = fs::canonicalize(&shared).ok();
    for (_, spec) in installed_agents(home) {
        if let Some(dir) = spec.skills_dir {
            let link = dir.join(&skill.name);
            let to_shared = ghostex_agent_sync::fsx::absolute_link_target(&link)
                .is_some_and(|target| target == shared || Some(&target) == shared_real.as_ref());
            if to_shared {
                let _ = ghostex_agent_sync::fsx::remove_link(&link);
            }
        }
    }
    let mut moved = Vec::new();
    for folder in folders {
        if ghostex_agent_sync::fsx::is_symlink(&folder) {
            let _ = ghostex_agent_sync::fsx::remove_link(&folder);
            continue;
        }
        let real = fs::canonicalize(&folder).unwrap_or(folder.clone());
        if real.is_dir() {
            moved.push(back_up(home, &real, &stamp)?.to_string_lossy().into_owned());
        }
    }
    if shared.is_dir() && !ghostex_agent_sync::fsx::is_symlink(&shared) {
        moved.push(
            back_up(home, &shared, &stamp)?
                .to_string_lossy()
                .into_owned(),
        );
    }
    let _ = switches::set_claude_override(home, &skill.name, None);
    let _ = switches::set_codex_off(home, &skill.name, false);
    Ok(json!({ "ok": true, "backups": moved }))
}

fn agent_copy<'a>(
    skill: &'a HubSkill,
    agent_id: &str,
) -> Result<&'a super::model::HubSkillAgent, DomainStateError> {
    skill
        .agents
        .iter()
        .find(|row| row.agent_id == agent_id && row.copy == "own")
        .ok_or_else(|| failed("That agent uses the shared copy already."))
}

/// `/api/compareAgentsHubSkill {name, agentId}`: the shared SKILL.md and the agent's own, and the
/// files that differ between the two folders.
pub(crate) fn compare_agents_hub_skill(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let (skill, _, _) = find_skill(paths, params)?;
    let agent_id = params.get("agentId").and_then(Value::as_str).unwrap_or("");
    let own = agent_copy(&skill, agent_id)?;
    let shared_dir = shared_skills_root(&paths.home_dir).join(&skill.name);
    let own_dir = Path::new(&own.skill_file).parent().unwrap_or(Path::new(""));
    let mut names: BTreeSet<String> = BTreeSet::new();
    for dir in [&shared_dir, &own_dir.to_path_buf()] {
        for file in skill_folder_files(dir) {
            if let Some(relative) = file["relative"].as_str() {
                names.insert(relative.to_string());
            }
        }
    }
    let changed: Vec<&String> = names
        .iter()
        .filter(|relative| {
            fs::read(shared_dir.join(relative)).ok() != fs::read(own_dir.join(relative)).ok()
        })
        .collect();
    Ok(json!({
        "shared": {
            "skillFile": shared_dir.join("SKILL.md").to_string_lossy(),
            "content": fs::read_to_string(shared_dir.join("SKILL.md")).unwrap_or_default(),
        },
        "own": {
            "skillFile": own.skill_file,
            "content": fs::read_to_string(&own.skill_file).unwrap_or_default(),
        },
        "changedFiles": changed,
    }))
}

/// `/api/useSharedAgentsHubSkill {name, agentId}`: the agent's own copy goes to the backup folder
/// and the agent gets the shared copy (a link in its skills folder, unless it reads the shared
/// folder by itself).
pub(crate) fn use_shared_agents_hub_skill(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let (skill, _, _) = find_skill(paths, params)?;
    let agent_id = params.get("agentId").and_then(Value::as_str).unwrap_or("");
    let own = agent_copy(&skill, agent_id)?;
    let home = &paths.home_dir;
    let shared = shared_skills_root(home).join(&skill.name);
    if !shared.join("SKILL.md").is_file() {
        return Err(failed(
            "There's no shared copy of this skill to use instead.",
        ));
    }
    let own_dir = Path::new(&own.skill_file)
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| failed("That copy has no folder."))?;
    let stamp = ghostex_agent_sync::now_backup_stamp();
    let backup = back_up(home, &own_dir, &stamp)?;
    let spec = installed_agents(home)
        .into_iter()
        .find(|(agent, _)| agent.id == agent_id)
        .map(|(_, spec)| spec);
    let reads_shared = spec.as_ref().is_some_and(|spec| spec.universal);
    if !reads_shared {
        let link = spec
            .and_then(|spec| spec.skills_dir)
            .map(|dir| dir.join(&skill.name))
            .unwrap_or(own_dir);
        if let Some(parent) = link.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let target = ghostex_agent_sync::fsx::link_target_for(&link, &shared);
        ghostex_agent_sync::fsx::create_dir_link(&target, &link)
            .map_err(|error| failed(format!("Couldn't link the shared copy: {error}")))?;
    }
    Ok(json!({ "ok": true, "backup": backup.to_string_lossy() }))
}
