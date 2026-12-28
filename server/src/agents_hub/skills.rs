//! The skill library: every skill any installed agent loads in the project, grouped by name, with
//! which copy each agent gets and how it uses it. The per-agent lists are the chat's `$` picker's
//! own (`session_chat_skill_list`), so the Hub and the picker always agree.
//!
//! CDXC:AgentLauncher 2026-12-21 WHY:
//! Design A ("One library", Q2129) shows one row per skill for every agent. The old Hub listed the
//! home skill folders by folder name, so a project skill, a plugin's skill and an agent's own
//! differing copy were missing or looked like duplicates. A skill's copies now resolve the way
//! each agent's own loader does (nearest first), skills an agent brings with it (plugins, Codex's
//! `.system`, Cursor's `skills-cursor`) go under "Built into your agents", and an own copy that
//! differs from the shared one is reported as a copy, never as a fault.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use super::frontmatter;
use super::model::{HubAgent, HubBuiltIn, HubBuiltInSkill, HubCommand, HubSkill, HubSkillAgent};
use super::switches::Switches;
use crate::agent_skills::GHOSTEX_AGENT_SKILL_NAMES;
use crate::paths::GxserverPaths;
use crate::session_chat_skills::{
    provider_skill_roots, session_chat_skill_candidates, SessionChatSkill,
};

pub(crate) struct SkillScan {
    pub skills: Vec<HubSkill>,
    pub built_in: Vec<HubBuiltIn>,
    pub commands: Vec<HubCommand>,
}

/// One agent's copy of a library skill.
struct Copy {
    agent_id: String,
    copy: &'static str,
    dir: PathBuf,
    skill_file: PathBuf,
    folder_of: Option<String>,
}

/// The installed agent whose own skills folder (its first home root) is `root`, if not `agent_id`.
fn folder_owner(home: &Path, agents: &[HubAgent], agent_id: &str, root: &Path) -> Option<String> {
    agents
        .iter()
        .filter(|agent| agent.id != agent_id)
        .find(|agent| {
            provider_skill_roots(&agent.id)
                .first()
                .is_some_and(|parts| {
                    parts
                        .iter()
                        .fold(home.to_path_buf(), |path, part| path.join(part))
                        == root
                })
        })
        .map(|agent| agent.id.clone())
}

pub(crate) fn shared_skills_root(home: &Path) -> PathBuf {
    home.join(".agents").join("skills")
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The plugin a cached plugin skill belongs to (`…/plugins/cache/<marketplace>/<plugin>/…`), or the
/// `plugin:` prefix of its name.
fn plugin_name(skill: &SessionChatSkill) -> Option<String> {
    if let Some((plugin, _)) = skill.name.split_once(':') {
        return Some(plugin.to_string());
    }
    let parts: Vec<String> = skill
        .directory_path
        .components()
        .filter_map(|part| match part {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let cache = parts.iter().position(|part| part == "cache")?;
    parts.get(cache + 2).cloned()
}

/// Whether the agent brought this skill with it: a plugin's, Codex's own (`.system`), Cursor's own
/// (`skills-cursor`) or one the Claude app syncs from the Claude account (`skills/synced/<id>/`).
fn built_in(skill: &SessionChatSkill) -> bool {
    if skill.source_kind == "pluginCache" {
        return true;
    }
    let parts: Vec<&str> = skill
        .directory_path
        .components()
        .filter_map(|part| part.as_os_str().to_str())
        .collect();
    parts
        .iter()
        .any(|part| matches!(*part, ".system" | "skills-cursor"))
        || parts.windows(2).any(|pair| pair == ["skills", "synced"])
}

fn is_skill_file(path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()) == Some("SKILL.md")
}

/// The Claude subagents (`.claude/agents/*.md`) of the project and the user.
fn claude_subagents(home: &Path, project: Option<&Path>, into: &mut Vec<HubCommand>) {
    let claude_home = ghostex_paths::agent_homes::claude_default_home(home);
    let mut folders = vec![(claude_home.join("agents"), "user")];
    if let Some(project) = project {
        folders.insert(0, (project.join(".claude").join("agents"), "project"));
    }
    for (folder, scope) in folders {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("md"))
            .collect();
        files.sort();
        for path in files {
            let name = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default();
            into.push(HubCommand {
                agent_id: "claude".into(),
                name,
                kind: "subagent",
                path: path_string(&path),
                scope,
            });
        }
    }
}

/// How `agent_id` uses the copy at `dir`/`skill_file`: its own switch first, then the skill's own
/// manual-only flags.
fn mode_for(
    switches: &Switches,
    agent_id: &str,
    name: &str,
    dir: &Path,
    skill_file: &Path,
) -> &'static str {
    if let Some(mode) = switches.forced_mode(agent_id, name, skill_file) {
        return mode;
    }
    let text = fs::read_to_string(skill_file).unwrap_or_default();
    let manual = if agent_id == "codex" {
        frontmatter::codex_manual_only(dir) || frontmatter::manual_only(&text)
    } else {
        frontmatter::manual_only(&text)
    };
    if manual {
        "typed"
    } else {
        "auto"
    }
}

