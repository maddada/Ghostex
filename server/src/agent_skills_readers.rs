//! Which agents on this computer can see a skill Ghostex installed, and the Fix that links it in
//! for one that can't.
//!
//! CDXC:AgentSkills 2026-12-08 DECISION:
//! User picked "Show Installed per agent" for the report where Settings said the Ghostex skills
//! were Installed while Claude said they didn't exist. "Installed" only checked Ghostex's own copy
//! in `~/.agents/skills`; an agent sees a skill only when its own skills folder holds it (Claude Code
//! and the other agents that need a link) or it reads `~/.agents/skills` itself (Codex, Cursor and
//! the rest the Agent Sync catalog marks universal). So each skill now lists every agent on this
//! computer with whether it can see the skill: the agents an install with no agents named links
//! into, each Claude profile in `~/.claude-profiles` and each Claude Swap account (their own config
//! folders, which a plain install never touches), and Fix links Ghostex's copy into the one that
//! can't. Codex profiles read `$HOME/.agents/skills` whatever their CODEX_HOME, so they share
//! Codex's line. "installed" keeps meaning Ghostex's copy is there, for clients that read only it.
//! SEE-ALSO: server/src/machine_integrations.rs (`agents` on each skill, `linkSkill`).

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use crate::{
    agent_skills::{
        self, CANONICAL_AGENT_SKILLS_DIR, GHOSTEX_SKILLS_CLI_AGENT_IDS, GHOSTEX_SKILL_NAME,
    },
    domain::DomainStateError,
};

/// One agent (or Claude profile or account) and the skills folder it reads.
#[derive(Clone, Debug)]
pub(crate) struct SkillReader {
    /// `claude-code`, `codex`, `claude-code:<profile>`, `claude-account:<folder>`.
    pub(crate) id: String,
    pub(crate) name: String,
    /// A sidebar agent icon id (`claude`, `codex`, `cursor-cli`…).
    pub(crate) icon: Option<String>,
    pub(crate) skills_dir: PathBuf,
    /// Reads `~/.agents/skills` too, so Ghostex's copy there is enough.
    pub(crate) reads_canonical: bool,
}

impl SkillReader {
    /// Whether this agent finds `skill` (a `SKILL.md` it can open) where it looks.
    pub(crate) fn sees(&self, home: &Path, skill: &str) -> bool {
        let has = |root: &Path| root.join(skill).join("SKILL.md").is_file();
        has(&self.skills_dir)
            || (self.reads_canonical && has(&home.join(CANONICAL_AGENT_SKILLS_DIR)))
    }
}

/// Every agent on this computer a bundled skill is meant for, in the Agent Sync catalog's order
/// (Claude Code first), with Claude's profiles and Claude Swap accounts right after Claude Code.
/// An agent counts as here when its own folder exists, as for an install that names no agents.
pub(crate) fn skill_readers(home: &Path) -> Vec<SkillReader> {
    use ghostex_agent_sync::AgentKind;
    let catalog = ghostex_agent_sync::agent_catalog(home);
    let mut readers = Vec::new();
    for spec in &catalog {
        if spec.kind != AgentKind::Agent
            || !GHOSTEX_SKILLS_CLI_AGENT_IDS.contains(&spec.id.as_str())
            || !spec.root.is_dir()
        {
            continue;
        }
        let Some(skills_dir) = agent_skills::agent_skill_global_dir(home, &spec.id) else {
            continue;
        };
        readers.push(SkillReader {
            id: spec.id.clone(),
            name: spec.display_name.clone(),
            icon: spec.icon.clone(),
            skills_dir,
            reads_canonical: spec.universal,
        });
        if spec.id == "claude-code" {
            readers.extend(claude_profile_readers(&catalog, &spec.display_name));
            readers.extend(claude_account_readers(home, &spec.display_name));
        }
    }
    readers
}

