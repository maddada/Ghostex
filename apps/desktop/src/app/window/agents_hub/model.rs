//! The Agents Hub library as gxserver answers it (`/api/readAgentsHub` and the skill, file and
//! add routes, server/src/agents_hub/model.rs), the views the Hub moves between, and the pure
//! rules the views apply to the answer (search, ordering, how an agent's copy is named).
use serde::Deserialize;

/// Where the Hub opens when its open message names a place (`initialTab`, kept from the tabbed
/// Hub so the Session details panel and Settings > Agents still land somewhere useful).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentsHubTab {
    Skills,
    Mds,
    Hooks,
    Configs,
    Sync,
}

impl AgentsHubTab {
    /// The `initialTab` ids the React modal accepted.
    pub fn from_id(value: &str) -> Option<Self> {
        match value {
            "skills" => Some(AgentsHubTab::Skills),
            "mds" => Some(AgentsHubTab::Mds),
            "hooks" => Some(AgentsHubTab::Hooks),
            "configs" => Some(AgentsHubTab::Configs),
            "sync" => Some(AgentsHubTab::Sync),
            _ => None,
        }
    }

    /// The view that place is in the library.
    pub fn view(self) -> HubView {
        match self {
            AgentsHubTab::Skills | AgentsHubTab::Mds => HubView::Home,
            AgentsHubTab::Hooks => HubView::Hooks,
            AgentsHubTab::Configs => HubView::SettingsFiles,
            AgentsHubTab::Sync => HubView::Sharing,
        }
    }
}

/// A view of the library. Home sits at the bottom of the Hub's stack and "‹ <previous>" pops.
#[derive(Clone, Debug, PartialEq)]
pub enum HubView {
    Home,
    Skill(String),
    File(HubFileTarget),
    Folders,
    BuiltIn(String),
    Hooks,
    Commands,
    SettingsFiles,
    Sharing,
}

impl HubView {
    /// What the back link names when this view is the one under the current view.
    pub fn back_label(&self) -> String {
        match self {
            HubView::Home => "Agents Hub".into(),
            HubView::Skill(name) => name.clone(),
            HubView::File(file) => file.title.clone(),
            HubView::Folders => "Folder files".into(),
            HubView::BuiltIn(_) => "Built into your agents".into(),
            HubView::Hooks => "Hooks".into(),
            HubView::Commands => "Subagents and commands".into(),
            HubView::SettingsFiles => "Agent settings files".into(),
            HubView::Sharing => "Sharing between agents".into(),
        }
    }
}

