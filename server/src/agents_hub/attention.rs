//! Needs attention: only problems Ghostex checked for itself, each with one plain fix. Two copies
//! of a skill are never a problem here; Keep them separate dismisses a row for good.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use ghostex_agent_sync::{ProblemKind, SyncReport};

use super::instructions::claude_imports_agents_md;
use super::model::{HubAgent, HubGhostexHooks, HubProblem};
use super::rules_file_cut::{hidden_id, rules_file_problems};
use crate::paths::GxserverPaths;

fn dismissed_file(paths: &GxserverPaths) -> PathBuf {
    paths.app_state_dir.join("agents-hub-dismissed.json")
}

pub(crate) fn dismissed(paths: &GxserverPaths) -> BTreeSet<String> {
    fs::read(dismissed_file(paths))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Vec<String>>(&bytes).ok())
        .unwrap_or_default()
        .into_iter()
        .collect()
}

pub(crate) fn dismiss(paths: &GxserverPaths, id: &str) -> Result<(), String> {
    let mut ids = dismissed(paths);
    ids.insert(id.to_string());
    let list: Vec<&String> = ids.iter().collect();
    let text = serde_json::to_string_pretty(&list).map_err(|error| error.to_string())?;
    fs::create_dir_all(&paths.app_state_dir).map_err(|error| error.to_string())?;
    fs::write(dismissed_file(paths), text).map_err(|error| error.to_string())
}

pub(crate) fn claude_import_problem_id(project: &Path) -> String {
    format!("claudeSkipsAgentsMd:{}", project.display())
}

fn agent_name<'a>(agents: &'a [HubAgent], id: &str) -> &'a str {
    agents
        .iter()
        .find(|agent| agent.id == id)
        .map_or("This agent", |agent| agent.name.as_str())
}

pub(crate) fn problems(
    paths: &GxserverPaths,
    agents: &[HubAgent],
    ghostex_hooks: &[HubGhostexHooks],
    report: &SyncReport,
    project: Option<&Path>,
) -> Vec<HubProblem> {
    let dismissed = dismissed(paths);
    let mut problems = Vec::new();
    for hooks in ghostex_hooks {
        let name = agent_name(agents, &hooks.agent_id);
        let (kind, title, detail, label) = match hooks.state {
            "missing" => (
                "hooksMissing",
                format!("{name} isn't reporting to Ghostex"),
                format!("Ghostex's hooks are missing from {name}, so its chats show no status."),
                "Repair",
            ),
            "outdated" => (
                "hooksOutdated",
                format!("{name}'s Ghostex hooks are old"),
                format!("{name}'s chats may show the wrong status until they're updated."),
                "Update",
            ),
            _ => continue,
        };
        problems.push(HubProblem {
            id: format!("{kind}:{}", hooks.agent_id),
            kind,
            title,
            detail,
            agent_id: Some(hooks.agent_id.clone()),
            action: Some("repairHooks"),
            action_label: Some(label),
            rules_file: None,
        });
    }
    if let Some(project) = project {
        let claude_md = project.join("CLAUDE.md");
        let id = claude_import_problem_id(project);
        if agents.iter().any(|agent| agent.id == "claude")
            && project.join("AGENTS.md").is_file()
            && claude_md.is_file()
            && !claude_imports_agents_md(&claude_md)
            && !dismissed.contains(&id)
        {
            problems.push(HubProblem {
                id,
                kind: "claudeSkipsAgentsMd",
                title: "Claude skips AGENTS.md here".into(),
                detail: "This project has a CLAUDE.md, so Claude reads only that. Add one line to it and Claude reads both.".into(),
                agent_id: Some("claude".into()),
                action: Some("addClaudeImport"),
                action_label: Some("Fix"),
                rules_file: None,
            });
        }
        if !dismissed.contains(&hidden_id(project)) {
            problems.extend(rules_file_problems(paths, agents, project));
        }
    }
    let count = broken_skill_links(report, &paths.home_dir).len();
    if count > 0 {
        problems.push(HubProblem {
            id: "brokenSkillLinks".into(),
            kind: "brokenSkillLinks",
            title: if count == 1 {
                "1 skill link is broken".into()
            } else {
                format!("{count} skill links are broken")
            },
            detail: "They point at skills that were moved or deleted. Removing them changes nothing an agent can use.".into(),
            agent_id: None,
            action: Some("fixBrokenLinks"),
            action_label: Some("Remove them"),
            rules_file: None,
        });
    }
    problems
}

/// The broken skill links Agent Sync found: in the agents' skills folders and in `~/.agents/skills`
/// itself (the scan reports them as `~/…`).
pub(crate) fn broken_skill_links(report: &SyncReport, home: &Path) -> Vec<PathBuf> {
    report
        .problems
        .iter()
        .filter(|problem| {
            matches!(
                problem.kind,
                ProblemKind::DanglingLinks | ProblemKind::SourceBrokenLinks
            )
        })
        .flat_map(|problem| problem.items.iter())
        .map(|item| match item.strip_prefix("~/") {
            Some(rest) => home.join(rest),
            None => PathBuf::from(item),
        })
        .collect()
}
