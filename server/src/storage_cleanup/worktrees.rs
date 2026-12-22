//! Daily `git worktree prune` across registered project repositories (Q1712, 2026-12-16).
//!
//! Only removes stale `.git/worktrees/<name>` administrative records whose working directory is
//! already gone on disk; never touches live worktrees, branches, or working files.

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
        if before == 0 {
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