pub(crate) fn scan_skills(
    paths: &GxserverPaths,
    agents: &[HubAgent],
    project: Option<&Path>,
) -> SkillScan {
    let home = &paths.home_dir;
    let shared_root = canonical(&shared_skills_root(home));
    let switches = Switches::read(home);
    let mut by_name: BTreeMap<String, Vec<Copy>> = BTreeMap::new();
    let mut built_in_by_agent: Vec<HubBuiltIn> = Vec::new();
    let mut commands = Vec::new();
    for agent in agents {
        // Uncollapsed and nearest first, so the first copy of a name is the one the agent loads.
        let (list, _) = session_chat_skill_candidates(paths, &agent.id, project, None);
        let mut names = HashSet::new();
        let mut command_names = HashSet::new();
        let mut own_built_in = Vec::new();
        for skill in list {
            if !is_skill_file(&skill.skill_file_path) {
                if !command_names.insert(skill.name.clone()) {
                    continue;
                }
                commands.push(HubCommand {
                    agent_id: agent.id.clone(),
                    name: skill.name.clone(),
                    kind: "command",
                    path: path_string(&skill.skill_file_path),
                    scope: if skill.source_kind == "repository" {
                        "project"
                    } else {
                        "user"
                    },
                });
                continue;
            }
            if built_in(&skill) {
                let (_, description) = frontmatter::name_and_description(&skill.skill_file_path);
                let shown = skill
                    .name
                    .split_once(':')
                    .map_or(skill.name.as_str(), |(_, name)| name)
                    .to_string();
                if own_built_in
                    .iter()
                    .any(|known: &HubBuiltInSkill| known.name == shown)
                {
                    continue;
                }
                own_built_in.push(HubBuiltInSkill {
                    name: shown,
                    description,
                    plugin: (skill.source_kind == "pluginCache")
                        .then(|| plugin_name(&skill))
                        .flatten(),
                    skill_file: path_string(&skill.skill_file_path),
                    folder_of: folder_owner(home, agents, &agent.id, &skill.root_path),
                });
                continue;
            }
            // Nearest first: the first copy of a name is the one the agent loads.
            if !names.insert(skill.name.clone()) {
                continue;
            }
            let dir = canonical(&skill.directory_path);
            // A link that resolves where the shared entry resolves is the shared copy too.
            let shared_entry = shared_skills_root(home).join(&skill.name);
            let copy = if skill.directory_path.starts_with(shared_skills_root(home))
                || dir.starts_with(&shared_root)
                || (shared_entry.exists() && canonical(&shared_entry) == dir)
            {
                "shared"
            } else if skill.source_kind == "repository" {
                "project"
            } else {
                "own"
            };
            let folder_of = (copy == "own")
                .then(|| folder_owner(home, agents, &agent.id, &skill.root_path))
                .flatten();
            by_name.entry(skill.name.clone()).or_default().push(Copy {
                agent_id: agent.id.clone(),
                copy,
                dir,
                skill_file: skill.skill_file_path.clone(),
                folder_of,
            });
        }
        if !own_built_in.is_empty() {
            own_built_in.sort_by(|a, b| a.name.cmp(&b.name));
            built_in_by_agent.push(HubBuiltIn {
                agent_id: agent.id.clone(),
                skills: own_built_in,
            });
        }
    }
    claude_subagents(home, project, &mut commands);

    let mut hashes: HashMap<PathBuf, Option<String>> = HashMap::new();
    let mut hash = |dir: &Path| {
        hashes
            .entry(dir.to_path_buf())
            .or_insert_with(|| ghostex_agent_sync::fsx::dir_content_hash(dir))
            .clone()
    };
    let mut skills = Vec::new();
    for (name, mut copies) in by_name {
        let shared_dir = shared_root.join(&name);
        let shared_file = shared_dir.join("SKILL.md");
        let has_shared = shared_file.is_file();
        // Codex drops a skill its own config turns off, so it has no copy listed: show it off.
        if has_shared
            && agents.iter().any(|agent| agent.id == "codex")
            && !copies.iter().any(|copy| copy.agent_id == "codex")
            && switches.forced_mode("codex", &name, &shared_file) == Some("off")
        {
            copies.push(Copy {
                agent_id: "codex".into(),
                copy: "shared",
                dir: shared_dir.clone(),
                skill_file: shared_file.clone(),
                folder_of: None,
            });
        }
        let shared_hash = has_shared.then(|| hash(&shared_dir)).flatten();
        let agent_rows: Vec<HubSkillAgent> = agents
            .iter()
            .filter_map(|agent| copies.iter().find(|copy| copy.agent_id == agent.id))
            .map(|copy| HubSkillAgent {
                agent_id: copy.agent_id.clone(),
                copy: copy.copy,
                differs: copy.copy == "own"
                    && shared_hash.is_some()
                    && hash(&copy.dir) != shared_hash,
                mode: mode_for(
                    &switches,
                    &copy.agent_id,
                    &name,
                    &copy.dir,
                    &copy.skill_file,
                ),
                skill_file: path_string(&copy.skill_file),
                folder_of: copy.folder_of.clone(),
            })
            .collect();
        let main_file = if has_shared {
            shared_file.clone()
        } else {
            copies
                .iter()
                .find(|copy| copy.copy == "project")
                .or_else(|| copies.first())
                .map(|copy| copy.skill_file.clone())
                .unwrap_or_default()
        };
        let scope = if copies.iter().any(|copy| copy.copy == "project") {
            "project"
        } else if has_shared {
            "shared"
        } else {
            "agent"
        };
        let mode = match agent_rows.first().map(|row| row.mode) {
            Some(first) if agent_rows.iter().all(|row| row.mode == first) => first,
            Some(_) => "varies",
            None => "auto",
        };
        let (_, description) = frontmatter::name_and_description(&main_file);
        skills.push(HubSkill {
            ghostex: GHOSTEX_AGENT_SKILL_NAMES.contains(&name.as_str()),
            name,
            description,
            scope,
            skill_file: path_string(&main_file),
            mode,
            agents: agent_rows,
        });
    }
    SkillScan {
        skills,
        built_in: built_in_by_agent,
        commands,
    }
}
