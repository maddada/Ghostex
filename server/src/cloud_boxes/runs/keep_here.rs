//! Folders that never go to a Cloud Box (`ghostex cloud keep-here`, Settings › Projects › Cloud box),
//! and the check of a project's main folder before an agent sends it.
//!
//! CDXC:CloudBoxes 2026-12-27 DECISION:
//! The user's rule is that unfinished, unpublished work in their own folder stays on their computer. So a folder can be marked: nothing of it goes to a box, whichever way a box is started, the user's own click included. An agent may turn the mark on, only the user turns it off. It holds for every folder inside, but each worktree of a project has its own mark and starts without one, so agents can go on in a worktree of theirs.
//! SEE-ALSO: `job.rs` (commands and a new chat's box), `../create.rs` (chats on a box), `../boot_steps.rs` (.env files), `../kit.rs` (starts from the phone), server/src/agents/launch_plan.rs (AgentBox chats).

use std::path::{Path, PathBuf};
use std::process::Stdio;

use ghostex_gx_cloud::run_files::kept_here;
use rusqlite::Connection;

use super::project::{self, Project};
use super::store::{self, Answer};
use crate::paths::GxserverPaths;
use crate::platform::git_program::own_git_command;

/// Marks are settings of their own, one per folder: `keepHere:<folder>`.
const MARK: &str = "keepHere:";
const ON: &str = "on";

/// The folder a mark is for: the whole worktree, since a box gets all of it, or outside git the
/// folder itself.
fn marked_as(folder: &Path) -> Answer<PathBuf> {
    let real = std::fs::canonicalize(folder)
        .map_err(|_| format!("{} isn't a folder on this computer.", folder.display()))?;
    match project::of_folder(&real.to_string_lossy()) {
        Ok(project) => Ok(std::fs::canonicalize(&project.worktree).unwrap_or(project.worktree)),
        // Git has a project here and didn't answer: a mark on the wrong folder would hold nothing.
        Err(message) if real.ancestors().any(|dir| dir.join(".git").exists()) => Err(message),
        Err(_) => Ok(real),
    }
}

/// The marked folder that keeps `folder` here: itself, or one around it.
pub(super) fn kept_by(paths: &GxserverPaths, folder: &Path) -> Answer<Option<PathBuf>> {
    let db = store::open(paths)?;
    kept_by_in(&db, folder)
}

fn kept_by_in(db: &Connection, folder: &Path) -> Answer<Option<PathBuf>> {
    let marks = store::settings_that_are(db, MARK, ON)?;
    // Most computers have none, and then git isn't asked.
    if marks.is_empty() {
        return Ok(None);
    }
    let folder = marked_as(folder)?;
    let key = |folder: &Path| project::of_folder(&folder.to_string_lossy()).map(|own| own.key);
    Ok(marks.into_iter().map(PathBuf::from).find(|mark| {
        folder == *mark
            || (folder.starts_with(mark)
                // A worktree inside the project's main folder isn't part of it.
                && !matches!((key(&folder), key(mark)), (Ok(own), Ok(around)) if own == around))
    }))
}

/// Marks `folder`, or takes the mark away. Answers with the folder that has it.
pub(super) fn mark(paths: &GxserverPaths, folder: &Path, on: bool) -> Answer<PathBuf> {
    let folder = marked_as(folder)?;
    let value = if on { ON } else { "off" };
    store::save_setting(paths, &format!("{MARK}{}", folder.to_string_lossy()), value)?;
    Ok(folder)
}

pub(super) fn shown(folder: &Path) -> String {
    let text = folder.to_string_lossy();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
}

/// Refuses a command whose folder is marked.
pub(super) fn check(paths: &GxserverPaths, folder: &Path) -> Answer<()> {
    match kept_by(paths, folder)? {
        None => Ok(()),
        Some(mark) => Err(format!(
            "Nothing was sent: {} is never sent to a Cloud Box. Run the command here. Work of your own in another git worktree may go, but don't move this folder's unfinished work there to send it. Only the user can turn this off, in Settings › Projects › Cloud box or with `ghostex cloud keep-here --off` in their own terminal.",
            shown(&mark)
        )),
    }
}

/// Refuses a chat on a box when the project's folder is marked.
pub(crate) fn check_chat(db: &Connection, folder: &str) -> Answer<()> {
    match kept_by_in(db, Path::new(folder))? {
        None => Ok(()),
        Some(mark) => Err(format!(
            "Nothing was started: {} is never sent to a Cloud Box. Start the chat on this computer, or in another worktree of the project. You can turn this off in Settings › Projects › Cloud box.",
            shown(&mark)
        )),
    }
}

/// Whether nothing of `folder` may leave. A mark that can't be read counts as one.
pub(crate) fn is_kept(paths: &GxserverPaths, folder: &str) -> bool {
    !matches!(kept_by(paths, Path::new(folder)), Ok(None))
}

/// Refuses an agent's command in the project's main folder while files there aren't committed.
///
/// CDXC:CloudBoxes 2026-12-27 WHY: the main folder is the user's own and often shared by several chats, so an agent there can't know whose unfinished work it would send. Sending uncommitted files is what the command is for, so it only has to say so (`--with-uncommitted`), and in a worktree of its own it is never asked. The user's own command and new chat go ahead.
pub(super) fn check_main_folder(project: &Project) -> Answer<()> {
    let git_dir = project::git(
        &project.worktree,
        &["rev-parse", "--path-format=absolute", "--git-dir"],
    )
    .and_then(|dir| std::fs::canonicalize(dir).ok())
    .ok_or("Git couldn't say which project this folder belongs to.")?;
    if git_dir != Path::new(&project.key) {
        return Ok(());
    }
    let (files, are, they) = match changed_files(&project.worktree)? {
        0 => return Ok(()),
        1 => ("1 changed file".to_string(), "isn't", "it"),
        many => (format!("{many} changed files"), "aren't", "they"),
    };
    Err(format!(
        "Nothing was sent: this is the project's main folder, and {files} here {are} committed. Run it from a git worktree of your own instead, so nobody else's unfinished work goes along. If {they} may go to the box, add --with-uncommitted before the `--`."
    ))
}

/// How many files that would go to a box aren't committed, those in submodules included.
fn changed_files(dir: &Path) -> Answer<usize> {
    let failed = || format!("Git couldn't list the changed files in {}.", dir.display());
    let output = own_git_command(
        dir,
        &[
            "status",
            "--porcelain",
            "-z",
            "--no-renames",
            "--untracked-files=all",
        ],
    )
    .env("GIT_OPTIONAL_LOCKS", "0")
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .output()
    .map_err(|_| failed())?;
    if !output.status.success() {
        return Err(failed());
    }
    let mut count = 0;
    for line in String::from_utf8_lossy(&output.stdout).split('\0') {
        // `XY <path>`.
        let (Some(state), Some(path)) = (line.get(..2), line.get(3..)) else {
            continue;
        };
        // Another git project, and private files, stay here anyway.
        if path.ends_with('/') || kept_here(path, state != "??").is_some() {
            continue;
        }
        let inside = dir.join(path);
        count += if inside.is_dir() && inside.join(".git").exists() {
            changed_files(&inside)?.max(1)
        } else {
            1
        };
    }
    Ok(count)
}
