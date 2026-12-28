//! The instruction files agents read: the project's own AGENTS.md and CLAUDE.md, the same files in
//! folders inside it, and Rules for every project (`~/.agents/main.md`, which each agent's own
//! instruction file points at through Agent Sync).
//!
//! CDXC:AgentLauncher 2026-12-21 WHY:
//! Which agent reads which file follows the agents' own rules, labelled "expected": Codex,
//! OpenCode, Cursor, Pi, Copilot, Droid and Amp read AGENTS.md; Claude reads CLAUDE.md, and
//! AGENTS.md only when the folder has no CLAUDE.md (seen in a Claude Code session in a repo with
//! only AGENTS.md) or when CLAUDE.md imports it with `@AGENTS.md`. OpenCode falls back to CLAUDE.md
//! when there is no AGENTS.md.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use ghostex_agent_sync::{InstructionState, SyncReport};

use super::model::{HubAgent, HubEveryProject, HubInstructionFile, HubInstructions};

const AGENTS_MD: &str = "AGENTS.md";
const CLAUDE_MD: &str = "CLAUDE.md";
/// Agents that read a folder's AGENTS.md.
const AGENTS_MD_READERS: &[&str] = &[
    "codex",
    "antigravity",
    "opencode",
    "cursor",
    "pi",
    "copilot",
    "droid",
    "amp",
    "omp",
];
/// How many folder files the Hub lists, and how deep it looks without git.
const MAX_FOLDER_FILES: usize = 200;
const WALK_DEPTH: usize = 5;

pub(crate) fn modified_ms(path: &Path) -> Option<u64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    Some(modified.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64)
}

/// Whether a CLAUDE.md pulls in AGENTS.md (`@AGENTS.md` on a line of its own or inside a line).
pub(crate) fn claude_imports_agents_md(claude_md: &Path) -> bool {
    fs::read_to_string(claude_md).is_ok_and(|text| {
        text.lines().any(|line| {
            line.split_whitespace()
                .any(|word| word == "@AGENTS.md" || word == "@./AGENTS.md")
        })
    })
}

/// Who reads `file` (an AGENTS.md or CLAUDE.md) in its folder, among the installed agents.
fn readers(file: &Path, agents: &[HubAgent]) -> Vec<String> {
    let folder = file.parent().unwrap_or(Path::new(""));
    let name = file
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let has_agents_md = folder.join(AGENTS_MD).is_file();
    let claude_md = folder.join(CLAUDE_MD);
    let has_claude_md = claude_md.is_file();
    agents
        .iter()
        .filter(|agent| match name {
            AGENTS_MD => {
                AGENTS_MD_READERS.contains(&agent.id.as_str())
                    || (agent.id == "claude"
                        && (!has_claude_md || claude_imports_agents_md(&claude_md)))
            }
            CLAUDE_MD => agent.id == "claude" || (agent.id == "opencode" && !has_agents_md),
            _ => false,
        })
        .map(|agent| agent.id.clone())
        .collect()
}

fn file_row(file: PathBuf, project: &Path, agents: &[HubAgent]) -> HubInstructionFile {
    let folder = file
        .parent()
        .and_then(|parent| parent.strip_prefix(project).ok())
        .map(|relative| relative.to_string_lossy().into_owned())
        .unwrap_or_default();
    HubInstructionFile {
        readers: readers(&file, agents),
        name: file
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        modified_ms: modified_ms(&file),
        path: file.to_string_lossy().into_owned(),
        folder,
    }
}

/// AGENTS.md and CLAUDE.md files in folders inside `project` (not its top folder): from git when
/// the project is a repository (so ignored folders stay out), else a short walk.
fn folder_files(project: &Path) -> Vec<PathBuf> {
    let from_git = crate::platform::git_program::git_command(
        project,
        &[
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
            ":(glob)**/AGENTS.md",
            ":(glob)**/CLAUDE.md",
        ],
    )
    .output()
    .ok()
    .filter(|output| output.status.success());
    let mut files: Vec<PathBuf> = match from_git {
        Some(output) => String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter(|line| line.contains('/'))
            .map(|line| project.join(line))
            .filter(|path| path.is_file())
            .collect(),
        None => {
            let mut found = Vec::new();
            walk(project, 0, &mut found);
            found
        }
    };
    files.sort();
    files.truncate(MAX_FOLDER_FILES);
    files
}

fn walk(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    if depth > WALK_DEPTH || found.len() >= MAX_FOLDER_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if !name.starts_with('.')
                && !matches!(
                    name.as_str(),
                    "node_modules" | "target" | "dist" | "build" | "vendor"
                )
            {
                walk(&path, depth + 1, found);
            }
        } else if depth > 0 && (name == AGENTS_MD || name == CLAUDE_MD) {
            found.push(path);
        }
    }
}

/// Agent Sync's shared instructions file.
pub(crate) fn main_md_path(home: &Path) -> PathBuf {
    home.join(".agents").join("main.md")
}

fn every_project(home: &Path, report: &SyncReport, agents: &[HubAgent]) -> HubEveryProject {
    let path = main_md_path(home);
    let mut readers = Vec::new();
    let mut not_reading = Vec::new();
    for agent in agents {
        let Some(instructions) = report
            .agents
            .iter()
            .find(|report| report.id == agent.sync_id)
            .and_then(|report| report.instructions.as_ref())
        else {
            continue;
        };
        let points_here = match instructions.state {
            InstructionState::Pointer | InstructionState::LegacyPointer => true,
            InstructionState::Symlink => {
                ghostex_agent_sync::fsx::absolute_link_target(Path::new(&instructions.path))
                    .is_some_and(|target| target == path)
            }
            _ => false,
        };
        if points_here {
            readers.push(agent.id.clone());
        } else {
            not_reading.push(agent.id.clone());
        }
    }
    HubEveryProject {
        exists: path.is_file(),
        modified_ms: modified_ms(&path),
        path: path.to_string_lossy().into_owned(),
        readers,
        not_reading,
    }
}

pub(crate) fn scan_instructions(
    home: &Path,
    project: Option<&Path>,
    report: &SyncReport,
    agents: &[HubAgent],
) -> HubInstructions {
    let (project_files, folders) = match project {
        Some(project) => {
            let top = [AGENTS_MD, CLAUDE_MD]
                .iter()
                .map(|name| project.join(name))
                .filter(|path| path.is_file())
                .map(|path| file_row(path, project, agents))
                .collect();
            let folders = folder_files(project)
                .into_iter()
                .map(|path| file_row(path, project, agents))
                .collect();
            (top, folders)
        }
        None => (Vec::new(), Vec::new()),
    };
    HubInstructions {
        project: project_files,
        folders,
        every_project: every_project(home, report, agents),
    }
}
