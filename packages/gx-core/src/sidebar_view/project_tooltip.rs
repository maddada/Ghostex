//! The project header's tooltip: the project's name, a quiet kind beside it, and label rows in
//! groups (where it is, what is going on in it). The desktop adds the "On" row of computers, whose
//! icons it owns (native_sidebar/project_tooltip.rs).

use super::groups::{GroupPlan, ProjectContextInput};
use super::inputs::ProjectDiffStats;

/// CDXC:Projects 2026-12-06 DECISION:
/// The user found the project header's tooltip (a plain stack of grey lines) "very ugly" and picked Q690 B "Grouped rows": the name in bold with a quiet kind on its right ("3 repos", "Worktree", "Hermes bot"), then label rows in groups split by space, never lines: Folder (the path with `~` for the home folder, cut in the middle); Sessions ("14 in 4 worktrees") and Changes ("3 files +42 -7", numbers lined up); and On, each computer with its header icon on one row. Quiet labels sit in one left column. A row with nothing to say is left out: Changes shows only when something changed (the header draws no numbers then either), so a clean, loading or non-repo folder has no Changes row. Supersedes the 2026-12-05 "Repository project · 12 repos" kind line, whose repo count is now the quiet "12 repos".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectTooltip {
    pub title: String,
    /// The quiet word on the title row's right; absent for a plain repository project.
    pub kind: Option<String>,
    /// Groups of rows, drawn with space between them.
    pub groups: Vec<Vec<ProjectTooltipRow>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectTooltipRow {
    pub label: String,
    pub parts: Vec<ProjectTooltipPart>,
    /// A path, cut in the middle rather than at its end so the project's own folder stays.
    pub path: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectTooltipPart {
    pub text: String,
    pub tone: ProjectTooltipTone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectTooltipTone {
    Value,
    /// The labels' quiet colour, for joining words ("in").
    Quiet,
    /// A number, drawn in tabular figures.
    Number,
    Added,
    Removed,
}

impl ProjectTooltip {
    /// The tooltip as plain lines ("Folder  ~/code/my-app"), for hover text that is not drawn as
    /// rows (an extension panel's project reference).
    pub fn text(&self) -> String {
        let mut lines = vec![match &self.kind {
            Some(kind) => format!("{} ({kind})", self.title),
            None => self.title.clone(),
        }];
        for row in self.groups.iter().flatten() {
            let value = row
                .parts
                .iter()
                .map(|part| part.text.as_str())
                .collect::<String>();
            lines.push(format!("{}  {}", row.label, value.trim()));
        }
        lines.join("\n")
    }
}

fn part(text: impl Into<String>, tone: ProjectTooltipTone) -> ProjectTooltipPart {
    ProjectTooltipPart {
        text: text.into(),
        tone,
    }
}

fn row(label: &str, parts: Vec<ProjectTooltipPart>) -> ProjectTooltipRow {
    ProjectTooltipRow {
        label: label.to_string(),
        parts,
        path: false,
    }
}

/// `home_folder` is this computer's: a remote computer's path keeps its own spelling.
pub(super) fn project_title_tooltip(
    plan: &GroupPlan,
    project: &ProjectContextInput,
    session_count: usize,
    muted_waiting: usize,
    home_folder: Option<&str>,
) -> ProjectTooltip {
    // Chats is no folder the user knows (CDXC:Projects 2026-12-28 in selectors.rs `CHATS_NAME`).
    if project.is_no_project {
        return ProjectTooltip {
            title: crate::CHATS_TOOLTIP.to_string(),
            ..ProjectTooltip::default()
        };
    }
    let home_folder = home_folder.filter(|_| plan.remote_machine.is_none());
    let folder = ProjectTooltipRow {
        label: "Folder".to_string(),
        parts: vec![part(
            path_under_home(&project.path, home_folder),
            ProjectTooltipTone::Value,
        )],
        path: true,
    };
    let sessions = part(session_count.to_string(), ProjectTooltipTone::Number);
    if project.bot_profile.is_some() {
        // A bot is not a repo: no changes or worktrees, and its gateway state, which its row's
        // dot shows.
        let gateway = if project.bot_gateway_running {
            "Running"
        } else {
            "Stopped"
        };
        return ProjectTooltip {
            title: plan.title.clone(),
            kind: Some("Hermes bot".to_string()),
            groups: vec![
                vec![folder],
                vec![
                    row("Sessions", vec![sessions]),
                    row("Gateway", vec![part(gateway, ProjectTooltipTone::Value)]),
                ],
            ],
        };
    }
    // CDXC:MultiRepo 2026-12-05 DECISION:
    // User: "let's please not show 12 repos here, show it in the tooltip when i hover on this project instead". A project that spans several repos names its repo count on the header tooltip ("12 repos" beside the name since Q690); the header row no longer draws it after the name. Supersedes the 2026-11-27 count beside the name.
    let kind = match project.repos.len() {
        0 => project.worktree.as_ref().map(|_| "Worktree".to_string()),
        repos => Some(format!("{repos} {}", count_label(repos as i64, "repo"))),
    };
    let mut sessions_parts = vec![sessions];
    if project.worktree_count > 0 {
        sessions_parts.extend([
            part(" in ", ProjectTooltipTone::Quiet),
            part(
                project.worktree_count.to_string(),
                ProjectTooltipTone::Number,
            ),
            part(
                format!(
                    " {}",
                    count_label(project.worktree_count as i64, "worktree")
                ),
                ProjectTooltipTone::Value,
            ),
        ]);
    }
    let mut work = vec![row("Sessions", sessions_parts)];
    // The only place a muted project says what waits in it.
    if project.muted || project.muted_by_space {
        let waits = match muted_waiting {
            0 => "Nothing waits for you".to_string(),
            waiting => format!("{waiting} waiting for you"),
        };
        work.push(row("Muted", vec![part(waits, ProjectTooltipTone::Value)]));
    }
    // CDXC:MultiRepo 2026-12-05 DECISION:
    // User picked Q568 A: drop the tooltip's "Git: not a repository" line for a project made of several repos, whose folder is no repo itself; the repo count already says what it is. Since Q690 no project shows a git line without real numbers (the Changes row above).
    work.extend(changes_row(&project.diff_stats));
    ProjectTooltip {
        title: plan.title.clone(),
        kind,
        groups: vec![vec![folder], work],
    }
}

/// "3 files +42 -7", or nothing when there is nothing to say.
fn changes_row(stats: &ProjectDiffStats) -> Option<ProjectTooltipRow> {
    let (files, additions, deletions) = (
        stats.files.max(0),
        stats.additions.max(0),
        stats.deletions.max(0),
    );
    if stats.is_loading || !stats.is_repo || files + additions + deletions == 0 {
        return None;
    }
    Some(row(
        "Changes",
        vec![
            part(files.to_string(), ProjectTooltipTone::Number),
            part(
                format!(" {}", count_label(files, "file")),
                ProjectTooltipTone::Value,
            ),
            part(format!("+{additions}"), ProjectTooltipTone::Added),
            part(format!("-{deletions}"), ProjectTooltipTone::Removed),
        ],
    ))
}

/// `path` with `~` for `home`, when it is that folder or inside it.
fn path_under_home(path: &str, home: Option<&str>) -> String {
    let Some(home) = home
        .map(|home| home.trim_end_matches(['/', '\\']))
        .filter(|home| !home.is_empty())
    else {
        return path.to_string();
    };
    match path.strip_prefix(home) {
        Some("") => "~".to_string(),
        Some(rest) if rest.starts_with(['/', '\\']) => format!("~{rest}"),
        _ => path.to_string(),
    }
}

/// `formatCountLabel`.
fn count_label(count: i64, singular: &str) -> String {
    if count.abs() == 1 {
        singular.to_string()
    } else {
        format!("{singular}s")
    }
}
