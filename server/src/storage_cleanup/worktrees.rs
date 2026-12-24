//! Daily `git worktree prune` across registered project repositories (Q1712, 2026-12-16).
//!
//! Only removes stale `.git/worktrees/<name>` administrative records whose working directory is
//! already gone on disk; never touches live worktrees, branches, or working files.
//!
//! CDXC:Worktrees 2026-12-24 WHY:
//! `git worktree prune` can't tell a deleted folder from one on a disk that is not mounted, and once the record is gone the returned folder is no longer a checkout: its staged changes and detached commits are out of reach and `git worktree repair` can't bring them back. A repository with a worktree on a missing disk is skipped until the disk is back.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use rusqlite::Connection;

const GIT_PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const GIT_PRUNE_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct WorktreePruneSummary {
    pub repos: u64,
    pub pruned_entries: u64,
}

/// Runs `git worktree prune` once per unique repository among registered Ghostex projects.
pub(crate) fn prune_git_worktrees(db: &Connection) -> WorktreePruneSummary {
    let Ok(mut stmt) = db.prepare("SELECT path FROM projects") else {
        return WorktreePruneSummary::default();
    };
    let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) else {
        return WorktreePruneSummary::default();
    };
    let mut seen_common_dirs: HashSet<PathBuf> = HashSet::new();
    let mut summary = WorktreePruneSummary::default();
    let paths = rows.flatten().collect::<Vec<_>>();
    drop(stmt);
    for path_text in paths {
        let trimmed = path_text.trim();
        if trimmed.is_empty() {
            continue;
        }
        let repo_path = Path::new(trimmed);
        if !repo_path.is_dir() {
            continue;
        }
        let Some(common_dir) = resolve_git_common_dir(repo_path) else {
            continue;
        };
        if !seen_common_dirs.insert(common_dir.clone()) {
            continue;
        }
        let worktrees_admin = common_dir.join("worktrees");
        if !worktrees_admin.is_dir() {
            continue;
        }
        let before = count_dir_entries(&worktrees_admin);
        if before == 0 || any_worktree_on_missing_disk(&worktrees_admin) {
            continue;
        }
        if run_git_command(repo_path, &["worktree", "prune"], GIT_PRUNE_TIMEOUT).is_some() {
            summary.repos += 1;
            let after = count_dir_entries(&worktrees_admin);
            summary.pruned_entries += before.saturating_sub(after);
        }
    }
    summary
}

/// Whether the folder of a worktree recorded in `worktrees_admin` can't be seen because its disk is
/// not mounted: nothing of its path is left below a mount parent, or below an empty folder (a
/// mount point anywhere else).
fn any_worktree_on_missing_disk(worktrees_admin: &Path) -> bool {
    let Ok(entries) = fs::read_dir(worktrees_admin) else {
        return true;
    };
    entries.flatten().any(|entry| {
        // The path of the worktree's own `.git` file; relative ones start at the record's folder.
        let Ok(recorded) = fs::read_to_string(entry.path().join("gitdir")) else {
            return false;
        };
        let git_file = entry.path().join(recorded.trim());
        let Some(folder) = git_file.parent().filter(|folder| !folder.exists()) else {
            return false;
        };
        #[cfg(unix)]
        if !crate::zmx::on_present_volume(folder) {
            return true;
        }
        folder
            .ancestors()
            .find(|ancestor| ancestor.is_dir())
            .is_none_or(|existing| {
                fs::read_dir(existing).is_ok_and(|mut inside| inside.next().is_none())
            })
    })
}

fn count_dir_entries(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .map(|entries| entries.flatten().count() as u64)
        .unwrap_or(0)
}

fn resolve_git_common_dir(repo_path: &Path) -> Option<PathBuf> {
    let stdout = run_git_command(
        repo_path,
        &["rev-parse", "--git-common-dir"],
        GIT_PROBE_TIMEOUT,
    )?;
    let raw = stdout.trim();
    if raw.is_empty() {
        return None;
    }
    let resolved = PathBuf::from(raw);
    let absolute = if resolved.is_absolute() {
        resolved
    } else {
        repo_path.join(resolved)
    };
    Some(fs::canonicalize(&absolute).unwrap_or(absolute))
}

fn run_git_command(cwd: &Path, args: &[&str], timeout: Duration) -> Option<String> {
    let mut cmd: Command = crate::platform::process::background_command("git");
    cmd.current_dir(cwd)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().ok()?;
    let stdout_pipe = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        use std::io::Read as _;
        let mut out = String::new();
        let _ = stdout_pipe.take(256 * 1024).read_to_string(&mut out);
        out
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let stdout = reader.join().unwrap_or_default();
    status.is_some_and(|s| s.success()).then_some(stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::tests::helpers::test_app_state;

    /// The prune forgot every worktree on an unplugged disk, and with it what was staged there.
    #[tokio::test]
    async fn a_worktree_on_an_unplugged_disk_is_not_forgotten() {
        let temp = tempfile::tempdir().unwrap();
        let state = test_app_state(crate::paths::get_gxserver_paths(Some(
            temp.path().to_path_buf(),
        )));
        let db = crate::storage::open_gxserver_database(&state.paths).unwrap();
        let repo = temp.path().join("repo");
        let disk = temp.path().join("disk");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&disk).unwrap();
        let git = |args: &[&str]| {
            let author = [
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
            ];
            let args = [&author[..], args].concat();
            run_git_command(&repo, &args, GIT_PROBE_TIMEOUT).expect("git")
        };
        git(&["init"]);
        git(&["commit", "--allow-empty", "-m", "first"]);
        let folder = disk.join("work");
        git(&["worktree", "add", folder.to_str().unwrap()]);
        crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str())
            .create_project(
                serde_json::json!({ "name": "Repo", "path": repo })
                    .as_object()
                    .unwrap(),
            )
            .unwrap();
        // The disk is unplugged: its mount point stays behind, empty.
        fs::remove_dir_all(&folder).unwrap();
        let recorded = repo.join(".git/worktrees/work");
        assert_eq!(prune_git_worktrees(&db), WorktreePruneSummary::default());
        assert!(recorded.exists());
        // The disk is there and the folder is not: deleted, so its record goes.
        fs::write(disk.join("other.txt"), "").unwrap();
        assert_eq!(prune_git_worktrees(&db).pruned_entries, 1);
        assert!(!recorded.exists());
    }
}
