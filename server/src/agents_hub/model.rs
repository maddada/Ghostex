//! The Agents Hub answer every client draws: one computer's agents, what needs attention, the
//! project's instruction files, the skill library, what is built into each agent, hooks, agent
//! settings files and how the agents share the `~/.agents` folder. Plain data, camelCase JSON.

use serde::Serialize;

/// One agent installed on this computer that Ghostex can run.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HubAgent {
    /// The chat's agent id (`claude`, `codex`, `cursor`, `opencode`, `pi`, `hermes`, `grok` …).
    pub id: String,
    /// Agent Sync's id for the same agent (`claude-code`, `github-copilot` …).
    pub sync_id: String,
    pub name: String,
    /// The sidebar's agent icon id, when there is one.
    pub icon: Option<String>,
    /// Has its own per-skill off switch (Claude `skillOverrides`, Codex `[[skills.config]]`).
    pub can_turn_off: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HubProject {
    pub path: String,
    pub name: String,
}

/// A problem Ghostex checked for itself; nothing guessed lands here.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HubProblem {
    pub id: String,
    /// `hooksMissing`, `hooksOutdated`, `claudeSkipsAgentsMd`, `rulesFileCut`, `brokenSkillLinks`.
    pub kind: &'static str,
    pub title: String,
    pub detail: String,
    pub agent_id: Option<String>,
    /// What the row's button does (`repairHooks`, `addClaudeImport`, `fixBrokenLinks`), if it has one.
    pub action: Option<&'static str>,
    pub action_label: Option<&'static str>,
    /// `rulesFileCut` only: the file, and how much of it each agent reads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rules_file: Option<HubRulesFile>,
}

/// A rules file that at least one agent used in the project doesn't read to the end.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HubRulesFile {
    pub path: String,
    /// `AGENTS.md`, or a `~/…` path for one outside the project.
    pub name: String,
    pub size_bytes: usize,
    /// The agent that stops first comes first.
    pub readers: Vec<HubRulesReader>,
}

/// How far one agent reads a rules file.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HubRulesReader {
    pub agent_id: String,
    pub name: String,
    pub limit_bytes: usize,
    pub limit_kb: usize,
    /// How much of the file it reads, rounded down.
    pub percent: usize,
    /// The first heading it never sees, when there is one.
    pub heading: Option<String>,
    /// That heading's line, or the line where it stops, counted from 1.
    pub line: usize,
    /// The other files that fill the same limit.
    pub with: Vec<String>,
}

/// One instruction file an agent reads.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HubInstructionFile {
    pub path: String,
    pub name: String,
    /// The folder inside the project it applies to (`""` for the project itself).
    pub folder: String,
    /// The agents expected to read it, by the agents' own rules (agent ids).
    pub readers: Vec<String>,
    pub modified_ms: Option<u64>,
}

/// Rules for every project: Agent Sync's `~/.agents/main.md`, which agents' own instruction
/// files point at.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HubEveryProject {
    pub path: String,
    pub exists: bool,
    /// Agents whose own instruction file points at it.
    pub readers: Vec<String>,
    /// Installed agents with an instruction file that does not point at it yet.
    pub not_reading: Vec<String>,
    pub modified_ms: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HubInstructions {
    /// The project's own AGENTS.md / CLAUDE.md files at its top folder.
    pub project: Vec<HubInstructionFile>,
    /// The same files in folders inside the project; each applies only in its folder.
    pub folders: Vec<HubInstructionFile>,
    pub every_project: HubEveryProject,
}

/// How an agent uses a skill: `auto` (when it fits), `typed` (only when you type `/name`) or `off`.
pub(crate) type SkillMode = &'static str;

/// Which copy of a skill one agent gets.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HubSkillAgent {
    pub agent_id: String,
    /// `shared` (the `~/.agents/skills` copy, linked or read directly), `project` (the project's
    /// own) or `own` (a folder of the agent's own).
    pub copy: &'static str,
    /// An own copy whose files differ from the shared copy of the same name.
    pub differs: bool,
    pub mode: SkillMode,
    pub skill_file: String,
    /// For an own copy in another agent's folder (Cursor and OpenCode read Claude's), that agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder_of: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HubSkill {
    pub name: String,
    pub description: String,
    /// `project`, `shared` or `agent` (only in some agents' own folders).
    pub scope: &'static str,
    /// The SKILL.md of the copy the page shows: the shared one, else the project's, else the
    /// first agent's own.
    pub skill_file: String,
    /// `auto`, `typed`, `off` or `varies` when the agents differ.
    pub mode: &'static str,
    pub agents: Vec<HubSkillAgent>,
    /// One of Ghostex's own skills.
    pub ghostex: bool,
}

/// A skill an agent brought with it or got from a plugin or its account.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HubBuiltInSkill {
    pub name: String,
    pub description: String,
    /// The plugin it comes from, or `None` for one the agent ships.
    pub plugin: Option<String>,
    pub skill_file: String,
    /// For one in another agent's folder (Antigravity reads Claude's), that agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder_of: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HubBuiltIn {
    pub agent_id: String,
    pub skills: Vec<HubBuiltInSkill>,
}

/// A slash command or subagent file.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HubCommand {
    pub agent_id: String,
    pub name: String,
    /// `command` or `subagent`.
    pub kind: &'static str,
    pub path: String,
    /// `project` or `user`.
    pub scope: &'static str,
}

/// A hook you added to an agent's settings.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HubHook {
    pub agent_id: String,
    pub event: String,
    pub command: String,
    /// The settings file it is in.
    pub path: String,
}

/// Ghostex's own hooks in one agent.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HubGhostexHooks {
    pub agent_id: String,
    /// `installed`, `outdated` or `missing`.
    pub state: &'static str,
    pub paths: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HubHooks {
    pub yours: Vec<HubHook>,
    pub ghostex: Vec<HubGhostexHooks>,
}

/// One agent settings file (opened in the editor, never shown on Home).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HubSettingsFile {
    pub agent_id: String,
    pub name: String,
    pub path: String,
    pub language: &'static str,
    /// A file the agent writes for itself (accounts, caches); listed under a fold.
    pub internal: bool,
}

/// How the agents share `~/.agents` (Agent Sync), in one line for Home.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HubSharing {
    pub agents_in_step: usize,
    pub agents_needing_changes: usize,
    /// Agents keeping their own copy of at least one shared skill: `(agent id, copies)`.
    pub own_copies: Vec<(String, usize)>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentsHubAnswer {
    pub generated_at: String,
    pub project: Option<HubProject>,
    pub agents: Vec<HubAgent>,
    pub attention: Vec<HubProblem>,
    pub instructions: HubInstructions,
    pub skills: Vec<HubSkill>,
    pub built_in: Vec<HubBuiltIn>,
    pub commands: Vec<HubCommand>,
    pub hooks: HubHooks,
    pub settings_files: Vec<HubSettingsFile>,
    pub sharing: HubSharing,
}
