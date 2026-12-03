//! Sync upstream in a project that spans several repos: which repos have something to sync, and
//! the submodules a pull of the project's own repo moves.
//!
//! CDXC:Git 2026-12-03 WHY:
//! In the Ghostex checkout itself (main 4 behind origin, every submodule detached at the commit
//! main records, as `git submodule update` leaves them) Sync upstream answered "Syncing remote
//! didn't finish in 8 of 8 repos: Create and checkout a branch before syncing." and left main 4
//! behind. Sync ran only in repos with commits to push, so a repo that was only behind was never
//! pulled, and a detached submodule counted as having commits (its HEAD was past its own stale
//! local default branch), so each one was asked to sync a branch it does not have. A detached
//! submodule at the commit its project records is the normal state, not work. Now the project's
//! own repo syncs its branch (pull, then push what is ahead, as one repo does), and the submodules
//! that were clean at the commit it recorded before are brought to the commit it records after
//! (`git submodule update --init --recursive`, never deinit, force, stash or clean). A submodule
//! with work of its own (a branch, uncommitted edits, another commit) keeps it and is listed
//! with the reason. Repos with a branch (sibling repos of a folder or workspace, a submodule
//! someone works on) sync their branch as before, now also when they are only behind.

use std::path::Path;
use std::time::Duration;

use super::git;
use super::RepoEntry;

/// A submodule update may fetch the commits it needs.
const SUBMODULE_UPDATE_TIMEOUT: Duration = Duration::from_secs(600);

/// Whether a repo has a branch to sync: one with an upstream it is ahead of or behind, or one
/// with no upstream holding commits its default branch lacks (it is pushed). A detached HEAD has
/// nothing to sync.
pub fn has_branch_to_sync(repo: &Path) -> bool {
    if git::current_branch(repo).is_none() {
        return false;
    }
    match git::read(
        repo,
        &["rev-list", "--count", "--left-right", "@{upstream}...HEAD"],
    ) {
        Some(counts) => counts
            .split_whitespace()
            .any(|count| count.parse::<u64>().unwrap_or(0) > 0),
        None => commits_beyond_default_branch(repo),
    }
}

/// Commits on the checked-out branch that the repo's default branch lacks.
pub fn commits_beyond_default_branch(repo: &Path) -> bool {
    let Some(default) = git::default_branch(repo) else {
        return false;
    };
    if git::current_branch(repo).as_deref() == Some(default.as_str()) {
        return false;
    }
    git::read(repo, &["rev-list", "--count", &format!("{default}..HEAD")])
        .and_then(|count| count.parse::<u64>().ok())
        .unwrap_or(0)
        > 0
}

/// The commit `root`'s HEAD records for the submodule at `rel`.
fn recorded_commit(root: &Path, rel: &str) -> Option<String> {
    git::read(
        root,
        &["rev-parse", "--verify", "--quiet", &format!("HEAD:{rel}")],
    )
    .filter(|sha| !sha.is_empty())
}

/// Whether a submodule is detached at the commit `root` records for it: the state
/// `git submodule update` leaves, with nothing of its own to push.
pub fn detached_at_recorded_commit(root: &Path, submodule: &RepoEntry) -> bool {
    let path = Path::new(&submodule.path);
    git::current_branch(path).is_none()
        && recorded_commit(root, &submodule.rel).is_some_and(|recorded| {
            git::read(path, &["rev-parse", "HEAD"]).as_deref() == Some(recorded.as_str())
        })
}

/// A submodule as it was before the project's repo pulled.
pub struct SubmoduleBefore {
    entry: RepoEntry,
    recorded: Option<String>,
    head: Option<String>,
    branch: Option<String>,
    edited: bool,
}

/// What became of a submodule whose recorded commit the pull moved.
pub enum SubmoduleOutcome {
    Updated,
    /// Left as it was, with the reason.
    Kept(String),
    Failed(String),
}

/// Reads each submodule before the pull.
pub fn submodules_before(root: &Path, submodules: &[RepoEntry]) -> Vec<SubmoduleBefore> {
    submodules
        .iter()
        .map(|entry| {
            let path = Path::new(&entry.path);
            let edited = git::read(
                path,
                &[
                    "status",
                    "--porcelain",
                    "--untracked-files=no",
                    "--ignore-submodules=dirty",
                ],
            )
            .is_some_and(|status| !status.is_empty());
            SubmoduleBefore {
                recorded: recorded_commit(root, &entry.rel),
                head: git::read(path, &["rev-parse", "HEAD"]),
                branch: git::current_branch(path),
                edited,
                entry: entry.clone(),
            }
        })
        .collect()
}

/// After the pull: brings each submodule that was clean at the commit recorded before to the one
/// recorded now, and says why any other moved one was left. Submodules whose recorded commit did
/// not move are not listed.
pub fn update_moved_submodules(
    root: &Path,
    before: Vec<SubmoduleBefore>,
) -> Vec<(RepoEntry, SubmoduleOutcome)> {
    let mut outcomes = Vec::new();
    for submodule in before {
        let now = recorded_commit(root, &submodule.entry.rel);
        if now.is_none() || now == submodule.recorded {
            continue;
        }
        let at_recorded = submodule.head.is_some() && submodule.head == submodule.recorded;
        let outcome = if let Some(branch) = &submodule.branch {
            SubmoduleOutcome::Kept(format!(
                "Kept on branch {branch}; the project now records another commit for it."
            ))
        } else if submodule.edited {
            SubmoduleOutcome::Kept(
                "Kept with its uncommitted changes; the project now records another commit for it."
                    .to_string(),
            )
        } else if !at_recorded {
            SubmoduleOutcome::Kept(
                "Kept at its own commit; the project now records another commit for it."
                    .to_string(),
            )
        } else {
            let run = git::run(
                root,
                &[
                    "submodule",
                    "update",
                    "--init",
                    "--recursive",
                    "--",
                    &submodule.entry.rel,
                ],
                SUBMODULE_UPDATE_TIMEOUT,
            );
            if run.ok {
                SubmoduleOutcome::Updated
            } else {
                SubmoduleOutcome::Failed(run.reason("Could not update the submodule."))
            }
        };
        outcomes.push((submodule.entry, outcome));
    }
    outcomes
}