/// Each `~/.claude-profiles/<name>` the catalog lists, as "Claude Code (<name> profile)".
fn claude_profile_readers(
    catalog: &[ghostex_agent_sync::AgentSpec],
    claude_name: &str,
) -> Vec<SkillReader> {
    catalog
        .iter()
        .filter(|spec| spec.kind == ghostex_agent_sync::AgentKind::Profile)
        .filter_map(|spec| {
            let profile = spec.id.strip_prefix("claude-code:")?;
            Some(SkillReader {
                id: spec.id.clone(),
                name: format!("{claude_name} ({profile} profile)"),
                icon: Some("claude".to_string()),
                skills_dir: spec.skills_dir.clone()?,
                reads_canonical: false,
            })
        })
        .collect()
}

/// Each Claude Swap account's config folder (`<swap root>/sessions/<N>-<email>`), named by the
/// account's email from Claude Swap's own list, else by the folder.
fn claude_account_readers(home: &Path, claude_name: &str) -> Vec<SkillReader> {
    let root = crate::accounts::claude_resets::swap_root(home);
    let Ok(entries) = fs::read_dir(root.join("sessions")) else {
        return Vec::new();
    };
    let accounts: Value = fs::read(root.join("sequence.json"))
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or(Value::Null);
    let mut folders: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .filter(|name| !name.starts_with('.'))
        .collect();
    folders.sort();
    folders
        .into_iter()
        .map(|folder| {
            let slot = folder.split('-').next().unwrap_or_default();
            let label = accounts["accounts"][slot]["email"]
                .as_str()
                .filter(|email| !email.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| folder.clone());
            SkillReader {
                id: format!("claude-account:{folder}"),
                name: format!("{claude_name} ({label})"),
                icon: Some("claude".to_string()),
                skills_dir: root.join("sessions").join(&folder).join("skills"),
                reads_canonical: false,
            }
        })
        .collect()
}

/// The `agents` list of one skill's row: each agent and whether it can see the skill.
pub(crate) fn skill_reader_rows(home: &Path, readers: &[SkillReader], skill: &str) -> Vec<Value> {
    readers
        .iter()
        .map(|reader| {
            json!({
                "id": reader.id,
                "name": reader.name,
                "icon": reader.icon,
                "canSee": reader.sees(home, skill),
            })
        })
        .collect()
}

/// Fix: links Ghostex's copy of `skill` into the skills folder of the agent `reader_id`. Nothing
/// changes when the agent already sees it; a `ghostex` skill of the user's own in that folder is
/// kept (CDXC:AgentSkills 2026-11-20 in agent_skills.rs), unless it is a link that leads nowhere.
pub(crate) fn link_skill_for_reader(
    home: &Path,
    skill: &str,
    reader_id: &str,
) -> Result<(), DomainStateError> {
    let canonical = home.join(CANONICAL_AGENT_SKILLS_DIR).join(skill);
    if !canonical.join("SKILL.md").is_file() {
        return Err(DomainStateError::bad_request(
            "Install the skill first, then fix the agents that can't see it.",
        ));
    }
    let Some(reader) = skill_readers(home)
        .into_iter()
        .find(|reader| reader.id == reader_id)
    else {
        return Err(DomainStateError::bad_request(
            "That agent isn't on this computer anymore.",
        ));
    };
    if reader.sees(home, skill) {
        return Ok(());
    }
    // A Claude Swap account's `skills` is often a link to `~/.claude/skills`: the relative link
    // has to be made in the real folder for it to lead to the right place.
    let skills_dir = fs::canonicalize(&reader.skills_dir).unwrap_or(reader.skills_dir.clone());
    let destination = skills_dir.join(skill);
    let leads_somewhere = fs::metadata(&destination).is_ok();
    if skill == GHOSTEX_SKILL_NAME
        && leads_somewhere
        && agent_skills::is_users_ghostex_entry(&destination, &canonical, &[])
    {
        return Err(DomainStateError::bad_request(format!(
            "A ghostex skill that Ghostex didn't install is in {}, so it was kept. Rename or remove it, then press Fix again.",
            skills_dir.display()
        )));
    }
    agent_skills::link_skill_into_agent_root(&canonical, &destination).map(|_| ())
}