/// A file the editor view opens: its path, the name it's shown under, one line about where it
/// lives, and the agents expected to read it (instructions only).
#[derive(Clone, Debug, PartialEq)]
pub struct HubFileTarget {
    pub path: String,
    pub title: String,
    pub subtitle: String,
    pub readers: Vec<String>,
    /// Instruction files say who reads them; other files don't.
    pub instructions: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubProject {
    pub path: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubAgent {
    pub id: String,
    pub sync_id: String,
    pub name: String,
    pub icon: String,
    pub can_turn_off: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubProblem {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub detail: String,
    pub agent_id: Option<String>,
    pub action: Option<String>,
    pub action_label: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubInstructionFile {
    pub path: String,
    pub name: String,
    /// "" for the project's own folder, else the folder relative to it.
    pub folder: String,
    pub readers: Vec<String>,
    pub modified_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubEveryProject {
    pub path: String,
    pub exists: bool,
    pub readers: Vec<String>,
    pub not_reading: Vec<String>,
    pub modified_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubInstructions {
    pub project: Vec<HubInstructionFile>,
    pub folders: Vec<HubInstructionFile>,
    pub every_project: HubEveryProject,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubSkillAgent {
    pub agent_id: String,
    /// `shared`, `project` or `own`.
    pub copy: String,
    pub differs: bool,
    /// `auto`, `typed` or `off`.
    pub mode: String,
    pub skill_file: String,
    /// An own copy in another agent's folder (Cursor and OpenCode read Claude's).
    pub folder_of: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubSkill {
    pub name: String,
    pub description: String,
    /// `project`, `shared` or `agent`.
    pub scope: String,
    pub skill_file: String,
    /// `auto`, `typed`, `off` or `varies`.
    pub mode: String,
    pub agents: Vec<HubSkillAgent>,
    pub ghostex: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubBuiltInSkill {
    pub name: String,
    pub description: String,
    pub plugin: Option<String>,
    pub skill_file: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubBuiltIn {
    pub agent_id: String,
    pub skills: Vec<HubBuiltInSkill>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubCommand {
    pub agent_id: String,
    pub name: String,
    /// `command` or `subagent`.
    pub kind: String,
    pub path: String,
    /// `project` or `user`.
    pub scope: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubHook {
    pub agent_id: String,
    pub event: String,
    pub command: String,
    pub path: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubGhostexHooks {
    pub agent_id: String,
    /// `installed`, `outdated` or `missing`.
    pub state: String,
    pub paths: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubHooks {
    pub yours: Vec<HubHook>,
    pub ghostex: Vec<HubGhostexHooks>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubSettingsFile {
    pub agent_id: String,
    pub name: String,
    pub path: String,
    pub language: String,
    pub internal: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubSharing {
    pub agents_in_step: usize,
    pub agents_needing_changes: usize,
    pub own_copies: Vec<(String, usize)>,
}

/// One `/api/readAgentsHub` answer.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubAnswer {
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

impl HubAnswer {
    pub fn agent(&self, id: &str) -> Option<&HubAgent> {
        self.agents.iter().find(|agent| agent.id == id)
    }

    /// An agent's name as people know it, or its id when it isn't installed.
    pub fn agent_name(&self, id: &str) -> String {
        self.agent(id)
            .map_or_else(|| id.to_string(), |agent| agent.name.clone())
    }

    pub fn skill(&self, name: &str) -> Option<&HubSkill> {
        self.skills.iter().find(|skill| skill.name == name)
    }

    /// The library's skills in the order Home lists them: this project's, then the shared ones,
    /// then those only in an agent's own folder, each by name; filtered by `query`.
    pub fn ordered_skills(&self, query: &str) -> Vec<&HubSkill> {
        let needle = query.trim().to_lowercase();
        let mut skills: Vec<&HubSkill> = self
            .skills
            .iter()
            .filter(|skill| {
                needle.is_empty()
                    || skill.name.to_lowercase().contains(&needle)
                    || skill.description.to_lowercase().contains(&needle)
            })
            .collect();
        skills.sort_by_key(|skill| {
            let rank = match skill.scope.as_str() {
                "project" => 0,
                "shared" => 1,
                _ => 2,
            };
            (rank, skill.name.to_lowercase())
        });
        skills
    }

    /// How many skills the agents brought with them, all agents together.
    pub fn built_in_count(&self) -> usize {
        self.built_in.iter().map(|agent| agent.skills.len()).sum()
    }
}

/// One `/api/readAgentsHubSkill` answer.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubSkillDetail {
    pub skill: HubSkill,
    pub folder: String,
    pub files: Vec<HubSkillFile>,
    pub cannot_turn_off: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubSkillFile {
    pub path: String,
    pub relative: String,
    pub modified_ms: Option<u64>,
}

/// One `/api/compareAgentsHubSkill` answer.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubCompare {
    pub shared: HubCompareSide,
    pub own: HubCompareSide,
    pub changed_files: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubCompareSide {
    pub skill_file: String,
    pub content: String,
}

/// One skills.sh result (`/api/searchAgentsHubSkills`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubSearchResult {
    pub id: String,
    pub name: String,
    pub source: String,
    pub installs: u64,
}

/// One `/api/previewAgentsHubSkill` answer.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubPreview {
    pub repository: String,
    pub skills: Vec<HubPreviewSkill>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubPreviewSkill {
    pub folder: String,
    pub name: String,
    pub description: String,
    pub content: String,
    pub file_count: usize,
}

/// How a skill's mode reads in a row: nothing for the usual "when it fits".
pub fn mode_label(mode: &str) -> Option<&'static str> {
    match mode {
        "typed" => Some("Only when typed"),
        "off" => Some("Off"),
        "varies" => Some("Varies"),
        _ => None,
    }
}

/// Which copy an agent gets, as its row on a skill's page says it.
pub fn copy_label(row: &HubSkillAgent, answer: &HubAnswer) -> String {
    match row.copy.as_str() {
        "shared" => "Shared copy".into(),
        "project" => "This project's copy".into(),
        _ => match row.folder_of.as_deref() {
            Some(owner) => format!("{}'s copy", answer.agent_name(owner)),
            None if row.differs => "Its own copy · different".into(),
            None => "Its own copy".into(),
        },
    }
}

/// "Claude, Codex and Pi"; "All agents" when every installed agent is named.
pub fn agent_names(ids: &[String], answer: &HubAnswer) -> String {
    if !answer.agents.is_empty()
        && answer
            .agents
            .iter()
            .all(|agent| ids.iter().any(|id| *id == agent.id))
    {
        return "All agents".into();
    }
    let names: Vec<String> = answer
        .agents
        .iter()
        .filter(|agent| ids.iter().any(|id| *id == agent.id))
        .map(|agent| agent.name.clone())
        .collect();
    join_names(&names)
}

/// "A", "A and B", "A, B and C".
pub fn join_names(names: &[String]) -> String {
    match names.len() {
        0 => String::new(),
        1 => names[0].clone(),
        n => format!("{} and {}", names[..n - 1].join(", "), names[n - 1]),
    }
}

/// "a, b, c and 4 more".
pub fn some_names(names: &[String], shown: usize) -> String {
    if names.len() <= shown {
        return names.join(", ");
    }
    format!(
        "{} and {} more",
        names[..shown].join(", "),
        names.len() - shown
    )
}

/// "Edited 2h ago" style age of a file's last change.
pub fn edited_ago(modified_ms: Option<u64>) -> Option<String> {
    let modified = modified_ms?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis() as u64;
    let minutes = now.saturating_sub(modified) / 60_000;
    Some(match minutes {
        0 => "Edited just now".into(),
        1..=59 => format!("Edited {minutes}m ago"),
        60..=1439 => format!("Edited {}h ago", minutes / 60),
        _ => format!("Edited {}d ago", minutes / 1440),
    })
}

/// The Kit highlighter's language for a file path.
pub fn editor_language_for_path(path: &str) -> &'static str {
    let extension = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "md" | "mdc" => "markdown",
        "json" | "jsonc" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "sh" | "bash" | "zsh" => "bash",
        "js" | "mjs" | "cjs" => "javascript",
        "ts" | "mts" => "typescript",
        "py" => "python",
        _ => "text",
    }
}
