//! `/api/readAgentsHub`: the whole Hub for one project (or none), and the set of paths it lists,
//! which file reads and saves are checked against.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use ghostex_agent_sync::{SkillEntryState, SyncReport};
use serde_json::{Map, Value};

use super::agents::installed_agents;
use super::attention::problems;
use super::hooks::{ghostex_hooks, settings_files, your_hooks};
use super::instructions::{main_md_path, scan_instructions};
use super::model::{AgentsHubAnswer, HubAgent, HubHooks, HubProject, HubSharing};
use super::skills::scan_skills;
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;

/// How long the listed paths of a read are trusted for file reads and saves before the Hub is
/// read again to check one.
const LISTED_FRESH_FOR: Duration = Duration::from_secs(15 * 60);

/// What one read listed: files, and folders whose files may be opened (a skill's folder).
#[derive(Clone, Default)]
pub(crate) struct Listed {
    pub files: HashSet<PathBuf>,
    pub folders: HashSet<PathBuf>,
}

impl Listed {
    pub(crate) fn allows(&self, path: &Path) -> bool {
        self.files.contains(path) || self.folders.iter().any(|folder| path.starts_with(folder))
    }
}

fn listed_cache() -> &'static Mutex<HashMap<Option<PathBuf>, (Instant, Listed)>> {
    static CACHE: OnceLock<Mutex<HashMap<Option<PathBuf>, (Instant, Listed)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The project a request names: an absolute folder that exists.
pub(crate) fn project_param(
    params: &Map<String, Value>,
) -> Result<Option<PathBuf>, DomainStateError> {
    let Some(path) = params
        .get("projectPath")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
    else {
        return Ok(None);
    };
    let path = PathBuf::from(path);
    if !path.is_absolute() || !path.is_dir() {
        return Err(DomainStateError::bad_request(
            "That project's folder isn't on this computer.",
        ));
    }
    Ok(Some(path))
}

fn sharing(report: &SyncReport, agents: &[HubAgent]) -> HubSharing {
    let mut in_step = 0;
    let mut needing = 0;
    let mut own_copies = Vec::new();
    for agent in agents {
        let Some(sync) = report.agents.iter().find(|sync| sync.id == agent.sync_id) else {
            continue;
        };
        match sync.status {
            ghostex_agent_sync::AgentStatus::Linked => in_step += 1,
            ghostex_agent_sync::AgentStatus::Attention => needing += 1,
            ghostex_agent_sync::AgentStatus::NotInstalled => {}
        }
        let copies = sync
            .skills
            .as_ref()
            .map(|skills| {
                skills
                    .entries
                    .iter()
                    .filter(|entry| {
                        matches!(
                            entry.state,
                            SkillEntryState::CopyDrifted | SkillEntryState::CopyIdentical
                        )
                    })
                    .count()
            })
            .unwrap_or(0);
        if copies > 0 {
            own_copies.push((agent.id.clone(), copies));
        }
    }
    HubSharing {
        agents_in_step: in_step,
        agents_needing_changes: needing,
        own_copies,
    }
}

fn listed(answer: &AgentsHubAnswer, home: &Path, project: Option<&Path>) -> Listed {
    let mut listed = Listed::default();
    let mut file = |path: &str| {
        if !path.is_empty() {
            listed.files.insert(PathBuf::from(path));
        }
    };
    for row in answer
        .instructions
        .project
        .iter()
        .chain(answer.instructions.folders.iter())
    {
        file(&row.path);
    }
    file(&answer.instructions.every_project.path);
    for rules_file in answer
        .attention
        .iter()
        .filter_map(|problem| problem.rules_file.as_ref())
    {
        file(&rules_file.path);
    }
    for hook in &answer.hooks.yours {
        file(&hook.path);
    }
    for settings in &answer.settings_files {
        file(&settings.path);
    }
    for command in &answer.commands {
        file(&command.path);
    }
    let mut folders = HashSet::new();
    let mut folder_of = |skill_file: &str| {
        if let Some(folder) = Path::new(skill_file)
            .parent()
            .filter(|_| !skill_file.is_empty())
        {
            folders.insert(folder.to_path_buf());
        }
    };
    for skill in &answer.skills {
        folder_of(&skill.skill_file);
        for agent in &skill.agents {
            folder_of(&agent.skill_file);
        }
    }
    for built_in in &answer.built_in {
        for skill in &built_in.skills {
            folder_of(&skill.skill_file);
        }
    }
    listed.folders = folders;
    // The files Create makes: the project's own AGENTS.md and CLAUDE.md, and Rules for every
    // project, even before they exist.
    if let Some(project) = project {
        listed.files.insert(project.join("AGENTS.md"));
        listed.files.insert(project.join("CLAUDE.md"));
    }
    listed.files.insert(main_md_path(home));
    listed
}

pub(crate) fn build(
    paths: &GxserverPaths,
    project: Option<&Path>,
) -> (AgentsHubAnswer, SyncReport) {
    let home = &paths.home_dir;
    let agents: Vec<HubAgent> = installed_agents(home)
        .into_iter()
        .map(|(agent, _)| agent)
        .collect();
    let report = ghostex_agent_sync::scan(home);
    let skill_scan = scan_skills(paths, &agents, project);
    let instructions = scan_instructions(home, project, &report, &agents);
    let ghostex = ghostex_hooks(paths, &agents);
    let attention = problems(paths, &agents, &ghostex, &report, project);
    let answer = AgentsHubAnswer {
        generated_at: chrono::Utc::now().to_rfc3339(),
        project: project.map(|project| HubProject {
            path: project.to_string_lossy().into_owned(),
            name: project
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
        }),
        attention,
        instructions,
        skills: skill_scan.skills,
        built_in: skill_scan.built_in,
        commands: skill_scan.commands,
        hooks: HubHooks {
            yours: your_hooks(home, &agents, project),
            ghostex,
        },
        settings_files: settings_files(home, &agents),
        sharing: sharing(&report, &agents),
        agents,
    };
    let listed = listed(&answer, home, project);
    if let Ok(mut cache) = listed_cache().lock() {
        cache.insert(project.map(Path::to_path_buf), (Instant::now(), listed));
    }
    (answer, report)
}

/// The paths the Hub lists for `project`, from the last read when it is fresh.
pub(crate) fn listed_paths(paths: &GxserverPaths, project: Option<&Path>) -> Listed {
    let key = project.map(Path::to_path_buf);
    if let Ok(cache) = listed_cache().lock() {
        if let Some((at, listed)) = cache.get(&key) {
            if at.elapsed() < LISTED_FRESH_FOR {
                return listed.clone();
            }
        }
    }
    build(paths, project);
    listed_cache()
        .lock()
        .ok()
        .and_then(|cache| cache.get(&key).map(|(_, listed)| listed.clone()))
        .unwrap_or_default()
}

pub(crate) fn read_agents_hub(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let project = project_param(params)?;
    let (answer, _) = build(paths, project.as_deref());
    serde_json::to_value(answer)
        .map_err(|error| DomainStateError::corrupt_state(format!("Agents Hub: {error}")))
}
