//! The Agents Hub library as gxserver answers it (`/api/readAgentsHub` and the skill, file and
//! add routes, server/src/agents_hub/model.rs), the views the Hub moves between, and the pure
//! rules the views apply to the answer (search, ordering, how an agent's copy is named).
use serde::Deserialize;

/// Where the Hub opens when its open message names a place (`initialTab`, kept from the tabbed
/// Hub so the Session details panel and Settings > Agents still land somewhere useful).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentsHubTab {
    Skills,
    Mds,
    Hooks,
    Configs,
    Sync,
}

impl AgentsHubTab {
    /// The `initialTab` ids the React modal accepted.
    pub(crate) fn from_id(value: &str) -> Option<Self> {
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
    pub(crate) fn view(self) -> HubView {
        match self {
            AgentsHubTab::Skills | AgentsHubTab::Mds => HubView::Home,
            AgentsHubTab::Hooks => HubView::Hooks,
            AgentsHubTab::Configs => HubView::SettingsFiles,
            AgentsHubTab::Sync => HubView::Sharing,
        }
    }
}

/// A view of the library. Home sits at the bottom of the Hub's stack; the parts beside it in the strip
/// of icons come next, and what one of them opened after that.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum HubView {
    Home,
    Attention,
    Instructions,
    /// Every skill, or only the open project's.
    Skills {
        project: bool,
    },
    Skill(String),
    File(HubFileTarget),
    BuiltIn(String),
    /// One skill an agent brought with it, to read.
    BuiltInSkill(HubReadTarget),
    Hooks,
    Commands,
    SettingsFiles,
    Sharing,
}

impl HubView {
    /// What the back link names when this view is the one under the current view.
    pub(crate) fn back_label(&self) -> String {
        match self {
            HubView::Home => "Agents Hub".into(),
            HubView::Attention => "Needs attention".into(),
            HubView::Instructions => "Instruction files".into(),
            HubView::Skills { project: true } => "This project's skills".into(),
            HubView::Skills { project: false } => "All skills".into(),
            HubView::Skill(name) => name.clone(),
            HubView::File(file) => file.title.clone(),
            HubView::BuiltIn(_) => "Built into your agents".into(),
            HubView::BuiltInSkill(target) => target.name.clone(),
            HubView::Hooks => "Hooks".into(),
            HubView::Commands => "Subagents and commands".into(),
            HubView::SettingsFiles => "Agent settings files".into(),
            HubView::Sharing => "Sharing between agents".into(),
        }
    }

    /// One of the strip's icons under Home.
    pub(crate) fn is_part(&self) -> bool {
        self.has_list() || matches!(self, HubView::Attention | HubView::Hooks | HubView::Sharing)
    }

    /// A part that is a list with what is picked in it beside it.
    pub(crate) fn has_list(&self) -> bool {
        matches!(
            self,
            HubView::Instructions
                | HubView::Skills { .. }
                | HubView::BuiltIn(_)
                | HubView::Commands
                | HubView::SettingsFiles
        )
    }

    /// Whether both show the same thing, however each was reached (a file at another line).
    pub(crate) fn same_thing(&self, other: &HubView) -> bool {
        match (self, other) {
            (HubView::File(a), HubView::File(b)) => a.path == b.path && a.place == b.place,
            _ => self == other,
        }
    }
}

/// A file the editor view opens: its path, the name it's shown under, one line about where it
/// lives, and the agents expected to read it (instructions only).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct HubFileTarget {
    pub(crate) path: String,
    pub(crate) title: String,
    pub(crate) subtitle: String,
    pub(crate) readers: Vec<String>,
    /// Instruction files say who reads them; other files don't.
    pub(crate) instructions: bool,
    /// The line to open at, from 1.
    pub(crate) line: Option<usize>,
    /// The other computer the file is on; `None` for this one.
    pub(crate) place: Option<HubPlace>,
}

/// A skill an agent brought with it, as its reading page shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct HubReadTarget {
    pub(crate) agent_id: String,
    /// The agent whose folder it is in, when that is another one.
    pub(crate) folder_of: Option<String>,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) plugin: Option<String>,
    pub(crate) skill_file: String,
}

impl HubReadTarget {
    pub(crate) fn new(agent_id: &str, skill: &HubBuiltInSkill) -> Self {
        Self {
            agent_id: agent_id.to_string(),
            folder_of: skill.folder_of.clone(),
            name: skill.name.clone(),
            description: skill.description.clone(),
            plugin: skill.plugin.clone(),
            skill_file: skill.skill_file.clone(),
        }
    }
}

/// A project on another computer, for the rules files found there.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubPlace {
    pub(crate) machine_id: String,
    pub(crate) machine_name: String,
    pub(crate) project_path: String,
}

/// `AgentsHubModalCommand::ReadOtherComputer`'s answer: where the open project is, and what needs
/// attention there.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubElsewhere {
    pub(crate) place: HubPlace,
    pub(crate) attention: Vec<HubProblem>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubProject {
    pub(crate) path: String,
    pub(crate) name: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubAgent {
    pub(crate) id: String,
    pub(crate) sync_id: String,
    pub(crate) name: String,
    pub(crate) icon: String,
    pub(crate) can_turn_off: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubProblem {
    pub(crate) id: String,
    pub(crate) kind: String,
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) agent_id: Option<String>,
    pub(crate) action: Option<String>,
    pub(crate) action_label: Option<String>,
    /// `rulesFileCut`: the file, and how much of it each agent reads.
    pub(crate) rules_file: Option<HubRulesFile>,
    /// The other computer this is about; `None` for this one.
    #[serde(skip)]
    pub(crate) place: Option<HubPlace>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubRulesFile {
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) size_bytes: usize,
    /// The agent that stops first comes first.
    pub(crate) readers: Vec<HubRulesReader>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubRulesReader {
    pub(crate) name: String,
    pub(crate) limit_bytes: usize,
    pub(crate) limit_kb: usize,
    pub(crate) percent: usize,
    pub(crate) heading: Option<String>,
    pub(crate) line: usize,
    /// The other files that fill the same limit.
    pub(crate) with: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubInstructionFile {
    pub(crate) path: String,
    pub(crate) name: String,
    /// "" for the project's own folder, else the folder relative to it.
    pub(crate) folder: String,
    pub(crate) readers: Vec<String>,
    pub(crate) modified_ms: Option<u64>,
}

impl HubInstructionFile {
    /// The file as the editor opens it.
    pub(crate) fn target(&self, project: &HubProject) -> HubFileTarget {
        let place = if self.folder.is_empty() {
            "project folder"
        } else {
            &self.folder
        };
        HubFileTarget {
            path: self.path.clone(),
            title: self.name.clone(),
            subtitle: format!("{} · {place}", project.name),
            readers: self.readers.clone(),
            instructions: true,
            ..HubFileTarget::default()
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubEveryProject {
    pub(crate) path: String,
    pub(crate) exists: bool,
    pub(crate) readers: Vec<String>,
    pub(crate) not_reading: Vec<String>,
    pub(crate) modified_ms: Option<u64>,
}

impl HubEveryProject {
    pub(crate) fn target(&self) -> HubFileTarget {
        HubFileTarget {
            path: self.path.clone(),
            title: "Rules for every project".into(),
            subtitle: "~/.agents/main.md".into(),
            readers: self.readers.clone(),
            instructions: true,
            ..HubFileTarget::default()
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubInstructions {
    pub(crate) project: Vec<HubInstructionFile>,
    pub(crate) folders: Vec<HubInstructionFile>,
    pub(crate) every_project: HubEveryProject,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubSkillAgent {
    pub(crate) agent_id: String,
    /// `shared`, `project` or `own`.
    pub(crate) copy: String,
    pub(crate) differs: bool,
    /// `auto`, `typed` or `off`.
    pub(crate) mode: String,
    pub(crate) skill_file: String,
    /// An own copy in another agent's folder (Cursor and OpenCode read Claude's).
    pub(crate) folder_of: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubSkill {
    pub(crate) name: String,
    pub(crate) description: String,
    /// `project`, `shared` or `agent`.
    pub(crate) scope: String,
    pub(crate) skill_file: String,
    /// `auto`, `typed`, `off` or `varies`.
    pub(crate) mode: String,
    pub(crate) agents: Vec<HubSkillAgent>,
    pub(crate) ghostex: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubBuiltInSkill {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) plugin: Option<String>,
    pub(crate) skill_file: String,
    /// One in another agent's folder (Antigravity reads Claude's), that agent.
    pub(crate) folder_of: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubBuiltIn {
    pub(crate) agent_id: String,
    pub(crate) skills: Vec<HubBuiltInSkill>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubCommand {
    pub(crate) agent_id: String,
    pub(crate) name: String,
    /// `command` or `subagent`.
    pub(crate) kind: String,
    pub(crate) path: String,
    /// `project` or `user`.
    pub(crate) scope: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubHook {
    pub(crate) agent_id: String,
    pub(crate) event: String,
    pub(crate) command: String,
    pub(crate) path: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubGhostexHooks {
    pub(crate) agent_id: String,
    /// `installed`, `outdated` or `missing`.
    pub(crate) state: String,
    pub(crate) paths: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubHooks {
    pub(crate) yours: Vec<HubHook>,
    pub(crate) ghostex: Vec<HubGhostexHooks>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubSettingsFile {
    pub(crate) agent_id: String,
    pub(crate) name: String,
    pub(crate) path: String,
    pub(crate) language: String,
    pub(crate) internal: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubSharing {
    pub(crate) agents_in_step: usize,
    pub(crate) agents_needing_changes: usize,
    pub(crate) own_copies: Vec<(String, usize)>,
}

/// One `/api/readAgentsHub` answer.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubAnswer {
    pub(crate) generated_at: String,
    pub(crate) project: Option<HubProject>,
    pub(crate) agents: Vec<HubAgent>,
    pub(crate) attention: Vec<HubProblem>,
    pub(crate) instructions: HubInstructions,
    pub(crate) skills: Vec<HubSkill>,
    pub(crate) built_in: Vec<HubBuiltIn>,
    pub(crate) commands: Vec<HubCommand>,
    pub(crate) hooks: HubHooks,
    pub(crate) settings_files: Vec<HubSettingsFile>,
    pub(crate) sharing: HubSharing,
}

impl HubAnswer {
    pub(crate) fn agent(&self, id: &str) -> Option<&HubAgent> {
        self.agents.iter().find(|agent| agent.id == id)
    }

    /// An agent's name as people know it, or its id when it isn't installed.
    pub(crate) fn agent_name(&self, id: &str) -> String {
        self.agent(id)
            .map_or_else(|| id.to_string(), |agent| agent.name.clone())
    }

    pub(crate) fn skill(&self, name: &str) -> Option<&HubSkill> {
        self.skills.iter().find(|skill| skill.name == name)
    }

    /// The library's skills in the order Home lists them: this project's, then the shared ones,
    /// then those only in an agent's own folder, each by name; filtered by `query`.
    pub(crate) fn ordered_skills(&self, query: &str) -> Vec<&HubSkill> {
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

    /// The AGENTS.md of a project that has none yet: Save creates it.
    pub(crate) fn new_instructions(&self, project: &HubProject) -> HubFileTarget {
        HubFileTarget {
            path: format!("{}/AGENTS.md", project.path.trim_end_matches('/')),
            title: "AGENTS.md".into(),
            subtitle: format!("{} · project folder", project.name),
            readers: self.agents.iter().map(|agent| agent.id.clone()).collect(),
            instructions: true,
            ..HubFileTarget::default()
        }
    }

    /// The instruction file at `path`, when it is one of the listed ones.
    pub(crate) fn instructions_at(&self, path: &str) -> Option<HubFileTarget> {
        let every = &self.instructions.every_project;
        if every.exists && every.path == path {
            return Some(every.target());
        }
        let project = self.project.as_ref()?;
        self.instructions
            .project
            .iter()
            .chain(&self.instructions.folders)
            .find(|file| file.path == path)
            .map(|file| file.target(project))
    }

    /// The built-in skill whose SKILL.md is `path`.
    pub(crate) fn built_in_at(&self, path: &str) -> Option<HubReadTarget> {
        self.built_in.iter().find_map(|agent| {
            let skill = agent.skills.iter().find(|skill| skill.skill_file == path)?;
            Some(HubReadTarget::new(&agent.agent_id, skill))
        })
    }

    /// How many skills the agents brought with them, all agents together.
    pub(crate) fn built_in_count(&self) -> usize {
        self.built_in.iter().map(|agent| agent.skills.len()).sum()
    }
}

/// One `/api/readAgentsHubSkill` answer.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubSkillDetail {
    pub(crate) skill: HubSkill,
    pub(crate) folder: String,
    pub(crate) files: Vec<HubSkillFile>,
    pub(crate) cannot_turn_off: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubSkillFile {
    pub(crate) path: String,
    pub(crate) relative: String,
    pub(crate) modified_ms: Option<u64>,
}

/// One `/api/compareAgentsHubSkill` answer.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubCompare {
    pub(crate) shared: HubCompareSide,
    pub(crate) own: HubCompareSide,
    pub(crate) changed_files: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubCompareSide {
    pub(crate) skill_file: String,
    pub(crate) content: String,
}

/// One skills.sh result (`/api/searchAgentsHubSkills`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubSearchResult {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) source: String,
    pub(crate) installs: u64,
}

/// One `/api/previewAgentsHubSkill` answer.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubPreview {
    pub(crate) repository: String,
    pub(crate) skills: Vec<HubPreviewSkill>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct HubPreviewSkill {
    pub(crate) folder: String,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) content: String,
    pub(crate) file_count: usize,
}

/// How a skill's mode reads in a row: nothing for the usual "when it fits".
pub(crate) fn mode_label(mode: &str) -> Option<&'static str> {
    match mode {
        "typed" => Some("Only when typed"),
        "off" => Some("Off"),
        "varies" => Some("Varies"),
        _ => None,
    }
}

/// Which copy an agent gets, as its row on a skill's page says it.
pub(crate) fn copy_label(row: &HubSkillAgent, answer: &HubAnswer) -> String {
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
pub(crate) fn agent_names(ids: &[String], answer: &HubAnswer) -> String {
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
pub(crate) fn join_names(names: &[String]) -> String {
    match names.len() {
        0 => String::new(),
        1 => names[0].clone(),
        n => format!("{} and {}", names[..n - 1].join(", "), names[n - 1]),
    }
}

/// "a, b, c and 4 more".
pub(crate) fn some_names(names: &[String], shown: usize) -> String {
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
pub(crate) fn edited_ago(modified_ms: Option<u64>) -> Option<String> {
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
pub(crate) fn editor_language_for_path(path: &str) -> &'static str {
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
